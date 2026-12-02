// SPDX-License-Identifier: Apache-2.0
//! The document area: tabs of open items and specs, the item header, the Item/Spec and Attachments pages, and
//! the editor and preview in Source, Split or Preview mode.
//!
//! One editor control shows the active document; switching tabs swaps its text. Documents save automatically a
//! second after the last change, when switching tabs, before any action that writes the file, and on exit.
//!
//! Under the editor (and the preview, and the Attachments page) is the action strip (FEAT-fair-clover-UR5X):
//! Attach Image, Attach Zip, Attach Office, Attach PDF, Attach Markdown (FEAT-royal-cougar-M8RU) and Attach Log,
//! each with a typed file picker, and Expand Spec on the right. When the labels don't fit, the attach buttons show
//! icons only; their names stay in the tooltip and the accessible name. Picked files are copied into the item's `images/` or `attachments/` (a spec's
//! `spec-assets/`), listed in the front matter, and linked from the text so coding agents find them.

use crate::app::{create_panel, create_splitter, App, ViewMode};
use crate::ids::*;
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use crate::icons::{self, Icon};
use crate::{assistant, attachments, editor, items, preview, tabs};
use planner_core::ItemSummary;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Text,
    Attachments,
}

/// An open item or spec.
pub struct Doc {
    /// Repo-relative path of the Markdown file.
    pub md: String,
    pub is_spec: bool,
    /// The text while the document is not the active one (the editor holds the live text otherwise).
    pub text: String,
    /// The text last read from or written to disk.
    pub saved: String,
    pub dirty: bool,
    pub sel: (i32, i32),
    pub scroll: POINT,
    /// The file used CRLF line ends; they are restored on save.
    pub crlf: bool,
    pub summary: Option<ItemSummary>,
}

impl Doc {
    pub fn label(&self) -> String {
        let base = if self.is_spec {
            self.md.clone()
        } else {
            let t = self.summary.as_ref().map(|s| s.title.clone()).unwrap_or_else(|| self.md.clone());
            if t.chars().count() > 28 {
                format!("{}…", t.chars().take(27).collect::<String>())
            } else {
                t
            }
        };
        if self.dirty {
            format!("{base} •")
        } else {
            base
        }
    }
}

pub struct DocArea {
    pub panel: HWND,
    pub tabs: HWND,
    pub h_id: HWND,
    pub h_title: HWND,
    pub h_status_label: HWND,
    pub h_status: HWND,
    pub h_priority_label: HWND,
    pub h_priority: HWND,
    pub h_approval: HWND,
    pub h_progress: HWND,
    pub page_tabs: HWND,
    pub editor: HWND,
    pub empty: HWND,
    pub webview_missing: HWND,
    pub splitter: HWND,
    pub strip: Strip,
    pub docs: Vec<Doc>,
    pub active: Option<usize>,
    pub page: Page,
}

impl DocArea {
    pub fn active_doc(&self) -> Option<&Doc> {
        self.active.and_then(|i| self.docs.get(i))
    }

    /// Puts the keyboard focus back in the editor after the window is activated.
    pub fn refocus(&self) {
        if self.active.is_some() && self.page == Page::Text && util::is_visible(self.editor) && util::focused().0.is_null() {
            util::focus(self.editor);
        }
    }
}

pub fn create(main: HWND) -> DocArea {
    let panel = create_panel(main, IDC_DOC_PANEL, Surface::Panel, "Document");
    let tabs = tabs::create(panel, IDC_DOC_TABS, true, "Open documents");
    let h_id = util::label(panel, IDC_HEADER_ID, "");
    util::set_accessible(h_id, "Item id", "ItemId");
    let h_title = util::label(panel, IDC_HEADER_TITLE, "");
    util::set_accessible(h_title, "Item title", "ItemTitle");
    let h_status_label = util::label(panel, IDC_HEADER_STATUS_LABEL, "Status");
    let combo_style = WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32);
    let h_status = util::create_child(windows::core::w!("COMBOBOX"), "", combo_style, WINDOW_EX_STYLE(0), panel, IDC_HEADER_STATUS);
    util::set_accessible(h_status, "Status", "StatusCombo");
    let h_priority_label = util::label(panel, IDC_HEADER_PRIORITY_LABEL, "Priority");
    let h_priority = util::create_child(windows::core::w!("COMBOBOX"), "", combo_style, WINDOW_EX_STYLE(0), panel, IDC_HEADER_PRIORITY);
    util::set_accessible(h_priority, "Priority", "PriorityCombo");
    for p in planner_core::priorities() {
        let w = util::wide(&p);
        send(h_priority, CB_ADDSTRING, 0, w.as_ptr() as isize);
    }
    let h_approval = util::label(panel, IDC_HEADER_APPROVAL, "");
    util::set_accessible(h_approval, "Approval", "ApprovalState");
    let h_progress = util::label(panel, IDC_HEADER_PROGRESS, "");
    util::set_accessible(h_progress, "Progress", "Progress");
    let page_tabs = tabs::create(panel, IDC_PAGE_TABS, false, "Document pages");
    let editor = editor::create(panel);
    let empty = util::label(panel, IDC_EMPTY_LABEL, "Select an item or a spec to edit it.\r\n\r\nNew adds a feature, bug or task to .plans/.");
    util::set_accessible(empty, "No document open", "EmptyMessage");
    let webview_missing = util::create_child(
        WC_LINK,
        &format!("Preview needs the Microsoft Edge WebView2 Runtime. <a href=\"{}\">Download WebView2</a>", crate::webview::RUNTIME_DOWNLOAD_URL),
        WINDOW_STYLE(0),
        WINDOW_EX_STYLE(0),
        panel,
        IDC_WEBVIEW_MISSING,
    );
    util::set_accessible(webview_missing, "WebView2 missing", "WebViewMissing");
    let splitter = create_splitter(panel, IDC_SPLIT_EDITOR);
    let strip = create_strip(panel);
    DocArea {
        panel,
        tabs,
        h_id,
        h_title,
        h_status_label,
        h_status,
        h_priority_label,
        h_priority,
        h_approval,
        h_progress,
        page_tabs,
        editor,
        empty,
        webview_missing,
        splitter,
        strip,
        docs: Vec::new(),
        active: None,
        page: Page::Text,
    }
}

pub fn apply_theme(app: &mut App) {
    let d = &app.docs;
    theme::style_control(d.h_status, Kind::Cfd);
    theme::style_control(d.h_priority, Kind::Cfd);
    theme::style_control(d.editor, Kind::Explorer);
    editor::apply_theme(d.editor);
    let title = theme::with(|t| t.font_title);
    util::set_font(d.h_title, title);
    let bold = theme::with(|t| t.font_bold);
    util::set_font(d.h_id, bold);
    for (b, (_, _, _, icon, ..)) in d.strip.buttons.iter().zip(STRIP) {
        theme::style_control(*b, Kind::Explorer);
        util::set_button_bitmap(*b, icons::button_bitmap(icon));
    }
    theme::style_control(d.strip.expand, Kind::Explorer);
    util::set_button_bitmap(d.strip.expand, icons::button_bitmap(Icon::Chat));
    if app.docs.active.is_some() {
        highlight_now(app);
    }
}

/// The rectangle (in the panel's coordinates) below the header where the editor, preview or attachments go.
pub fn content_rect(app: &App) -> RECT {
    let r = util::client_rect(app.docs.panel);
    let px = theme::px;
    if app.docs.active.is_none() {
        return r;
    }
    RECT { left: 0, top: px(32) + px(68) + px(30), right: r.right, bottom: r.bottom - strip_height() }
}

/// The action strip's height: a 1 px divider and a 30 DIP row.
fn strip_height() -> i32 {
    theme::px(STRIP_DIP) + 1
}

/// The header: the id line with status, priority, approval and progress on its right, and the title below. Labels
/// are as wide as their text, so none paints over its neighbours. When the column is narrow, the "Status" and
/// "Priority" captions go first (the drop-downs keep them as accessible names), then the controls move to the right
/// of the title, which gets shorter.
fn layout_header(d: &DocArea) {
    let px = theme::px;
    let width = util::client_rect(d.panel).right;
    let is_item = d.active_doc().is_some_and(|x| !x.is_spec);
    let (font, bold) = theme::with(|t| (t.font, t.font_bold));
    let text_w = |h: HWND, f| {
        let t = util::get_text(h);
        if t.is_empty() {
            0
        } else {
            util::text_width(&t, f) + px(6)
        }
    };
    let y = px(32);
    let id_w = text_w(d.h_id, bold);
    util::move_window(d.h_id, px(14), y + px(8), id_w, px(20));
    let gap = px(8);
    let (approval_w, progress_w) = (text_w(d.h_approval, font), text_w(d.h_progress, font));
    let (mut status_w, mut priority_w) = if is_item { (px(118), px(100)) } else { (0, 0) };
    // In a narrow column the drop-downs are as wide as their longest choice plus the arrow.
    let fit = |h: HWND| -> i32 {
        let n = send(h, CB_GETCOUNT, 0, 0).max(0);
        let widest = (0..n)
            .map(|i| {
                let len = send(h, CB_GETLBTEXTLEN, i as usize, 0).max(0) as usize;
                let mut buf = vec![0u16; len + 1];
                send(h, CB_GETLBTEXT, i as usize, buf.as_mut_ptr() as isize);
                util::text_width(&util::from_wide(&buf), font)
            })
            .max()
            .unwrap_or(0);
        widest + px(34)
    };
    let (status_lw, priority_lw) = if is_item { (text_w(d.h_status_label, font), text_w(d.h_priority_label, font)) } else { (0, 0) };
    let sum = |ws: &[i32]| -> i32 { ws.iter().filter(|w| **w > 0).map(|w| w + gap).sum() };
    let texts = sum(&[progress_w, approval_w]);
    let captions_w = sum(&[priority_lw, status_lw]);
    let right = width - px(14);
    let room = right - (px(14) + id_w + px(16));
    if is_item && texts + sum(&[priority_w, status_w]) > room {
        status_w = status_w.min(fit(d.h_status));
        priority_w = priority_w.min(fit(d.h_priority));
    }
    let combos = sum(&[priority_w, status_w]);
    // (captions shown, approval and progress beside the title, drop-downs beside the title)
    let (captions, texts_low, combos_low) = if texts + combos + captions_w <= room {
        (true, false, false)
    } else if texts + combos <= room {
        (false, false, false)
    } else if combos <= room {
        (false, true, false)
    } else {
        (false, true, true)
    };
    let (row1, row2) = (y + px(8), y + px(30));
    let low = if texts_low { texts } else { 0 } + if combos_low { combos } else { 0 };
    util::move_window(d.h_title, px(14), y + px(26), (right - low - px(14)).max(0), px(30));
    let (mut x1, mut x2) = (right, right);
    let mut place = |h: HWND, w: i32, combo: bool, low: bool| {
        if w > 0 {
            let (x, row) = if low { (&mut x2, row2) } else { (&mut x1, row1) };
            *x -= w;
            if combo {
                util::move_window(h, *x, row - px(3), w, px(300));
            } else {
                util::move_window(h, *x, row + px(2), w, px(20));
            }
            *x -= gap;
        }
    };
    place(d.h_progress, progress_w, false, texts_low);
    place(d.h_approval, approval_w, false, texts_low);
    place(d.h_priority, priority_w, true, combos_low);
    if captions {
        place(d.h_priority_label, priority_lw, false, false);
    }
    place(d.h_status, status_w, true, combos_low);
    if captions {
        place(d.h_status_label, status_lw, false, false);
    }
    for (h, on) in [
        (d.h_id, true),
        (d.h_title, true),
        (d.h_approval, approval_w > 0),
        (d.h_progress, progress_w > 0),
        (d.h_status, is_item),
        (d.h_priority, is_item),
        (d.h_status_label, is_item && captions),
        (d.h_priority_label, is_item && captions),
    ] {
        util::show(h, on);
    }
}

pub fn layout(app: &mut App) {
    let px = theme::px;
    let r = util::client_rect(app.docs.panel);
    let has_doc = app.docs.active.is_some();
    let d = &app.docs;
    for h in [d.tabs, d.page_tabs] {
        util::show(h, has_doc);
    }
    if !has_doc {
        for h in [d.h_id, d.h_title, d.h_status_label, d.h_status, d.h_priority_label, d.h_priority, d.h_approval, d.h_progress] {
            util::show(h, false);
        }
    }
    util::show(d.empty, !has_doc);
    util::show(d.strip.panel, has_doc);
    if has_doc {
        util::move_window(d.strip.panel, 0, r.bottom - strip_height(), r.right, strip_height());
        layout_strip(&d.strip);
    }
    if !has_doc {
        util::move_window(d.empty, px(24), px(24), r.right - px(48), px(80));
        util::show(d.editor, false);
        util::show(d.splitter, false);
        util::show(d.webview_missing, false);
        util::show(app.atts.panel, false);
        preview::layout(app, RECT::default(), false);
        return;
    }
    util::move_window(d.tabs, 0, 0, r.right, px(32));
    layout_header(d);
    util::move_window(d.page_tabs, 0, px(32) + px(68), r.right, px(30));
    let c = content_rect(app);
    let d = &app.docs;
    if d.page == Page::Attachments {
        util::show(d.editor, false);
        util::show(d.splitter, false);
        util::show(d.webview_missing, false);
        util::show(app.atts.panel, true);
        util::move_window(app.atts.panel, c.left, c.top, c.right - c.left, c.bottom - c.top);
        attachments::layout(&app.atts);
        preview::layout(app, RECT::default(), false);
        return;
    }
    util::show(app.atts.panel, false);
    let w = c.right - c.left;
    let split_w = px(6);
    let (editor_rect, preview_rect) = match app.view {
        ViewMode::Source => (Some(c), None),
        ViewMode::Preview => (None, Some(c)),
        ViewMode::Split => {
            let ew = ((w as f64) * app.split_fraction) as i32;
            (
                Some(RECT { left: c.left, top: c.top, right: c.left + ew, bottom: c.bottom }),
                Some(RECT { left: c.left + ew + split_w, top: c.top, right: c.right, bottom: c.bottom }),
            )
        }
    };
    let d = &app.docs;
    match editor_rect {
        Some(er) => {
            util::show(d.editor, true);
            util::move_window(d.editor, er.left, er.top, er.right - er.left, er.bottom - er.top);
            editor::apply_padding(d.editor);
        }
        None => util::show(d.editor, false),
    }
    util::show(d.splitter, app.view == ViewMode::Split);
    if app.view == ViewMode::Split {
        let ew = ((w as f64) * app.split_fraction) as i32;
        util::move_window(d.splitter, c.left + ew, c.top, split_w, c.bottom - c.top);
    }
    match preview_rect {
        Some(pr) => {
            let missing = crate::webview::state() == crate::webview::EnvState::Failed;
            util::show(d.webview_missing, missing);
            if missing {
                util::move_window(d.webview_missing, pr.left + px(16), pr.top + px(16), pr.right - pr.left - px(32), px(40));
            }
            preview::layout(app, pr, !missing);
        }
        None => {
            util::show(app.docs.webview_missing, false);
            preview::layout(app, RECT::default(), false);
        }
    }
}

fn update_tabs(app: &mut App) {
    let labels: Vec<String> = app.docs.docs.iter().map(|d| d.label()).collect();
    tabs::set_items(app.docs.tabs, &labels, app.docs.active.map(|i| i as i32).unwrap_or(0));
}

fn update_page_tabs(app: &mut App) {
    let Some(d) = app.docs.active_doc() else { return };
    let first = if d.is_spec { "Spec" } else { "Item" };
    let n = app.atts.rows.len();
    let second = if n > 0 { format!("Attachments ({n})") } else { "Attachments".to_string() };
    let sel = if app.docs.page == Page::Attachments { 1 } else { 0 };
    tabs::set_items(app.docs.page_tabs, &[first.to_string(), second], sel);
}

/// Fills the header from the active document's summary.
pub fn refresh_header(app: &mut App) {
    let Some(d) = app.docs.active_doc() else { return };
    let d_is_spec = d.is_spec;
    let summary = d.summary.clone();
    let md = d.md.clone();
    let dh = &app.docs;
    if d_is_spec {
        util::set_text_if_changed(dh.h_id, "SPEC");
        let title = app.repo.as_ref().and_then(|r| r.spec_files().into_iter().find(|s| s.md_path == md)).map(|s| s.title).unwrap_or_else(|| md.clone());
        util::set_text_if_changed(dh.h_title, &title);
        util::set_text_if_changed(dh.h_approval, "");
        util::set_text_if_changed(dh.h_progress, "");
    } else if let Some(s) = summary {
        util::set_text_if_changed(dh.h_id, &format!("{}  ·  {}", s.id.clone().unwrap_or_default(), s.item_type.map(|t| t.as_str()).unwrap_or("item")));
        util::set_text_if_changed(dh.h_title, &s.title);
        // Status choices depend on the type.
        send(dh.h_status, CB_RESETCONTENT, 0, 0);
        if let Some(t) = s.item_type {
            let mut sel = -1isize;
            for (i, st) in t.statuses().iter().enumerate() {
                let w = util::wide(st);
                send(dh.h_status, CB_ADDSTRING, 0, w.as_ptr() as isize);
                if s.status.as_deref() == Some(*st) {
                    sel = i as isize;
                }
            }
            send(dh.h_status, CB_SETCURSEL, sel as usize, 0);
        }
        let prio = planner_core::priorities().iter().position(|p| Some(p.as_str()) == s.priority.as_deref()).map(|i| i as isize).unwrap_or(-1);
        send(dh.h_priority, CB_SETCURSEL, prio as usize, 0);
        let approval = match (s.approved, &s.approved_on) {
            (Some(true), Some(on)) => format!("✓ Approved {on}"),
            (Some(true), None) => "✓ Approved".to_string(),
            _ => "Not approved".to_string(),
        };
        util::set_text_if_changed(dh.h_approval, &approval);
        let mut progress = if s.task_count > 0 { format!("☑ {}/{}", s.done_count, s.task_count) } else { String::new() };
        if s.attachment_count > 0 {
            progress.push_str(&format!("  📎 {}", s.attachment_count));
        }
        util::set_text_if_changed(dh.h_progress, &progress);
    }
    // The labels are as wide as their text.
    layout_header(&app.docs);
}

// ---------------------------------------------------------------------------------------------------------------
// Opening, switching, closing

/// Opens a document (or switches to it when already open).
pub fn open(app: &mut App, md: &str) {
    if let Some(i) = app.docs.docs.iter().position(|d| d.md == md) {
        activate(app, i);
        return;
    }
    let Some(repo) = app.repo.clone() else { return };
    let is_spec = repo.is_spec_file(md.to_string());
    // Reconcile attachments on open (spec 7.2). Single-file items have no attachment folders; that's fine.
    let _ = repo.reconcile_attachments(md.to_string());
    let raw = match repo.read_text(md.to_string()) {
        Ok(t) => t,
        Err(e) => {
            util::error(app.hwnd, &e.to_string());
            return;
        }
    };
    let crlf = raw.contains("\r\n");
    let text = raw.replace("\r\n", "\n");
    let summary = if is_spec { None } else { repo.item(md.to_string()).ok() };
    stash_active(app);
    app.docs.docs.push(Doc { md: md.to_string(), is_spec, text: text.clone(), saved: text, dirty: false, sel: (0, 0), scroll: POINT::default(), crlf, summary });
    let i = app.docs.docs.len() - 1;
    // Keep the number of open tabs reasonable: close the oldest clean one.
    if app.docs.docs.len() > 12 {
        if let Some(old) = app.docs.docs.iter().position(|d| !d.dirty) {
            if old != i {
                app.docs.docs.remove(old);
            }
        }
    }
    let i = app.docs.docs.len() - 1;
    app.docs.active = None;
    show_doc(app, i);
}

/// Saves the live editor state into the active document before switching away.
fn stash_active(app: &mut App) {
    if let Some(i) = app.docs.active {
        let text = editor::get_text(app.docs.editor);
        let sel = editor::selection(app.docs.editor);
        let scroll = editor::scroll_pos(app.docs.editor);
        if let Some(d) = app.docs.docs.get_mut(i) {
            d.text = text;
            d.sel = sel;
            d.scroll = scroll;
        }
    }
}

fn show_doc(app: &mut App, i: usize) {
    app.docs.active = Some(i);
    let d = &app.docs.docs[i];
    editor::set_text(app.docs.editor, &d.text);
    editor::set_selection(app.docs.editor, d.sel.0, d.sel.1);
    editor::set_scroll_pos(app.docs.editor, d.scroll);
    highlight_now(app);
    attachments::reload(app);
    update_tabs(app);
    update_page_tabs(app);
    refresh_header(app);
    layout(app);
    items::select_md(app, &app.docs.docs[i].md.clone());
    if let Some(a) = &app.assistant.engine {
        a.set_context(Some(app.docs.docs[i].md.clone()));
    }
    crate::assistant::context_changed(app);
    preview::render(app);
    app.update_ui();
    if app.docs.page == Page::Text && util::is_visible(app.docs.editor) {
        util::focus(app.docs.editor);
    }
}

/// Switches to an open document.
pub fn activate(app: &mut App, i: usize) {
    if app.docs.active == Some(i) || i >= app.docs.docs.len() {
        return;
    }
    save_active(app);
    stash_active(app);
    show_doc(app, i);
}

/// Closes a tab (saving it first).
pub fn close(app: &mut App, i: usize) {
    if i >= app.docs.docs.len() {
        return;
    }
    if app.docs.active == Some(i) {
        save_active(app);
    } else {
        save_doc(app, i);
    }
    app.docs.docs.remove(i);
    let next = if app.docs.docs.is_empty() {
        None
    } else {
        Some(match app.docs.active {
            Some(a) if a > i => a - 1,
            Some(a) if a == i => i.min(app.docs.docs.len() - 1),
            Some(a) => a,
            None => 0,
        })
    };
    app.docs.active = None;
    match next {
        Some(n) => show_doc(app, n),
        None => {
            editor::set_text(app.docs.editor, "");
            app.atts.rows.clear();
            update_tabs(app);
            layout(app);
            if let Some(a) = &app.assistant.engine {
                a.set_context(None);
            }
            crate::assistant::context_changed(app);
            app.update_ui();
        }
    }
}

pub fn close_all(app: &mut App) {
    save_all(app);
    app.docs.docs.clear();
    app.docs.active = None;
    editor::set_text(app.docs.editor, "");
    app.atts.rows.clear();
    update_tabs(app);
    layout(app);
}

// ---------------------------------------------------------------------------------------------------------------
// Editing and saving

/// The editor changed (typing): mark dirty, re-highlight, re-render and autosave soon.
pub fn on_change(app: &mut App) {
    let Some(i) = app.docs.active else { return };
    let was_dirty = app.docs.docs[i].dirty;
    app.docs.docs[i].dirty = true;
    if !was_dirty {
        update_tabs(app);
    }
    app.start_timer(TIMER_HIGHLIGHT, 150);
    app.start_timer(TIMER_PREVIEW, 150);
    app.start_timer(TIMER_AUTOSAVE, 1000);
}

/// The app changed the editor's text itself (its change notification was suppressed).
pub fn after_edit(app: &mut App) {
    on_change(app);
}

pub fn highlight_now(app: &mut App) {
    if app.docs.active.is_some() {
        editor::highlight(app.docs.editor);
    }
}

fn save_doc(app: &mut App, i: usize) -> bool {
    let Some(repo) = app.repo.clone() else { return false };
    let d = &app.docs.docs[i];
    if !d.dirty {
        return true;
    }
    let mut text = d.text.clone();
    if !d.is_spec {
        if let Some(edit) = planner_core::updated_date_edit(text.clone()) {
            text = apply_edit(&text, &edit);
        }
    }
    let out = if d.crlf { text.replace('\n', "\r\n") } else { text.clone() };
    match repo.write_text(d.md.clone(), out) {
        Ok(()) => {
            let d = &mut app.docs.docs[i];
            d.text = text.clone();
            d.saved = text;
            d.dirty = false;
            true
        }
        Err(e) => {
            util::error(app.hwnd, &format!("Couldn't save {}: {e}", d.md));
            false
        }
    }
}

fn apply_edit(text: &str, edit: &planner_core::FrontMatterEdit) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let a = (edit.utf16_start as usize).min(units.len());
    let b = (a + edit.utf16_length as usize).min(units.len());
    let mut out = String::from_utf16_lossy(&units[..a]);
    out.push_str(&edit.replacement);
    out.push_str(&String::from_utf16_lossy(&units[b..]));
    out
}

/// Saves the active document. Returns false when saving failed.
pub fn save_active(app: &mut App) -> bool {
    let Some(i) = app.docs.active else { return true };
    if !app.docs.docs[i].dirty {
        return true;
    }
    unsafe {
        let _ = KillTimer(Some(app.hwnd), TIMER_AUTOSAVE);
    }
    let live = editor::get_text(app.docs.editor);
    app.docs.docs[i].text = live.clone();
    // Bump `updated:` in the editor too, so the editor and the file agree.
    if !app.docs.docs[i].is_spec {
        if let Some(edit) = planner_core::updated_date_edit(live) {
            let (sa, sb) = editor::selection(app.docs.editor);
            let scroll = editor::scroll_pos(app.docs.editor);
            let start = edit.utf16_start as i32;
            let delta = edit.replacement.encode_utf16().count() as i32 - edit.utf16_length as i32;
            editor::set_selection(app.docs.editor, start, start + edit.utf16_length as i32);
            editor::replace_selection(app.docs.editor, &edit.replacement, false);
            let fix = |p: i32| if p > start { p + delta } else { p };
            editor::set_selection(app.docs.editor, fix(sa), fix(sb));
            editor::set_scroll_pos(app.docs.editor, scroll);
            app.docs.docs[i].text = editor::get_text(app.docs.editor);
            editor::highlight(app.docs.editor);
        }
    }
    let ok = save_doc(app, i);
    if ok {
        let old = app.docs.docs[i].summary.clone();
        if let Some(repo) = &app.repo {
            if !app.docs.docs[i].is_spec {
                app.docs.docs[i].summary = repo.item(app.docs.docs[i].md.clone()).ok();
            }
        }
        update_tabs(app);
        refresh_header(app);
        let new = app.docs.docs[i].summary.clone();
        let changed = match (&old, &new) {
            (Some(a), Some(b)) => a.title != b.title || a.status != b.status || a.priority != b.priority || a.done_count != b.done_count,
            _ => false,
        };
        if changed {
            items::populate(app);
        }
        app.update_ui();
    }
    ok
}

pub fn save_all(app: &mut App) {
    if app.docs.active.is_some() {
        save_active(app);
    }
    for i in 0..app.docs.docs.len() {
        if Some(i) != app.docs.active {
            save_doc(app, i);
        }
    }
}

/// After a rescan: reloads documents whose file changed on disk and that have no unsaved edits.
pub fn reload_unchanged(app: &mut App) {
    let Some(repo) = app.repo.clone() else { return };
    let mut i = 0;
    while i < app.docs.docs.len() {
        let md = app.docs.docs[i].md.clone();
        match repo.read_text(md.clone()) {
            Ok(raw) => {
                let disk = raw.replace("\r\n", "\n");
                let d = &app.docs.docs[i];
                if disk != d.saved {
                    if d.dirty {
                        app.flash(&format!("{md} changed on disk; your unsaved edits are kept."));
                    } else {
                        reload_doc(app, i, disk);
                    }
                }
                if !app.docs.docs[i].is_spec {
                    app.docs.docs[i].summary = repo.item(md).ok();
                }
                i += 1;
            }
            Err(_) => {
                // The file is gone (moved or deleted): close its tab.
                let was_active = app.docs.active == Some(i);
                app.docs.docs.remove(i);
                if was_active || app.docs.active.is_some_and(|a| a >= app.docs.docs.len()) {
                    app.docs.active = None;
                    if !app.docs.docs.is_empty() {
                        show_doc(app, 0);
                    }
                } else if let Some(a) = app.docs.active {
                    if a > i {
                        app.docs.active = Some(a - 1);
                    }
                }
            }
        }
    }
    update_tabs(app);
    if app.docs.active.is_none() {
        layout(app);
    }
    refresh_header(app);
    update_page_tabs(app);
}

/// Replaces a clean document's text with the disk version, keeping the caret and scroll position.
fn reload_doc(app: &mut App, i: usize, disk: String) {
    let d = &mut app.docs.docs[i];
    d.text = disk.clone();
    d.saved = disk.clone();
    d.dirty = false;
    if app.docs.active == Some(i) {
        let sel = editor::selection(app.docs.editor);
        let scroll = editor::scroll_pos(app.docs.editor);
        editor::set_text(app.docs.editor, &disk);
        editor::set_selection(app.docs.editor, sel.0, sel.1);
        editor::set_scroll_pos(app.docs.editor, scroll);
        highlight_now(app);
        preview::render(app);
    }
}

/// Saves, lets `f` change the file on disk, then reloads the document.
fn change_on_disk(app: &mut App, f: impl FnOnce(&planner_core::PlannerRepo, &str) -> planner_core::Result<()>) {
    let (Some(repo), Some(i)) = (app.repo.clone(), app.docs.active) else { return };
    if !save_active(app) {
        return;
    }
    let md = app.docs.docs[i].md.clone();
    if let Err(e) = f(&repo, &md) {
        util::error(app.hwnd, &e.to_string());
    }
    app.refresh();
}

pub fn set_status(app: &mut App, status: &str) {
    let s = status.to_string();
    change_on_disk(app, move |repo, md| repo.set_status(md.to_string(), s).map(|_| ()));
}

pub fn set_priority(app: &mut App, priority: &str) {
    let p = priority.to_string();
    change_on_disk(app, move |repo, md| repo.set_priority(md.to_string(), p).map(|_| ()));
}

pub fn on_status_combo(app: &mut App) {
    let i = send(app.docs.h_status, CB_GETCURSEL, 0, 0);
    let t = app.docs.active_doc().and_then(|d| d.summary.as_ref()).and_then(|s| s.item_type);
    if let (true, Some(t)) = (i >= 0, t) {
        if let Some(s) = t.statuses().get(i as usize) {
            set_status(app, s);
        }
    }
}

pub fn on_priority_combo(app: &mut App) {
    let i = send(app.docs.h_priority, CB_GETCURSEL, 0, 0);
    if i >= 0 {
        if let Some(p) = planner_core::priorities().get(i as usize).cloned() {
            set_priority(app, &p);
        }
    }
}

pub fn set_page(app: &mut App, page: Page) {
    if app.docs.active.is_none() {
        return;
    }
    app.docs.page = page;
    if page == Page::Attachments {
        attachments::reload(app);
    }
    update_page_tabs(app);
    layout(app);
    if page == Page::Text {
        preview::render(app);
        if util::is_visible(app.docs.editor) {
            util::focus(app.docs.editor);
        }
    } else {
        util::focus(app.atts.list);
    }
}

/// Find and Replace need the editor on screen.
pub fn ensure_editor_visible(app: &mut App) {
    if app.docs.page != Page::Text {
        set_page(app, Page::Text);
    }
    if app.view == ViewMode::Preview {
        app.set_view(ViewMode::Split);
    }
}

/// Updates the page tab label after the attachment list changed.
pub fn attachments_changed(app: &mut App) {
    update_page_tabs(app);
}

// ---------------------------------------------------------------------------------------------------------------
// The editor action strip (FEAT-fair-clover-UR5X)

const STRIP_DIP: i32 = 30;
/// Files over this size aren't attached.
const MAX_ATTACHMENT: u64 = 50 * 1024 * 1024;

/// The attach buttons: id, label, automation id, icon, file type name, extensions (by `attachments::kind_for`),
/// whether the files are images.
type StripButton = (i32, &'static str, &'static str, Icon, &'static str, &'static [&'static str], bool);

const STRIP: [StripButton; 6] = [
    (IDC_STRIP_IMAGE, "Attach Image", "AttachImage", Icon::Photo, "Images", &["png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "svg", "bmp", "tif", "tiff", "ico"], true),
    (IDC_STRIP_ZIP, "Attach Zip", "AttachZip", Icon::Zip, "Archives", &["zip", "gz", "tgz", "tar", "7z", "rar", "bz2", "xz", "zst"], false),
    (
        IDC_STRIP_OFFICE,
        "Attach Office",
        "AttachOffice",
        Icon::Document,
        "Office documents",
        &["doc", "docx", "dot", "dotx", "rtf", "odt", "pages", "xls", "xlsx", "xlsm", "xlt", "xltx", "csv", "tsv", "ods", "numbers", "ppt", "pptx", "pps", "ppsx", "pot", "potx", "odp", "key"],
        false,
    ),
    (IDC_STRIP_PDF, "Attach PDF", "AttachPdf", Icon::Pdf, "PDF documents", &["pdf"], false),
    (IDC_STRIP_MARKDOWN, "Attach Markdown", "AttachMarkdown", Icon::Markdown, "Markdown, HTML and text", &["md", "markdown", "mdown", "html", "htm", "txt", "text"], false),
    (
        IDC_STRIP_LOG,
        "Attach Log",
        "AttachLog",
        Icon::Page,
        "Logs and text",
        &["log", "out", "err", "trace", "crash", "ips", "dmp", "stacktrace", "jsonl", "har", "txt", "text", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf"],
        false,
    ),
];

pub struct Strip {
    pub panel: HWND,
    divider: HWND,
    pub buttons: [HWND; 6],
    sep: HWND,
    pub expand: HWND,
    tooltip: HWND,
}

fn create_strip(parent: HWND) -> Strip {
    let panel = create_panel(parent, IDC_STRIP, Surface::Panel, "Editor actions");
    let divider = create_panel(panel, IDC_STRIP_DIVIDER, Surface::Border, "Divider");
    let tooltip = util::tooltip(panel);
    let buttons = STRIP.map(|(id, text, auto, ..)| {
        let b = util::button(panel, id, text);
        util::set_accessible(b, text, auto);
        b
    });
    for (b, (_, text, _, _, _, exts, image)) in buttons.iter().zip(STRIP) {
        let tip = strip_tooltip(text, exts, image);
        util::set_tooltip(tooltip, panel, *b, &tip);
        util::set_accessible_help(*b, &tip);
    }
    let sep = create_panel(panel, IDC_STRIP_SEP, Surface::Border, "Separator");
    let expand = util::button(panel, IDC_STRIP_EXPAND, "Expand Spec");
    util::set_accessible(expand, "Expand Spec", "ExpandSpec");
    Strip { panel, divider, buttons, sep, expand, tooltip }
}

/// An attach button's tooltip: its title, up to eight of its extensions, and where the files go.
fn strip_tooltip(text: &str, exts: &[&str], image: bool) -> String {
    let folder = if image { "images/" } else { "attachments/" };
    let shown: Vec<&str> = exts.iter().take(8).copied().collect();
    let more = if exts.len() > 8 { ", …" } else { "" };
    format!("{text}: {}{more}. Copied to the item's {folder} (a spec's spec-assets/{folder}) and linked from the text.", shown.join(", "))
}

fn layout_strip(s: &Strip) {
    let px = theme::px;
    let r = util::client_rect(s.panel);
    util::move_window(s.divider, 0, 0, r.right, 1);
    let font = theme::with(|t| t.font);
    let has_icons = icons::available();
    let icon_w = if has_icons { px(icons::BUTTON_DIP + 6) } else { 0 };
    let (top, h) = (1 + px(3), px(STRIP_DIP - 6));
    let gap = px(4);
    let labelled = |text: &str| util::text_width(text, font) + icon_w + px(20);
    let icon_btn = icon_w + px(12);
    // Widest first: every label; then attach buttons as icons (names stay in the tooltip and the accessible
    // name); then Expand Spec as an icon too. Expand Spec stays at the right edge and never covers an attach
    // button: any attach button that still doesn't fit is hidden (they are all in Item › Attach Files… too).
    let attach_w = |icon_only: bool| -> i32 { STRIP.iter().map(|b| if icon_only { icon_btn } else { labelled(b.1) } + gap).sum() };
    let full_ew = util::text_width("Expand Spec", font) + icon_w + px(24);
    let avail = |ew: i32| r.right - px(8) - ew - px(12) - px(8);
    let icon_only = has_icons && attach_w(false) > avail(full_ew);
    let expand_icon_only = has_icons && icon_only && attach_w(true) > avail(full_ew);
    let ew = if expand_icon_only { icon_btn + px(4) } else { full_ew };
    util::set_button_text(s.expand, if expand_icon_only { "" } else { "Expand Spec" });
    let ex = (r.right - px(8) - ew).max(0);
    let limit = ex - px(12);
    let mut x = px(8);
    for (b, (_, text, ..)) in s.buttons.iter().zip(STRIP) {
        util::set_button_text(*b, if icon_only { "" } else { text });
        let w = if icon_only { icon_btn } else { labelled(text) };
        let fits = x + w <= limit;
        util::show(*b, fits);
        if fits {
            util::move_window(*b, x, top, w, h);
        }
        x += w + gap;
    }
    util::move_window(s.expand, ex, top, ew, h);
    util::move_window(s.sep, ex - px(8), top + px(3), 1, h - px(6));
}

/// Enables the strip's buttons: attaching needs an open document; Expand Spec also needs a key and an idle
/// assistant (`expand_ready`).
pub fn update_strip(app: &mut App, expand_ready: bool, has_key: bool) {
    let s = &app.docs.strip;
    let has_doc = app.docs.active.is_some();
    for b in s.buttons {
        util::enable(b, has_doc);
    }
    util::enable(s.expand, expand_ready);
    let tip = if !has_key {
        "Add an OpenRouter key in Settings › AI".to_string()
    } else {
        "Expand Spec (Ctrl+Alt+E): sends the instruction from Settings › AI about this item or spec. The assistant asks its questions here and proposes edits for review.".to_string()
    };
    util::set_tooltip(s.tooltip, s.panel, s.expand, &tip);
}

/// A click on a strip button.
pub fn on_strip(app: &mut App, id: i32) {
    if id == IDC_STRIP_EXPAND {
        assistant::expand(app);
        return;
    }
    let Some(&(_, title, _, _, type_name, exts, image)) = STRIP.iter().find(|b| b.0 == id) else { return };
    let (Some(repo), Some(d)) = (app.repo.clone(), app.docs.active_doc()) else {
        app.flash("Open an item or a spec first.");
        return;
    };
    // Links go at the caret when the button took the focus straight from the editor (Source or Split).
    let at_caret = editor::focus_went_to() == app.docs.strip.buttons[STRIP.iter().position(|b| b.0 == id).unwrap_or(0)]
        && app.docs.page == Page::Text
        && app.view != ViewMode::Preview;
    let mut md = d.md.clone();
    let is_spec = d.is_spec;
    let single_file = !is_spec && d.summary.as_ref().is_some_and(|s| s.item_dir.is_none());
    let name = if is_spec { md.clone() } else { d.summary.as_ref().and_then(|s| s.id.clone()).unwrap_or_else(|| md.clone()) };
    if single_file {
        if !util::confirm(app.hwnd, "This item is a single Markdown file, so it has no folder for attachments. Convert it to an item folder (<ID>-<slug>/README.md) now?") {
            return;
        }
        if !save_active(app) {
            return;
        }
        match repo.convert_to_folder(md.clone()) {
            Ok(s) => {
                if let Some(i) = app.docs.active {
                    close(app, i);
                }
                open(app, &s.md_path);
                md = s.md_path;
            }
            Err(e) => {
                util::error(app.hwnd, &e.to_string());
                return;
            }
        }
    }
    let sub = if image { "images/" } else { "attachments/" };
    let folder = if is_spec { format!("spec-assets/{sub}") } else { sub.to_string() };
    let note = format!("Copied to {folder} in {name} so the assistant and coding agents can read them.");
    let files = util::pick_files_typed(app.hwnd, title, &note, type_name, exts);
    if files.is_empty() {
        return;
    }
    let mut refused = Vec::new();
    let mut ok = Vec::new();
    for f in files {
        let fname = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        match std::fs::metadata(&f) {
            Ok(m) if m.is_dir() => refused.push(format!("{fname} is a folder. Zip it first, then use Attach Zip.")),
            Ok(m) if m.len() > MAX_ATTACHMENT => refused.push(format!(
                "{fname} is {} MB; files over 50 MB aren't attached. Keep large files outside the repo and link to them.",
                m.len().div_ceil(1024 * 1024)
            )),
            Ok(_) => ok.push(f),
            Err(e) => refused.push(format!("{fname}: {e}")),
        }
    }
    if !ok.is_empty() && !save_active(app) {
        return;
    }
    let (mut image_links, mut file_links) = (Vec::new(), Vec::new());
    for f in &ok {
        match repo.add_attachment(md.clone(), f.to_string_lossy().to_string()) {
            Ok(a) if a.info.kind == planner_core::AttachmentKind::Image => image_links.push(a.markdown),
            Ok(a) => file_links.push(a.markdown),
            Err(e) => refused.push(e.to_string()),
        }
    }
    let added = image_links.len() + file_links.len();
    if added > 0 {
        // The front matter's list changed on disk: reload, then link the files.
        app.refresh();
        if app.docs.active.is_some() {
            let ed = app.docs.editor;
            if at_caret {
                let mut links = image_links.clone();
                links.extend(file_links.iter().cloned());
                editor::insert(ed, &links.join("\n"));
            } else {
                let text = editor::get_text(ed);
                let new = append_links(&text, &image_links, &file_links);
                editor::set_selection(ed, 0, -1);
                editor::replace_selection(ed, &new, true);
            }
            after_edit(app);
        }
        let noun = if image { "image" } else { "file" };
        app.flash(&format!("Attached {added} {noun}{} to {folder}.", if added == 1 { "" } else { "s" }));
    }
    if !refused.is_empty() {
        util::info(app.hwnd, &refused.join("\n\n"));
    }
}

/// Links files at the end of a document: images as their own paragraphs at the end, other files as list items
/// under `## Attachments` (at the end of that section, or a new section at the end).
pub fn append_links(text: &str, images: &[String], files: &[String]) -> String {
    let mut lines: Vec<String> = text.trim_end().lines().map(str::to_string).collect();
    if !files.is_empty() {
        let items: Vec<String> = files.iter().map(|f| format!("- {f}")).collect();
        match lines.iter().position(|l| l.trim().eq_ignore_ascii_case("## attachments")) {
            Some(h) => {
                let end = lines.iter().enumerate().skip(h + 1).find(|(_, l)| l.starts_with("# ") || l.starts_with("## ")).map(|(i, _)| i).unwrap_or(lines.len());
                // Insert after the section's last non-empty line.
                let mut at = end;
                while at > h + 1 && lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                let mut block = Vec::new();
                if at == h + 1 {
                    block.push(String::new());
                }
                block.extend(items);
                lines.splice(at..at, block);
            }
            None => {
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                lines.push("## Attachments".into());
                lines.push(String::new());
                lines.extend(items);
            }
        }
    }
    for i in images {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(i.clone());
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::{append_links, strip_tooltip, STRIP};
    use crate::ids::*;

    /// FEAT-royal-cougar-M8RU: six buttons in order, the Markdown types, Log narrowed, every type has a kind.
    #[test]
    fn strip_table_types() {
        let ids: Vec<i32> = STRIP.iter().map(|b| b.0).collect();
        assert_eq!(ids, [IDC_STRIP_IMAGE, IDC_STRIP_ZIP, IDC_STRIP_OFFICE, IDC_STRIP_PDF, IDC_STRIP_MARKDOWN, IDC_STRIP_LOG]);
        assert!(STRIP.iter().all(|b| (IDC_STRIP_IMAGE..=IDC_STRIP_EXPAND).contains(&b.0)), "a strip button is outside the click range");
        let md = STRIP.iter().find(|b| b.0 == IDC_STRIP_MARKDOWN).unwrap();
        assert_eq!((md.1, md.2), ("Attach Markdown", "AttachMarkdown"));
        assert_eq!(md.5, ["md", "markdown", "mdown", "html", "htm", "txt", "text"]);
        let log = STRIP.iter().find(|b| b.0 == IDC_STRIP_LOG).unwrap();
        for gone in ["md", "markdown", "mdown", "html", "htm"] {
            assert!(!log.5.contains(&gone), "Attach Log still offers .{gone}");
        }
        assert_eq!(log.5, ["log", "out", "err", "trace", "crash", "ips", "dmp", "stacktrace", "jsonl", "har", "txt", "text", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf"]);
        for b in STRIP {
            for ext in b.5 {
                assert_ne!(planner_core::attachment_kind(format!("f.{ext}")), planner_core::AttachmentKind::Other, "{}: .{ext} maps to other", b.1);
            }
        }
        let tip = strip_tooltip(md.1, md.5, md.6);
        assert_eq!(tip, "Attach Markdown: md, markdown, mdown, html, htm, txt, text. Copied to the item's attachments/ (a spec's spec-assets/attachments/) and linked from the text.");
    }

    #[test]
    fn links_go_to_the_end_and_under_attachments() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(append_links("# T\n\nText.\n", &s(&["![](images/a.png)"]), &[]), "# T\n\nText.\n\n![](images/a.png)\n");
        assert_eq!(append_links("# T\n", &[], &s(&["[r.pdf](attachments/r.pdf)"])), "# T\n\n## Attachments\n\n- [r.pdf](attachments/r.pdf)\n");
        let existing = "# T\n\n## Attachments\n\n- [a.log](attachments/a.log)\n\n## Log\n\nx\n";
        assert_eq!(
            append_links(existing, &[], &s(&["[b.zip](attachments/b.zip)"])),
            "# T\n\n## Attachments\n\n- [a.log](attachments/a.log)\n- [b.zip](attachments/b.zip)\n\n## Log\n\nx\n"
        );
        assert_eq!(append_links("# T\n\n## Attachments\n", &[], &s(&["[c](attachments/c)"])), "# T\n\n## Attachments\n\n- [c](attachments/c)\n");
    }
}
