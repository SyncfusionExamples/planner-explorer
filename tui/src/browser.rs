// SPDX-License-Identifier: Apache-2.0
//! "Open preview in browser" (`o`): writes the bundled preview page (`shared/preview/`) to a cache folder, plus an
//! HTML page that renders the document with `MD.render`, and opens files with the system's default application.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

include!(concat!(env!("OUT_DIR"), "/preview_files.rs"));

/// The folder the preview files are written to.
pub fn cache_dir() -> PathBuf {
    std::env::temp_dir().join(format!("planner-explorer-preview-{}", env!("CARGO_PKG_VERSION")))
}

/// A `file://` URL for a local path (a folder URL ends with `/`).
pub fn file_url(path: &Path, is_dir: bool) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
    if !s.starts_with('/') {
        s = format!("/{s}");
    }
    let mut out = String::from("file://");
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    if is_dir && !out.ends_with('/') {
        out.push('/');
    }
    out
}

/// The preview page for the browser: the app's CSP is dropped (it blocks `file://` scripts), and a script renders
/// `text` once the page has loaded.
pub fn page_html(text: &str, title: &str, asset_base: &str) -> String {
    let index = PREVIEW_FILES.iter().find(|(n, _)| *n == "index.html").map(|(_, b)| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
    let without_csp: String = index.lines().filter(|l| !l.contains("Content-Security-Policy")).collect::<Vec<_>>().join("\n");
    let json = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()).replace("</", "<\\/");
    let script = format!(
        "<script>document.addEventListener('DOMContentLoaded', function () {{ document.title = {}; \
         var dark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches; \
         MD.render({{ text: {}, theme: dark ? 'dark' : 'light', assetBase: {}, noteFolder: '', copyButtons: false, showFrontMatter: true }}); }});</script>\n</body>",
        json(title),
        json(text),
        json(asset_base)
    );
    without_csp.replace("</body>", &script)
}

/// Writes the preview files (once per version) and a page for this document. Returns the page's path.
pub fn write_preview(text: &str, title: &str, doc_dir: &Path) -> std::io::Result<PathBuf> {
    let dir = cache_dir();
    for (rel, bytes) in PREVIEW_FILES {
        let p = dir.join(rel);
        if std::fs::metadata(&p).map(|m| m.len() == bytes.len() as u64).unwrap_or(false) {
            continue;
        }
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, bytes)?;
    }
    let mut name: String = title.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    name.truncate(60);
    let page = dir.join(format!("preview-{name}.html"));
    std::fs::write(&page, page_html(text, title, &file_url(doc_dir, true)))?;
    Ok(page)
}

/// Opens a file or URL with the system's default application (browser, image viewer).
pub fn open_external(target: &Path) -> std::io::Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(target);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]).arg(target);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_the_preview_page() {
        let names: Vec<&str> = PREVIEW_FILES.iter().map(|(n, _)| *n).collect();
        for n in ["index.html", "preview.js", "vendor/mermaid.min.js", "vendor/markdown-it.min.js"] {
            assert!(names.contains(&n), "{n} is not embedded");
        }
        let html = page_html("# Hi </script>", "T", "file:///tmp/x/");
        assert!(!html.contains("Content-Security-Policy"));
        assert!(html.contains("MD.render"));
        assert!(!html.contains("# Hi </script>"));
    }

    #[test]
    fn file_urls() {
        assert_eq!(file_url(Path::new("/a b/c"), true), "file:///a%20b/c/");
        assert_eq!(file_url(Path::new("C:\\x\\y.png"), false), "file:///C:/x/y.png");
    }
}
