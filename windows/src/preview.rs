// SPDX-License-Identifier: Apache-2.0
//! Preview and Split (spec 7.1): the shared preview page (`shared/preview/`) in WebView2.
//!
//! The page's files are embedded in the exe and extracted once to
//! `%LOCALAPPDATA%\Syncfusion\PlannerExplorer\preview-<hash>`, served as `https://planner-preview.local/`. The repo
//! is served as `https://planner-repo.local/` so linked images load (the page's CSP allows that host). The app
//! calls `MD.render(...)` 150 ms after the last edit and follows the editor's scroll position; the page posts
//! `task` (a checkbox click), `link`, `image`, `copyImage`, `scroll`, `ready` and `rendered` messages back.

use crate::app::App;
use crate::docs::Page;
use crate::util;
use crate::webview::{self, Host, ScriptTag, Slot};
use crate::{clipboard, docs, editor, theme};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::RECT;

mod files {
    include!(concat!(env!("OUT_DIR"), "/preview_files.rs"));
}

const PREVIEW_HOST: &str = "planner-preview.local";
const REPO_HOST: &str = "planner-repo.local";

pub struct Preview {
    pub host: Option<Host>,
    /// The page posted `ready`.
    pub ready: bool,
    pub requested: bool,
    pub last_rect: RECT,
    pub visible: bool,
}

impl Preview {
    pub fn new() -> Preview {
        Preview { host: None, ready: false, requested: false, last_rect: RECT::default(), visible: false }
    }
}

/// Extracts the embedded preview page (once per version) and returns its folder.
pub fn assets_dir() -> Option<PathBuf> {
    let dir = webview::data_dir().join(format!("preview-{}", files::HASH));
    let stamp = dir.join(".complete");
    if stamp.is_file() {
        return Some(dir);
    }
    for (rel, bytes) in files::FILES {
        let p = dir.join(rel.replace('/', "\\"));
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).ok()?;
        }
        std::fs::write(&p, bytes).ok()?;
    }
    std::fs::write(&stamp, files::HASH).ok()?;
    Some(dir)
}

pub fn on_env_ready(app: &mut App, ok: bool) {
    if ok && !app.preview.requested {
        app.preview.requested = webview::create_controller(Slot::Preview, app.docs.panel);
    }
    if !ok {
        app.update_banner();
        docs::layout(app);
    }
}

pub fn on_host(app: &mut App, host: Option<Host>) {
    let Some(host) = host else {
        app.flash("The preview couldn't start (WebView2).");
        return;
    };
    host.set_background(theme::is_dark());
    match assets_dir() {
        Some(dir) => host.map_folder(PREVIEW_HOST, &dir),
        None => app.flash("Couldn't write the preview files to the local app data folder."),
    }
    if let Some(repo) = &app.repo {
        host.map_folder(REPO_HOST, Path::new(&repo.root()));
    }
    host.navigate(&format!("https://{PREVIEW_HOST}/index.html"));
    host.set_visible(false);
    app.preview.host = Some(host);
    app.preview.ready = false;
    docs::layout(app);
}

/// Points `https://planner-repo.local/` at the newly opened repo.
pub fn set_repo(app: &mut App) {
    if let (Some(h), Some(repo)) = (&app.preview.host, &app.repo) {
        h.map_folder(REPO_HOST, Path::new(&repo.root()));
    }
}

pub fn apply_theme(app: &mut App) {
    if let Some(h) = &app.preview.host {
        h.set_background(theme::is_dark());
    }
    render(app);
}

/// Places the preview (in the document panel's coordinates) and shows or hides it.
pub fn layout(app: &mut App, r: RECT, visible: bool) {
    let was_visible = app.preview.visible;
    app.preview.visible = visible;
    app.preview.last_rect = r;
    if let Some(h) = &app.preview.host {
        if visible {
            h.set_bounds(r);
        }
        h.set_visible(visible);
    }
    if visible && !was_visible {
        render(app);
    }
}

fn wants_preview(app: &App) -> bool {
    app.view != crate::app::ViewMode::Source && app.docs.page == Page::Text && app.docs.active.is_some()
}

/// Renders the active document now (if the preview is showing).
pub fn render(app: &mut App) {
    if !wants_preview(app) || !app.preview.ready {
        return;
    }
    let Some(h) = &app.preview.host else { return };
    let Some(d) = app.docs.active_doc() else { return };
    let text = editor::get_text(app.docs.editor);
    let note_folder = d.md.rsplit_once('/').map(|(dir, _)| dir.to_string()).unwrap_or_default();
    let params = serde_json::json!({
        "text": text,
        "theme": if theme::is_dark() { "dark" } else { "light" },
        "noteFolder": note_folder,
        "assetBase": format!("https://{REPO_HOST}/"),
        "scrollLine": editor::first_visible_line(app.docs.editor),
        "showFrontMatter": true,
    });
    h.execute(&format!("MD.render({params});"));
}

/// Follows the editor's scroll position.
pub fn sync_scroll(app: &mut App) {
    if !wants_preview(app) || !app.preview.ready || app.view != crate::app::ViewMode::Split {
        return;
    }
    if let Some(h) = &app.preview.host {
        h.execute(&format!("MD.scrollToLine({}, false);", editor::first_visible_line(app.docs.editor)));
    }
}

pub fn on_message(app: &mut App, json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    match v.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "ready" => {
            app.preview.ready = true;
            render(app);
        }
        "rendered" => {
            if let Some(h) = &app.preview.host {
                h.execute_with_result("document.querySelectorAll('pre.mermaid svg').length", ScriptTag::MermaidCount);
            }
        }
        "task" => {
            if let Some(line) = v.get("line").and_then(|l| l.as_u64()) {
                if app.docs.active.is_some() && editor::toggle_task_on_line(app.docs.editor, line as usize) {
                    docs::after_edit(app);
                    render(app);
                }
            }
        }
        "link" => {
            let href = v.get("href").and_then(|h| h.as_str()).unwrap_or("").to_string();
            open_link(app, &href);
        }
        "image" => {
            let src = v.get("src").and_then(|s| s.as_str()).unwrap_or("");
            if let Some(path) = repo_file_from_url(app, src) {
                util::shell_open(&path.to_string_lossy());
            }
        }
        "copyImage" => {
            let href = v.get("href").and_then(|s| s.as_str()).unwrap_or("");
            let rel = href.strip_prefix("mdraft-image://copy/").unwrap_or("");
            if let Some(repo) = &app.repo {
                let rel = percent_decode(rel);
                if let Ok(abs) = repo.absolute(rel) {
                    if clipboard::copy_image_file(app.hwnd, Path::new(&abs)) {
                        app.flash("Copied the image.");
                    }
                }
            }
        }
        _ => {}
    }
}

/// `UiEvent::ScriptResult` for the Mermaid count: shown in the status bar (UI tests read it).
pub fn on_mermaid_count(app: &mut App, json: &str) {
    let n: u64 = json.trim().parse().unwrap_or(0);
    let text = if n == 0 { "Preview rendered".to_string() } else { format!("Preview: {n} diagram{} rendered as SVG", if n == 1 { "" } else { "s" }) };
    util::set_text(app.status_preview, &text);
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn repo_file_from_url(app: &App, src: &str) -> Option<PathBuf> {
    let rel = src.strip_prefix(&format!("https://{REPO_HOST}/"))?;
    let repo = app.repo.as_ref()?;
    repo.absolute(percent_decode(rel)).ok().map(PathBuf::from)
}

/// A link clicked in the preview: web links open in the browser, links to Markdown files in the repo open as
/// documents, other files open with their app.
fn open_link(app: &mut App, href: &str) {
    if href.starts_with("http://") || href.starts_with("https://") || href.starts_with("mailto:") {
        util::shell_open(href);
        return;
    }
    let (Some(repo), Some(d)) = (app.repo.clone(), app.docs.active_doc()) else { return };
    let target = percent_decode(href.split('#').next().unwrap_or(""));
    if target.is_empty() || target.contains(':') {
        return;
    }
    let base = d.md.rsplit_once('/').map(|(dir, _)| dir.to_string()).unwrap_or_default();
    let mut parts: Vec<&str> = if base.is_empty() { Vec::new() } else { base.split('/').collect() };
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            x => parts.push(x),
        }
    }
    let rel = parts.join("/");
    let Ok(abs) = repo.absolute(rel.clone()) else { return };
    let p = Path::new(&abs);
    if p.is_dir() && p.join("README.md").is_file() {
        docs::open(app, &format!("{rel}/README.md"));
    } else if rel.to_ascii_lowercase().ends_with(".md") && p.is_file() {
        docs::open(app, &rel);
    } else if p.exists() {
        util::shell_open(&abs);
    }
}
