// SPDX-License-Identifier: Apache-2.0
//! The assistant panel (spec 6 and 9), built from native controls on top of the core's `Assistant`.
//!
//! - Header: the model label (`Auto · anthropic/claude-sonnet-… · $X / M tokens (blended)`) with a tooltip that
//!   explains the auto rule, the web access toggle and the conversation's running cost, and New Chat.
//! - The transcript (a read-only RichEdit): your messages, streamed text, compact tool lines, notices, errors.
//! - Clarifying questions (`ask_user`) as group boxes with radio buttons and an "Other" field.
//! - On errors: Retry, and links for 401 (Settings) and 402 (OpenRouter credits).
//! - The composer: a splitter that sets the message box's height (remembered app-wide), the "Custom instructions"
//!   caption, the full-width message box, and a button row under it with Send (Stop while a run is in progress).
//!   Files reach the assistant only as item attachments (the strip under the editor), never per conversation.
//!
//! The quick actions (Complete with AI, Check Progress, Check Folder) live above the item list (`items.rs`); Expand
//! Spec lives in the strip under the editor (`docs.rs`) and the Item menu.
//!
//! Changing the model in Settings switches the open conversation (`model_setting_changed`); the header follows
//! the engine's `ModelCleared` / `ModelSelected` events.
//!
//! Events arrive on the core's channel; a 60 ms timer drains it on the UI thread.

use crate::app::{create_hsplitter, create_panel, App, COMPOSER_RANGE_MAX, COMPOSER_RANGE_MIN, COMPOSER_VALUE};
use crate::icons::{self, Icon};
use crate::ids::*;
use crate::prefs::COMPOSER_MIN;
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use crate::{docs, review, sidebar};
use planner_core::ai::provider::{AiErrorInfo, AiErrorKind};
use planner_core::ai::tools::AskQuestion;
use planner_core::ai::{Assistant, AssistantEvent};
use planner_core::settings;
use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedReceiver;
use windows::core::PWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::RichEdit::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_RETURN, VK_SHIFT};
use windows::Win32::Graphics::Gdi::{GetDC, GetTextMetricsW, ReleaseDC, SelectObject, SetBkMode, SetTextColor, DrawTextW, DT_NOPREFIX, DT_WORDBREAK, HFONT, HGDIOBJ, TEXTMETRICW, TRANSPARENT};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

/// One clarifying question on screen.
struct Card {
    group: HWND,
    text: HWND,
    radios: Vec<HWND>,
    options: Vec<String>,
    other_radio: HWND,
    other_edit: HWND,
}

struct Questions {
    request_id: u64,
    cards: Vec<Card>,
}

pub struct Panel {
    pub panel: HWND,
    title: HWND,
    new_chat: HWND,
    model: HWND,
    web: HWND,
    cost: HWND,
    transcript: HWND,
    nokey_text: HWND,
    nokey_link: HWND,
    nokey_edit: HWND,
    nokey_save: HWND,
    err_retry: HWND,
    err_link: HWND,
    pub input: HWND,
    send: HWND,
    stop: HWND,
    caption: HWND,
    pub splitter: HWND,
    submit: HWND,
    tooltip: HWND,
    pub engine: Option<Arc<Assistant>>,
    rx: Option<UnboundedReceiver<AssistantEvent>>,
    pub running: bool,
    error: Option<AiErrorInfo>,
    questions: Option<Questions>,
    /// The role of the last transcript entry, so streamed text continues it.
    last_role: String,
    has_key: bool,
}

pub fn create(main: HWND) -> Panel {
    let panel = create_panel(main, IDC_ASSIST_PANEL, Surface::Panel, "Assistant panel");
    let title = util::label(panel, IDC_ASSIST_TITLE, "Assistant");
    util::set_accessible(title, "Assistant heading", "AssistantTitle");
    let new_chat = util::button(panel, IDC_ASSIST_NEW, "New Chat");
    util::set_accessible(new_chat, "New Chat", "NewChat");
    let model = util::label(panel, IDC_ASSIST_MODEL, "");
    util::set_automation_id(model, "ModelHeader");
    let web = util::create_child(windows::core::w!("BUTTON"), "Web on", WS_TABSTOP | WINDOW_STYLE((BS_AUTOCHECKBOX | BS_PUSHLIKE) as u32), WINDOW_EX_STYLE(0), panel, IDC_ASSIST_WEB);
    util::set_accessible(web, "Web access", "WebToggle");
    let cost = util::label(panel, IDC_ASSIST_COST, "Cost: $0.0000");
    util::set_automation_id(cost, "Cost");
    let transcript = util::create_child(
        MSFTEDIT_CLASS,
        "",
        WS_VSCROLL | WS_TABSTOP | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32),
        WINDOW_EX_STYLE(0),
        panel,
        IDC_ASSIST_TRANSCRIPT,
    );
    util::set_accessible(transcript, "Assistant transcript", "Transcript");
    send(transcript, EM_EXLIMITTEXT, 0, 16 * 1024 * 1024);
    send(transcript, EM_SETTARGETDEVICE, 0, 0);
    send(transcript, EM_AUTOURLDETECT, 1, 0);
    let nokey_text = util::label(
        panel,
        IDC_ASSIST_NOKEY_TEXT,
        "The assistant uses your own OpenRouter API key. Paste it below; it is stored in Windows Credential Manager and never written to the repo. Everything except the assistant works without a key.",
    );
    util::set_accessible(nokey_text, "No API key", "NoKeyText");
    let nokey_link = util::create_child(WC_LINK, "Get a key at <a href=\"https://openrouter.ai/keys\">openrouter.ai/keys</a>", WINDOW_STYLE(0), WINDOW_EX_STYLE(0), panel, IDC_ASSIST_NOKEY_LINK);
    util::set_accessible(nokey_link, "Get a key at openrouter.ai/keys", "NoKeyLink");
    let nokey_edit = util::create_child(windows::core::w!("EDIT"), "", WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_AUTOHSCROLL | ES_PASSWORD) as u32), WINDOW_EX_STYLE(0), panel, IDC_ASSIST_NOKEY_EDIT);
    util::set_accessible(nokey_edit, "OpenRouter API key", "NoKeyEdit");
    let nokey_save = util::button(panel, IDC_ASSIST_NOKEY_SAVE, "Save Key");
    util::set_accessible(nokey_save, "Save Key", "NoKeySave");
    let err_retry = util::button(panel, IDC_ASSIST_RETRY, "Retry");
    util::set_accessible(err_retry, "Retry", "Retry");
    let err_link = util::create_child(WC_LINK, "", WINDOW_STYLE(0), WINDOW_EX_STYLE(0), panel, IDC_ASSIST_ERRLINK);
    util::set_accessible(err_link, "Error help", "ErrorLink");
    let splitter = create_hsplitter(panel, IDC_SPLIT_COMPOSER);
    let caption = util::label(panel, IDC_ASSIST_CAPTION, "Custom instructions");
    util::set_accessible(caption, "Custom instructions", "ComposerCaption");
    // No permanent WS_VSCROLL: the scroll bar is shown only while the text overflows (`update_input_scroll`).
    let input = util::create_child(
        windows::core::w!("EDIT"),
        "",
        WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
        WINDOW_EX_STYLE(0),
        panel,
        IDC_ASSIST_INPUT,
    );
    util::set_accessible(input, "Message", "AssistantInput");
    // No 30,000-character cap: a very long paste scrolls inside the box.
    send(input, EM_SETLIMITTEXT, 0, 0);
    unsafe {
        let _ = SetWindowSubclass(input, Some(input_subclass), 0xA551, 0);
    }
    let send_b = util::button(panel, IDC_ASSIST_SEND, "Send");
    util::set_accessible(send_b, "Send", "Send");
    let stop = util::button(panel, IDC_ASSIST_STOP, "Stop");
    util::set_accessible(stop, "Stop", "Stop");
    let submit = util::button(panel, IDC_ASSIST_SUBMIT, "Submit Answers");
    util::set_accessible(submit, "Submit Answers", "SubmitAnswers");
    let tooltip = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            windows::core::PCWSTR::null(),
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(panel),
            None,
            Some(util::hinstance()),
            None,
        )
        .unwrap_or_default()
    };
    send(tooltip, TTM_SETMAXTIPWIDTH, 0, theme::px(420) as isize);
    send(tooltip, TTM_SETDELAYTIME, TTDT_AUTOPOP as usize, 30_000);
    let mut text = util::wide(&planner_core::ai::auto_model_explanation());
    let ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd: panel,
        uId: model.0 as usize,
        lpszText: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    };
    send(tooltip, TTM_ADDTOOLW, 0, &ti as *const _ as isize);
    util::set_tooltip(tooltip, panel, send_b, SEND_TIP);
    util::set_tooltip(tooltip, panel, splitter, "Drag to resize the message box. Double-click for the default height.");
    for h in [err_retry, err_link, stop, submit] {
        util::show(h, false);
    }
    Panel {
        panel,
        title,
        new_chat,
        model,
        web,
        cost,
        transcript,
        nokey_text,
        nokey_link,
        nokey_edit,
        nokey_save,
        err_retry,
        err_link,
        input,
        send: send_b,
        stop,
        caption,
        splitter,
        submit,
        tooltip,
        engine: None,
        rx: None,
        running: false,
        error: None,
        questions: None,
        last_role: String::new(),
        has_key: false,
    }
}

const SEND_TIP: &str = "Send (Ctrl+Enter). Return also sends; Shift+Return or Alt+Return starts a new line.";
const PLACEHOLDER: &str = "Type your own instruction for the assistant, or use Expand Spec below the editor…";

thread_local! {
    /// A run is in progress: Return in the message box neither sends nor inserts anything.
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

fn key_down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

/// The message box's keys (FEAT-sunny-swan-RE5T): Return sends; Shift+Return and Alt+Return insert a newline;
/// Ctrl+Return sends too (the message loop keeps Return in the message box away from the accelerator table, so it
/// arrives here). While a run is in progress, Return does nothing. Also paints the placeholder while the box is
/// empty (multi-line edits have no cue banner).
unsafe extern "system" fn input_subclass(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _id: usize, _d: usize) -> LRESULT {
    let shift = key_down(VK_SHIFT.0);
    match msg {
        WM_KEYDOWN if w.0 == VK_RETURN.0 as usize && !shift => {
            if !RUNNING.with(|r| r.get()) {
                util::post(crate::app::main_hwnd(), WM_COMMAND, IDC_ASSIST_SEND as usize, 0);
            }
            return LRESULT(0);
        }
        // The Return character of a plain or Ctrl+Return (Ctrl gives a line feed) is not inserted.
        WM_CHAR if (w.0 == '\r' as usize && !shift) || w.0 == '\n' as usize => return LRESULT(0),
        // Alt+Return: a newline.
        WM_SYSKEYDOWN if w.0 == VK_RETURN.0 as usize => {
            let nl = util::wide("\r\n");
            send(h, EM_REPLACESEL, 1, nl.as_ptr() as isize);
            return LRESULT(0);
        }
        WM_SYSCHAR if w.0 == '\r' as usize => return LRESULT(0),
        // Multi-line edits send no EN_CHANGE for WM_SETTEXT (clearing after Send, UI Automation's SetValue).
        WM_SETTEXT => {
            let r = unsafe { DefSubclassProc(h, msg, w, l) };
            update_input_scroll(h);
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(h), None, true);
            }
            return r;
        }
        WM_PAINT => {
            let r = unsafe { DefSubclassProc(h, msg, w, l) };
            if send(h, WM_GETTEXTLENGTH, 0, 0) == 0 {
                paint_placeholder(h);
            }
            return r;
        }
        _ => {}
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}

fn paint_placeholder(h: HWND) {
    unsafe {
        let dc = GetDC(Some(h));
        let font = HFONT(send(h, WM_GETFONT, 0, 0) as *mut _);
        let old = SelectObject(dc, HGDIOBJ(font.0));
        SetTextColor(dc, theme::palette().subtle);
        SetBkMode(dc, TRANSPARENT);
        let mut rc = windows::Win32::Foundation::RECT::default();
        send(h, EM_GETRECT, 0, &mut rc as *mut _ as isize);
        let mut text: Vec<u16> = PLACEHOLDER.encode_utf16().collect();
        DrawTextW(dc, &mut text, &mut rc, DT_WORDBREAK | DT_NOPREFIX);
        SelectObject(dc, old);
        ReleaseDC(Some(h), dc);
    }
}

/// Shows the message box's vertical scroll bar only while its text doesn't fit (FEAT-smart-lotus-Z5FD).
fn update_input_scroll(input: HWND) {
    let lines = send(input, EM_GETLINECOUNT, 0, 0).max(1) as i32;
    let line_h = unsafe {
        let dc = GetDC(Some(input));
        let font = HFONT(send(input, WM_GETFONT, 0, 0) as *mut _);
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut tm);
        SelectObject(dc, old);
        ReleaseDC(Some(input), dc);
        tm.tmHeight.max(1)
    };
    let mut rc = windows::Win32::Foundation::RECT::default();
    send(input, EM_GETRECT, 0, &mut rc as *mut _ as isize);
    let visible = ((rc.bottom - rc.top) / line_h).max(1);
    let overflow = lines > visible;
    let has = unsafe { GetWindowLongW(input, GWL_STYLE) } as u32 & WS_VSCROLL.0 != 0;
    if overflow != has {
        unsafe {
            let _ = ShowScrollBar(input, SB_VERT, overflow);
        }
    }
}

/// The message box's text changed.
pub fn input_changed(app: &mut App) {
    let input = app.assistant.input;
    update_input_scroll(input);
    // The placeholder appears or disappears.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(input), None, true);
    }
}

pub fn apply_theme(app: &mut App) {
    let a = &app.assistant;
    for b in [a.new_chat, a.nokey_save, a.err_retry, a.send, a.stop, a.submit, a.web] {
        theme::style_control(b, Kind::Explorer);
    }
    theme::style_control(a.nokey_edit, Kind::Cfd);
    // DarkMode_Explorer gives the multi-line message box a dark scroll bar.
    theme::style_control(a.input, Kind::Explorer);
    theme::style_control(a.transcript, Kind::Explorer);
    util::set_font(a.title, theme::with(|t| t.font_bold));
    util::set_font(a.model, theme::with(|t| t.font_small));
    util::set_font(a.caption, theme::with(|t| t.font_small));
    for (b, icon) in [(a.send, Icon::Send), (a.stop, Icon::Stop), (a.new_chat, Icon::Add), (a.err_retry, Icon::Refresh), (a.nokey_save, Icon::Save)] {
        util::set_button_bitmap(b, icons::button_bitmap(icon));
    }
    let p = theme::palette();
    send(a.transcript, EM_SETBKGNDCOLOR, 0, p.editor.0 as isize);
    let mut cf = char_format(p.text, false, false);
    send(a.transcript, EM_SETCHARFORMAT, SCF_DEFAULT as usize, &mut cf as *mut _ as isize);
    if let Some(q) = &a.questions {
        for c in &q.cards {
            for r in c.radios.iter().chain([&c.other_radio, &c.group]) {
                theme::style_control(*r, Kind::CheckLike);
            }
            theme::style_control(c.other_edit, Kind::Cfd);
        }
    }
    update_input_scroll(a.input);
    refresh_key_state(app);
}

// Composer geometry (DIP).
const ROW_H: i32 = 30;
const ROW_GAP: i32 = 6;
const CAPTION_H: i32 = 18;
const SPLIT_H: i32 = 6;
/// The transcript never gets smaller than this while the message box grows.
const TRANSCRIPT_MIN: i32 = 120;

fn to_dip(v: i32) -> i32 {
    let dpi = theme::with(|t| t.dpi) as i32;
    (v as i64 * 96 / dpi.max(1) as i64) as i32
}

/// The bottom edge of the message box in panel pixels.
fn input_bottom(app: &App) -> i32 {
    let r = util::client_rect(app.assistant.panel);
    r.bottom - theme::px(10) - theme::px(ROW_H) - theme::px(ROW_GAP)
}

/// The message box height (DIP) for a splitter dragged to `pos` (its top, in panel coordinates).
pub fn height_for_splitter(app: &App, pos: i32) -> i32 {
    let input_top = pos + theme::px(SPLIT_H) + theme::px(CAPTION_H) + theme::px(2);
    to_dip(input_bottom(app) - input_top)
}

/// Sets the message box height (DIP) within its limits and lays out again; saves the preferences with `save`.
pub fn set_composer_height(app: &mut App, dip: i32, save: bool) {
    let max = COMPOSER_RANGE_MAX.load(Ordering::Relaxed).max(COMPOSER_MIN);
    app.prefs.composer_height = dip.clamp(COMPOSER_MIN, max);
    if app.prefs.assistant_visible {
        layout(app);
    }
    if save {
        app.prefs.save();
    }
}

pub fn layout(app: &mut App) {
    let a = &app.assistant;
    let r = util::client_rect(a.panel);
    let px = theme::px;
    let (w, h) = (r.right, r.bottom);
    let m = px(10);
    let mut y = px(8);
    util::move_window(a.title, m, y + px(5), w - px(120), px(20));
    util::move_window(a.new_chat, w - m - px(104), y, px(104), px(28));
    y += px(34);
    util::move_window(a.web, w - m - px(84), y, px(84), px(28));
    util::move_window(a.model, m, y, w - m * 2 - px(92), px(34));
    y += px(38);
    util::move_window(a.cost, m, y, w - m * 2, px(18));
    y += px(24);
    let show_nokey = !a.has_key;
    for c in [a.nokey_text, a.nokey_link, a.nokey_edit, a.nokey_save] {
        util::show(c, show_nokey);
    }
    if show_nokey {
        util::move_window(a.nokey_text, m, y, w - m * 2, px(70));
        y += px(72);
        util::move_window(a.nokey_link, m, y, w - m * 2, px(20));
        y += px(24);
        util::move_window(a.nokey_edit, m, y, w - m * 2 - px(104), px(26));
        util::move_window(a.nokey_save, w - m - px(96), y - px(1), px(96), px(28));
        y += px(34);
    }
    // Without a key there is no composer (and the saved height is left alone).
    let composer = a.has_key;
    for c in [a.input, a.send, a.caption, a.splitter] {
        util::show(c, composer);
    }
    util::show(a.stop, composer && a.running);
    util::show(a.send, composer && !a.running);
    let mut bottom = h - m;
    // Question cards and the error row sit above the composer; measure them first.
    let card_heights: Vec<i32> = a.questions.as_ref().map(|q| q.cards.iter().map(|c| px(30) + px(36) + (c.radios.len() as i32 + 1) * px(26) + px(10)).collect()).unwrap_or_default();
    let cards_total = if a.questions.is_some() { card_heights.iter().sum::<i32>() + px(40) } else { 0 };
    let show_err = a.error.is_some();
    let err_h = if show_err { px(36) } else { 0 };
    if composer {
        // The button row: Send on the right; Stop takes its place during a run.
        let row_top = h - m - px(ROW_H);
        let bw = px(96);
        util::move_window(a.send, w - m - bw, row_top, bw, px(ROW_H));
        util::move_window(a.stop, w - m - bw, row_top, bw, px(ROW_H));
        let in_bottom = row_top - px(ROW_GAP);
        let above = px(SPLIT_H) + px(CAPTION_H) + px(2);
        // The largest message box that leaves the transcript its minimum, after the cards and the error row. If
        // the panel is too small the box shrinks for the moment (down to its minimum); the saved height stays.
        // The transcript ends 2 px above the splitter.
        let max_px = (in_bottom - above - px(2) - cards_total - err_h - y - px(TRANSCRIPT_MIN)).max(px(COMPOSER_MIN));
        let input_h = px(app.prefs.composer_height).clamp(px(COMPOSER_MIN), max_px);
        COMPOSER_RANGE_MIN.store(COMPOSER_MIN, Ordering::Relaxed);
        COMPOSER_RANGE_MAX.store(to_dip(max_px), Ordering::Relaxed);
        COMPOSER_VALUE.store(to_dip(input_h), Ordering::Relaxed);
        let input_top = in_bottom - input_h;
        util::move_window(a.input, m, input_top, w - m * 2, input_h);
        let cap_top = input_top - px(2) - px(CAPTION_H);
        util::move_window(a.caption, m, cap_top, w - m * 2, px(CAPTION_H));
        let split_top = cap_top - px(SPLIT_H);
        util::move_window(a.splitter, 0, split_top, w, px(SPLIT_H));
        bottom = split_top - px(2);
        update_input_scroll(a.input);
    }
    if let Some(q) = &a.questions {
        // Cards are laid out top to bottom, ending above the composer.
        let mut cy = (bottom - cards_total).max(y + px(60));
        for (c, ch) in q.cards.iter().zip(card_heights) {
            util::move_window(c.group, m, cy, w - m * 2, ch - px(6));
            util::move_window(c.text, m + px(10), cy + px(20), w - m * 2 - px(20), px(36));
            let mut ry = cy + px(58);
            for rb in &c.radios {
                util::move_window(*rb, m + px(12), ry, w - m * 2 - px(24), px(24));
                ry += px(26);
            }
            util::move_window(c.other_radio, m + px(12), ry, px(70), px(24));
            util::move_window(c.other_edit, m + px(86), ry, w - m * 2 - px(98), px(24));
            cy += ch;
        }
        util::show(a.submit, true);
        util::move_window(a.submit, w - m - px(130), cy, px(130), px(30));
        bottom = (bottom - cards_total).max(y + px(60));
    } else {
        util::show(a.submit, false);
    }
    util::show(a.err_link, show_err);
    util::show(a.err_retry, show_err && a.error.as_ref().is_some_and(|e| e.retryable));
    if show_err {
        util::move_window(a.err_retry, w - m - px(84), bottom - px(30), px(84), px(28));
        util::move_window(a.err_link, m, bottom - px(26), w - m * 2 - px(92), px(22));
        bottom -= err_h;
    }
    util::move_window(a.transcript, m, y, w - m * 2, (bottom - y).max(px(40)));
    let pad = theme::px(6);
    let tr = util::client_rect(a.transcript);
    let rc = windows::Win32::Foundation::RECT { left: pad, top: pad, right: tr.right - pad, bottom: tr.bottom - pad };
    send(a.transcript, EM_SETRECT, 0, &rc as *const _ as isize);
}

fn char_format(color: COLORREF, bold: bool, italic: bool) -> CHARFORMAT2W {
    let mut cf = CHARFORMAT2W::default();
    cf.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
    cf.Base.dwMask = CFM_COLOR | CFM_BOLD | CFM_ITALIC | CFM_FACE | CFM_SIZE;
    cf.Base.crTextColor = color;
    cf.Base.yHeight = 180;
    let mut fx = CFE_EFFECTS(0);
    if bold {
        fx |= CFE_BOLD;
    }
    if italic {
        fx |= CFE_ITALIC;
    }
    cf.Base.dwEffects = fx;
    let face = theme::with(|t| t.ui_face.clone());
    for (i, u) in face.encode_utf16().take(31).enumerate() {
        cf.Base.szFaceName[i] = u;
    }
    cf
}

/// Appends text to the transcript in a colour and style.
fn append(app: &App, text: &str, color: COLORREF, bold: bool, italic: bool) {
    let t = app.assistant.transcript;
    let len = send(t, WM_GETTEXTLENGTH, 0, 0);
    let r = CHARRANGE { cpMin: len as i32 + 64 * 1024 * 1024, cpMax: len as i32 + 64 * 1024 * 1024 };
    send(t, EM_EXSETSEL, 0, &r as *const _ as isize);
    let mut cf = char_format(color, bold, italic);
    send(t, EM_SETCHARFORMAT, SCF_SELECTION as usize, &mut cf as *mut _ as isize);
    let w = util::wide(text);
    send(t, EM_REPLACESEL, 0, w.as_ptr() as isize);
    send(t, WM_VSCROLL, SB_BOTTOM.0 as usize, 0);
}

fn entry(app: &mut App, role: &str, text: &str) {
    let p = theme::palette();
    let first = send(app.assistant.transcript, WM_GETTEXTLENGTH, 0, 0) == 0;
    let gap = if first { "" } else { "\n\n" };
    match role {
        "user" => {
            append(app, &format!("{gap}You\n"), p.accent, true, false);
            append(app, text, p.text, false, false);
        }
        "assistant" => {
            append(app, &format!("{gap}Assistant\n"), p.accent, true, false);
            append(app, text, p.text, false, false);
        }
        "tool" => append(app, &format!("\n• {text}"), p.subtle, false, false),
        "notice" => append(app, &format!("{gap}{text}"), p.subtle, false, true),
        _ => append(app, &format!("{gap}⚠ {text}"), p.error, true, false),
    }
    app.assistant.last_role = role.to_string();
}

fn clear_transcript(app: &mut App) {
    util::set_text(app.assistant.transcript, "");
    app.assistant.last_role.clear();
}

/// Creates the assistant for a newly opened repo.
pub fn attach_repo(app: &mut App) {
    if let Some(e) = app.assistant.engine.take() {
        e.stop();
    }
    app.assistant.rx = None;
    clear_transcript(app);
    app.assistant.questions_clear();
    app.assistant.error = None;
    app.assistant.running = false;
    let Some(repo) = &app.repo else { return };
    match Assistant::with_channel(&repo.root()) {
        Ok((a, rx)) => {
            app.assistant.engine = Some(a);
            app.assistant.rx = Some(rx);
        }
        Err(e) => entry(app, "error", &format!("The assistant couldn't start: {e}")),
    }
    update_header(app, None);
    refresh_key_state(app);
    update_controls(app);
    if app.prefs.assistant_visible {
        layout(app);
    }
}

impl Panel {
    fn questions_clear(&mut self) {
        if let Some(q) = self.questions.take() {
            for c in q.cards {
                for h in c.radios.into_iter().chain([c.group, c.text, c.other_radio, c.other_edit]) {
                    unsafe {
                        let _ = DestroyWindow(h);
                    }
                }
            }
        }
    }
}

fn mock_mode() -> bool {
    std::env::var("PLANNER_EXPLORER_AI_MOCK").map(|v| !v.is_empty()).unwrap_or(false)
}

fn refresh_key_state(app: &mut App) {
    let has = settings::api_key_status().present || mock_mode();
    if has != app.assistant.has_key {
        app.assistant.has_key = has;
        if app.prefs.assistant_visible {
            layout(app);
        }
    }
    app.assistant.has_key = has;
}

/// The tooltip of a model picked in Settings.
const PICKED_TIP: &str = "This model was picked in Settings › AI. Choose Auto there to let Planner Explorer pick the cheaper of the newest Claude Sonnet and GPT Sol models.";

fn update_header(app: &mut App, header: Option<&planner_core::ModelHeader>) {
    let s = settings::load_ai_settings();
    let (label, tip) = match header {
        Some(h) => {
            let mut l = h.label.clone();
            if let Some(n) = &h.cached_notice {
                l.push_str(&format!("\n{n}"));
            }
            (l, if h.auto_mode { h.explanation.clone() } else { PICKED_TIP.to_string() })
        }
        // No model chosen yet: what the settings say ("Auto · chosen when you send" or the picked id).
        None => (planner_core::ai::unchosen_label(&s), if s.is_auto() { planner_core::ai::auto_model_explanation() } else { PICKED_TIP.to_string() }),
    };
    set_header_text(app, &label, &tip);
    let web = app.assistant.engine.as_ref().map(|e| e.web_access()).unwrap_or(s.web_access);
    set_web(app, web);
}

fn set_header_text(app: &mut App, label: &str, tip: &str) {
    util::set_text(app.assistant.model, label);
    let mut text = util::wide(tip);
    let ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        hwnd: app.assistant.panel,
        uId: app.assistant.model.0 as usize,
        lpszText: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    };
    send(app.assistant.tooltip, TTM_UPDATETIPTEXTW, 0, &ti as *const _ as isize);
}

fn set_web(app: &App, on: bool) {
    send(app.assistant.web, BM_SETCHECK, if on { 1 } else { 0 }, 0);
    util::set_text_if_changed(app.assistant.web, if on { "Web on" } else { "Web off" });
}

fn update_controls(app: &mut App) {
    let a = &app.assistant;
    let has_doc = app.docs.active.is_some();
    let ready = a.engine.is_some() && a.has_key && !a.running;
    let [complete, progress, folder] = app.items.quick;
    util::enable(complete, ready && has_doc);
    util::enable(progress, ready && app.docs.active_doc().is_some_and(|d| !d.is_spec));
    util::enable(folder, ready && app.repo.is_some());
    util::enable(a.send, ready);
    util::show(a.stop, a.has_key && a.running);
    util::show(a.send, a.has_key && !a.running);
    util::enable(a.new_chat, a.engine.is_some());
    RUNNING.with(|r| r.set(a.running));
    let (has_key, running, has_engine) = (a.has_key, a.running, a.engine.is_some());
    docs::update_strip(app, has_engine && has_key && !running && has_doc, has_key);
}

pub fn context_changed(app: &mut App) {
    update_controls(app);
}

/// The AI settings were saved. Web access is re-read, and a changed model setting switches the open conversation
/// (BUG-kind-narwhal-3X5U D4): the engine reports the result as `ModelCleared` or `ModelSelected` plus a
/// "Switched to <id>." notice (or an error), which update the header. Nothing is read from `model_header()`.
pub fn settings_changed(app: &mut App) {
    refresh_key_state(app);
    let s = settings::load_ai_settings();
    match &app.assistant.engine {
        Some(e) => {
            if e.web_access() != s.web_access {
                e.set_web_access(s.web_access);
            }
            e.model_setting_changed();
            set_web(app, s.web_access);
        }
        None => update_header(app, None),
    }
    update_controls(app);
    if app.prefs.assistant_visible {
        layout(app);
    }
}

fn show_panel(app: &mut App) {
    if !app.prefs.assistant_visible {
        app.prefs.assistant_visible = true;
        app.layout();
        app.update_ui();
    }
}

/// Saves open documents (the assistant reads files from disk), sets the context and returns the engine.
fn prepare(app: &mut App) -> Option<Arc<Assistant>> {
    show_panel(app);
    if !app.assistant.has_key {
        app.flash("Add your OpenRouter API key in the assistant panel or in Settings first.");
        util::focus(app.assistant.nokey_edit);
        return None;
    }
    if app.assistant.running {
        app.flash("The assistant is still working. Stop it first, or wait for it to finish.");
        return None;
    }
    let engine = app.assistant.engine.clone()?;
    docs::save_all(app);
    engine.set_context(app.docs.active_doc().map(|d| d.md.clone()));
    app.assistant.error = None;
    app.assistant.questions_clear();
    Some(engine)
}

pub fn send_message(app: &mut App) {
    let text = util::get_text(app.assistant.input).trim().to_string();
    if text.is_empty() {
        return;
    }
    let Some(engine) = prepare(app) else { return };
    entry(app, "user", &text);
    util::set_text(app.assistant.input, "");
    util::focus(app.assistant.input);
    engine.send(text);
    app.assistant.running = true;
    update_controls(app);
    layout(app);
}

pub fn complete(app: &mut App) {
    if app.docs.active.is_none() {
        app.flash("Open an item or a spec to complete it with AI.");
        return;
    }
    let Some(engine) = prepare(app) else { return };
    entry(app, "user", "Complete with AI");
    engine.complete_with_ai();
    app.assistant.running = true;
    update_controls(app);
    layout(app);
}

/// Expand Spec (FEAT-fair-clover-UR5X): the instruction from Settings › AI, plus the core's fixed rules.
pub fn expand(app: &mut App) {
    if app.docs.active.is_none() {
        app.flash("Open an item or a spec to expand it.");
        return;
    }
    let Some(engine) = prepare(app) else { return };
    let instruction = settings::load_ai_settings().expand_instruction_or_default();
    entry(app, "user", &instruction);
    engine.expand_spec();
    app.assistant.running = true;
    update_controls(app);
    layout(app);
}

pub fn check_progress(app: &mut App) {
    if app.docs.active_doc().is_none_or(|d| d.is_spec) {
        app.flash("Open an approved item to check its progress.");
        return;
    }
    let Some(engine) = prepare(app) else { return };
    entry(app, "user", "Check Progress");
    engine.check_progress();
    app.assistant.running = true;
    update_controls(app);
    layout(app);
}

pub fn check_folder(app: &mut App) {
    let folder = sidebar::selected_planner_folder(app).or_else(|| app.docs.active_doc().and_then(|d| d.summary.as_ref()).map(|s| s.folder.clone()));
    let Some(folder) = folder else {
        app.flash("Select a planner folder in the sidebar to check it.");
        return;
    };
    let Some(engine) = prepare(app) else { return };
    entry(app, "user", &format!("Check Folder: {folder}"));
    engine.check_folder(folder);
    app.assistant.running = true;
    update_controls(app);
    layout(app);
}

pub fn on_command(app: &mut App, id: i32, code: u32, _ctrl: HWND) {
    if code != BN_CLICKED && code != 0 {
        return;
    }
    match id {
        IDC_ASSIST_SEND => send_message(app),
        IDC_ASSIST_STOP => {
            if let Some(e) = &app.assistant.engine {
                e.stop();
            }
        }
        IDC_ASSIST_NEW => {
            if let Some(e) = &app.assistant.engine {
                e.new_conversation();
            }
            clear_transcript(app);
            app.assistant.questions_clear();
            app.assistant.error = None;
            app.assistant.running = false;
            util::set_text(app.assistant.cost, "Cost: $0.0000");
            update_header(app, None);
            update_controls(app);
            layout(app);
        }
        IDC_ASSIST_COMPLETE => complete(app),
        IDC_ASSIST_PROGRESS => check_progress(app),
        IDC_ASSIST_FOLDER => check_folder(app),
        IDC_ASSIST_WEB => {
            let on = send(app.assistant.web, BM_GETCHECK, 0, 0) == 1;
            match &app.assistant.engine {
                Some(e) => e.set_web_access(on),
                None => {
                    let mut s = settings::load_ai_settings();
                    s.web_access = on;
                    let _ = settings::save_ai_settings(s);
                }
            }
            set_web(app, on);
            app.flash(if on { "Web access on: requests include OpenRouter's web search." } else { "Web access off." });
        }
        IDC_ASSIST_RETRY => {
            if let Some(e) = app.assistant.engine.clone() {
                app.assistant.error = None;
                e.retry();
                app.assistant.running = true;
                update_controls(app);
                layout(app);
            }
        }
        IDC_ASSIST_NOKEY_SAVE => {
            let key = util::get_text(app.assistant.nokey_edit);
            match settings::save_api_key(key) {
                Ok(()) => {
                    util::set_text(app.assistant.nokey_edit, "");
                    refresh_key_state(app);
                    update_controls(app);
                    layout(app);
                    app.flash("Saved the API key in Windows Credential Manager.");
                }
                Err(e) => util::error(app.hwnd, &e.to_string()),
            }
        }
        IDC_ASSIST_SUBMIT => submit_answers(app),
        x if (IDC_QUESTION_BASE..=IDC_QUESTION_LAST).contains(&x) => {
            // Typing in an "Other" field selects its radio button.
            let card = ((x - IDC_QUESTION_BASE) / 20) as usize;
            let slot = (x - IDC_QUESTION_BASE) % 20;
            if slot == 11 && code == EN_CHANGE {
                if let Some(c) = app.assistant.questions.as_ref().and_then(|q| q.cards.get(card)) {
                    if !util::get_text(c.other_edit).is_empty() {
                        for r in &c.radios {
                            send(*r, BM_SETCHECK, 0, 0);
                        }
                        send(c.other_radio, BM_SETCHECK, 1, 0);
                    }
                }
            }
        }
        _ => {}
    }
}

pub fn on_link(app: &mut App, id: i32, l: LPARAM) {
    let link = unsafe { &*(l.0 as *const NMLINK) };
    let url = util::from_wide(&link.item.szUrl);
    if id == IDC_ASSIST_ERRLINK && url == "settings" {
        app.open_settings();
    } else if url.starts_with("https://") {
        util::shell_open(&url);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Events

pub fn poll(app: &mut App) {
    let mut events = Vec::new();
    if let Some(rx) = app.assistant.rx.as_mut() {
        while let Ok(e) = rx.try_recv() {
            events.push(e);
        }
    }
    for e in events {
        on_event(app, e);
    }
}

fn on_event(app: &mut App, e: AssistantEvent) {
    match e {
        AssistantEvent::Started { .. } => {
            app.assistant.running = true;
            update_controls(app);
            layout(app);
        }
        AssistantEvent::ModelSelected { header } => update_header(app, Some(&header)),
        AssistantEvent::ModelCleared { auto_mode, label } => {
            let tip = if auto_mode { planner_core::ai::auto_model_explanation() } else { PICKED_TIP.to_string() };
            set_header_text(app, &label, &tip);
        }
        AssistantEvent::Notice { text } => entry(app, "notice", &text),
        AssistantEvent::TextDelta { text } => {
            if app.assistant.last_role == "assistant" {
                append(app, &text, theme::palette().text, false, false);
            } else {
                entry(app, "assistant", &text);
            }
        }
        AssistantEvent::ToolActivity { summary } => entry(app, "tool", &summary),
        AssistantEvent::Questions { request_id, questions } => show_questions(app, request_id, questions),
        AssistantEvent::Cost { total_usd } => util::set_text(app.assistant.cost, &format!("Cost: ${total_usd:.4}")),
        AssistantEvent::ReviewReady { review } => {
            entry(app, "notice", &format!("Proposed changes to {} file(s) are ready for review.", review.files.len()));
            review::open(app.hwnd, review);
        }
        AssistantEvent::Error { error } => {
            entry(app, "error", &error.message);
            let link = match error.kind {
                AiErrorKind::KeyRejected => "Key rejected. <a href=\"settings\">Open Settings</a> to check your OpenRouter key.".to_string(),
                AiErrorKind::OutOfCredit => format!("Out of credit. <a href=\"{}\">Add credits on OpenRouter</a>.", error.link),
                AiErrorKind::NoKey => "No API key. <a href=\"settings\">Open Settings</a> to add one.".to_string(),
                _ if !error.link.is_empty() => format!("<a href=\"{}\">More information</a>", error.link),
                _ if error.retryable => "Something went wrong; your conversation is kept. Retry when ready.".to_string(),
                _ => error.message.clone(),
            };
            util::set_text(app.assistant.err_link, &link);
            app.assistant.error = Some(error);
            layout(app);
        }
        AssistantEvent::Finished { stopped } => {
            if stopped {
                entry(app, "notice", "Stopped.");
            }
            app.assistant.running = false;
            app.assistant.questions_clear();
            update_controls(app);
            layout(app);
        }
    }
}

fn show_questions(app: &mut App, request_id: u64, questions: Vec<AskQuestion>) {
    app.assistant.questions_clear();
    let panel = app.assistant.panel;
    let font = theme::with(|t| t.font);
    let mut cards = Vec::new();
    for (i, q) in questions.iter().take(4).enumerate() {
        let base = IDC_QUESTION_BASE + i as i32 * 20;
        let group = util::create_child(windows::core::w!("BUTTON"), &format!("Question {} of {}", i + 1, questions.len().min(4)), WINDOW_STYLE(BS_GROUPBOX as u32), WINDOW_EX_STYLE(0), panel, base);
        let text = util::label(panel, base + 15, &q.question);
        util::set_accessible(text, &q.question, &format!("Question{}", i + 1));
        let mut radios = Vec::new();
        for (j, o) in q.options.iter().take(4).enumerate() {
            let style = WS_TABSTOP | WINDOW_STYLE(BS_AUTORADIOBUTTON as u32) | if j == 0 { WS_GROUP } else { WINDOW_STYLE(0) };
            let r = util::create_child(windows::core::w!("BUTTON"), o, style, WINDOW_EX_STYLE(0), panel, base + 1 + j as i32);
            util::set_accessible(r, o, &format!("Question{}Option{}", i + 1, j + 1));
            radios.push(r);
        }
        let other_radio = util::create_child(windows::core::w!("BUTTON"), "Other:", WS_TABSTOP | WINDOW_STYLE(BS_AUTORADIOBUTTON as u32), WINDOW_EX_STYLE(0), panel, base + 10);
        util::set_accessible(other_radio, "Other", &format!("Question{}Other", i + 1));
        let other_edit = util::create_child(windows::core::w!("EDIT"), "", WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32), WINDOW_EX_STYLE(0), panel, base + 11);
        util::set_accessible(other_edit, "Other answer", &format!("Question{}OtherText", i + 1));
        for h in radios.iter().chain([&group, &text, &other_radio, &other_edit]) {
            util::set_font(*h, font);
        }
        for h in radios.iter().chain([&group, &other_radio]) {
            theme::style_control(*h, Kind::CheckLike);
        }
        theme::style_control(other_edit, Kind::Cfd);
        cards.push(Card { group, text, radios, options: q.options.iter().take(4).cloned().collect(), other_radio, other_edit });
    }
    app.assistant.questions = Some(Questions { request_id, cards });
    // The submit button sits after the cards in tab order.
    unsafe {
        let _ = SetWindowPos(app.assistant.submit, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    entry(app, "notice", "The assistant has questions. Answer them below.");
    layout(app);
    if let Some(r) = app.assistant.questions.as_ref().and_then(|q| q.cards.first()).and_then(|c| c.radios.first()) {
        util::focus(*r);
    }
}

fn submit_answers(app: &mut App) {
    let Some(q) = &app.assistant.questions else { return };
    let mut answers = Vec::new();
    for c in &q.cards {
        let mut answer = None;
        for (r, o) in c.radios.iter().zip(&c.options) {
            if send(*r, BM_GETCHECK, 0, 0) == 1 {
                answer = Some(o.clone());
            }
        }
        let other = util::get_text(c.other_edit).trim().to_string();
        if answer.is_none() && (send(c.other_radio, BM_GETCHECK, 0, 0) == 1 || !other.is_empty()) && !other.is_empty() {
            answer = Some(other);
        }
        match answer {
            Some(a) => answers.push(a),
            None => {
                app.flash("Answer each question, or type an answer next to Other.");
                return;
            }
        }
    }
    let id = q.request_id;
    if let Some(e) = &app.assistant.engine {
        e.answer(id, answers.clone());
    }
    entry(app, "user", &answers.join("\n"));
    app.assistant.questions_clear();
    layout(app);
}

/// The review dialog closed.
pub fn review_done(app: &mut App, decisions: Option<Vec<planner_core::ai::staging::FileDecision>>) {
    let Some(engine) = app.assistant.engine.clone() else { return };
    let Some(decisions) = decisions else {
        engine.discard_review();
        entry(app, "notice", "The proposed changes were discarded.");
        return;
    };
    docs::save_all(app);
    match engine.apply_review(decisions) {
        Ok(r) => {
            app.refresh();
            let mut parts = Vec::new();
            if !r.written.is_empty() {
                parts.push(format!("Wrote {} file{}", r.written.len(), if r.written.len() == 1 { "" } else { "s" }));
            }
            if !r.created_items.is_empty() {
                parts.push(format!("created {} item{}", r.created_items.len(), if r.created_items.len() == 1 { "" } else { "s" }));
            }
            if !r.skipped.is_empty() {
                parts.push(format!("skipped {}", r.skipped.len()));
            }
            if !r.refused.is_empty() {
                parts.push(format!("refused {}", r.refused.len()));
            }
            let msg = if parts.is_empty() { "No changes written.".to_string() } else { parts.join(", ") + "." };
            entry(app, "notice", &msg);
            app.flash(&msg);
            for f in &r.refused {
                entry(app, "notice", &format!("Not written: {}. {}", f.path, f.reason));
            }
            if let Some(first) = r.created_items.first() {
                docs::open(app, first);
            }
            if !r.conflicts.is_empty() {
                entry(
                    app,
                    "notice",
                    &format!("Not written because they changed on disk during the run: {}. Run the request again to start from the new text.", r.conflicts.join(", ")),
                );
                if util::yes_no(
                    app.hwnd,
                    &format!(
                        "These files changed on disk after the assistant started, so they weren't written:\n\n{}\n\nRun the assistant again on the current text?",
                        r.conflicts.join("\n")
                    ),
                ) {
                    engine.retry();
                    app.assistant.running = true;
                    update_controls(app);
                }
            }
        }
        Err(e) => util::error(app.hwnd, &e.to_string()),
    }
}

