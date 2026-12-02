// SPDX-License-Identifier: Apache-2.0
//! Items: finding them in a planner folder, summarising them, creating them and keeping their front matter valid.

use crate::classify::{self, guess_type, id_in_name, parse_id};
use crate::frontmatter as fm;
use crate::model::*;
use crate::util;
use std::fs;
use std::path::{Path, PathBuf};

/// The file that holds an item inside its own folder.
pub const ITEM_FILE: &str = "README.md";
/// Sub-folders of an item folder that hold its files (never items themselves).
pub const IMAGES_DIR: &str = "images";
pub const ATTACHMENTS_DIR: &str = "attachments";
/// Files at the top of a planner folder that are not items.
pub const RESERVED_FILES: &[&str] = &["agents.md", "claude.md", "readme.md", "index.md", "changelog.md", "template.md", "_template.md"];

fn is_markdown(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

fn item_file_in(dir: &Path) -> Option<PathBuf> {
    for n in ["README.md", "readme.md", "Readme.md", "index.md", "INDEX.md"] {
        let p = dir.join(n);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// The Markdown files of the items in a planner folder: flat `.md` files, and `README.md` of item folders.
/// Looks up to three levels deep (for grouping folders such as `bugs/2026/`), at most `limit` items.
pub fn discover(folder: &Path, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(folder, 0, true, limit, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, depth: u32, top: bool, limit: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= limit {
            return;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            let lower = name.to_ascii_lowercase();
            if util::is_ignored_dir(&name) || lower == IMAGES_DIR || lower == ATTACHMENTS_DIR || lower == "assets" || name.starts_with('_') {
                continue;
            }
            // A nested planner folder (for example `plans/bugs`) has items of its own.
            if crate::scan::is_nested_planner_dir(&path) {
                continue;
            }
            if let Some(md) = item_file_in(&path) {
                out.push(md);
            } else if depth < 2 {
                walk(&path, depth + 1, false, limit, out);
            }
        } else if ft.is_file() && is_markdown(&path) && !name.starts_with('.') {
            let lower = name.to_ascii_lowercase();
            if (top && RESERVED_FILES.contains(&lower.as_str())) || lower == "agents.md" || lower == "claude.md" {
                continue;
            }
            out.push(path);
        }
    }
}

/// Counts checklist items (`- [ ] text`, `- [x] text`, also `*`, `+` and numbered) outside fenced code.
/// Empty boxes with no text are placeholders and don't count.
pub fn checklist_counts(body: &str) -> (u32, u32) {
    let boxes = checklist_boxes(body);
    (boxes.iter().filter(|(c, _)| *c).count() as u32, boxes.len() as u32)
}

/// Unchecked boxes. With `skip_dropped`, a box whose text says "dropped:" (AGENTS.md section 4) isn't counted.
pub fn open_boxes(body: &str, skip_dropped: bool) -> u32 {
    checklist_boxes(body).iter().filter(|(c, text)| !*c && !(skip_dropped && text.to_ascii_lowercase().contains("dropped:"))).count() as u32
}

/// Every checklist box outside fenced code: (checked, text after the box).
fn checklist_boxes(body: &str) -> Vec<(bool, &str)> {
    let mut out = Vec::new();
    let mut fence: Option<String> = None;
    for line in body.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            let marker: String = t.chars().take_while(|c| *c == '`' || *c == '~').collect();
            match &fence {
                Some(f) if marker.starts_with(f.as_str()) => fence = None,
                None => fence = Some(marker),
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        let rest = if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")) {
            r
        } else {
            let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits == 0 {
                continue;
            }
            match t[digits..].strip_prefix(". ").or_else(|| t[digits..].strip_prefix(") ")) {
                Some(r) => r,
                None => continue,
            }
        };
        let (checked, text) = if let Some(x) = rest.strip_prefix("[ ]") {
            (false, x)
        } else if let Some(x) = rest.strip_prefix("[x]").or_else(|| rest.strip_prefix("[X]")) {
            (true, x)
        } else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        out.push((checked, text));
    }
    out
}

/// The first `# ` heading of a body, if any.
pub fn first_heading(body: &str) -> Option<String> {
    body.lines()
        .find_map(|l| l.strip_prefix("# ").map(|h| h.trim().trim_end_matches('#').trim().to_string()))
        .filter(|h| !h.is_empty())
}

/// The item's type: front matter `type`, then its id, then its file/folder name and content, then the folder's kind.
pub fn item_type(front: &fm::FrontMatter, name: &str, body: &str, folder_kind: FolderKind) -> Option<ItemType> {
    if let Some(t) = front.str("type").and_then(|s| ItemType::parse(&s)) {
        return Some(t);
    }
    if let Some(id) = front.str("id").and_then(|s| parse_id(&s)) {
        return Some(id.item_type);
    }
    if let Some(t) = guess_type(name, body) {
        return Some(t);
    }
    folder_kind.only_type()
}

/// The name used for type guesses: the item folder's name for `README.md`, else the file name.
pub fn display_name(md: &Path) -> String {
    let file = md.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if item_file_in(md.parent().unwrap_or(md)).as_deref() == Some(md) {
        if let Some(dir) = md.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()) {
            return dir.to_string();
        }
    }
    file.to_string()
}

/// True when `md` is the main file of its own item folder (`<folder>/<ID>-slug/README.md`).
pub fn is_folder_item(md: &Path, planner_folder: &Path) -> bool {
    md.parent().is_some_and(|p| p != planner_folder) && item_file_in(md.parent().unwrap()).as_deref() == Some(md)
}

/// Builds the summary of one item from its text.
pub fn summarize(root: &Path, planner_folder: &Path, folder_kind: FolderKind, md: &Path, text: &str) -> ItemSummary {
    let front = fm::parse(text);
    let body = fm::body(text);
    let name = display_name(md);
    let folder_item = is_folder_item(md, planner_folder);
    let item_dir = if folder_item { md.parent().map(|d| util::rel(root, d)) } else { None };
    let stem = Path::new(&name).file_stem().and_then(|s| s.to_str()).unwrap_or(&name).to_string();
    let title = front.str("title").or_else(|| first_heading(body)).unwrap_or(stem);
    let (done, total) = checklist_counts(body);
    let attachment_count = match front.get("attachments") {
        Some(serde_yaml::Value::Sequence(s)) => s.len() as u32,
        _ if folder_item => crate::attachments::files_on_disk(md.parent().unwrap()).len() as u32,
        _ => 0,
    };
    let id = front.str("id").and_then(|s| parse_id(&s)).map(|i| i.canonical);
    ItemSummary {
        md_path: util::rel(root, md),
        item_dir,
        folder: util::rel(root, planner_folder),
        id,
        item_type: item_type(&front, &name, body, folder_kind),
        title,
        status: front.str("status").map(|s| s.to_ascii_lowercase()),
        priority: front.str("priority").map(|s| s.to_ascii_lowercase()),
        created: front.str("created"),
        updated: front.str("updated"),
        done_count: done,
        task_count: total,
        attachment_count,
        has_front_matter: front.present,
        implementation: front.str("implementation").map(|s| s.to_ascii_lowercase()),
        fix: front.str("fix").map(|s| s.to_ascii_lowercase()),
        verified: parse_yes_no(front.get("verified")),
        done: parse_yes_no(front.get("done")),
        approved: parse_yes_no(front.get("approved")),
        approved_on: front.str("approved-on"),
    }
}

/// Sets `approved: yes` with `approved-on: <today>`, or `approved: no` without a date, in text.
pub fn apply_approval(text: &str, approved: bool, today: &str) -> String {
    if approved {
        let out = fm::set_scalar(text, "approved", "yes");
        fm::set_scalar(&out, "approved-on", today)
    } else {
        let out = fm::set_scalar(text, "approved", "no");
        fm::remove(&out, "approved-on")
    }
}

/// Is the item finished, judged from front matter alone (for items being completed)?
fn finished_in_front(t: ItemType, front: &fm::FrontMatter, status: &str) -> bool {
    match t {
        ItemType::Feature => front.str("implementation").as_deref() == Some("done") || matches!(status, "done" | "dropped"),
        ItemType::Bug => matches!(front.str("fix").as_deref(), Some("fixed" | "wont-fix")) || matches!(status, "fixed" | "verified" | "wont-fix" | "duplicate"),
        ItemType::Task => parse_yes_no(front.get("done")) == Some(true) || matches!(status, "done" | "dropped"),
    }
}

/// `yes`/`no` (YAML may also give a boolean).
pub fn parse_yes_no(v: Option<&serde_yaml::Value>) -> Option<bool> {
    match v? {
        serde_yaml::Value::Bool(b) => Some(*b),
        serde_yaml::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" | "y" => Some(true),
            "no" | "false" | "n" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// The implementation/fix fields a status implies. Statuses that say nothing about them (feature
/// `in-progress`, bug `duplicate`) imply nothing, so the fields are left as they are.
pub fn progress_fields_for_status(t: ItemType, status: &str) -> Vec<(&'static str, &'static str)> {
    match (t, status) {
        (ItemType::Feature, "proposed" | "planned" | "dropped") => vec![("implementation", "none")],
        (ItemType::Feature, "partial") => vec![("implementation", "partial")],
        (ItemType::Feature, "done") => vec![("implementation", "done")],
        (ItemType::Bug, "open" | "confirmed") => vec![("fix", "none"), ("verified", "no")],
        (ItemType::Bug, "in-progress") => vec![("fix", "in-progress"), ("verified", "no")],
        (ItemType::Bug, "fixed") => vec![("fix", "fixed"), ("verified", "no")],
        (ItemType::Bug, "verified") => vec![("fix", "fixed"), ("verified", "yes")],
        (ItemType::Bug, "wont-fix") => vec![("fix", "wont-fix"), ("verified", "no")],
        (ItemType::Task, "todo" | "in-progress" | "dropped") => vec![("done", "no")],
        (ItemType::Task, "done") => vec![("done", "yes")],
        _ => vec![],
    }
}

/// Is the item finished (built, fixed or closed)? See `item_is_finished`.
pub fn is_finished(item: &ItemSummary) -> bool {
    let status = item.status.as_deref().unwrap_or("");
    match item.item_type {
        Some(ItemType::Feature) => item.implementation.as_deref() == Some("done") || matches!(status, "done" | "dropped"),
        Some(ItemType::Bug) => {
            matches!(item.fix.as_deref(), Some("fixed" | "wont-fix")) || matches!(status, "fixed" | "verified" | "wont-fix" | "duplicate")
        }
        Some(ItemType::Task) => item.done == Some(true) || matches!(status, "done" | "dropped"),
        None => false,
    }
}

/// Default implementation/fix fields for an item that has none yet, derived from its status.
fn default_progress_fields(t: ItemType, status: &str) -> Vec<(&'static str, &'static str)> {
    let mut v = progress_fields_for_status(t, status);
    let keys: Vec<&str> = match t {
        ItemType::Feature => vec!["implementation"],
        ItemType::Bug => vec!["fix", "verified"],
        ItemType::Task => vec!["done"],
    };
    for k in keys {
        if !v.iter().any(|(key, _)| *key == k) {
            v.push((k, if k == "verified" || k == "done" { "no" } else if t == ItemType::Bug && status == "duplicate" { "wont-fix" } else { "none" }));
        }
    }
    v
}

/// Sets `status` and the implementation/fix fields it implies, in text.
pub fn apply_status(text: &str, t: Option<ItemType>, status: &str) -> String {
    let mut out = fm::set_scalar(text, "status", status);
    if let Some(t) = t {
        for (k, v) in progress_fields_for_status(t, status) {
            out = fm::set_scalar(&out, k, v);
        }
    }
    out
}

/// The body of a new item.
pub fn template(t: ItemType, title: &str) -> String {
    match t {
        ItemType::Feature => format!(
            "# {title}\n\n\
             ## Summary\n\n\
             <!-- One or two sentences: what this feature does and who it is for. -->\n\n\
             ## Motivation\n\n\
             <!-- Why it is needed. Link related items by id, for example BUG-brave-otter-7K2M. -->\n\n\
             ## Requirements\n\n\
             <!-- One checkbox per requirement. Agents check a box only when that requirement is fully implemented. -->\n\
             - [ ] \n\n\
             ## Acceptance criteria\n\n\
             - [ ] \n\n\
             ## Design notes\n\n\
             ## Out of scope\n\n\
             ## Implementation log\n\n\
             <!-- Agents append one dated entry per work session, newest last. -->\n"
        ),
        ItemType::Bug => format!(
            "# {title}\n\n\
             ## Summary\n\n\
             <!-- One or two sentences describing the problem. -->\n\n\
             ## Environment\n\n\
             - App version: \n\
             - OS: \n\n\
             ## Steps to reproduce\n\n\
             1. \n\n\
             ## Expected result\n\n\
             ## Actual result\n\n\
             ## Fix checklist\n\n\
             - [ ] Root cause identified\n\
             - [ ] Fix implemented\n\
             - [ ] Regression test added\n\
             - [ ] Verified with the steps to reproduce\n\n\
             ## Implementation log\n\n\
             <!-- Agents append one dated entry per work session, newest last. -->\n"
        ),
        ItemType::Task => format!(
            "# {title}\n\n\
             ## Summary\n\n\
             <!-- One or two sentences: what needs doing and why. Tasks are work that is neither a feature nor a bug. -->\n\n\
             ## Steps\n\n\
             <!-- One checkbox per step. Agents check a box only when that step is fully done. -->\n\
             - [ ] \n\n\
             ## Done when\n\n\
             - [ ] \n\n\
             ## Notes\n\n\
             ## Implementation log\n\n\
             <!-- Agents append one dated entry per work session, newest last. -->\n"
        ),
    }
}

/// The front matter of a new item, in canonical key order.
pub fn new_front_matter(id: &str, t: ItemType, title: &str, today: &str) -> String {
    let progress = match t {
        ItemType::Feature => "implementation: none\napproved: no\n",
        ItemType::Bug => "fix: none\nverified: no\napproved: no\n",
        ItemType::Task => "done: no\napproved: no\n",
    };
    format!(
        "---\nid: {id}\ntype: {}\ntitle: {}\nstatus: {}\n{progress}priority: medium\ncreated: {today}\nupdated: {today}\nattachments: []\n---\n\n",
        t.as_str(),
        fm::scalar(title),
        t.initial_status()
    )
}

/// Adds whatever an item's front matter is missing (id, type, title, status, created, updated) without
/// touching fields that are already there. Returns None when nothing needed to change, or when the type
/// can't be told (an unclassified file in a mixed folder).
pub fn complete_front_matter(text: &str, name: &str, folder_kind: FolderKind, next_id: &mut dyn FnMut(ItemType) -> String, today: &str) -> Option<String> {
    let front = fm::parse(text);
    if front.invalid {
        return None;
    }
    let body = fm::body(text);
    let t = item_type(&front, name, body, folder_kind)?;
    let mut out = text.to_string();
    let has_valid_id = front.str("id").and_then(|s| parse_id(&s)).is_some_and(|id| id.item_type == t);
    if !has_valid_id {
        out = fm::set_scalar(&out, "id", &next_id(t));
    }
    if front.str("type").is_none() {
        out = fm::set_scalar(&out, "type", t.as_str());
    }
    if front.str("title").is_none() {
        let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name).to_string();
        let title = first_heading(body).unwrap_or(stem);
        out = fm::set_scalar(&out, "title", &title);
    }
    let status = front.str("status").map(|s| s.to_ascii_lowercase());
    if status.is_none() {
        out = fm::set_scalar(&out, "status", t.initial_status());
    }
    let status = status.unwrap_or_else(|| t.initial_status().to_string());
    for (k, v) in default_progress_fields(t, &status) {
        if front.get(k).is_none() {
            out = fm::set_scalar(&out, k, v);
        }
    }
    // Items that predate approval: finished ones count as approved (they were built), open ones wait for approval.
    if front.get("approved").is_none() {
        let finished = finished_in_front(t, &front, &status) || finished_in_front(t, &fm::parse(&out), &status);
        out = fm::set_scalar(&out, "approved", if finished { "yes" } else { "no" });
    }
    if front.str("created").is_none() {
        out = fm::set_scalar(&out, "created", today);
    }
    if front.str("updated").is_none() {
        out = fm::set_scalar(&out, "updated", today);
    }
    if out == text {
        None
    } else {
        Some(out)
    }
}

/// Every id in the repo's planner folders (front matter ids and ids in item folder names).
pub fn collect_ids(root: &Path, folders: &[FolderNode]) -> Vec<(String, PathBuf, Option<String>)> {
    let mut out = Vec::new();
    for f in folders.iter().filter(|f| f.is_planner) {
        let dir = root.join(&f.rel_path);
        for md in discover(&dir, 5000) {
            let text = util::read_prefix(&md, 16 * 1024).unwrap_or_default();
            let front = fm::parse(&text);
            if let Some(id) = front.str("id").and_then(|s| parse_id(&s)) {
                out.push((id.canonical, md.clone(), front.str("created")));
            } else if let Some(id) = id_in_name(&display_name(&md)) {
                out.push((id.canonical, md.clone(), None));
            }
        }
    }
    out
}

/// Hands out new named ids (FEAT-0023), `FEAT-sweet-salmon-46TF`, that no item in the repo uses yet. Random
/// names keep two branches from picking the same id, which numbering couldn't.
pub struct IdAllocator {
    used: std::collections::HashSet<String>,
    random: Box<dyn FnMut() -> u64>,
}

impl IdAllocator {
    /// `used`: the canonical ids already in the repo.
    pub fn new(used: impl IntoIterator<Item = String>) -> Self {
        Self::with_random(used, Box::new(util::random_u64))
    }

    /// The same with a chosen random source (tests).
    pub fn with_random(used: impl IntoIterator<Item = String>, random: Box<dyn FnMut() -> u64>) -> Self {
        IdAllocator { used: used.into_iter().map(|s| s.to_ascii_uppercase()).collect(), random }
    }

    pub fn next(&mut self, t: ItemType) -> String {
        loop {
            let id = classify::generate_id(t, &mut self.random);
            if self.used.insert(id.to_ascii_uppercase()) {
                return id;
            }
        }
    }
}

/// The folder name of a new item: `<ID>-<slug>`.
pub fn item_dir_name(id: &str, title: &str) -> String {
    format!("{id}-{}", util::slug(title, 48))
}

/// Rewrites relative links and images (`](path)`) so they still work after the file moves one folder deeper.
pub fn rebase_links_one_level_down(body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 32);
    let mut rest = body;
    while let Some(i) = rest.find("](") {
        out.push_str(&rest[..i + 2]);
        rest = &rest[i + 2..];
        let target_end = rest.find(')').unwrap_or(rest.len());
        let target = &rest[..target_end];
        let is_relative = !target.is_empty()
            && !target.starts_with('#')
            && !target.starts_with('/')
            && !target.starts_with('<')
            && !target.contains("://")
            && !target.starts_with("mailto:");
        if is_relative {
            out.push_str("../");
        }
    }
    out.push_str(rest);
    out
}

/// Is `s` an allowed status for `t`?
pub fn valid_status(t: ItemType, s: &str) -> bool {
    t.statuses().contains(&s)
}

pub fn valid_priority(s: &str) -> bool {
    PRIORITIES.contains(&s)
}

/// For tests and the API: the planner folder kind from items' types plus the fallback.
pub fn kind_of(types: &[Option<ItemType>], fallback: FolderKind) -> FolderKind {
    let mut c = classify::TypeCounts::default();
    types.iter().for_each(|t| c.add(*t));
    classify::kind_from_counts(&c, fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checklists() {
        let body = "- [ ] a\n- [x] b\n* [X] c\n1. [ ] d\n- [ ] \n```\n- [x] code\n```\n- not a box\n";
        assert_eq!(checklist_counts(body), (2, 4));
    }

    #[test]
    fn complete_assigns_id_and_fields() {
        let mut alloc = IdAllocator::new(Vec::new());
        let text = "# Login crash\n\n## Steps to reproduce\n1. x\n";
        let out = complete_front_matter(text, "login.md", FolderKind::Mixed, &mut |t| alloc.next(t), "2026-11-16").unwrap();
        let f = fm::parse(&out);
        let id = parse_id(&f.str("id").unwrap()).unwrap();
        assert_eq!((id.item_type, id.number), (ItemType::Bug, None));
        assert_eq!(f.str("type").as_deref(), Some("bug"));
        assert_eq!(f.str("title").as_deref(), Some("Login crash"));
        assert_eq!(f.str("status").as_deref(), Some("open"));
        assert!(fm::body(&out).ends_with("# Login crash\n\n## Steps to reproduce\n1. x\n"));
        // Running again changes nothing.
        assert!(complete_front_matter(&out, "login.md", FolderKind::Mixed, &mut |t| alloc.next(t), "2026-11-16").is_none());
    }

    #[test]
    fn complete_skips_unknown_type_in_mixed_folder() {
        let mut alloc = IdAllocator::new(Vec::new());
        assert!(complete_front_matter("hello", "notes.md", FolderKind::Mixed, &mut |t| alloc.next(t), "2026-11-16").is_none());
        assert!(complete_front_matter("hello", "notes.md", FolderKind::Features, &mut |t| alloc.next(t), "2026-11-16").is_some());
    }

    #[test]
    fn new_item_text_parses() {
        let text = new_front_matter("FEAT-0001", ItemType::Feature, "Dark mode: everywhere", "2026-11-16") + &template(ItemType::Feature, "Dark mode: everywhere");
        let f = fm::parse(&text);
        assert!(!f.invalid);
        assert_eq!(f.str("title").as_deref(), Some("Dark mode: everywhere"));
        assert_eq!(checklist_counts(fm::body(&text)), (0, 0));
    }

    #[test]
    fn allocator_skips_used_ids() {
        // FEAT-0023: the same random draws give a different id when the first is taken.
        let draws = || {
            let mut n = 0u64;
            Box::new(move || {
                n += 1;
                n * 7
            }) as Box<dyn FnMut() -> u64>
        };
        let first = IdAllocator::with_random(Vec::new(), draws()).next(ItemType::Feature);
        let mut alloc = IdAllocator::with_random(vec![first.clone()], draws());
        let second = alloc.next(ItemType::Feature);
        assert_ne!(first, second);
        assert!(parse_id(&second).is_some());
    }

    #[test]
    fn link_rebase() {
        assert_eq!(
            rebase_links_one_level_down("![a](images/a.png) [x](https://e.com) [y](#h) [z](other.md)"),
            "![a](../images/a.png) [x](https://e.com) [y](#h) [z](../other.md)"
        );
    }
}
