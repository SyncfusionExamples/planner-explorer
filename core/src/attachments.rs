// SPDX-License-Identifier: Apache-2.0
//! Attachments and images of an item.
//!
//! Storage format (version 1, everything in git):
//! - Each item lives in its own folder: `<planner folder>/<ID>-<slug>/README.md`.
//! - Images go in `<item>/images/`, every other file in `<item>/attachments/`.
//! - The item's front matter lists every file under `attachments:` with `file` (relative to the item folder),
//!   `kind`, `size` (bytes), `added` (YYYY-MM-DD) and `description`. The list is kept in step with the folders by
//!   `sync`: files found on disk are added, entries whose file is gone are dropped, descriptions are kept.
//!
//! Later versions may store files by reference (for example in a SQL database or object store). Such entries will
//! carry `ref:` instead of `file:`; the `AttachmentStore` trait is the seam for that.

use crate::frontmatter as fm;
use crate::items::{ATTACHMENTS_DIR, IMAGES_DIR};
use crate::model::*;
use crate::util;
use serde_yaml::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// The kind of a file, from its extension.
pub fn kind_for(name: &str) -> AttachmentKind {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".tar.gz") || lower.ends_with(".tar.bz2") || lower.ends_with(".tar.xz") {
        return AttachmentKind::Archive;
    }
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "heif" | "svg" | "bmp" | "tif" | "tiff" | "ico" => AttachmentKind::Image,
        "doc" | "docx" | "dot" | "dotx" | "rtf" | "odt" | "pages" => AttachmentKind::Word,
        "xls" | "xlsx" | "xlsm" | "xlt" | "xltx" | "csv" | "tsv" | "ods" | "numbers" => AttachmentKind::Excel,
        "ppt" | "pptx" | "pps" | "ppsx" | "pot" | "potx" | "odp" | "key" => AttachmentKind::PowerPoint,
        "pdf" => AttachmentKind::Pdf,
        "md" | "markdown" | "mdown" => AttachmentKind::Markdown,
        "zip" | "gz" | "tgz" | "tar" | "7z" | "rar" | "bz2" | "xz" | "zst" | "dmg" => AttachmentKind::Archive,
        "log" | "out" | "err" | "trace" | "crash" | "ips" | "dmp" | "stacktrace" | "jsonl" | "har" => AttachmentKind::Log,
        "txt" | "text" | "json" | "xml" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "html" | "htm" => AttachmentKind::Text,
        _ => AttachmentKind::Other,
    }
}

/// Where a file of this kind is stored inside the item folder.
pub fn subdir_for(kind: AttachmentKind) -> &'static str {
    if kind == AttachmentKind::Image {
        IMAGES_DIR
    } else {
        ATTACHMENTS_DIR
    }
}

/// Files in `images/` and `attachments/` (recursively), as paths relative to the item folder, sorted.
pub fn files_on_disk(item_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for sub in [IMAGES_DIR, ATTACHMENTS_DIR] {
        collect(&item_dir.join(sub), item_dir, &mut out);
    }
    out.sort();
    out
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            collect(&p, base, out);
        } else if p.is_file() {
            out.push(util::rel(base, &p));
        }
    }
}

fn entry_from_yaml(v: &Value) -> Option<AttachmentInfo> {
    let m = v.as_mapping()?;
    let s = |k: &str| m.get(Value::String(k.into())).and_then(|v| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    });
    let file = s("file")?;
    Some(AttachmentInfo {
        kind: s("kind").map(|k| AttachmentKind::parse(&k)).unwrap_or_else(|| kind_for(&file)),
        size: m.get(Value::String("size".into())).and_then(Value::as_u64).unwrap_or(0),
        added: s("added").unwrap_or_default(),
        description: s("description").unwrap_or_default(),
        exists: false,
        file,
    })
}

/// The attachments listed in an item's front matter, with `exists` filled in.
pub fn listed(item_dir: &Path, text: &str) -> Vec<AttachmentInfo> {
    let front = fm::parse(text);
    let Some(Value::Sequence(seq)) = front.get("attachments") else { return Vec::new() };
    seq.iter()
        .filter_map(entry_from_yaml)
        .map(|mut a| {
            a.exists = util::resolve(item_dir, &a.file).map(|p| p.is_file()).unwrap_or(false);
            a
        })
        .collect()
}

/// Renders the `attachments:` list (the lines after the key).
pub fn render(list: &[AttachmentInfo]) -> Vec<String> {
    let mut lines = Vec::new();
    for a in list {
        lines.push(format!("  - file: {}", fm::scalar(&a.file)));
        lines.push(format!("    kind: {}", a.kind.as_str()));
        lines.push(format!("    size: {}", a.size));
        lines.push(format!("    added: {}", if a.added.is_empty() { "\"\"".to_string() } else { a.added.clone() }));
        lines.push(format!("    description: {}", fm::scalar(&a.description)));
    }
    lines
}

/// Brings the front matter list in step with the files on disk. Returns the new text and list
/// (the text is unchanged when nothing differs).
pub fn sync(item_dir: &Path, text: &str, today: &str) -> (String, Vec<AttachmentInfo>) {
    let on_disk = files_on_disk(item_dir);
    let old = listed(item_dir, text);
    let mut new: Vec<AttachmentInfo> = Vec::new();
    for mut a in old.iter().cloned() {
        if !a.exists || new.iter().any(|n| n.file == a.file) {
            continue;
        }
        let size = fs::metadata(item_dir.join(&a.file)).map(|m| m.len()).unwrap_or(a.size);
        a.size = size;
        new.push(a);
    }
    for f in &on_disk {
        if new.iter().any(|a| &a.file == f) {
            continue;
        }
        let size = fs::metadata(item_dir.join(f)).map(|m| m.len()).unwrap_or(0);
        new.push(AttachmentInfo { file: f.clone(), kind: kind_for(f), size, added: today.to_string(), description: String::new(), exists: true });
    }
    let front = fm::parse(text);
    let has_key = front.get("attachments").is_some();
    let unchanged = new.len() == old.len() && new.iter().zip(old.iter()).all(|(a, b)| a.file == b.file && a.size == b.size && a.kind == b.kind);
    if unchanged && (has_key || new.is_empty()) && front.present {
        return (text.to_string(), new);
    }
    if !front.present && new.is_empty() {
        return (text.to_string(), new);
    }
    (fm::set_block(text, "attachments", &render(&new)), new)
}

/// Sets the description of one attachment.
pub fn set_description(item_dir: &Path, text: &str, file: &str, description: &str) -> Result<String> {
    let mut list = listed(item_dir, text);
    let a = list.iter_mut().find(|a| a.file == file).ok_or_else(|| PlannerError::not_found(format!("“{file}” isn't an attachment of this item")))?;
    a.description = description.trim().to_string();
    Ok(fm::set_block(text, "attachments", &render(&list)))
}

/// Where attachments are kept. Version 1 stores files in the item's folder in git.
pub trait AttachmentStore {
    /// Stores a copy of `source` for the item and returns its path relative to the item folder.
    fn put(&self, item_dir: &Path, source: &Path, name: Option<&str>) -> Result<String>;
    /// Removes a stored file.
    fn remove(&self, item_dir: &Path, file: &str) -> Result<()>;
}

/// Stores files in `images/` and `attachments/` next to the item's README.md.
pub struct FolderStore;

impl AttachmentStore for FolderStore {
    fn put(&self, item_dir: &Path, source: &Path, name: Option<&str>) -> Result<String> {
        if !source.is_file() {
            return Err(PlannerError::not_found(format!("{} isn't a file", source.display())));
        }
        let name = util::safe_file_name(name.unwrap_or_else(|| source.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
        let sub = item_dir.join(subdir_for(kind_for(&name)));
        fs::create_dir_all(&sub).map_err(|e| PlannerError::io(sub.display(), e))?;
        let dest: PathBuf = util::unique_path(&sub, &name);
        fs::copy(source, &dest).map_err(|e| PlannerError::io(format!("Copying {}", source.display()), e))?;
        Ok(util::rel(item_dir, &dest))
    }

    fn remove(&self, item_dir: &Path, file: &str) -> Result<()> {
        let p = util::resolve(item_dir, file)?;
        let top = p.strip_prefix(item_dir).ok().and_then(|r| r.components().next()).and_then(|c| c.as_os_str().to_str()).unwrap_or("");
        if top != IMAGES_DIR && top != ATTACHMENTS_DIR {
            return Err(PlannerError::invalid(format!("“{file}” isn't in images/ or attachments/")));
        }
        if p.exists() {
            fs::remove_file(&p).map_err(|e| PlannerError::io(p.display(), e))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(kind_for("Report.DOCX"), AttachmentKind::Word);
        assert_eq!(kind_for("data.csv"), AttachmentKind::Excel);
        assert_eq!(kind_for("deck.pptx"), AttachmentKind::PowerPoint);
        assert_eq!(kind_for("a.pdf"), AttachmentKind::Pdf);
        assert_eq!(kind_for("logs.tar.gz"), AttachmentKind::Archive);
        assert_eq!(kind_for("app.log"), AttachmentKind::Log);
        assert_eq!(kind_for("crash.ips"), AttachmentKind::Log);
        assert_eq!(kind_for("readme.txt"), AttachmentKind::Text);
        assert_eq!(kind_for("shot.PNG"), AttachmentKind::Image);
        assert_eq!(kind_for("notes.md"), AttachmentKind::Markdown);
        assert_eq!(kind_for("binary.bin"), AttachmentKind::Other);
    }

    #[test]
    fn render_roundtrip() {
        let list = vec![AttachmentInfo {
            file: "attachments/a b: c.log".into(),
            kind: AttachmentKind::Log,
            size: 12,
            added: "2026-11-16".into(),
            description: "Crash log: first run".into(),
            exists: true,
        }];
        let text = fm::set_block("---\nid: BUG-0001\n---\nbody", "attachments", &render(&list));
        let tmp = tempfile::tempdir().unwrap();
        let back = listed(tmp.path(), &text);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].file, "attachments/a b: c.log");
        assert_eq!(back[0].description, "Crash log: first run");
        assert_eq!(back[0].size, 12);
        assert!(!back[0].exists);
    }
}
