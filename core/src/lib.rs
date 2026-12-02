// SPDX-License-Identifier: Apache-2.0
//! Planner Explorer core: everything the app knows about planner folders, items, ids, front matter and
//! attachments, plus the OpenRouter assistant. The macOS app talks to it through UniFFI; the Windows app and the
//! terminal app use it directly.
//!
//! Paths in the API are relative to the repo root and use `/` separators. Functions named `…_in_text`
//! transform an editor's in-memory text; the others read and write files.

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!();

pub mod ai;
pub mod attachments;
pub mod classify;
pub mod extract;
pub mod frontmatter;
pub mod highlight;
pub mod instructions;
pub mod items;
pub mod model;
pub mod planning;
pub mod repo_ext;
pub mod scan;
pub mod selftest;
pub mod settings;
pub mod spec;
#[doc(hidden)]
pub mod testdata;
pub mod util;
pub mod watch;

pub use model::*;
pub use planning::{ItemFilter, NewItemResult, NewItemTarget};
pub use repo_ext::AddedAttachment;
pub use ai::{Assistant, AssistantEvent, AssistantListener, ModelHeader};

use attachments::{AttachmentStore, FolderStore};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// An in-editor replacement, in UTF-16 units so the Mac and Windows text views can apply it directly.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct FrontMatterEdit {
    pub utf16_start: u32,
    pub utf16_length: u32,
    pub replacement: String,
}

/// Where to store a pasted or dropped image, and how to link it from the item.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ImageTarget {
    pub absolute_path: String,
    /// Relative to the item's Markdown file: `images/<name>`.
    pub link_path: String,
}

/// The result of bringing an item's `attachments:` list in step with its folders.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct AttachmentSync {
    pub text: String,
    pub changed: bool,
    pub attachments: Vec<AttachmentInfo>,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The repo root containing `path` (the nearest folder with `.git`), or None.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn find_repo_root(path: String) -> Option<String> {
    let mut p = PathBuf::from(path);
    loop {
        if p.join(".git").exists() {
            return Some(p.to_string_lossy().to_string());
        }
        if !p.pop() {
            return None;
        }
    }
}

/// The kind a folder name suggests by convention (`bugs`, `bug reports`, `features`, `plans`, `backlog`…).
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn kind_for_folder_name(name: String) -> Option<FolderKind> {
    classify::kind_from_name(&name)
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn attachment_kind(file_name: String) -> AttachmentKind {
    attachments::kind_for(&file_name)
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn statuses_for(item_type: ItemType) -> Vec<String> {
    item_type.statuses().iter().map(|s| s.to_string()).collect()
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn priorities() -> Vec<String> {
    PRIORITIES.iter().map(|s| s.to_string()).collect()
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn today() -> String {
    util::today()
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// The front matter fields of in-memory text.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn parse_front_matter(text: String) -> FrontMatterInfo {
    let f = frontmatter::parse(&text);
    let parsed = f.str("id").and_then(|s| classify::parse_id(&s));
    let id = parsed.as_ref().map(|i| i.canonical.clone());
    FrontMatterInfo {
        present: f.present,
        invalid: f.invalid,
        item_type: f.str("type").and_then(|t| ItemType::parse(&t)).or_else(|| parsed.as_ref().map(|i| i.item_type)),
        id,
        title: f.str("title"),
        status: f.str("status"),
        priority: f.str("priority"),
        implementation: f.str("implementation").map(|s| s.to_ascii_lowercase()),
        fix: f.str("fix").map(|s| s.to_ascii_lowercase()),
        verified: items::parse_yes_no(f.get("verified")),
        done: items::parse_yes_no(f.get("done")),
        approved: items::parse_yes_no(f.get("approved")),
        utf16_length: if f.present { utf16_len(&text[..f.block_len]) } else { 0 },
    }
}

/// Sets `status` and the `implementation` / `fix` / `verified` fields it implies (done → implementation done,
/// verified → fix fixed and verified yes…), keeping the rest of the front matter as it is.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn apply_status_in_text(text: String, status: String) -> String {
    let info = parse_front_matter(text.clone());
    items::apply_status(&text, info.item_type, &status.trim().to_ascii_lowercase())
}

/// Is the item finished? Features: `implementation: done`, or status `done` / `dropped`. Bugs: `fix: fixed` /
/// `wont-fix`, or status `fixed`, `verified`, `wont-fix` or `duplicate`. Tasks: `done: yes`, or status `done` /
/// `dropped`. Items of unknown type are never finished.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn item_is_finished(item: ItemSummary) -> bool {
    items::is_finished(&item)
}

/// Approves an item for implementation (`approved: yes`, `approved-on: <today>`) or withdraws approval, in text.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn set_approved_in_text(text: String, approved: bool) -> String {
    items::apply_approval(&text, approved, &util::today())
}

/// True only for `approved: yes`. Agents implement approved items only.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn item_is_approved(item: ItemSummary) -> bool {
    item.approved == Some(true)
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn implementation_values() -> Vec<String> {
    IMPLEMENTATION_VALUES.iter().map(|s| s.to_string()).collect()
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn fix_values() -> Vec<String> {
    FIX_VALUES.iter().map(|s| s.to_string()).collect()
}

/// Task `done:` values (FEAT-0022).
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn done_values() -> Vec<String> {
    DONE_VALUES.iter().map(|s| s.to_string()).collect()
}

/// Sets a top-level scalar field, keeping the rest of the front matter as it is.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn set_field_in_text(text: String, key: String, value: String) -> String {
    frontmatter::set_scalar(&text, &key, &value)
}

/// The edit that sets an existing `updated:` field to today, or None when it is already today or absent.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn updated_date_edit(text: String) -> Option<FrontMatterEdit> {
    let block = frontmatter::find(&text)?;
    let today = util::today();
    let mut pos = block.yaml_start;
    for line in text[block.yaml_start..block.yaml_end].split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("updated:") {
            let value = rest.trim().trim_matches('"').trim_matches('\'');
            if value == today {
                return None;
            }
            let content = line.trim_end_matches(['\n', '\r']);
            return Some(FrontMatterEdit {
                utf16_start: utf16_len(&text[..pos]),
                utf16_length: utf16_len(content),
                replacement: format!("updated: {today}"),
            });
        }
        pos += line.len();
    }
    None
}

/// Checked and total checklist items in a document's body.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn checklist_progress(text: String) -> Vec<u32> {
    let (d, t) = items::checklist_counts(frontmatter::body(&text));
    vec![d, t]
}

/// A repo opened in Planner Explorer.
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct PlannerRepo {
    root: PathBuf,
}

impl PlannerRepo {
    fn abs(&self, rel: &str) -> Result<PathBuf> {
        util::resolve(&self.root, rel)
    }

    fn folder_node(&self, rel: &str) -> Result<FolderNode> {
        let dir = self.abs(rel)?;
        if !dir.is_dir() {
            return Err(PlannerError::not_found(format!("The folder “{rel}” doesn't exist.")));
        }
        let parent = Path::new(rel).parent().map(|p| p.to_string_lossy().to_string()).filter(|p| !p.is_empty());
        let depth = rel.matches('/').count() as u32;
        Ok(scan::classify_folder(&self.root, &dir, parent.as_deref(), depth))
    }

    /// The planner folder an item belongs to (the nearest ancestor that is one).
    fn planner_folder_of(&self, md: &Path) -> Result<FolderNode> {
        let mut p = md.parent();
        // `<item>/README.md`: the item folder itself is never the planner folder.
        let is_readme = md.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("readme.md") || n.eq_ignore_ascii_case("index.md"));
        if is_readme {
            p = p.and_then(Path::parent);
        }
        while let Some(dir) = p {
            if dir == self.root || !dir.starts_with(&self.root) {
                break;
            }
            let rel = util::rel(&self.root, dir);
            let node = self.folder_node(&rel)?;
            if node.is_planner {
                return Ok(node);
            }
            p = dir.parent();
        }
        Err(PlannerError::not_found(format!("{} isn't inside a planner folder.", util::rel(&self.root, md))))
    }

    fn all_ids(&self) -> Vec<(String, PathBuf, Option<String>)> {
        items::collect_ids(&self.root, &scan::scan(&self.root).folders)
    }

    fn allocator(&self) -> items::IdAllocator {
        items::IdAllocator::new(self.all_ids().into_iter().map(|(id, _, _)| id))
    }

    fn summary_at(&self, md: &Path) -> Result<ItemSummary> {
        let folder = self.planner_folder_of(md)?;
        let text = util::read(md)?;
        Ok(items::summarize(&self.root, &self.root.join(&folder.rel_path), folder.kind, md, &text))
    }

    fn item_dir(&self, md_rel: &str) -> Result<PathBuf> {
        let md = self.abs(md_rel)?;
        let folder = self.planner_folder_of(&md)?;
        if !items::is_folder_item(&md, &self.root.join(&folder.rel_path)) {
            return Err(PlannerError::invalid(
                "This item is a single Markdown file. Convert it to an item folder before adding attachments.",
            ));
        }
        Ok(md.parent().unwrap().to_path_buf())
    }

    /// The selected folder, then each planner folder above it, then the default folder.
    fn scopes(&self, folders: &[FolderNode], selected: Option<&str>) -> Vec<String> {
        let mut scopes: Vec<String> = Vec::new();
        if let Some(sel) = selected.filter(|s| !s.is_empty()) {
            let mut cur = Some(Path::new(sel).to_path_buf());
            while let Some(c) = cur.filter(|c| !c.as_os_str().is_empty()) {
                let rel = c.to_string_lossy().to_string();
                if folders.iter().any(|f| f.rel_path == rel) {
                    scopes.push(rel);
                }
                cur = c.parent().map(|p| p.to_path_buf());
            }
        }
        if let Some(d) = self.default_folder() {
            if !scopes.contains(&d) {
                scopes.push(d);
            }
        }
        scopes
    }

    fn ensure_instructions(&self, folder: &FolderNode) -> Result<()> {
        let dir = self.abs(&folder.rel_path)?;
        let marker = instructions::marker_kind(&dir).flatten();
        if !folder.has_instructions || marker != Some(folder.kind) || instructions::is_outdated(&dir) {
            instructions::write(&dir, folder.kind)?;
        }
        Ok(())
    }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl PlannerRepo {
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    pub fn open(root: String) -> Result<Arc<Self>> {
        let root = PathBuf::from(root);
        if !root.is_dir() {
            return Err(PlannerError::not_found(format!("{} isn't a folder.", root.display())));
        }
        let root = root.canonicalize().map_err(|e| PlannerError::io(root.display(), e))?;
        Ok(Arc::new(PlannerRepo { root }))
    }

    pub fn root(&self) -> String {
        self.root.to_string_lossy().to_string()
    }

    pub fn is_git_repo(&self) -> bool {
        self.root.join(".git").exists()
    }

    /// Finds and classifies folders (parents before children).
    pub fn scan(&self) -> RepoScan {
        scan::scan(&self.root)
    }

    pub fn folder(&self, rel_path: String) -> Result<FolderNode> {
        self.folder_node(&rel_path)
    }

    /// The items of a planner folder, sorted by id (items without an id last, by title).
    pub fn list_items(&self, folder: String) -> Result<Vec<ItemSummary>> {
        let node = self.folder_node(&folder)?;
        let dir = self.abs(&folder)?;
        let mut out: Vec<ItemSummary> = items::discover(&dir, 5000)
            .iter()
            .filter_map(|md| fs::read_to_string(md).ok().map(|t| items::summarize(&self.root, &dir, node.kind, md, &t)))
            .collect();
        out.sort_by(|a, b| {
            // Per type: numbered ids in order, then named ids (FEAT-0023) oldest first (no date last).
            let key = |s: &ItemSummary| {
                let created = s.created.clone().unwrap_or_else(|| "9999".into());
                s.id.as_deref().and_then(classify::parse_id).map(|i| (i.item_type, i.number.is_none(), i.number, created, i.canonical))
            };
            match (key(a), key(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            }
        });
        Ok(out)
    }

    pub fn item(&self, md_path: String) -> Result<ItemSummary> {
        self.summary_at(&self.abs(&md_path)?)
    }

    /// Creates a planner folder (or adopts an existing ordinary folder). Without a kind, the kind comes from
    /// the name by convention (`bugs` → bugs, `plans` → features), else from the files already in it, else mixed.
    /// Writes `.planner.toml`, `AGENTS.md` and `CLAUDE.md`.
    pub fn create_folder(&self, parent: Option<String>, name: String, kind: Option<FolderKind>) -> Result<FolderNode> {
        let clean = name.trim();
        if clean.is_empty() || clean.contains('/') || clean.contains('\\') || (clean.starts_with('.') && clean != classify::PLANS_DIR) {
            return Err(PlannerError::InvalidName { msg: format!("“{name}” can't be used as a folder name.") });
        }
        let rel = match parent.as_deref().filter(|p| !p.is_empty()) {
            Some(p) => format!("{p}/{clean}"),
            None => clean.to_string(),
        };
        let dir = self.abs(&rel)?;
        if dir.is_dir() {
            if instructions::marker_kind(&dir).is_some() {
                return Err(PlannerError::AlreadyExists { msg: format!("“{rel}” is already a planner folder.") });
            }
        } else if dir.exists() {
            return Err(PlannerError::AlreadyExists { msg: format!("A file named “{rel}” already exists.") });
        } else {
            fs::create_dir_all(&dir).map_err(|e| PlannerError::io(dir.display(), e))?;
        }
        let counts = scan::count_types(&dir);
        let k = kind
            .filter(|k| *k != FolderKind::Other)
            .or_else(|| (counts.typed() > 0).then(|| classify::kind_from_counts(&counts, FolderKind::Mixed)))
            .or_else(|| classify::kind_from_name(clean))
            .unwrap_or(FolderKind::Mixed);
        instructions::write(&dir, k)?;
        self.folder_node(&rel)
    }

    /// Creates a planner folder and, with `with_subfolders`, `plans` (features), `bugs` and `tasks` inside it.
    /// The parent becomes mixed. Sub-folders that already exist are adopted. Returns the folders created or
    /// adopted, parent first.
    pub fn create_folder_tree(&self, parent: Option<String>, name: String, with_subfolders: bool) -> Result<Vec<FolderNode>> {
        if !with_subfolders {
            return Ok(vec![self.create_folder(parent, name, None)?]);
        }
        let top = self.create_folder(parent, name, Some(FolderKind::Mixed))?;
        let mut out = vec![top.clone()];
        for (sub, kind) in [("plans", FolderKind::Features), ("bugs", FolderKind::Bugs), ("tasks", FolderKind::Tasks)] {
            let rel = format!("{}/{sub}", top.rel_path);
            let node = match self.create_folder(Some(top.rel_path.clone()), sub.to_string(), Some(kind)) {
                Ok(n) => n,
                Err(PlannerError::AlreadyExists { .. }) if self.abs(&rel)?.is_dir() => self.folder_node(&rel)?,
                Err(e) => return Err(e),
            };
            out.push(node);
        }
        Ok(out)
    }

    /// Writes a new `spec.md` (FEAT-0018) in `dir` (None or "" for the repo itself), titled with the folder's name.
    /// Fails when the folder already has one or sits inside a planner folder (where it would be an item).
    pub fn create_spec(&self, dir: Option<String>) -> Result<SpecFile> {
        let dir = dir.unwrap_or_default().trim_matches('/').to_string();
        let abs = if dir.is_empty() { self.root.clone() } else { self.abs(&dir)? };
        if !abs.is_dir() {
            return Err(PlannerError::not_found(format!("The folder “{dir}” doesn't exist.")));
        }
        let folders = scan::scan(&self.root).folders;
        if folders.iter().any(|f| f.is_planner && (f.rel_path == dir || dir.starts_with(&format!("{}/", f.rel_path)))) {
            return Err(PlannerError::invalid(format!("“{dir}” is a planner folder. A spec.md belongs next to it, not inside it.")));
        }
        if let Some(existing) = spec::find(&abs) {
            return Err(PlannerError::AlreadyExists { msg: format!("“{}” already exists.", util::rel(&self.root, &existing)) });
        }
        let md = abs.join(spec::SPEC_FILE);
        util::write_atomic(&md, &spec::template(&spec::folder_title(&self.root, &dir), !dir.is_empty()))?;
        Ok(spec::describe(&self.root, &md, &dir, &folders))
    }

    /// One-click setup (FEAT-0018) of the repo (`dir` None or "") or a component folder: writes `spec.md` if it has
    /// none, and creates a `.plans` planner folder (mixed, FEAT-0019) with `features`, `bugs` and `tasks` (FEAT-0022) inside it if it has no planner
    /// folder yet (for the repo: none anywhere; for a component: none inside it). Returns what was created; both parts empty means there was nothing to do.
    pub fn initialize(&self, dir: Option<String>) -> Result<InitResult> {
        let dir = dir.unwrap_or_default().trim_matches('/').to_string();
        let abs = if dir.is_empty() { self.root.clone() } else { self.abs(&dir)? };
        if !abs.is_dir() {
            return Err(PlannerError::not_found(format!("The folder “{dir}” doesn't exist.")));
        }
        let spec = if spec::find(&abs).is_none() { Some(self.create_spec(Some(dir.clone()))?) } else { None };
        let mut folders = Vec::new();
        if !spec::has_planner_folder(&dir, &scan::scan(&self.root).folders) {
            let parent = (!dir.is_empty()).then(|| dir.clone());
            let top = self.create_folder(parent, classify::PLANS_DIR.to_string(), Some(FolderKind::Mixed))?;
            folders.push(top.clone());
            for (sub, kind) in [("features", FolderKind::Features), ("bugs", FolderKind::Bugs), ("tasks", FolderKind::Tasks)] {
                let rel = format!("{}/{sub}", top.rel_path);
                let node = match self.create_folder(Some(top.rel_path.clone()), sub.to_string(), Some(kind)) {
                    Ok(n) => n,
                    Err(PlannerError::AlreadyExists { .. }) if self.abs(&rel)?.is_dir() => self.folder_node(&rel)?,
                    Err(e) => return Err(e),
                };
                folders.push(node);
            }
        }
        // The spec was described before the planner folder existed.
        let spec = spec.map(|s| SpecFile { has_planner_folder: !folders.is_empty() || s.has_planner_folder, ..s });
        Ok(InitResult { spec, folders })
    }

    /// The default planner folder for new items: the top-level `.plans` (FEAT-0019), else the top-level planner
    /// folder named `plans` (any case), else the first top-level planner folder, else the first planner folder.
    pub fn default_folder(&self) -> Option<String> {
        let folders: Vec<FolderNode> = scan::scan(&self.root).folders.into_iter().filter(|f| f.is_planner).collect();
        folders
            .iter()
            .find(|f| f.depth == 0 && f.name == classify::PLANS_DIR)
            .or_else(|| folders.iter().find(|f| f.depth == 0 && classify::normalize_name(&f.name) == "plans"))
            .or_else(|| folders.iter().find(|f| f.depth == 0))
            .or_else(|| folders.first())
            .map(|f| f.rel_path.clone())
    }

    /// The planner folder a new item of `item_type` should go in. The search covers the selected folder, then each
    /// planner folder above it, then the default folder (`plans`), and never the rest of the repo. In each of
    /// those, in order: the folder itself if it is just for this type, else the shallowest folder inside it that
    /// is; then the same allowing mixed folders. A mixed folder that sorts its items into single-type folders (such
    /// as `.plans` with `features` and `bugs`) doesn't take a type it has no folder for, so a new type such as
    /// tasks (FEAT-0022) gets its own folder. None when nothing in scope accepts the type.
    pub fn target_folder(&self, selected: Option<String>, item_type: ItemType) -> Option<String> {
        let folders: Vec<FolderNode> = scan::scan(&self.root).folders.into_iter().filter(|f| f.is_planner).collect();
        let scopes = self.scopes(&folders, selected.as_deref());
        let exact = |f: &FolderNode| f.kind != FolderKind::Mixed && f.kind.accepts(item_type);
        let sorted_by_type = |f: &FolderNode| {
            let prefix = format!("{}/", f.rel_path);
            folders.iter().any(|c| c.rel_path.starts_with(&prefix) && c.depth == f.depth + 1 && c.kind.only_type().is_some())
        };
        let accepts = |f: &FolderNode| f.kind.accepts(item_type) && !(f.kind == FolderKind::Mixed && sorted_by_type(f));
        for test in [&exact as &dyn Fn(&FolderNode) -> bool, &accepts] {
            for scope in &scopes {
                if folders.iter().any(|f| &f.rel_path == scope && test(f)) {
                    return Some(scope.clone());
                }
                let prefix = format!("{scope}/");
                if let Some(f) = folders.iter().filter(|f| f.rel_path.starts_with(&prefix) && test(f)).min_by_key(|f| f.depth) {
                    return Some(f.rel_path.clone());
                }
            }
        }
        None
    }

    /// Where to create a folder for `item_type` when `target_folder` finds none: the first mixed folder in scope,
    /// else the default folder, else the selected folder. Never the top of the repo while a planner folder exists.
    pub fn suggested_parent(&self, selected: Option<String>) -> Option<String> {
        let folders: Vec<FolderNode> = scan::scan(&self.root).folders.into_iter().filter(|f| f.is_planner).collect();
        let scopes = self.scopes(&folders, selected.as_deref());
        scopes
            .iter()
            .find(|s| folders.iter().any(|f| &f.rel_path == *s && f.kind == FolderKind::Mixed))
            .cloned()
            .or_else(|| self.default_folder())
            .or_else(|| scopes.first().cloned())
    }

    /// Renames the planner folder `<dir>/plans` to `<dir>/.plans` (FEAT-0019); `dir` None or "" is the repo itself.
    /// Fails when there is no `plans` planner folder there or `.plans` already exists. Returns the folder at its
    /// new place.
    pub fn migrate_plans_folder(&self, dir: Option<String>) -> Result<FolderNode> {
        let dir = dir.unwrap_or_default().trim_matches('/').to_string();
        let join = |name: &str| if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") };
        let (old_rel, new_rel) = (join(classify::LEGACY_PLANS_DIR), join(classify::PLANS_DIR));
        let (src, dest) = (self.abs(&old_rel)?, self.abs(&new_rel)?);
        let is_planner = scan::scan(&self.root).folders.iter().any(|f| f.is_planner && f.rel_path == old_rel);
        if !src.is_dir() || !is_planner {
            return Err(PlannerError::not_found(format!("There is no “{old_rel}” planner folder to move.")));
        }
        if dest.exists() {
            return Err(PlannerError::AlreadyExists { msg: format!("“{new_rel}” already exists. Move the items across by hand.") });
        }
        fs::rename(&src, &dest).map_err(|e| PlannerError::io(src.display(), e))?;
        self.folder_node(&new_rel)
    }

    /// Moves a folder (with everything in it) into another folder, or to the top of the repo when `new_parent`
    /// is None. Refuses to move a folder into itself or onto an existing name. Returns the folder at its new place.
    pub fn move_folder(&self, folder: String, new_parent: Option<String>) -> Result<FolderNode> {
        let src = self.abs(&folder)?;
        if !src.is_dir() || folder.is_empty() {
            return Err(PlannerError::not_found(format!("The folder “{folder}” doesn't exist.")));
        }
        let parent_rel = new_parent.filter(|p| !p.is_empty());
        let parent_dir = match &parent_rel {
            Some(p) => self.abs(p)?,
            None => self.root.clone(),
        };
        if !parent_dir.is_dir() {
            return Err(PlannerError::not_found("The destination folder doesn't exist."));
        }
        if parent_dir.starts_with(&src) {
            return Err(PlannerError::invalid(format!("“{folder}” can't be moved into itself.")));
        }
        let name = src.file_name().unwrap().to_string_lossy().to_string();
        let dest = parent_dir.join(&name);
        if dest == src {
            return self.folder_node(&folder);
        }
        if dest.exists() {
            return Err(PlannerError::AlreadyExists { msg: format!("“{}” already has a folder named “{name}”.", parent_rel.as_deref().unwrap_or("The repo")) });
        }
        fs::rename(&src, &dest).map_err(|e| PlannerError::io(src.display(), e))?;
        self.folder_node(&util::rel(&self.root, &dest))
    }

    /// Moves an item (its folder, or a single-file item) into another planner folder that accepts its type.
    /// Returns the item at its new path.
    pub fn move_item(&self, md_path: String, folder: String) -> Result<ItemSummary> {
        let md = self.abs(&md_path)?;
        let s = self.summary_at(&md)?;
        let target = self.folder_node(&folder)?;
        if !target.is_planner {
            return Err(PlannerError::invalid(format!("“{folder}” isn't a planner folder.")));
        }
        if let Some(t) = s.item_type {
            if !target.kind.accepts(t) {
                return Err(PlannerError::invalid(format!("“{folder}” holds {} only; a {} can't go there.", target.kind, t.as_str())));
            }
        }
        if s.folder == folder {
            return Ok(s);
        }
        let dest_dir = self.abs(&folder)?;
        let new_md = match &s.item_dir {
            Some(dir_rel) => {
                let dir = self.abs(dir_rel)?;
                let dest = util::unique_path(&dest_dir, &dir.file_name().unwrap().to_string_lossy());
                fs::rename(&dir, &dest).map_err(|e| PlannerError::io(dir.display(), e))?;
                dest.join(md.file_name().unwrap())
            }
            None => {
                let dest = util::unique_path(&dest_dir, &md.file_name().unwrap().to_string_lossy());
                fs::rename(&md, &dest).map_err(|e| PlannerError::io(md.display(), e))?;
                dest
            }
        };
        self.summary_at(&new_md)
    }

    /// True when a planner folder's AGENTS.md is missing or was written by an older version of the Planner.
    pub fn instructions_outdated(&self, folder: String) -> bool {
        self.abs(&folder).map(|d| instructions::is_outdated(&d)).unwrap_or(false)
    }

    /// Approves an item for implementation, or withdraws approval. Sets `updated`.
    pub fn set_approved(&self, md_path: String, approved: bool) -> Result<ItemSummary> {
        let md = self.abs(&md_path)?;
        let text = util::read(&md)?;
        let text = items::apply_approval(&text, approved, &util::today());
        let text = frontmatter::set_scalar(&text, "updated", &util::today());
        util::write_atomic(&md, &text)?;
        self.summary_at(&md)
    }

    /// Sets `implementation` (features), `fix` / `verified` (bugs) or `done` (tasks) and `updated`.
    pub fn set_progress_field(&self, md_path: String, key: String, value: String) -> Result<ItemSummary> {
        let md = self.abs(&md_path)?;
        let value = value.trim().to_ascii_lowercase();
        let ok = match key.as_str() {
            "implementation" => IMPLEMENTATION_VALUES.contains(&value.as_str()),
            "fix" => FIX_VALUES.contains(&value.as_str()),
            "verified" => VERIFIED_VALUES.contains(&value.as_str()),
            "done" => DONE_VALUES.contains(&value.as_str()),
            _ => false,
        };
        if !ok {
            return Err(PlannerError::invalid(format!("“{value}” isn't a valid value for {key}.")));
        }
        let text = util::read(&md)?;
        let text = frontmatter::set_scalar(&text, &key, &value);
        let text = frontmatter::set_scalar(&text, "updated", &util::today());
        util::write_atomic(&md, &text)?;
        self.summary_at(&md)
    }

    /// Changes a planner folder's declared kind (its contents still decide once it has items of both types).
    pub fn set_folder_kind(&self, folder: String, kind: FolderKind) -> Result<FolderNode> {
        if kind == FolderKind::Other {
            return Err(PlannerError::invalid("Choose features, bugs, tasks or mixed."));
        }
        let dir = self.abs(&folder)?;
        let counts = scan::count_types(&dir);
        if let Some(only) = kind.only_type() {
            if counts.typed() > counts.of(only) {
                return Err(PlannerError::invalid(format!("“{folder}” holds more than one type of item, so it has to stay mixed.")));
            }
        }
        instructions::write(&dir, kind)?;
        self.folder_node(&folder)
    }

    /// Writes or upgrades the agent instructions of a planner folder, keeping the team's own text.
    pub fn write_instructions(&self, folder: String) -> Result<()> {
        let node = self.folder_node(&folder)?;
        if !node.is_planner {
            return Err(PlannerError::invalid(format!("“{folder}” isn't a planner folder.")));
        }
        instructions::write(&self.abs(&folder)?, node.kind)
    }

    /// The next free id for a type, across all planner folders.
    pub fn next_id(&self, item_type: ItemType) -> String {
        self.allocator().next(item_type)
    }

    /// Creates `<folder>/<ID>-<slug>/README.md` from the template and returns it.
    pub fn create_item(&self, folder: String, item_type: ItemType, title: String) -> Result<ItemSummary> {
        let title = title.trim();
        if title.is_empty() {
            return Err(PlannerError::invalid("Give the item a title."));
        }
        let node = self.folder_node(&folder)?;
        if !node.is_planner {
            return Err(PlannerError::invalid(format!("“{folder}” isn't a planner folder.")));
        }
        if !node.kind.accepts(item_type) {
            return Err(PlannerError::invalid(format!(
                "“{folder}” is a {} folder; it can't hold a {}.",
                node.kind,
                item_type.as_str()
            )));
        }
        let id = self.next_id(item_type);
        let dir = util::unique_path(&self.abs(&folder)?, &items::item_dir_name(&id, title));
        fs::create_dir_all(&dir).map_err(|e| PlannerError::io(dir.display(), e))?;
        let today = util::today();
        let text = items::new_front_matter(&id, item_type, title, &today) + &items::template(item_type, title);
        let md = dir.join(items::ITEM_FILE);
        util::write_atomic(&md, &text)?;
        self.ensure_instructions(&self.folder_node(&folder)?)?;
        self.summary_at(&md)
    }

    /// Fills in missing front matter (id, type, title, status, dates) for every item in a folder whose type
    /// can be told. Returns the Markdown files that changed.
    pub fn assign_missing_ids(&self, folder: String) -> Result<Vec<String>> {
        let node = self.folder_node(&folder)?;
        if !node.is_planner {
            return Ok(Vec::new());
        }
        let dir = self.abs(&folder)?;
        let mut alloc = self.allocator();
        let today = util::today();
        let mut changed = Vec::new();
        for md in items::discover(&dir, 5000) {
            let Ok(text) = fs::read_to_string(&md) else { continue };
            if let Some(new) = items::complete_front_matter(&text, &items::display_name(&md), node.kind, &mut |t| alloc.next(t), &today) {
                util::write_atomic(&md, &new)?;
                changed.push(util::rel(&self.root, &md));
            }
        }
        Ok(changed)
    }

    /// The same as `assign_missing_ids` for one in-memory document. None when nothing changes.
    pub fn complete_front_matter_in_text(&self, md_path: String, text: String) -> Result<Option<String>> {
        let md = self.abs(&md_path)?;
        let folder = self.planner_folder_of(&md)?;
        let mut alloc = self.allocator();
        Ok(items::complete_front_matter(&text, &items::display_name(&md), folder.kind, &mut |t| alloc.next(t), &util::today()))
    }

    /// Ids used by more than one item.
    pub fn duplicate_ids(&self) -> Vec<DuplicateId> {
        let mut by_id: BTreeMap<String, Vec<(PathBuf, Option<String>)>> = BTreeMap::new();
        for (id, path, created) in self.all_ids() {
            by_id.entry(id).or_default().push((path, created));
        }
        by_id
            .into_iter()
            .filter(|(_, v)| v.len() > 1)
            .map(|(id, mut v)| {
                v.sort_by(|a, b| (a.1.clone().unwrap_or_else(|| "0000".into()), &a.0).cmp(&(b.1.clone().unwrap_or_else(|| "0000".into()), &b.0)));
                DuplicateId { id, md_paths: v.into_iter().map(|(p, _)| util::rel(&self.root, &p)).collect() }
            })
            .collect()
    }

    /// Gives an item the next free id and renames its item folder to match. Returns the updated item.
    pub fn renumber(&self, md_path: String) -> Result<ItemSummary> {
        let md = self.abs(&md_path)?;
        let summary = self.summary_at(&md)?;
        let t = summary.item_type.ok_or_else(|| PlannerError::invalid("The item's type isn't known, so it can't get an id."))?;
        let new_id = self.next_id(t);
        let text = util::read(&md)?;
        let text = frontmatter::set_scalar(&text, "id", &new_id);
        let text = frontmatter::set_scalar(&text, "updated", &util::today());
        util::write_atomic(&md, &text)?;
        if let Some(dir_rel) = summary.item_dir.as_deref() {
            let dir = self.abs(dir_rel)?;
            let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
            // The old id is in the front matter, or only in the folder name.
            let Some(old_id) = summary.id.clone().or_else(|| classify::id_in_name(name).map(|i| i.canonical)) else {
                return self.summary_at(&md);
            };
            let old_id = old_id.as_str();
            if name.to_ascii_uppercase().starts_with(&old_id.to_ascii_uppercase()) {
                let new_dir = util::unique_path(dir.parent().unwrap(), &format!("{new_id}{}", &name[old_id.len()..]));
                fs::rename(&dir, &new_dir).map_err(|e| PlannerError::io(dir.display(), e))?;
                return self.summary_at(&new_dir.join(md.file_name().unwrap()));
            }
        }
        self.summary_at(&md)
    }

    /// Sets an item's status (one of `statuses_for` its type) and `updated`.
    pub fn set_status(&self, md_path: String, status: String) -> Result<ItemSummary> {
        let md = self.abs(&md_path)?;
        let s = self.summary_at(&md)?;
        let status = status.trim().to_ascii_lowercase();
        if let Some(t) = s.item_type {
            if !items::valid_status(t, &status) {
                return Err(PlannerError::invalid(format!("“{status}” isn't a {} status. Use one of: {}.", t.as_str(), t.statuses().join(", "))));
            }
        }
        let text = util::read(&md)?;
        let text = items::apply_status(&text, s.item_type, &status);
        let text = frontmatter::set_scalar(&text, "updated", &util::today());
        util::write_atomic(&md, &text)?;
        self.summary_at(&md)
    }

    pub fn set_priority(&self, md_path: String, priority: String) -> Result<ItemSummary> {
        let md = self.abs(&md_path)?;
        let priority = priority.trim().to_ascii_lowercase();
        if !items::valid_priority(&priority) {
            return Err(PlannerError::invalid(format!("Use one of: {}.", PRIORITIES.join(", "))));
        }
        let text = util::read(&md)?;
        let text = frontmatter::set_scalar(&text, "priority", &priority);
        let text = frontmatter::set_scalar(&text, "updated", &util::today());
        util::write_atomic(&md, &text)?;
        self.summary_at(&md)
    }

    /// Moves a single-file item into its own folder (`<ID>-<slug>/README.md`), assigning an id first if needed,
    /// and fixes relative links. Returns the item at its new path.
    pub fn convert_to_folder(&self, md_path: String) -> Result<ItemSummary> {
        let md = self.abs(&md_path)?;
        let folder = self.planner_folder_of(&md)?;
        let folder_dir = self.abs(&folder.rel_path)?;
        if items::is_folder_item(&md, &folder_dir) {
            return self.summary_at(&md);
        }
        let mut text = util::read(&md)?;
        let mut alloc = self.allocator();
        if let Some(t) = items::complete_front_matter(&text, &items::display_name(&md), folder.kind, &mut |t| alloc.next(t), &util::today()) {
            text = t;
        }
        let s = items::summarize(&self.root, &folder_dir, folder.kind, &md, &text);
        let id = s.id.ok_or_else(|| PlannerError::invalid("Set the item's type (feature or bug) before converting it."))?;
        let block_len = frontmatter::find(&text).map(|b| b.end).unwrap_or(0);
        let new_text = format!("{}{}", &text[..block_len], items::rebase_links_one_level_down(&text[block_len..]));
        let dir = util::unique_path(md.parent().unwrap(), &items::item_dir_name(&id, &s.title));
        fs::create_dir_all(&dir).map_err(|e| PlannerError::io(dir.display(), e))?;
        let new_md = dir.join(items::ITEM_FILE);
        util::write_atomic(&new_md, &new_text)?;
        fs::remove_file(&md).map_err(|e| PlannerError::io(md.display(), e))?;
        self.summary_at(&new_md)
    }

    /// The attachments listed in an item's front matter.
    pub fn attachments(&self, md_path: String) -> Result<Vec<AttachmentInfo>> {
        let md = self.abs(&md_path)?;
        let dir = md.parent().unwrap_or(&self.root).to_path_buf();
        Ok(attachments::listed(&dir, &util::read(&md)?))
    }

    /// Copies a file into the item's `images/` or `attachments/` folder (by kind) without touching README.md.
    /// Call `sync_attachments_in_text` (or `sync_attachments`) afterwards to list it.
    pub fn store_attachment(&self, md_path: String, source_path: String, name: Option<String>) -> Result<AttachmentInfo> {
        let dir = self.item_dir(&md_path)?;
        let file = FolderStore.put(&dir, Path::new(&source_path), name.as_deref())?;
        let size = fs::metadata(dir.join(&file)).map(|m| m.len()).unwrap_or(0);
        Ok(AttachmentInfo { kind: attachments::kind_for(&file), file, size, added: util::today(), description: String::new(), exists: true })
    }

    /// A free path in the item's `images/` folder for a pasted image.
    pub fn image_target(&self, md_path: String, file_name: String) -> Result<ImageTarget> {
        let dir = self.item_dir(&md_path)?;
        let images = dir.join(items::IMAGES_DIR);
        fs::create_dir_all(&images).map_err(|e| PlannerError::io(images.display(), e))?;
        let p = util::unique_path(&images, &util::safe_file_name(&file_name));
        Ok(ImageTarget { absolute_path: p.to_string_lossy().to_string(), link_path: util::rel(&dir, &p) })
    }

    /// Deletes an attachment's file. Call a sync afterwards.
    pub fn delete_attachment_file(&self, md_path: String, file: String) -> Result<()> {
        let dir = self.item_dir(&md_path)?;
        FolderStore.remove(&dir, &file)
    }

    /// Brings the `attachments:` list of in-memory text in step with the item's folders.
    pub fn sync_attachments_in_text(&self, md_path: String, text: String) -> Result<AttachmentSync> {
        let md = self.abs(&md_path)?;
        let dir = md.parent().unwrap_or(&self.root).to_path_buf();
        let (new, list) = attachments::sync(&dir, &text, &util::today());
        Ok(AttachmentSync { changed: new != text, text: new, attachments: list })
    }

    /// The same as `sync_attachments_in_text`, reading and writing the file.
    pub fn sync_attachments(&self, md_path: String) -> Result<Vec<AttachmentInfo>> {
        let md = self.abs(&md_path)?;
        let text = util::read(&md)?;
        let r = self.sync_attachments_in_text(md_path, text.clone())?;
        if r.changed {
            util::write_atomic(&md, &r.text)?;
        }
        Ok(r.attachments)
    }

    pub fn set_attachment_description_in_text(&self, md_path: String, text: String, file: String, description: String) -> Result<String> {
        let md = self.abs(&md_path)?;
        attachments::set_description(md.parent().unwrap_or(&self.root), &text, &file, &description)
    }
}
