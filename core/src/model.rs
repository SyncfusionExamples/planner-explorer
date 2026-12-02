// SPDX-License-Identifier: Apache-2.0
//! Types shared across the core and exported to Swift (and later Windows) through UniFFI.

use std::fmt;

/// What a planner folder holds. Decided by a quick scan of its items, then its marker file, then its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum FolderKind {
    /// Feature specs and plans only.
    Features,
    /// Bug reports and issues only.
    Bugs,
    /// Tasks only: work that is neither a feature nor a bug (FEAT-0022).
    Tasks,
    /// More than one type of item.
    Mixed,
    /// Not a planner folder (shown greyed out, or hidden).
    Other,
}

impl FolderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FolderKind::Features => "features",
            FolderKind::Bugs => "bugs",
            FolderKind::Tasks => "tasks",
            FolderKind::Mixed => "mixed",
            FolderKind::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<FolderKind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "features" | "feature" | "plans" => Some(FolderKind::Features),
            "bugs" | "bug" | "issues" | "issue" => Some(FolderKind::Bugs),
            "tasks" | "task" | "todo" | "chores" => Some(FolderKind::Tasks),
            "mixed" | "both" => Some(FolderKind::Mixed),
            _ => None,
        }
    }

    /// The item types a folder of this kind accepts.
    pub fn accepts(self, t: ItemType) -> bool {
        match self {
            FolderKind::Features => t == ItemType::Feature,
            FolderKind::Bugs => t == ItemType::Bug,
            FolderKind::Tasks => t == ItemType::Task,
            FolderKind::Mixed => true,
            FolderKind::Other => false,
        }
    }
}

impl fmt::Display for FolderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FolderKind {
    /// The one item type a folder of this kind holds; None for mixed and other folders.
    pub fn only_type(self) -> Option<ItemType> {
        match self {
            FolderKind::Features => Some(ItemType::Feature),
            FolderKind::Bugs => Some(ItemType::Bug),
            FolderKind::Tasks => Some(ItemType::Task),
            FolderKind::Mixed | FolderKind::Other => None,
        }
    }

    /// The kind of a folder that holds just `t`.
    pub fn for_type(t: ItemType) -> FolderKind {
        match t {
            ItemType::Feature => FolderKind::Features,
            ItemType::Bug => FolderKind::Bugs,
            ItemType::Task => FolderKind::Tasks,
        }
    }
}

/// The kind of a single item: a feature spec, a bug report, or a task (work that is neither, FEAT-0022).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ItemType {
    Feature,
    Bug,
    Task,
}

impl ItemType {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemType::Feature => "feature",
            ItemType::Bug => "bug",
            ItemType::Task => "task",
        }
    }

    pub const ALL: [ItemType; 3] = [ItemType::Feature, ItemType::Bug, ItemType::Task];

    /// The ID prefix: `FEAT-0001`, `BUG-0001`, `TASK-0001`.
    pub fn prefix(self) -> &'static str {
        match self {
            ItemType::Feature => "FEAT",
            ItemType::Bug => "BUG",
            ItemType::Task => "TASK",
        }
    }

    /// The type an id prefix stands for (any case).
    pub fn from_prefix(prefix: &str) -> Option<ItemType> {
        ItemType::ALL.into_iter().find(|t| t.prefix().eq_ignore_ascii_case(prefix))
    }

    pub fn parse(s: &str) -> Option<ItemType> {
        match s.trim().to_ascii_lowercase().as_str() {
            "feature" | "feat" | "enhancement" | "story" | "spec" | "plan" => Some(ItemType::Feature),
            "bug" | "issue" | "defect" | "crash" | "bug report" | "bug-report" => Some(ItemType::Bug),
            "task" | "chore" | "todo" | "to-do" => Some(ItemType::Task),
            _ => None,
        }
    }

    /// The status a new item starts with.
    pub fn initial_status(self) -> &'static str {
        match self {
            ItemType::Feature => "proposed",
            ItemType::Bug => "open",
            ItemType::Task => "todo",
        }
    }

    /// The allowed `status:` values, in workflow order. The agent instructions list the same values.
    pub fn statuses(self) -> &'static [&'static str] {
        match self {
            ItemType::Feature => FEATURE_STATUSES,
            ItemType::Bug => BUG_STATUSES,
            ItemType::Task => TASK_STATUSES,
        }
    }
}

pub const FEATURE_STATUSES: &[&str] = &["proposed", "planned", "in-progress", "partial", "done", "dropped"];
pub const BUG_STATUSES: &[&str] = &["open", "confirmed", "in-progress", "fixed", "verified", "wont-fix", "duplicate"];
pub const TASK_STATUSES: &[&str] = &["todo", "in-progress", "done", "dropped"];
pub const PRIORITIES: &[&str] = &["low", "medium", "high", "critical"];
/// Feature `implementation:` values: how much of it is built, independent of the workflow `status`.
pub const IMPLEMENTATION_VALUES: &[&str] = &["none", "partial", "done"];
/// Bug `fix:` values: whether it is fixed, independent of verification.
pub const FIX_VALUES: &[&str] = &["none", "in-progress", "fixed", "wont-fix"];
/// Bug `verified:` values.
pub const VERIFIED_VALUES: &[&str] = &["no", "yes"];
/// Task `done:` values.
pub const DONE_VALUES: &[&str] = &["no", "yes"];

/// What an attachment is, decided from its file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum AttachmentKind {
    Image,
    Word,
    Excel,
    PowerPoint,
    Pdf,
    Markdown,
    Archive,
    Text,
    Log,
    Other,
}

impl AttachmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AttachmentKind::Image => "image",
            AttachmentKind::Word => "word",
            AttachmentKind::Excel => "excel",
            AttachmentKind::PowerPoint => "powerpoint",
            AttachmentKind::Pdf => "pdf",
            AttachmentKind::Markdown => "markdown",
            AttachmentKind::Archive => "archive",
            AttachmentKind::Text => "text",
            AttachmentKind::Log => "log",
            AttachmentKind::Other => "other",
        }
    }

    pub fn parse(s: &str) -> AttachmentKind {
        match s.trim().to_ascii_lowercase().as_str() {
            "image" => AttachmentKind::Image,
            "word" => AttachmentKind::Word,
            "excel" => AttachmentKind::Excel,
            "powerpoint" => AttachmentKind::PowerPoint,
            "pdf" => AttachmentKind::Pdf,
            "markdown" => AttachmentKind::Markdown,
            "archive" => AttachmentKind::Archive,
            "text" => AttachmentKind::Text,
            "log" => AttachmentKind::Log,
            _ => AttachmentKind::Other,
        }
    }
}

/// One folder in the repo tree (depth-limited), classified.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct FolderNode {
    /// Path relative to the repo root, with `/` separators. Never empty.
    pub rel_path: String,
    pub name: String,
    /// The parent's `rel_path`, or None for a top-level folder.
    pub parent: Option<String>,
    /// 0 for top-level folders.
    pub depth: u32,
    pub is_planner: bool,
    pub kind: FolderKind,
    pub feature_count: u32,
    pub bug_count: u32,
    pub task_count: u32,
    /// Items whose type couldn't be told (no front matter and no clues).
    pub unknown_count: u32,
    /// True when the folder has an AGENTS.md written by the Planner.
    pub has_instructions: bool,
    /// Why it was recognised: "name", "marker", "content" (or "" for other folders).
    pub detected_by: String,
}

/// The result of scanning a repo.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct RepoScan {
    pub root: String,
    /// Folders in display order: each parent before its children, siblings sorted by name.
    pub folders: Vec<FolderNode>,
    /// `spec.md` files (FEAT-0018): the repo's own first, then those of component folders, by path.
    pub specs: Vec<SpecFile>,
}

/// A `spec.md` describing the repo or one of its components (FEAT-0018). Specs have no front matter or id.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SpecFile {
    /// The spec's Markdown file, relative to the repo root (`spec.md`, `backend/spec.md`).
    pub md_path: String,
    /// The folder it describes, relative to the repo root; empty for the repo itself.
    pub dir: String,
    /// The first `# ` heading, else the folder's name.
    pub title: String,
    /// True when the spec's folder has planner folders of its own: any in the repo for the repo's spec, one inside
    /// `dir` for a component's.
    pub has_planner_folder: bool,
}

/// What `PlannerRepo::initialize` created (FEAT-0018).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct InitResult {
    /// The new `spec.md`, or None when there already was one.
    pub spec: Option<SpecFile>,
    /// The planner folders created, top first; empty when there already was one.
    pub folders: Vec<FolderNode>,
}

/// One item (a feature spec, bug report or task) as listed in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ItemSummary {
    /// The item's Markdown file, relative to the repo root.
    pub md_path: String,
    /// The item's own folder (`<ID>-<slug>`), relative to the repo root; None for a flat .md file.
    pub item_dir: Option<String>,
    /// The planner folder the item belongs to.
    pub folder: String,
    /// `FEAT-0001` / `BUG-0001`, or None when the file has no id yet.
    pub id: Option<String>,
    pub item_type: Option<ItemType>,
    pub title: String,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    /// Checked and total checklist items (`- [x]` / `- [ ]`) outside code blocks.
    pub done_count: u32,
    pub task_count: u32,
    pub attachment_count: u32,
    pub has_front_matter: bool,
    /// Features: `implementation:` (none, partial, done).
    pub implementation: Option<String>,
    /// Bugs: `fix:` (none, in-progress, fixed, wont-fix).
    pub fix: Option<String>,
    /// Bugs: `verified: yes`.
    pub verified: Option<bool>,
    /// Tasks: `done: yes`.
    pub done: Option<bool>,
    /// `approved: yes` — approved for implementation. Missing counts as not approved.
    pub approved: Option<bool>,
    /// `approved-on:` date.
    pub approved_on: Option<String>,
}

/// One attachment of an item, as recorded in its front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct AttachmentInfo {
    /// Path relative to the item's folder: `images/<name>` or `attachments/<name>`.
    pub file: String,
    pub kind: AttachmentKind,
    pub size: u64,
    /// The date it was added (YYYY-MM-DD).
    pub added: String,
    pub description: String,
    /// False when the front matter lists a file that is missing on disk.
    pub exists: bool,
}

/// An id used by more than one item (for example after merging two branches).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct DuplicateId {
    pub id: String,
    /// The Markdown files that carry it, oldest `created` first (items without `created` count as oldest).
    pub md_paths: Vec<String>,
}

/// Front matter fields the editor shows (parsed from in-memory text).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct FrontMatterInfo {
    pub present: bool,
    /// The YAML couldn't be parsed.
    pub invalid: bool,
    pub id: Option<String>,
    pub item_type: Option<ItemType>,
    pub title: Option<String>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub implementation: Option<String>,
    pub fix: Option<String>,
    pub verified: Option<bool>,
    pub done: Option<bool>,
    pub approved: Option<bool>,
    /// UTF-16 length of the front matter block including both `---` lines and the newline after them,
    /// so the editor can dim or fold it.
    pub utf16_length: u32,
}

#[derive(Debug, thiserror::Error)]
#[cfg_attr(feature = "ffi", derive(uniffi::Error))]
pub enum PlannerError {
    #[error("{msg}")]
    Io { msg: String },
    #[error("{msg}")]
    InvalidName { msg: String },
    #[error("{msg}")]
    NotFound { msg: String },
    #[error("{msg}")]
    AlreadyExists { msg: String },
    #[error("{msg}")]
    Invalid { msg: String },
}

impl PlannerError {
    pub fn io(context: impl fmt::Display, e: std::io::Error) -> Self {
        PlannerError::Io { msg: format!("{context}: {e}") }
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        PlannerError::NotFound { msg: msg.into() }
    }
    pub fn invalid(msg: impl Into<String>) -> Self {
        PlannerError::Invalid { msg: msg.into() }
    }
}

pub type Result<T> = std::result::Result<T, PlannerError>;
