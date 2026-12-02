// SPDX-License-Identifier: Apache-2.0
//! The review dialog (spec 6.7): every proposed file as a diff in WebView2, with per-hunk Accept / Reject and
//! Accept All / Reject All. New items show their whole file. Nothing is written until Apply.
//!
//! The dialog is a top-level window owned by (and disabling) the main window. Its state lives in its own
//! thread-local, so it never needs the app state; Apply and Discard report back with `UiEvent::ReviewDone`.
//! Without the WebView2 runtime, a plain-text diff takes the web view's place.

use crate::app::{push_event, UiEvent};
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use crate::webview::{self, Host, Slot};
use planner_core::ai::staging::{FileDecision, Review};
use std::cell::RefCell;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = windows::core::w!("PlannerExplorerReview");

const ID_LIST: i32 = 10;
const ID_ACCEPT: i32 = 11;
const ID_REJECT: i32 = 12;
const ID_ACCEPT_ALL: i32 = 13;
const ID_REJECT_ALL: i32 = 14;
const ID_APPLY: i32 = 15;
const ID_DISCARD: i32 = 16;
const ID_NOTE: i32 = 17;
const ID_FALLBACK: i32 = 18;

struct ReviewWin {
    hwnd: HWND,
    owner: HWND,
    list: HWND,
    buttons: Vec<HWND>,
    note: HWND,
    fallback: HWND,
    host: Option<Host>,
    review: Review,
    /// Accepted state per file, per hunk.
    accepted: Vec<Vec<bool>>,
    /// List rows: (file index, hunk index).
    rows: Vec<(usize, usize)>,
}

thread_local! {
    static REVIEW: RefCell<Option<ReviewWin>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut ReviewWin) -> R) -> Option<R> {
    REVIEW.with(|r| r.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub fn register_class(icon: HICON, small: HICON) {
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(proc),
        hInstance: util::hinstance(),
        hIcon: icon,
        hIconSm: small,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        lpszClassName: CLASS,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

/// Lets Tab move between the dialog's controls.
pub fn is_dialog_message(msg: &MSG) -> bool {
    let Some(h) = with(|w| w.hwnd) else { return false };
    unsafe { IsDialogMessageW(h, msg).as_bool() }
}

/// Opens the review for a finished run.
pub fn open(owner: HWND, review: Review) {
    if REVIEW.with(|r| r.borrow().is_some()) {
        // A review is already open: replace its content.
        close(None);
    }
    let px = theme::px;
    let title = util::wide("Review Proposed Changes");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            CLASS,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            px(1000),
            px(700),
            Some(owner),
            None,
            Some(util::hinstance()),
            None,
        )
        .unwrap_or_default()
    };
    if hwnd.0.is_null() {
        return;
    }
    util::set_accessible(hwnd, "Review Proposed Changes", "ReviewDialog");
    theme::apply_frame(hwnd, theme::is_dark());
    let list = util::create_child(WC_LISTVIEWW, "", WS_TABSTOP | WINDOW_STYLE(LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SINGLESEL), WINDOW_EX_STYLE(0), hwnd, ID_LIST);
    util::set_accessible(list, "Changes", "ReviewHunks");
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
    for (i, (name, w)) in [("File", 260), ("Change", 220), ("Decision", 90)].iter().enumerate() {
        let mut t = util::wide(name);
        let col = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: px(*w), pszText: PWSTR(t.as_mut_ptr()), ..Default::default() };
        send(list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
    }
    let specs = [
        (ID_ACCEPT, "Accept Hunk", "AcceptHunk"),
        (ID_REJECT, "Reject Hunk", "RejectHunk"),
        (ID_ACCEPT_ALL, "Accept All", "AcceptAll"),
        (ID_REJECT_ALL, "Reject All", "RejectAll"),
        (ID_APPLY, "Apply", "ApplyReview"),
        (ID_DISCARD, "Discard", "DiscardReview"),
    ];
    let buttons: Vec<HWND> = specs
        .iter()
        .map(|(id, text, auto)| {
            let b = util::button(hwnd, *id, text);
            util::set_accessible(b, text, auto);
            theme::style_control(b, Kind::Explorer);
            b
        })
        .collect();
    let note = util::label(hwnd, ID_NOTE, "");
    util::set_accessible(note, "Review note", "ReviewNote");
    let fallback = util::create_child(
        windows::core::w!("EDIT"),
        "",
        WS_VSCROLL | WS_HSCROLL | WS_BORDER | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_AUTOHSCROLL) as u32),
        WINDOW_EX_STYLE(0),
        hwnd,
        ID_FALLBACK,
    );
    util::set_accessible(fallback, "Diff", "ReviewDiffText");
    let font = theme::with(|t| t.font);
    for h in buttons.iter().chain([&list, &note]) {
        util::set_font(*h, font);
    }
    util::set_font(fallback, theme::with(|t| t.font_mono));
    let p = theme::palette();
    theme::style_control(list, Kind::Explorer);
    theme::style_control(HWND(send(list, LVM_GETHEADER, 0, 0) as *mut _), Kind::Header);
    send(list, LVM_SETBKCOLOR, 0, p.panel.0 as isize);
    send(list, LVM_SETTEXTBKCOLOR, 0, p.panel.0 as isize);
    send(list, LVM_SETTEXTCOLOR, 0, p.text.0 as isize);

    // Everything starts accepted except changes to files that changed on disk, which can't be accepted.
    let accepted: Vec<Vec<bool>> = review.files.iter().map(|f| vec![!f.changed_on_disk; f.hunks.len().max(1)]).collect();
    let mut rows = Vec::new();
    for (fi, f) in review.files.iter().enumerate() {
        if f.hunks.is_empty() {
            rows.push((fi, 0));
        }
        for hi in 0..f.hunks.len() {
            rows.push((fi, hi));
        }
    }
    let changed: Vec<String> = review.files.iter().filter(|f| f.changed_on_disk).map(|f| f.path.clone()).collect();
    let note_text = if changed.is_empty() {
        format!("{} file(s) with proposed changes. Accept or reject each change, then Apply. Only accepted changes are written.", review.files.len())
    } else {
        format!("Changed on disk since the run started, so their changes can't be accepted (run the request again instead): {}", changed.join(", "))
    };
    util::set_text(note, &note_text);
    REVIEW.with(|r| {
        *r.borrow_mut() = Some(ReviewWin { hwnd, owner, list, buttons, note, fallback, host: None, review, accepted, rows });
    });
    fill_list();
    unsafe {
        let _ = EnableWindow(owner, false);
        // Centre on the owner.
        let mut orc = RECT::default();
        let _ = GetWindowRect(owner, &mut orc);
        let (w, h) = (px(1000), px(700));
        let _ = SetWindowPos(hwnd, None, orc.left + (orc.right - orc.left - w) / 2, orc.top + (orc.bottom - orc.top - h) / 2, w, h, SWP_NOZORDER);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    layout();
    let has_web = webview::state() == webview::EnvState::Ready && webview::create_controller(Slot::Review, hwnd);
    if !has_web {
        show_fallback();
    }
    select_row(0);
}

/// The diff web view is ready.
pub fn on_host(host: Option<Host>) {
    let Some(host) = host else {
        show_fallback();
        return;
    };
    let html = with(|w| diff_html(w));
    with(|w| {
        host.set_background(theme::is_dark());
        if let Some(html) = &html {
            host.navigate_to_string(html);
        }
        host.set_visible(true);
        util::show(w.fallback, false);
        w.host = Some(host);
    });
    layout();
}

/// A Accept/Reject click inside the diff.
pub fn on_message(json: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return };
    if v.get("type").and_then(|t| t.as_str()) != Some("hunk") {
        return;
    }
    let (Some(f), Some(h), Some(a)) = (v.get("file").and_then(|x| x.as_u64()), v.get("hunk").and_then(|x| x.as_u64()), v.get("accept").and_then(|x| x.as_bool())) else { return };
    set_decision(f as usize, h as usize, a);
}

fn set_decision(file: usize, hunk: usize, accept: bool) {
    with(|w| {
        // Hunks of a file that changed on disk can't be accepted.
        if accept && w.review.files.get(file).is_some_and(|f| f.changed_on_disk) {
            return;
        }
        if let Some(v) = w.accepted.get_mut(file).and_then(|f| f.get_mut(hunk)) {
            *v = accept;
        }
        if let Some(h) = &w.host {
            h.execute(&format!("setState({file},{hunk},{accept});"));
        }
    });
    fill_list();
}

/// Accept All / Reject All: every flag in one go, one list refresh and one script, so a large review stays
/// fast and the selection and scroll position are kept. Accept All skips files that changed on disk.
fn set_all(accept: bool) {
    with(|w| {
        for (f, flags) in w.review.files.iter().zip(w.accepted.iter_mut()) {
            flags.iter_mut().for_each(|v| *v = accept && !f.changed_on_disk);
        }
        if let Some(h) = &w.host {
            h.execute(&format!("setAll({accept});"));
        }
    });
    fill_list();
}

fn fill_list() {
    with(|w| {
        let keep = send(w.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        send(w.list, WM_SETREDRAW, 0, 0);
        send(w.list, LVM_DELETEALLITEMS, 0, 0);
        for (i, (fi, hi)) in w.rows.iter().enumerate() {
            let f = &w.review.files[*fi];
            let mut path = util::wide(&f.path);
            let item = LVITEMW { mask: LVIF_TEXT, iItem: i as i32, pszText: PWSTR(path.as_mut_ptr()), ..Default::default() };
            send(w.list, LVM_INSERTITEMW, 0, &item as *const _ as isize);
            let change = if f.is_new {
                "New file".to_string()
            } else {
                f.hunks.get(*hi).map(|h| format!("Change {}: {}", hi + 1, h.header)).unwrap_or_default()
            };
            let decision = if f.changed_on_disk { "Conflict" } else if w.accepted[*fi][*hi] { "Accept" } else { "Reject" };
            for (c, t) in [change, decision.to_string()].iter().enumerate() {
                let mut tw = util::wide(t);
                let it = LVITEMW { iSubItem: c as i32 + 1, pszText: PWSTR(tw.as_mut_ptr()), ..Default::default() };
                send(w.list, LVM_SETITEMTEXTW, i, &it as *const _ as isize);
            }
        }
        if keep >= 0 {
            let it = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
            send(w.list, LVM_SETITEMSTATE, keep as usize, &it as *const _ as isize);
        }
        send(w.list, WM_SETREDRAW, 1, 0);
    });
}

fn select_row(i: usize) {
    with(|w| {
        let it = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
        send(w.list, LVM_SETITEMSTATE, i, &it as *const _ as isize);
    });
}

fn selected_row() -> Option<(usize, usize)> {
    with(|w| {
        let i = send(w.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        (i >= 0).then(|| w.rows.get(i as usize).copied()).flatten()
    })
    .flatten()
}

fn show_fallback() {
    with(|w| {
        let mut text = String::new();
        for f in &w.review.files {
            text.push_str(&format!("=== {}{}\r\n", f.path, if f.is_new { " (new file)" } else { "" }));
            if f.is_new {
                for l in f.proposed.lines() {
                    text.push_str(&format!("+{l}\r\n"));
                }
            }
            for (i, h) in f.hunks.iter().enumerate() {
                if f.is_new {
                    break;
                }
                text.push_str(&format!("--- Change {}: {}\r\n", i + 1, h.header));
                for l in &h.lines {
                    text.push_str(&format!("{}{}\r\n", l.tag, l.text));
                }
            }
            text.push_str("\r\n");
        }
        util::set_text(w.fallback, &text);
        util::show(w.fallback, true);
    });
    layout();
}

fn layout() {
    with(|w| {
        let r = util::client_rect(w.hwnd);
        let px = theme::px;
        let m = px(10);
        util::move_window(w.note, m, m, r.right - m * 2, px(36));
        let top = m + px(40);
        let bottom = r.bottom - px(48);
        let list_w = px(420).min(r.right / 2);
        util::move_window(w.list, m, top, list_w, bottom - top);
        let diff = RECT { left: m + list_w + px(8), top, right: r.right - m, bottom };
        util::move_window(w.fallback, diff.left, diff.top, diff.right - diff.left, diff.bottom - diff.top);
        if let Some(h) = &w.host {
            h.set_bounds(diff);
        }
        let mut x = m;
        for (i, b) in w.buttons.iter().enumerate() {
            let bw = if i >= 4 { px(90) } else { px(104) };
            if i == 4 {
                x = r.right - m - px(90) * 2 - px(8);
            }
            util::move_window(*b, x, r.bottom - px(40), bw, px(30));
            x += bw + px(8);
        }
    });
}

fn decisions() -> Vec<FileDecision> {
    with(|w| {
        w.review
            .files
            .iter()
            .enumerate()
            .map(|(fi, f)| FileDecision {
                path: f.path.clone(),
                accepted_hunks: if f.hunks.is_empty() {
                    if w.accepted[fi][0] { vec![0] } else { vec![] }
                } else {
                    f.hunks.iter().enumerate().filter(|(hi, _)| w.accepted[fi][*hi]).map(|(_, h)| h.index).collect()
                },
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Closes the dialog and reports the result.
fn close(result: Option<Vec<FileDecision>>) {
    let Some(state) = REVIEW.with(|r| r.borrow_mut().take()) else { return };
    if let Some(h) = &state.host {
        h.close();
    }
    unsafe {
        let _ = EnableWindow(state.owner, true);
        let _ = DestroyWindow(state.hwnd);
        let _ = SetForegroundWindow(state.owner);
    }
    push_event(UiEvent::ReviewDone(result));
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The diff page: one block per file, one card per hunk with Accept / Reject buttons.
fn diff_html(w: &ReviewWin) -> String {
    let dark = theme::is_dark();
    let (bg, fg, sub, border, add, del, card) = if dark {
        ("#1e1e1e", "#e6e6e6", "#a0a0a0", "#3a3a3a", "#12361f", "#4b1818", "#252526")
    } else {
        ("#ffffff", "#1b1b1b", "#666666", "#e0e0e0", "#e6ffec", "#ffebe9", "#fafafa")
    };
    let mut body = String::new();
    for (fi, f) in w.review.files.iter().enumerate() {
        body.push_str(&format!(
            "<h2>{}{}{}</h2>",
            esc(&f.path),
            if f.is_new { " <span class=\"badge\">new file</span>" } else { "" },
            if f.changed_on_disk { " <span class=\"badge warn\">changed on disk</span>" } else { "" }
        ));
        if f.is_new || f.hunks.is_empty() {
            body.push_str(&format!(
                "<div class=\"hunk{}{}\" id=\"h{fi}_0\" data-file=\"{fi}\" data-hunk=\"0\"><div class=\"hh\"><span>Whole file</span>{}</div><pre>",
                if w.accepted[fi][0] { "" } else { " rejected" },
                if f.changed_on_disk { " conflict" } else { "" },
                buttons(w.accepted[fi][0], f.changed_on_disk)
            ));
            for l in f.proposed.lines() {
                body.push_str(&format!("<span class=\"add\">+{}</span>\n", esc(l)));
            }
            body.push_str("</pre></div>");
            continue;
        }
        for (hi, h) in f.hunks.iter().enumerate() {
            body.push_str(&format!(
                "<div class=\"hunk{}{}\" id=\"h{fi}_{hi}\" data-file=\"{fi}\" data-hunk=\"{hi}\"><div class=\"hh\"><span>Change {} · {}</span>{}</div><pre>",
                if w.accepted[fi][hi] { "" } else { " rejected" },
                if f.changed_on_disk { " conflict" } else { "" },
                hi + 1,
                esc(&h.header),
                buttons(w.accepted[fi][hi], f.changed_on_disk)
            ));
            for l in &h.lines {
                let class = match l.tag.as_str() {
                    "+" => "add",
                    "-" => "del",
                    _ => "ctx",
                };
                body.push_str(&format!("<span class=\"{class}\">{}{}</span>\n", esc(&l.tag), esc(&l.text)));
            }
            body.push_str("</pre></div>");
        }
    }
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><style>
body {{ background:{bg}; color:{fg}; font: 13px "Segoe UI Variable Text","Segoe UI",sans-serif; margin: 12px; }}
h2 {{ font-size: 14px; margin: 18px 0 8px; }}
.badge {{ font-size: 11px; font-weight: 600; padding: 1px 6px; border-radius: 8px; background: {border}; color: {sub}; }}
.badge.warn {{ background: #f2994a; color: #000; }}
.hunk {{ border: 1px solid {border}; border-radius: 6px; margin: 0 0 12px; background: {card}; overflow: hidden; }}
.hunk.rejected {{ opacity: .5; }}
.hunk.rejected pre {{ text-decoration: line-through; }}
.hh {{ display: flex; justify-content: space-between; align-items: center; padding: 6px 10px; border-bottom: 1px solid {border}; color: {sub}; font-family: Consolas, monospace; font-size: 12px; }}
pre {{ margin: 0; padding: 6px 0; font: 12px "Cascadia Mono", Consolas, monospace; white-space: pre-wrap; }}
pre span {{ display: block; padding: 0 10px; }}
.add {{ background: {add}; }} .del {{ background: {del}; }} .ctx {{ color: {sub}; }}
button {{ font: inherit; font-family: "Segoe UI", sans-serif; font-size: 12px; margin-left: 6px; padding: 3px 10px; border-radius: 4px; border: 1px solid {border}; background: {bg}; color: {fg}; cursor: pointer; }}
button.on {{ border-color: #1c8c8c; background: #1c8c8c; color: #fff; }}
button:disabled {{ opacity: .4; cursor: default; }}
</style></head><body>{body}
<script>
function setState(f, h, accepted) {{
  const el = document.getElementById('h' + f + '_' + h); if (!el) return;
  el.classList.toggle('rejected', !accepted);
  el.querySelector('[data-act=accept]').classList.toggle('on', accepted);
  el.querySelector('[data-act=reject]').classList.toggle('on', !accepted);
}}
function setAll(accepted) {{
  document.querySelectorAll('.hunk').forEach(el => setState(+el.dataset.file, +el.dataset.hunk, accepted && !el.classList.contains('conflict')));
}}
function show(f, h) {{ const el = document.getElementById('h' + f + '_' + h); if (el) el.scrollIntoView({{block: 'center'}}); }}
document.addEventListener('click', e => {{
  const b = e.target.closest('button[data-act]'); if (!b || b.disabled) return;
  const card = b.closest('.hunk');
  window.chrome.webview.postMessage({{ type: 'hunk', file: +card.dataset.file, hunk: +card.dataset.hunk, accept: b.dataset.act === 'accept' }});
}});
</script></body></html>"#
    )
}

fn buttons(accepted: bool, conflict: bool) -> String {
    format!(
        "<span><button data-act=\"accept\" class=\"{}\"{}>Accept</button><button data-act=\"reject\" class=\"{}\">Reject</button></span>",
        if accepted { "on" } else { "" },
        if conflict { " disabled title=\"This file changed on disk during the run. Run the request again.\"" } else { "" },
        if accepted { "" } else { "on" }
    )
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            layout();
            return LRESULT(0);
        }
        WM_GETMINMAXINFO => {
            let mm = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
            mm.ptMinTrackSize = windows::Win32::Foundation::POINT { x: theme::px(700), y: theme::px(420) };
            return LRESULT(0);
        }
        WM_ERASEBKGND => {
            let r = util::client_rect(h);
            theme::fill(HDC(w.0 as *mut _), &r, theme::palette().window);
            return LRESULT(1);
        }
        m if theme::is_ctl_color(m) => return theme::ctl_color(m, w, Surface::Window),
        WM_COMMAND => {
            let id = util::loword(w.0) as i32;
            match id {
                ID_ACCEPT | ID_REJECT => {
                    if let Some((f, hk)) = selected_row() {
                        set_decision(f, hk, id == ID_ACCEPT);
                    }
                }
                ID_ACCEPT_ALL | ID_REJECT_ALL => set_all(id == ID_ACCEPT_ALL),
                ID_APPLY => close(Some(decisions())),
                ID_DISCARD if util::confirm(h, "Discard all proposed changes? Nothing will be written.") => close(None),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_NOTIFY => {
            let nm = unsafe { &*(l.0 as *const NMHDR) };
            if nm.idFrom as i32 == ID_LIST && nm.code == LVN_ITEMCHANGED {
                if let Some((f, hk)) = selected_row() {
                    with(|s| {
                        if let Some(host) = &s.host {
                            host.execute(&format!("show({f},{hk});"));
                        }
                    });
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            if util::confirm(h, "Close the review and discard the proposed changes?") {
                close(None);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(h, msg, w, l) }
}
