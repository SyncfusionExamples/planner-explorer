// SPDX-License-Identifier: Apache-2.0
//! `spec.md` files (FEAT-0018): one at the top of the repo describes the product, and component folders
//! (`backend/`, `gui/`…) may have their own. Specs have no front matter or id; they are not items.

use crate::frontmatter as fm;
use crate::items;
use crate::model::*;
use crate::util;
use std::fs;
use std::path::{Path, PathBuf};

pub const SPEC_FILE: &str = "spec.md";

/// The `spec.md` directly in `dir` (any case), if there is one.
pub fn find(dir: &Path) -> Option<PathBuf> {
    let rd = fs::read_dir(dir).ok()?;
    let mut hits: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(SPEC_FILE) && e.path().is_file())
        .map(|e| e.path())
        .collect();
    // Prefer the lowercase name when a case-sensitive file system holds both.
    hits.sort_by_key(|p| p.file_name().map(|n| n != SPEC_FILE).unwrap_or(true));
    hits.into_iter().next()
}

/// Lists the specs of the repo and of the given (non-planner) folders, with `has_planner_folder` filled in.
pub fn collect(root: &Path, folders: &[FolderNode]) -> Vec<SpecFile> {
    let mut dirs: Vec<String> = vec![String::new()];
    dirs.extend(folders.iter().filter(|f| !f.is_planner && !inside_planner(&f.rel_path, folders)).map(|f| f.rel_path.clone()));
    let mut out = Vec::new();
    for d in dirs {
        let dir = if d.is_empty() { root.to_path_buf() } else { root.join(&d) };
        let Some(md) = find(&dir) else { continue };
        out.push(describe(root, &md, &d, folders));
    }
    out.sort_by_key(|a| (!a.dir.is_empty(), a.md_path.to_lowercase()));
    out
}

/// True when `rel` is inside a planner folder (a spec.md there would be an item).
fn inside_planner(rel: &str, folders: &[FolderNode]) -> bool {
    folders.iter().any(|f| f.is_planner && rel.starts_with(&format!("{}/", f.rel_path)))
}

/// Does `dir` have a planner folder of its own? For the repo (`dir` empty) any planner folder counts; for a
/// component folder, one anywhere inside it.
pub fn has_planner_folder(dir: &str, folders: &[FolderNode]) -> bool {
    folders.iter().any(|f| f.is_planner && (dir.is_empty() || f.rel_path.starts_with(&format!("{dir}/"))))
}

pub fn describe(root: &Path, md: &Path, dir: &str, folders: &[FolderNode]) -> SpecFile {
    let text = util::read_prefix(md, 8 * 1024).unwrap_or_default();
    let title = items::first_heading(fm::body(&text)).unwrap_or_else(|| folder_title(root, dir));
    SpecFile { md_path: util::rel(root, md), dir: dir.to_string(), title, has_planner_folder: has_planner_folder(dir, folders) }
}

/// The name a new spec is titled with: the folder's name (the repo's for the repo's own spec).
pub fn folder_title(root: &Path, dir: &str) -> String {
    let p = if dir.is_empty() { root.to_path_buf() } else { root.join(dir) };
    p.file_name().and_then(|n| n.to_str()).unwrap_or("Spec").to_string()
}

/// The text of a new `spec.md`. The comments say what each section is for; they don't show in the preview.
pub fn template(title: &str, is_component: bool) -> String {
    let what = if is_component { "this component" } else { "this product" };
    format!(
        "# {title}\n\
         \n\
         <!-- One paragraph: what {what} is, who it is for and why it exists. -->\n\
         \n\
         ## Purpose\n\
         \n\
         <!-- The problem, the solution, the goals and the non-goals. -->\n\
         \n\
         ## Users\n\
         \n\
         <!-- Who uses it and what they need from it. -->\n\
         \n\
         ## Requirements\n\
         \n\
         <!-- The main capabilities. Detailed, testable requirements go in feature items. -->\n\
         \n\
         ## Architecture\n\
         \n\
         <!-- Main parts, technologies, data and how they fit together. Name folders and files. -->\n\
         \n\
         ## Milestones\n\
         \n\
         <!-- The order of work, as checklists. Each milestone links the items that deliver it. -->\n\
         \n\
         <!-- Work items live in .plans/ (features FEAT-…, bugs BUG-…, tasks TASK-…). This spec is the big picture they fit into. -->\n"
    )
}
