// SPDX-License-Identifier: Apache-2.0
//! Scans a repo for planner folders and classifies each one with a quick look at its items.

use crate::classify::{self, kind_from_name};
use crate::frontmatter as fm;
use crate::instructions;
use crate::items;
use crate::model::*;
use crate::util;
use std::fs;
use std::path::Path;

/// How deep the scan looks: top-level folders are depth 0. Depth 2 finds `docs/planning/bugs`.
pub const MAX_DEPTH: u32 = 2;
/// At most this many items are read when classifying a folder.
pub const CLASSIFY_LIMIT: usize = 300;
/// Bytes read from each item when classifying.
pub const CLASSIFY_BYTES: usize = 8 * 1024;

pub fn scan(root: &Path) -> RepoScan {
    let mut folders = Vec::new();
    walk(root, root, None, 0, &mut folders);
    let specs = crate::spec::collect(root, &folders);
    RepoScan { root: root.to_string_lossy().to_string(), folders, specs }
}

fn walk(root: &Path, dir: &Path, parent: Option<&str>, depth: u32, out: &mut Vec<FolderNode>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut dirs: Vec<_> = rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).collect();
    dirs.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in dirs {
        let name = e.file_name().to_string_lossy().to_string();
        if util::is_ignored_dir(&name) {
            continue;
        }
        let path = e.path();
        let node = classify_folder(root, &path, parent, depth);
        let is_planner = node.is_planner;
        let rel = node.rel_path.clone();
        out.push(node);
        if is_planner {
            // Inside a planner folder, sub-folders are items or groups of items, except nested planner folders.
            walk_nested(root, &path, &rel, depth + 1, out);
        } else if depth < MAX_DEPTH {
            walk(root, &path, Some(&rel), depth + 1, out);
        }
    }
}

/// How deep nested planner folders are looked for below a planner folder.
pub const MAX_NESTED_DEPTH: u32 = 6;

/// Lists planner folders nested inside a planner folder (for example `plans/bugs`), and theirs in turn.
fn walk_nested(root: &Path, dir: &Path, parent: &str, depth: u32, out: &mut Vec<FolderNode>) {
    if depth > MAX_NESTED_DEPTH {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut dirs: Vec<_> = rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).collect();
    dirs.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in dirs {
        let path = e.path();
        if util::is_ignored_dir(&e.file_name().to_string_lossy()) || !is_nested_planner_dir(&path) {
            continue;
        }
        let node = classify_folder(root, &path, Some(parent), depth);
        let rel = node.rel_path.clone();
        out.push(node);
        walk_nested(root, &path, &rel, depth + 1, out);
    }
}

/// Is a sub-folder of a planner folder a planner folder of its own? Yes when it has a `.planner.toml`, or when
/// it has a conventional name (`bugs`, `plans`…), looks like a documents folder and isn't an item folder.
pub fn is_nested_planner_dir(dir: &Path) -> bool {
    if instructions::marker_kind(dir).is_some() {
        return true;
    }
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    kind_from_name(name).is_some() && !dir.join("README.md").is_file() && looks_like_docs(dir)
}

/// Does the folder look like a place for Markdown documents (not a source folder that happens to be called
/// `issues` or `Planner`)? It must be empty, or hold Markdown (at its top or one or two levels down) and no
/// source code at its top.
pub fn looks_like_docs(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    let entries: Vec<_> = rd.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).collect();
    if entries.is_empty() {
        return true;
    }
    for e in &entries {
        let p = e.path();
        if p.is_file() {
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if util::SOURCE_EXTENSIONS.contains(&ext.as_str()) {
                return false;
            }
        }
    }
    has_markdown(dir, 0)
}

fn has_markdown(dir: &Path, depth: u32) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            if !util::is_ignored_dir(&name) {
                subdirs.push(p);
            }
        } else {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".md") || lower.ends_with(".markdown") {
                return true;
            }
        }
    }
    depth < 2 && subdirs.iter().take(50).any(|d| has_markdown(d, depth + 1))
}

/// Does the folder hold items that carry planner ids (a planner folder with an unconventional name)?
fn has_planner_items(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    let mut candidates = Vec::new();
    for e in rd.flatten().take(200) {
        let p = e.path();
        if p.is_dir() {
            let readme = p.join("README.md");
            if readme.is_file() {
                candidates.push(readme);
            }
        } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("md"))
            && !items::RESERVED_FILES.contains(&e.file_name().to_string_lossy().to_ascii_lowercase().as_str())
        {
            candidates.push(p);
        }
    }
    candidates.iter().take(30).any(|md| {
        let text = util::read_prefix(md, 4096).unwrap_or_default();
        fm::parse(&text).str("id").and_then(|s| classify::parse_id(&s)).is_some()
    })
}

pub fn classify_folder(root: &Path, dir: &Path, parent: Option<&str>, depth: u32) -> FolderNode {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    let rel_path = util::rel(root, dir);
    let marker = instructions::marker_kind(dir);
    let name_kind = kind_from_name(&name);
    let detected_by = if marker.is_some() {
        "marker"
    } else if name_kind.is_some() && looks_like_docs(dir) {
        "name"
    } else if has_planner_items(dir) {
        "content"
    } else {
        ""
    };
    let mut node = FolderNode {
        rel_path,
        name,
        parent: parent.map(str::to_string),
        depth,
        is_planner: !detected_by.is_empty(),
        kind: FolderKind::Other,
        feature_count: 0,
        bug_count: 0,
        task_count: 0,
        unknown_count: 0,
        has_instructions: instructions::has_instructions(dir),
        detected_by: detected_by.to_string(),
    };
    if !node.is_planner {
        return node;
    }
    let counts = count_types(dir);
    node.feature_count = counts.feature;
    node.bug_count = counts.bug;
    node.task_count = counts.task;
    node.unknown_count = counts.unknown;
    let fallback = marker.flatten().or(name_kind).unwrap_or(FolderKind::Mixed);
    // Contents decide, except that a folder declared mixed stays mixed (it may hold either type).
    node.kind = if marker.flatten() == Some(FolderKind::Mixed) { FolderKind::Mixed } else { classify::kind_from_counts(&counts, fallback) };
    node
}

/// Quick scan: counts features, bugs, tasks and unclassified items (types are told without the folder's own kind).
pub fn count_types(dir: &Path) -> classify::TypeCounts {
    let mut c = classify::TypeCounts::default();
    for md in items::discover(dir, CLASSIFY_LIMIT) {
        let text = util::read_prefix(&md, CLASSIFY_BYTES).unwrap_or_default();
        let front = fm::parse(&text);
        c.add(items::item_type(&front, &items::display_name(&md), fm::body(&text), FolderKind::Other));
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn source_folder_named_planner_is_not_planner() {
        // BUG-0003: App/Sources/Planner holds only folders of Swift files.
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("App/Sources/Planner/Model");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("Workspace.swift"), "").unwrap();
        fs::create_dir_all(tmp.path().join("Planner.xcodeproj/xcshareddata")).unwrap();
        let s = scan(tmp.path());
        assert!(s.folders.iter().all(|f| !f.is_planner), "{:?}", s.folders);
        assert!(s.folders.iter().all(|f| !f.rel_path.contains("xcodeproj")));
        // An empty folder named planner, or one with Markdown in it, still counts.
        fs::create_dir_all(tmp.path().join("planner")).unwrap();
        fs::create_dir_all(tmp.path().join("docs/backlog/2026")).unwrap();
        fs::write(tmp.path().join("docs/backlog/2026/x.md"), "# X").unwrap();
        let s = scan(tmp.path());
        assert!(s.folders.iter().find(|f| f.rel_path == "planner").unwrap().is_planner);
        assert!(s.folders.iter().find(|f| f.rel_path == "docs/backlog").unwrap().is_planner);
    }

    #[test]
    fn source_folder_named_issues_is_not_planner() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src/issues");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("mod.rs"), "fn x(){}").unwrap();
        let s = scan(tmp.path());
        let n = s.folders.iter().find(|f| f.rel_path == "src/issues").unwrap();
        assert!(!n.is_planner);
        assert_eq!(n.kind, FolderKind::Other);
    }
}
