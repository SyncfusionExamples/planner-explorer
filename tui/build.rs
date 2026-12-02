// SPDX-License-Identifier: Apache-2.0
//! Embeds `shared/preview/` (the preview page and its libraries) in the binary, for "open preview in browser".

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, base, out);
        } else {
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            // The Mac editor's inline renderer and the folder's README are not needed in the browser.
            if matches!(rel.as_str(), "README.md" | "inline.html" | "inline.js") || rel.ends_with(".DS_Store") {
                continue;
            }
            out.push((rel, p));
        }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let preview = manifest.join("../shared/preview").canonicalize().expect("shared/preview is missing");
    println!("cargo:rerun-if-changed={}", preview.display());
    let mut files = Vec::new();
    walk(&preview, &preview, &mut files);
    let mut code = String::from("/// The files of `shared/preview/`, relative path and contents.\npub static PREVIEW_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, path) in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let _ = writeln!(code, "    ({rel:?}, include_bytes!({:?})),", path.to_string_lossy());
    }
    code.push_str("];\n");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("preview_files.rs");
    std::fs::write(out, code).unwrap();
}
