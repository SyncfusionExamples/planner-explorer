// SPDX-License-Identifier: Apache-2.0
//! Staged edits (spec 6.5 and 6.7). Nothing the model proposes is written while a run is going: changes are
//! kept here, checked against the edit rules, and shown as a per-hunk review when the run ends. Only accepted
//! hunks are written, atomically.

use crate::frontmatter as fm;
use crate::items;
use crate::model::*;
use crate::planning;
use crate::util;
use similar::{ChangeTag, DiffOp, TextDiff};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// One proposed file.
#[derive(Debug, Clone)]
pub struct Staged {
    /// The text on disk when the run first touched the file; None for a new file.
    pub original: Option<String>,
    /// The proposed text.
    pub current: String,
    /// Set for a new item proposed with `new_item`: the folder it goes in and its type.
    pub new_item: Option<(String, ItemType)>,
}

#[derive(Debug, Clone, Default)]
pub struct Staging {
    pub files: BTreeMap<String, Staged>,
}

/// A line of a hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct DiffLine {
    /// " " context, "-" removed, "+" added.
    pub tag: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Hunk {
    pub index: u32,
    /// `@@ -a,b +c,d @@`
    pub header: String,
    pub lines: Vec<DiffLine>,
}

/// One changed file in the review.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct FileReview {
    /// Relative to the repo root.
    pub path: String,
    pub is_new: bool,
    /// The file changed on disk after the run started; writing it would lose those changes.
    pub changed_on_disk: bool,
    pub hunks: Vec<Hunk>,
    /// The whole proposed text (new files show it in full).
    pub proposed: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Review {
    pub files: Vec<FileReview>,
}

/// What the user decided for one file: the indices of the hunks to accept.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct FileDecision {
    pub path: String,
    pub accepted_hunks: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ApplyResult {
    /// Files written.
    pub written: Vec<String>,
    /// Files with every hunk rejected.
    pub skipped: Vec<String>,
    /// Files not written because they changed on disk since the run started.
    pub conflicts: Vec<String>,
    /// New items created, as their Markdown paths.
    pub created_items: Vec<String>,
    /// Files not written because the accepted hunks together break the item rules: (path, reason).
    pub refused: Vec<RefusedFile>,
}

/// A file `apply` didn't write because the accepted hunks break the item rules.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct RefusedFile {
    pub path: String,
    pub reason: String,
}

// ---------------------------------------------------------------------------------------------------------------
// Path rules

/// Resolves a path the model gave (relative to the repo, `/` or `\` separators) to a canonical absolute path
/// inside the repo. Rejects absolute paths, `..`, and symlinks that lead outside the repo.
pub fn resolve_in_repo(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.trim().replace('\\', "/");
    let rel = rel.trim_start_matches("./");
    if rel.is_empty() || rel == "." {
        return Ok(root.to_path_buf());
    }
    let p = Path::new(rel);
    if p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return Err(PlannerError::invalid(format!("“{rel}” is outside the repo. Use a path relative to the repo root.")));
    }
    let joined = root.join(p);
    // Canonicalise the longest existing prefix, so symlinks are followed even for files that don't exist yet.
    let mut existing = joined.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match (existing.file_name().map(|n| n.to_os_string()), existing.parent()) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                existing = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut canon = existing.canonicalize().map_err(|e| PlannerError::io(existing.display(), e))?;
    for n in rest.into_iter().rev() {
        canon.push(n);
    }
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    if !canon.starts_with(&root_canon) {
        return Err(PlannerError::invalid(format!("“{rel}” leads outside the repo (through a symlink).")));
    }
    Ok(canon)
}

/// May the model propose changes to this file? Only items (`.md` inside planner folders) and `spec.md` files;
/// never `AGENTS.md`, `CLAUDE.md`, `.planner.toml` or attachments.
pub fn check_editable(root: &Path, abs: &Path) -> std::result::Result<String, String> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let rel = util::rel(&root, abs);
    let name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    let lower = name.to_ascii_lowercase();
    if lower == "agents.md" || lower == "claude.md" || lower == ".planner.toml" {
        return Err(format!("{rel} is maintained by the app and can't be edited."));
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.iter().any(|p| *p == items::IMAGES_DIR || *p == items::ATTACHMENTS_DIR || *p == planning::SPEC_ASSETS_DIR) {
        return Err(format!("{rel} is an attachment; attachments can't be edited."));
    }
    if lower == "spec.md" && planning::is_spec_path(&root, abs) {
        return Ok(rel);
    }
    if !(lower.ends_with(".md") || lower.ends_with(".markdown")) {
        return Err(format!("{rel} isn't a Markdown file. Only items and spec.md files can be changed."));
    }
    // Inside a planner folder?
    let folders = crate::scan::scan(&root).folders;
    let planner = folders.iter().filter(|f| f.is_planner).filter(|f| rel.starts_with(&format!("{}/", f.rel_path))).max_by_key(|f| f.rel_path.len());
    let Some(planner) = planner else {
        return Err(format!("{rel} isn't an item or a spec.md. Only items in planner folders and spec.md files can be changed."));
    };
    // A README.md directly in a planner folder describes the folder; it isn't an item.
    let inner = &rel[planner.rel_path.len() + 1..];
    if !inner.contains('/') && items::RESERVED_FILES.contains(&lower.as_str()) {
        return Err(format!("{rel} isn't an item."));
    }
    Ok(rel)
}

// ---------------------------------------------------------------------------------------------------------------
// Approval rules

/// The furthest status an unapproved item may have.
fn unapproved_limit(t: ItemType) -> &'static str {
    match t {
        ItemType::Feature => "planned",
        ItemType::Bug => "confirmed",
        ItemType::Task => "todo",
    }
}

fn status_index(t: ItemType, s: &str) -> Option<usize> {
    t.statuses().iter().position(|x| *x == s)
}

fn yaml_str(f: &fm::FrontMatter, key: &str) -> Option<String> {
    f.get(key).map(|v| match v {
        serde_yaml::Value::String(s) => s.trim().to_ascii_lowercase(),
        serde_yaml::Value::Bool(b) => if *b { "yes".into() } else { "no".into() },
        other => serde_yaml::to_string(other).unwrap_or_default().trim().to_string(),
    })
}

/// Checks a proposed text against the original. Returns an explanation for the model when the change breaks a
/// rule: `approved` / `approved-on` never change; on unapproved items no box gets checked and the status doesn't
/// move past `planned` (features), `confirmed` (bugs) or `todo` (tasks).
pub fn check_change(original: Option<&str>, proposed: &str) -> std::result::Result<(), String> {
    let before = fm::parse(original.unwrap_or(""));
    let after = fm::parse(proposed);
    for key in ["approved", "approved-on"] {
        let (b, a) = (yaml_str(&before, key), yaml_str(&after, key));
        // A new item may say `approved: no` explicitly.
        let same = b == a || (original.is_none() && key == "approved" && matches!(a.as_deref(), None | Some("no")));
        if !same {
            return Err(format!(
                "Rejected: the change alters `{key}`. Only people approve items; leave `approved` and `approved-on` exactly as they are."
            ));
        }
    }
    let approved = yaml_str(&before, "approved").as_deref() == Some("yes");
    if approved {
        return Ok(());
    }
    let (done_before, _) = items::checklist_counts(fm::body(original.unwrap_or("")));
    let (done_after, _) = items::checklist_counts(fm::body(proposed));
    if done_after > done_before {
        return Err("Rejected: this item isn't approved for implementation, so no checklist box may be checked. Ask the user to approve it first.".into());
    }
    let t = after.str("type").and_then(|t| ItemType::parse(&t)).or_else(|| before.str("type").and_then(|t| ItemType::parse(&t)));
    if let Some(t) = t {
        let old = before.str("status").map(|s| s.to_ascii_lowercase());
        let new = after.str("status").map(|s| s.to_ascii_lowercase());
        if new != old {
            if let Some(n) = new.as_deref().and_then(|s| status_index(t, s)) {
                let limit = status_index(t, unapproved_limit(t)).unwrap_or(0);
                if n > limit {
                    return Err(format!(
                        "Rejected: this {} isn't approved for implementation, so its status can't move past `{}`.",
                        t.as_str(),
                        unapproved_limit(t)
                    ));
                }
            }
        }
        let progress: &[(&str, &str)] = match t {
            ItemType::Feature => &[("implementation", "none")],
            ItemType::Bug => &[("fix", "none"), ("verified", "no")],
            ItemType::Task => &[("done", "no")],
        };
        for (k, default) in progress {
            let (b, a) = (yaml_str(&before, k), yaml_str(&after, k));
            if a != b && a.as_deref().is_some_and(|v| v != *default) {
                return Err(format!("Rejected: this {} isn't approved for implementation, so `{k}` can't change to `{}`.", t.as_str(), a.unwrap_or_default()));
            }
        }
    }
    Ok(())
}

/// Why an item's status is out of step with its progress fields or checklist, if it is (AGENTS.md section 4).
/// Boxes marked "dropped" don't count as open.
pub fn consistency_problem(text: &str) -> Option<String> {
    let front = fm::parse(text);
    let t = front.str("type").and_then(|t| ItemType::parse(&t))?;
    let status = yaml_str(&front, "status")?;
    for (k, want) in items::progress_fields_for_status(t, &status) {
        if let Some(have) = yaml_str(&front, k) {
            if have != want {
                return Some(format!("`status: {status}` needs `{k}: {want}`, but it says `{k}: {have}`."));
            }
        }
    }
    let finished_key = match t {
        ItemType::Feature => yaml_str(&front, "implementation").filter(|v| v == "done").map(|_| ("implementation: done", "done")),
        ItemType::Task => yaml_str(&front, "done").filter(|v| v == "yes").map(|_| ("done: yes", "done")),
        ItemType::Bug => yaml_str(&front, "verified").filter(|v| v == "yes").map(|_| ("verified: yes", "verified")),
    };
    if let Some((field, needed)) = finished_key {
        if status != needed && !(t != ItemType::Bug && status == "dropped") {
            return Some(format!("`{field}` needs `status: {needed}`, but it says `status: {status}`."));
        }
    }
    if matches!((t, status.as_str()), (ItemType::Feature, "done") | (ItemType::Task, "done")) {
        let open = items::open_boxes(fm::body(text), true);
        if open > 0 {
            return Some(format!("`status: done` needs every box checked, but {open} {} still open.", if open == 1 { "is" } else { "are" }));
        }
    }
    None
}

/// Checks the text built from the accepted hunks before it is written: the edit rules of [`check_change`], and
/// that status, progress fields and boxes still agree. An item that was already out of step isn't refused for
/// staying so.
pub fn check_accepted(original: Option<&str>, text: &str) -> std::result::Result<(), String> {
    check_change(original, text).map_err(|e| e.trim_start_matches("Rejected: ").to_string())?;
    if let Some(problem) = consistency_problem(text) {
        let was_ok = original.is_none_or(|o| consistency_problem(o).is_none());
        if was_ok {
            return Err(format!("The accepted changes together leave the item out of step: {problem} Accept the matching changes too, or none of them."));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Staging operations

impl Staging {
    /// The text the model sees for a path: the staged text, else the file on disk.
    pub fn current_text(&self, root: &Path, rel: &str) -> Option<String> {
        if let Some(s) = self.files.get(rel) {
            return Some(s.current.clone());
        }
        std::fs::read_to_string(root.join(rel)).ok()
    }

    /// Stages `proposed` for `rel` after checking the rules. Returns an error message for the model otherwise.
    pub fn propose(&mut self, root: &Path, rel: &str, proposed: String) -> std::result::Result<(), String> {
        let original = match self.files.get(rel) {
            Some(s) => s.original.clone(),
            None => std::fs::read_to_string(root.join(rel)).ok(),
        };
        // New items (original None) are checked as unapproved items starting from nothing.
        check_change(original.as_deref(), &proposed)?;
        let entry = self.files.entry(rel.to_string()).or_insert(Staged { original: original.clone(), current: String::new(), new_item: None });
        entry.current = proposed;
        Ok(())
    }

    /// Stages a new item file.
    pub fn propose_new_item(&mut self, rel: &str, folder: &str, t: ItemType, text: String) {
        self.files.insert(rel.to_string(), Staged { original: None, current: text, new_item: Some((folder.to_string(), t)) });
    }

    pub fn is_empty(&self) -> bool {
        self.files.values().all(|s| s.original.as_deref() == Some(s.current.as_str()))
    }

    /// The review: one entry per changed file, with hunks.
    pub fn review(&self, root: &Path) -> Review {
        let mut files = Vec::new();
        for (path, s) in &self.files {
            if s.original.as_deref() == Some(s.current.as_str()) {
                continue;
            }
            let on_disk = std::fs::read_to_string(root.join(path)).ok();
            let changed_on_disk = match &s.original {
                Some(o) => on_disk.as_deref() != Some(o.as_str()),
                None => on_disk.is_some() && s.new_item.is_none(),
            };
            files.push(FileReview { path: path.clone(), is_new: s.original.is_none(), changed_on_disk, hunks: hunks(s.original.as_deref().unwrap_or(""), &s.current), proposed: s.current.clone() });
        }
        Review { files }
    }
}

/// The hunks of a diff, with three lines of context.
pub fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    let diff = TextDiff::from_lines(old, new);
    diff.grouped_ops(3)
        .iter()
        .enumerate()
        .map(|(i, group)| {
            let mut lines = Vec::new();
            for op in group {
                for change in diff.iter_changes(op) {
                    let tag = match change.tag() {
                        ChangeTag::Equal => " ",
                        ChangeTag::Delete => "-",
                        ChangeTag::Insert => "+",
                    };
                    lines.push(DiffLine { tag: tag.into(), text: change.value().trim_end_matches(['\n', '\r']).to_string() });
                }
            }
            let first = group.first().unwrap();
            let last = group.last().unwrap();
            let (o0, o1) = (first.old_range().start, last.old_range().end);
            let (n0, n1) = (first.new_range().start, last.new_range().end);
            Hunk { index: i as u32, header: format!("@@ -{},{} +{},{} @@", o0 + 1, o1 - o0, n0 + 1, n1 - n0), lines }
        })
        .collect()
}

/// The text with only the accepted hunks applied.
pub fn apply_hunks(old: &str, new: &str, accepted: &[u32]) -> String {
    let diff = TextDiff::from_lines(old, new);
    let old_lines: Vec<&str> = diff.old_slices().to_vec();
    let new_lines: Vec<&str> = diff.new_slices().to_vec();
    // Which hunk each change op belongs to, keyed by its old start (changes never share one).
    let groups = diff.grouped_ops(3);
    let hunk_of = |op: &DiffOp| -> Option<u32> {
        groups.iter().position(|g| g.iter().any(|o| o == op)).map(|i| i as u32)
    };
    let mut out = String::new();
    for op in diff.ops() {
        match op {
            DiffOp::Equal { old_index, len, .. } => {
                for l in &old_lines[*old_index..old_index + len] {
                    out.push_str(l);
                }
            }
            _ => {
                let take_new = hunk_of(op).is_some_and(|h| accepted.contains(&h));
                if take_new {
                    for l in &new_lines[op.new_range()] {
                        out.push_str(l);
                    }
                } else {
                    for l in &old_lines[op.old_range()] {
                        out.push_str(l);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEM: &str = "---\nid: FEAT-0001\ntype: feature\ntitle: X\nstatus: proposed\nimplementation: none\napproved: no\n---\n# X\n\n- [ ] a\n- [ ] b\n";

    #[test]
    fn approval_cannot_change() {
        let p = ITEM.replace("approved: no", "approved: yes");
        assert!(check_change(Some(ITEM), &p).unwrap_err().contains("approved"));
        let p = ITEM.replace("approved: no", "approved: no\napproved-on: 2026-01-01");
        assert!(check_change(Some(ITEM), &p).is_err());
    }

    #[test]
    fn unapproved_items_cannot_progress() {
        assert!(check_change(Some(ITEM), &ITEM.replace("- [ ] a", "- [x] a")).is_err());
        assert!(check_change(Some(ITEM), &ITEM.replace("status: proposed", "status: in-progress")).is_err());
        assert!(check_change(Some(ITEM), &ITEM.replace("status: proposed", "status: planned")).is_ok());
        assert!(check_change(Some(ITEM), &ITEM.replace("implementation: none", "implementation: done")).is_err());
        assert!(check_change(Some(ITEM), &ITEM.replace("- [ ] b\n", "- [ ] b\n- [ ] c\n")).is_ok());
        let approved = ITEM.replace("approved: no", "approved: yes\napproved-on: 2026-11-01");
        assert!(check_change(Some(&approved), &approved.replace("- [ ] a", "- [x] a").replace("status: proposed", "status: partial")).is_ok());
    }

    #[test]
    fn partial_hunks() {
        let old = (1..=20).map(|i| format!("line {i}\n")).collect::<String>();
        let new = old.replace("line 2\n", "line two\n").replace("line 18\n", "line eighteen\n");
        let h = hunks(&old, &new);
        assert_eq!(h.len(), 2);
        assert!(h[0].header.starts_with("@@ -1,"));
        let only_second = apply_hunks(&old, &new, &[1]);
        assert!(only_second.contains("line 2\n") && only_second.contains("line eighteen\n"));
        assert_eq!(apply_hunks(&old, &new, &[0, 1]), new);
        assert_eq!(apply_hunks(&old, &new, &[]), old);
    }

    #[test]
    fn every_subset_of_three_hunks() {
        let old = (1..=30).map(|i| format!("line {i}\n")).collect::<String>();
        let new = old.replace("line 2\n", "line two\n").replace("line 15\n", "line fifteen\n").replace("line 29\n", "line 29\nline 29b\n");
        assert_eq!(hunks(&old, &new).len(), 3);
        let changes = [("line 2\n", "line two\n"), ("line 15\n", "line fifteen\n"), ("line 29\n", "line 29\nline 29b\n")];
        for mask in 0u32..8 {
            let accepted: Vec<u32> = (0..3).filter(|i| mask & (1 << i) != 0).collect();
            let mut want = old.clone();
            for i in &accepted {
                let (a, b) = changes[*i as usize];
                want = want.replace(a, b);
            }
            assert_eq!(apply_hunks(&old, &new, &accepted), want, "subset {accepted:?}");
        }
        assert_eq!(apply_hunks(&old, &new, &[]), old);
        assert_eq!(apply_hunks(&old, &new, &[0, 1, 2]), new);
    }

    #[test]
    fn accepted_text_must_stay_in_step() {
        let item = "---\nid: FEAT-0001\ntype: feature\ntitle: X\nstatus: partial\nimplementation: partial\napproved: yes\napproved-on: 2026-11-01\n---\n# X\n\n- [x] a\n- [ ] b\n- [ ] c — dropped: not needed\n";
        let done = item.replace("status: partial\nimplementation: partial", "status: done\nimplementation: done");
        // Status moved to done with an open box: refused.
        assert!(check_accepted(Some(item), &done).unwrap_err().contains("every box checked"));
        // With the box checked it's fine; dropped boxes don't count.
        assert!(check_accepted(Some(item), &done.replace("- [ ] b", "- [x] b")).is_ok());
        // Only the box: still partial, fine.
        assert!(check_accepted(Some(item), &item.replace("- [ ] b", "- [x] b")).is_ok());
        // Status without its field.
        assert!(check_accepted(Some(item), &item.replace("status: partial", "status: done").replace("- [ ] b", "- [x] b")).unwrap_err().contains("implementation: done"));
        assert!(check_accepted(Some(item), &item.replace("implementation: partial", "implementation: done").replace("- [ ] b", "- [x] b")).is_err());
        // An approval change is still refused.
        assert!(check_accepted(Some(item), &item.replace("approved: yes", "approved: no")).unwrap_err().contains("approved"));
        // An item already out of step isn't refused for staying so.
        let bad = item.replace("implementation: partial", "implementation: none");
        assert!(check_accepted(Some(&bad), &bad.replace("- [ ] b", "- [x] b")).is_ok());
        // Bugs and tasks.
        let bug = "---\nid: BUG-0001\ntype: bug\ntitle: B\nstatus: in-progress\nfix: in-progress\nverified: no\napproved: yes\n---\n# B\n";
        assert!(check_accepted(Some(bug), &bug.replace("status: in-progress", "status: fixed")).is_err());
        assert!(check_accepted(Some(bug), &bug.replace("status: in-progress", "status: fixed").replace("fix: in-progress", "fix: fixed")).is_ok());
        let task = "---\nid: TASK-0001\ntype: task\ntitle: T\nstatus: in-progress\ndone: no\napproved: yes\n---\n# T\n\n- [ ] s\n";
        assert!(check_accepted(Some(task), &task.replace("status: in-progress\ndone: no", "status: done\ndone: yes")).is_err());
        assert!(check_accepted(Some(task), &task.replace("status: in-progress\ndone: no", "status: done\ndone: yes").replace("- [ ] s", "- [x] s")).is_ok());
    }

    #[test]
    fn path_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join(".plans/features/FEAT-0001-x/attachments")).unwrap();
        std::fs::write(root.join(".plans/features/.planner.toml"), "kind = \"features\"\n").unwrap();
        std::fs::write(root.join(".plans/features/AGENTS.md"), "x").unwrap();
        std::fs::write(root.join(".plans/features/FEAT-0001-x/README.md"), ITEM).unwrap();
        std::fs::write(root.join("spec.md"), "# S\n").unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();
        assert!(resolve_in_repo(&root, "../x").is_err());
        assert!(resolve_in_repo(&root, "/etc/passwd").is_err());
        let ok = |p: &str| check_editable(&root, &resolve_in_repo(&root, p).unwrap());
        assert!(ok("spec.md").is_ok());
        assert!(ok(".plans/features/FEAT-0001-x/README.md").is_ok());
        assert!(ok(".plans/features/AGENTS.md").is_err());
        assert!(ok(".plans/features/.planner.toml").is_err());
        assert!(ok(".plans/features/FEAT-0001-x/attachments/n.md").is_err());
        assert!(ok("src/main.rs").is_err());
        assert!(ok("README.md").is_err());
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
            assert!(resolve_in_repo(&root, "link/x.md").is_err());
        }
    }
}
