// SPDX-License-Identifier: Apache-2.0
//! Planner Explorer rules that every front end shares:
//!
//! - where New Feature / New Bug / New Task put the item (spec section 4.1),
//! - the All / Open / Done filter (4.3),
//! - attachments of a `spec.md`, stored in `spec-assets/` next to it (7.2), and one attachment API that works the
//!   same for items and specs.

use crate::attachments;
use crate::classify;
use crate::items;
use crate::model::*;
use crate::scan;
use crate::util;
use serde_yaml::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// The folder next to a `spec.md` that holds its images and attachments.
pub const SPEC_ASSETS_DIR: &str = "spec-assets";
/// The list of a spec's attachments, inside `spec-assets/`.
pub const SPEC_ATTACHMENTS_FILE: &str = "attachments.yaml";

/// The All / Open / Done item filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ItemFilter {
    All,
    Open,
    Done,
}

impl ItemFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemFilter::All => "all",
            ItemFilter::Open => "open",
            ItemFilter::Done => "done",
        }
    }
    pub fn parse(s: &str) -> Option<ItemFilter> {
        match s.trim().to_ascii_lowercase().as_str() {
            "all" => Some(ItemFilter::All),
            "open" => Some(ItemFilter::Open),
            "done" => Some(ItemFilter::Done),
            _ => None,
        }
    }
    /// All → Open → Done → All (the TUI's `h` key).
    pub fn next(self) -> ItemFilter {
        match self {
            ItemFilter::All => ItemFilter::Open,
            ItemFilter::Open => ItemFilter::Done,
            ItemFilter::Done => ItemFilter::All,
        }
    }
    pub fn keeps(self, item: &ItemSummary) -> bool {
        match self {
            ItemFilter::All => true,
            ItemFilter::Open => !is_done(item),
            ItemFilter::Done => is_done(item),
        }
    }
}

/// Is the item done? Features `done`/`dropped`, bugs `fixed`/`verified`/`wont-fix`/`duplicate`, tasks
/// `done`/`dropped`, and the progress fields those statuses imply (`implementation: done`, `fix: fixed`, `done: yes`).
pub fn is_done(item: &ItemSummary) -> bool {
    items::is_finished(item)
}

/// Where a new item goes, decided by [`target_for_new`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct NewItemTarget {
    /// The type folder, relative to the repo root (`.plans/features`, `backend/.plans/bugs`, `plans/tasks`).
    pub folder: String,
    /// The `.plans` (or legacy `plans`) folder that holds it.
    pub plans_folder: String,
    /// True when the repo has no `.plans/` yet, so Set Up has to run first.
    pub needs_setup: bool,
    /// True when the type folder doesn't exist yet and will be created.
    pub creates_folder: bool,
    /// True when this is a legacy `plans/` folder (the "Move to .plans" banner applies).
    pub legacy: bool,
}

/// The sub-folder of `.plans/` for a type.
pub fn type_dir(t: ItemType) -> &'static str {
    match t {
        ItemType::Feature => "features",
        ItemType::Bug => "bugs",
        ItemType::Task => "tasks",
    }
}

/// The `.plans` (or legacy planner folder `plans`) directly inside `dir` (repo-relative, "" for the root).
fn plans_in(root: &Path, dir: &str, planners: &[FolderNode]) -> Option<(String, bool)> {
    let join = |n: &str| if dir.is_empty() { n.to_string() } else { format!("{dir}/{n}") };
    let modern = join(classify::PLANS_DIR);
    if root.join(&modern).is_dir() {
        return Some((modern, false));
    }
    let legacy = join(classify::LEGACY_PLANS_DIR);
    if root.join(&legacy).is_dir() && planners.iter().any(|f| f.rel_path == legacy) {
        return Some((legacy, true));
    }
    None
}

/// Rule 4.1. New items always go in the matching type folder of the `.plans/` the selection belongs to: the
/// nearest component folder above the selection that has its own `.plans/`, else the repo's. Selecting an
/// unrelated folder never changes the target.
pub fn target_for_new(root: &Path, selection: Option<&str>, item_type: ItemType) -> NewItemTarget {
    let planners: Vec<FolderNode> = scan::scan(root).folders.into_iter().filter(|f| f.is_planner).collect();
    let mut found: Option<(String, bool)> = None;
    if let Some(sel) = selection.map(|s| s.trim_matches('/')).filter(|s| !s.is_empty()) {
        // Walk up from the selection; the repo root is handled below.
        let mut cur = Path::new(sel).parent().map(Path::to_path_buf);
        // A selected folder counts itself as a candidate parent too.
        if root.join(sel).is_dir() {
            cur = Some(PathBuf::from(sel));
        }
        while let Some(c) = cur.filter(|c| !c.as_os_str().is_empty()) {
            let rel = util::rel(Path::new(""), &c);
            // Skip folders that are themselves inside a `.plans` (the `.plans` itself is found from its parent).
            let name = c.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name != classify::PLANS_DIR {
                if let Some(hit) = plans_in(root, &rel, &planners) {
                    found = Some(hit);
                    break;
                }
            }
            cur = c.parent().map(Path::to_path_buf);
        }
    }
    let found = found.or_else(|| plans_in(root, "", &planners));
    let (plans_folder, legacy, needs_setup) = match found {
        Some((p, legacy)) => (p, legacy, false),
        None => (classify::PLANS_DIR.to_string(), false, true),
    };
    let folder = format!("{plans_folder}/{}", type_dir(item_type));
    let creates_folder = !root.join(&folder).is_dir();
    NewItemTarget { folder, plans_folder, needs_setup, creates_folder, legacy }
}

/// The result of creating an item with rule 4.1.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct NewItemResult {
    pub item: ItemSummary,
    /// A one-line notice to show, for example when Set Up had to run first.
    pub notice: Option<String>,
}

// ---------------------------------------------------------------------------------------------------------------
// Attachments of items and specs

/// Is `md` (absolute) a spec file? `spec.md` (any case) outside planner folders.
pub fn is_spec_path(root: &Path, md: &Path) -> bool {
    let is_spec_name = md.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(crate::spec::SPEC_FILE));
    if !is_spec_name {
        return false;
    }
    let rel = util::rel(root, md);
    let folders = scan::scan(root).folders;
    !folders.iter().any(|f| f.is_planner && rel.starts_with(&format!("{}/", f.rel_path)))
}

/// The folder whose `images/` and `attachments/` hold a spec's files.
pub fn spec_assets_dir(spec_md: &Path) -> PathBuf {
    spec_md.parent().unwrap_or(Path::new(".")).join(SPEC_ASSETS_DIR)
}

/// The attachments listed in a spec's `attachments.yaml`, with `exists` filled in.
pub fn spec_listed(spec_md: &Path) -> Vec<AttachmentInfo> {
    let assets = spec_assets_dir(spec_md);
    let Ok(text) = fs::read_to_string(assets.join(SPEC_ATTACHMENTS_FILE)) else { return Vec::new() };
    let Ok(v) = serde_yaml::from_str::<Value>(&text) else { return Vec::new() };
    let seq = match &v {
        Value::Sequence(s) => s.clone(),
        Value::Mapping(m) => match m.get(Value::String("attachments".into())) {
            Some(Value::Sequence(s)) => s.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    // Reuse the item parser by wrapping the list in front matter.
    let fake = format!("---\nattachments:\n{}\n---\n", serde_yaml::to_string(&Value::Sequence(seq)).unwrap_or_default()
        .lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n"));
    attachments::listed(&assets, &fake)
}

fn write_spec_list(spec_md: &Path, list: &[AttachmentInfo]) -> Result<()> {
    let assets = spec_assets_dir(spec_md);
    let mut text = String::from("# Attachments of the spec.md next to this folder. Kept in step with images/ and attachments/ by Planner Explorer.\nattachments:\n");
    if list.is_empty() {
        text = text.trim_end().to_string() + " []\n";
    } else {
        for l in attachments::render(list) {
            text.push_str(&l);
            text.push('\n');
        }
    }
    util::write_atomic(&assets.join(SPEC_ATTACHMENTS_FILE), &text)
}

/// Brings a spec's `attachments.yaml` in step with `spec-assets/images` and `spec-assets/attachments`.
pub fn spec_sync(spec_md: &Path, today: &str) -> Result<Vec<AttachmentInfo>> {
    let assets = spec_assets_dir(spec_md);
    let on_disk = attachments::files_on_disk(&assets);
    let old = spec_listed(spec_md);
    let mut new: Vec<AttachmentInfo> = Vec::new();
    for mut a in old.iter().cloned() {
        if !a.exists || new.iter().any(|n| n.file == a.file) {
            continue;
        }
        a.size = fs::metadata(assets.join(&a.file)).map(|m| m.len()).unwrap_or(a.size);
        new.push(a);
    }
    for f in &on_disk {
        if new.iter().any(|a| &a.file == f) {
            continue;
        }
        let size = fs::metadata(assets.join(f)).map(|m| m.len()).unwrap_or(0);
        new.push(AttachmentInfo { file: f.clone(), kind: attachments::kind_for(f), size, added: today.to_string(), description: String::new(), exists: true });
    }
    let unchanged = new.len() == old.len() && new.iter().zip(old.iter()).all(|(a, b)| a.file == b.file && a.size == b.size && a.kind == b.kind);
    let has_file = assets.join(SPEC_ATTACHMENTS_FILE).is_file();
    if !(unchanged && (has_file || new.is_empty())) {
        write_spec_list(spec_md, &new)?;
    }
    Ok(new)
}

pub fn spec_set_description(spec_md: &Path, file: &str, description: &str) -> Result<()> {
    let mut list = spec_listed(spec_md);
    let a = list.iter_mut().find(|a| a.file == file).ok_or_else(|| PlannerError::not_found(format!("“{file}” isn't an attachment of this spec")))?;
    a.description = description.trim().to_string();
    write_spec_list(spec_md, &list)
}

/// The file types accepted without asking (spec 7.2). Others are accepted as kind `other` after a confirmation.
pub const ACCEPTED_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "heic", "svg", "pdf", "zip", "doc", "docx", "rtf", "odt", "xls", "xlsx", "csv", "ods",
    "ppt", "pptx", "odp", "md", "markdown", "txt", "log", "json", "yaml", "yml", "toml",
];

/// True when adding a file of this name should ask the user first (its type isn't in the accepted list).
#[cfg_attr(feature = "ffi", uniffi::export(name = "needs_attachment_confirmation"))]
pub fn needs_attachment_confirmation_export(file_name: String) -> bool {
    needs_confirmation(&file_name)
}

/// True when adding a file of this name should ask the user first (its type isn't in the accepted list).
pub fn needs_confirmation(file_name: &str) -> bool {
    let ext = Path::new(file_name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    !ACCEPTED_EXTENSIONS.contains(&ext.as_str())
}

/// `pasted-<yyyyMMdd-HHmmss>.png` for the current local time.
pub fn pasted_image_name() -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let fmt = time::macros::format_description!("[year][month][day]-[hour][minute][second]");
    format!("pasted-{}.png", now.format(&fmt).unwrap_or_else(|_| "image".into()))
}

/// Replaces Markdown link targets equal to `old` with `new` in `text` (`](old)` and `](old "title")`).
pub fn rename_links(text: &str, old: &str, new: &str) -> String {
    let mut out = text.replace(&format!("]({old})"), &format!("]({new})"));
    out = out.replace(&format!("]({old} "), &format!("]({new} "));
    let enc_old = old.replace(' ', "%20");
    if enc_old != old {
        out = out.replace(&format!("]({enc_old})"), &format!("]({})", new.replace(' ', "%20")));
    }
    out
}

/// True when `text` links to `link`.
pub fn is_linked(text: &str, link: &str) -> bool {
    text.contains(&format!("]({link})")) || text.contains(&format!("]({link} ")) || text.contains(&format!("]({})", link.replace(' ', "%20")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(t: ItemType, status: &str) -> ItemSummary {
        ItemSummary {
            md_path: "x".into(), item_dir: None, folder: "f".into(), id: None, item_type: Some(t), title: "t".into(),
            status: Some(status.into()), priority: None, created: None, updated: None, done_count: 0, task_count: 0,
            attachment_count: 0, has_front_matter: true, implementation: None, fix: None, verified: None, done: None,
            approved: None, approved_on: None,
        }
    }

    #[test]
    fn done_filter() {
        assert!(is_done(&summary(ItemType::Feature, "done")));
        assert!(is_done(&summary(ItemType::Feature, "dropped")));
        assert!(!is_done(&summary(ItemType::Feature, "in-progress")));
        for s in ["fixed", "verified", "wont-fix", "duplicate"] {
            assert!(is_done(&summary(ItemType::Bug, s)), "{s}");
        }
        assert!(!is_done(&summary(ItemType::Bug, "open")));
        assert!(is_done(&summary(ItemType::Task, "done")));
        assert!(!is_done(&summary(ItemType::Task, "todo")));
        assert!(ItemFilter::Open.keeps(&summary(ItemType::Bug, "open")));
        assert!(!ItemFilter::Open.keeps(&summary(ItemType::Bug, "fixed")));
        assert!(ItemFilter::Done.keeps(&summary(ItemType::Bug, "fixed")));
        assert_eq!(ItemFilter::All.next(), ItemFilter::Open);
        assert_eq!(ItemFilter::Done.next(), ItemFilter::All);
    }

    #[test]
    fn links() {
        let t = "![](images/a b.png) and [x](attachments/r.pdf \"t\")";
        assert!(is_linked(t, "attachments/r.pdf"));
        let r = rename_links(t, "attachments/r.pdf", "attachments/s.pdf");
        assert!(r.contains("](attachments/s.pdf \"t\")"));
        assert!(needs_confirmation("a.exe"));
        assert!(!needs_confirmation("a.PNG"));
        assert!(pasted_image_name().starts_with("pasted-"));
    }
}
