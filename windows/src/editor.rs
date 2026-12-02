// SPDX-License-Identifier: Apache-2.0
//! The Markdown editor: a RichEdit (Msftedit) control.
//!
//! - Highlighting comes from the core's `pulldown-cmark` highlighter (`highlight_markdown`), whose spans carry
//!   UTF-16 offsets that map directly to RichEdit character positions (the text is kept with `\n` line ends,
//!   which RichEdit stores as one `\r` each).
//! - Enter continues lists (`list_continuation`), Ctrl+Enter toggles the checkbox on the caret's line.
//! - Find and Replace use the standard dialogs (`FindTextW` / `ReplaceTextW`).
//! - Pastes and drops go through the OLE callback in `clipboard.rs`: files and images become attachments,
//!   everything else is pasted as plain text.

use crate::clipboard;
use crate::ids::*;
use crate::theme::{self, rgb};
use crate::util::{self, send};
use planner_core::highlight::{highlight_markdown, list_continuation, toggle_task_line, SpanKind};
use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::RichEdit::*;
use windows::Win32::UI::Controls::{EM_EMPTYUNDOBUFFER, EM_GETFIRSTVISIBLELINE, EM_LINEINDEX, EM_REPLACESEL, EM_SCROLLCARET, EM_SETRECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Creates the editor in `parent`.
pub fn create(parent: HWND) -> HWND {
    unsafe {
        let _ = LoadLibraryW(windows::core::w!("Msftedit.dll"));
    }
    let style = WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_WANTRETURN | ES_NOHIDESEL | ES_AUTOVSCROLL) as u32);
    let h = util::create_child(MSFTEDIT_CLASS, "", style, WINDOW_EX_STYLE(0), parent, IDC_EDITOR);
    util::set_accessible(h, "Editor", "Editor");
    send(h, EM_EXLIMITTEXT, 0, 64 * 1024 * 1024);
    send(h, EM_SETTARGETDEVICE, 0, 0); // wrap to the window
    send(h, EM_AUTOURLDETECT, 0, 0);
    send(h, EM_SETUNDOLIMIT, 200, 0);
    send(h, EM_SETEVENTMASK, 0, (ENM_CHANGE | ENM_SCROLL) as isize);
    let cb = clipboard::EditorCallback::create();
    send(h, EM_SETOLECALLBACK, 0, cb.as_raw() as isize);
    // RichEdit AddRefs the callback; keep our reference alive with it.
    std::mem::forget(cb);
    unsafe {
        let _ = SetWindowSubclass(h, Some(subclass), 0xED17, 0);
    }
    apply_theme(h);
    h
}

/// Background, default text colour and font for the current theme.
pub fn apply_theme(h: HWND) {
    let p = theme::palette();
    send(h, EM_SETBKGNDCOLOR, 0, p.editor.0 as isize);
    let mut cf = base_format();
    send(h, EM_SETCHARFORMAT, SCF_ALL as usize, &mut cf as *mut _ as isize);
    // The default format for new text.
    send(h, EM_SETCHARFORMAT, SCF_DEFAULT as usize, &mut cf as *mut _ as isize);
    apply_padding(h);
}

/// Inner margins, re-applied after every resize.
pub fn apply_padding(h: HWND) {
    let r = util::client_rect(h);
    let pad = theme::px(10);
    let rc = windows::Win32::Foundation::RECT { left: pad, top: theme::px(6), right: r.right - pad, bottom: r.bottom - theme::px(4) };
    send(h, EM_SETRECT, 0, &rc as *const _ as isize);
}

fn base_format() -> CHARFORMAT2W {
    let mut cf = CHARFORMAT2W::default();
    cf.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
    cf.Base.dwMask = CFM_COLOR | CFM_BOLD | CFM_ITALIC | CFM_STRIKEOUT | CFM_UNDERLINE | CFM_BACKCOLOR | CFM_FACE | CFM_SIZE;
    cf.Base.dwEffects = CFE_AUTOBACKCOLOR;
    cf.Base.crTextColor = theme::palette().text;
    // 10 pt in twips.
    cf.Base.yHeight = 200;
    let face = theme::with(|t| unsafe {
        let mut lf = windows::Win32::Graphics::Gdi::LOGFONTW::default();
        windows::Win32::Graphics::Gdi::GetObjectW(windows::Win32::Graphics::Gdi::HGDIOBJ(t.font_mono.0), std::mem::size_of::<windows::Win32::Graphics::Gdi::LOGFONTW>() as i32, Some(&mut lf as *mut _ as *mut _));
        lf.lfFaceName
    });
    cf.Base.szFaceName = face;
    cf
}

// ---------------------------------------------------------------------------------------------------------------
// Text

/// The editor's text with `\n` line ends.
pub fn get_text(h: HWND) -> String {
    let len = text_length(h);
    let mut buf = vec![0u16; len + 1];
    let gt = GETTEXTEX { cb: (buf.len() * 2) as u32, flags: GT_DEFAULT, codepage: 1200, lpDefaultChar: windows::core::PCSTR::null(), lpUsedDefChar: std::ptr::null_mut() };
    let n = send(h, EM_GETTEXTEX, &gt as *const _ as usize, buf.as_mut_ptr() as isize) as usize;
    String::from_utf16_lossy(&buf[..n.min(len)]).replace('\r', "\n")
}

fn text_length(h: HWND) -> usize {
    let gtl = GETTEXTLENGTHEX { flags: GTL_NUMCHARS | GTL_PRECISE, codepage: 1200 };
    send(h, EM_GETTEXTLENGTHEX, &gtl as *const _ as usize, 0).max(0) as usize
}

/// Replaces the whole text (not undoable), with `\n` line ends.
pub fn set_text(h: HWND, text: &str) {
    let normal = text.replace("\r\n", "\n");
    let w = util::wide(&normal);
    let st = SETTEXTEX { flags: ST_DEFAULT, codepage: 1200 };
    send(h, EM_SETTEXTEX, &st as *const _ as usize, w.as_ptr() as isize);
    send(h, EM_EMPTYUNDOBUFFER, 0, 0);
}

pub fn selection(h: HWND) -> (i32, i32) {
    let mut r = CHARRANGE::default();
    send(h, EM_EXGETSEL, 0, &mut r as *mut _ as isize);
    (r.cpMin, r.cpMax)
}

pub fn set_selection(h: HWND, a: i32, b: i32) {
    let r = CHARRANGE { cpMin: a, cpMax: b };
    send(h, EM_EXSETSEL, 0, &r as *const _ as isize);
}

pub fn scroll_pos(h: HWND) -> POINT {
    let mut p = POINT::default();
    send(h, EM_GETSCROLLPOS, 0, &mut p as *mut _ as isize);
    p
}

pub fn set_scroll_pos(h: HWND, p: POINT) {
    send(h, EM_SETSCROLLPOS, 0, &p as *const _ as isize);
}

/// Replaces the selection; `undo` makes it one undoable step.
pub fn replace_selection(h: HWND, s: &str, undo: bool) {
    let w = util::wide(&s.replace("\r\n", "\n"));
    send(h, EM_REPLACESEL, undo as usize, w.as_ptr() as isize);
}

/// Inserts text at the caret as one undoable step.
pub fn insert(h: HWND, s: &str) {
    replace_selection(h, s, true);
}

/// The paragraph (source line) the caret is on: its index, its start and its text.
pub fn caret_line(h: HWND) -> (usize, i32, String) {
    let (start, _) = selection(h);
    line_at(h, start)
}

fn line_at(h: HWND, cp: i32) -> (usize, i32, String) {
    // Paragraphs are lines of the source; with word wrap a paragraph spans several display lines, so find the
    // paragraph from the text rather than from EM_LINEFROMCHAR.
    let text = get_text(h);
    let units: Vec<u16> = text.encode_utf16().collect();
    let cp = (cp.max(0) as usize).min(units.len());
    let line_start = units[..cp].iter().rposition(|&c| c == '\n' as u16).map(|i| i + 1).unwrap_or(0);
    let line_end = units[cp..].iter().position(|&c| c == '\n' as u16).map(|i| cp + i).unwrap_or(units.len());
    let index = units[..line_start].iter().filter(|&&c| c == '\n' as u16).count();
    (index, line_start as i32, String::from_utf16_lossy(&units[line_start..line_end]))
}

/// The first source line visible at the top of the editor (for preview scroll sync).
pub fn first_visible_line(h: HWND) -> usize {
    let display = send(h, EM_GETFIRSTVISIBLELINE, 0, 0);
    let cp = send(h, EM_LINEINDEX, display as usize, 0) as i32;
    line_at(h, cp).0
}

/// Smart lists: continues the list on the caret's line, or ends it on an empty item. False when Enter should
/// insert a plain newline.
pub fn handle_enter(h: HWND) -> bool {
    let (a, b) = selection(h);
    if a != b {
        return false;
    }
    let (_, start, line) = caret_line(h);
    let col = (a - start) as usize;
    // Only at the end of the line.
    if col < line.encode_utf16().count() {
        return false;
    }
    match list_continuation(line.clone()) {
        Some(cont) if cont.is_empty() => {
            // An empty item ends the list: remove its marker.
            set_selection(h, start, a);
            replace_selection(h, "", true);
            true
        }
        Some(cont) => {
            replace_selection(h, &format!("\n{cont}"), true);
            true
        }
        None => false,
    }
}

/// Toggles the checkbox on the caret's line (Ctrl+Enter). False when the line has none.
pub fn toggle_task(h: HWND) -> bool {
    let (sa, sb) = selection(h);
    let (_, start, line) = caret_line(h);
    let Some(new) = toggle_task_line(line.clone()) else { return false };
    let len = line.encode_utf16().count() as i32;
    set_selection(h, start, start + len);
    replace_selection(h, &new, true);
    set_selection(h, sa, sb);
    true
}

/// Toggles the checkbox on source line `index` (a click in the preview).
pub fn toggle_task_on_line(h: HWND, index: usize) -> bool {
    let text = get_text(h);
    let mut offset = 0usize;
    for (i, line) in text.split('\n').enumerate() {
        let len = line.encode_utf16().count();
        if i == index {
            let Some(new) = toggle_task_line(line.to_string()) else { return false };
            let (sa, sb) = selection(h);
            set_selection(h, offset as i32, (offset + len) as i32);
            replace_selection(h, &new, true);
            set_selection(h, sa, sb);
            return true;
        }
        offset += len + 1;
    }
    false
}

// ---------------------------------------------------------------------------------------------------------------
// Highlighting

fn span_format(kind: SpanKind, dark: bool) -> Option<(COLORREF, bool, bool, bool, bool, Option<COLORREF>)> {
    // (colour, bold, italic, strike, underline, background)
    let p = theme::palette();
    let code_bg = if dark { rgb(45, 45, 45) } else { rgb(243, 243, 243) };
    let heading = if dark { rgb(110, 200, 255) } else { rgb(0, 84, 166) };
    let link = if dark { rgb(110, 170, 255) } else { rgb(0, 102, 204) };
    let code = if dark { rgb(230, 160, 110) } else { rgb(163, 21, 21) };
    let diagram = if dark { rgb(200, 150, 255) } else { rgb(120, 60, 180) };
    let id = if dark { rgb(90, 210, 210) } else { rgb(14, 110, 115) };
    Some(match kind {
        SpanKind::FrontMatter => (p.subtle, false, false, false, false, None),
        SpanKind::Heading1 | SpanKind::Heading2 | SpanKind::Heading3 => (heading, true, false, false, false, None),
        SpanKind::Emphasis => (p.text, false, true, false, false, None),
        SpanKind::Strong => (p.text, true, false, false, false, None),
        SpanKind::Strikethrough => (p.subtle, false, false, true, false, None),
        SpanKind::InlineCode => (code, false, false, false, false, Some(code_bg)),
        SpanKind::CodeBlock => (code, false, false, false, false, Some(code_bg)),
        SpanKind::DiagramBlock => (diagram, false, false, false, false, Some(code_bg)),
        SpanKind::Link | SpanKind::Image => (link, false, false, false, true, None),
        SpanKind::ListMarker => (p.accent, true, false, false, false, None),
        SpanKind::TaskUnchecked => (p.accent, true, false, false, false, None),
        SpanKind::TaskChecked => (theme::status_color("done"), true, false, false, false, None),
        SpanKind::BlockQuote => (p.subtle, false, true, false, false, None),
        SpanKind::Rule | SpanKind::Html => (p.subtle, false, false, false, false, None),
        SpanKind::ItemId => (id, true, false, false, false, None),
        SpanKind::TableRow => return None,
    })
}

fn text_document(h: HWND) -> Option<ITextDocument> {
    let mut ole: *mut std::ffi::c_void = std::ptr::null_mut();
    send(h, EM_GETOLEINTERFACE, 0, &mut ole as *mut _ as isize);
    if ole.is_null() {
        return None;
    }
    let unk = unsafe { IRichEditOle::from_raw(ole) };
    unk.cast::<ITextDocument>().ok()
}

/// Re-applies syntax colours to the whole text without touching the undo stack, the selection or the scroll
/// position.
pub fn highlight(h: HWND) {
    let text = get_text(h);
    let spans = highlight_markdown(text);
    let dark = theme::is_dark();
    let doc = text_document(h);
    unsafe {
        if let Some(d) = &doc {
            let _ = d.Undo(tomSuspend.0);
        }
    }
    let mask = send(h, EM_SETEVENTMASK, 0, 0);
    send(h, WM_SETREDRAW, 0, 0);
    let sel = selection(h);
    let scroll = scroll_pos(h);

    let mut base = base_format();
    set_selection(h, 0, -1);
    send(h, EM_SETCHARFORMAT, SCF_SELECTION as usize, &mut base as *mut _ as isize);
    for s in &spans {
        let Some((color, bold, italic, strike, underline, bg)) = span_format(s.kind, dark) else { continue };
        let mut cf = CHARFORMAT2W::default();
        cf.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
        cf.Base.dwMask = CFM_COLOR | CFM_BOLD | CFM_ITALIC | CFM_STRIKEOUT | CFM_UNDERLINE;
        cf.Base.crTextColor = color;
        let mut fx = CFE_EFFECTS(0);
        if bold {
            fx |= CFE_BOLD;
        }
        if italic {
            fx |= CFE_ITALIC;
        }
        if strike {
            fx |= CFE_STRIKEOUT;
        }
        if underline {
            fx |= CFE_UNDERLINE;
        }
        if let Some(bg) = bg {
            cf.Base.dwMask |= CFM_BACKCOLOR;
            cf.crBackColor = bg;
        }
        cf.Base.dwEffects = fx;
        set_selection(h, s.utf16_start as i32, s.utf16_end as i32);
        send(h, EM_SETCHARFORMAT, SCF_SELECTION as usize, &mut cf as *mut _ as isize);
    }

    set_selection(h, sel.0, sel.1);
    set_scroll_pos(h, scroll);
    send(h, WM_SETREDRAW, 1, 0);
    unsafe {
        let _ = InvalidateRect(Some(h), None, false);
    }
    send(h, EM_SETEVENTMASK, 0, mask);
    unsafe {
        if let Some(d) = &doc {
            let _ = d.Undo(tomResume.0);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Keys and the context menu

fn key_down(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

thread_local! {
    /// The window that took the focus when the editor last lost it (the editor action strip inserts links at the
    /// caret when one of its buttons took the focus straight from the editor).
    static FOCUS_WENT_TO: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// The window that took the focus from the editor the last time it lost it.
pub fn focus_went_to() -> HWND {
    HWND(FOCUS_WENT_TO.with(|f| f.get()) as *mut _)
}

unsafe extern "system" fn subclass(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match msg {
        WM_KILLFOCUS => FOCUS_WENT_TO.with(|f| f.set(w.0 as isize)),
        WM_SETFOCUS => FOCUS_WENT_TO.with(|f| f.set(0)),
        WM_KEYDOWN if w.0 == VK_RETURN.0 as usize && !key_down(VK_CONTROL) && !key_down(VK_SHIFT) && !key_down(VK_MENU) => {
            if handle_enter(h) {
                // TranslateMessage already posted the WM_CHAR for this Enter; RichEdit would insert a second
                // newline on it.
                SWALLOW_CR.with(|c| c.set(true));
                return LRESULT(0);
            }
        }
        WM_CHAR if w.0 == '\r' as usize => {
            if SWALLOW_CR.with(|c| c.replace(false)) {
                return LRESULT(0);
            }
        }
        WM_CONTEXTMENU => {
            let menu = crate::menus::popup();
            crate::menus::add_item(menu, CMD_UNDO, "&Undo");
            crate::menus::add_sep(menu);
            crate::menus::add_item(menu, CMD_CUT, "Cu&t");
            crate::menus::add_item(menu, CMD_COPY, "&Copy");
            crate::menus::add_item(menu, CMD_PASTE, "&Paste");
            crate::menus::add_item(menu, CMD_SELECT_ALL, "Select &All");
            crate::menus::add_sep(menu);
            crate::menus::add_item(menu, CMD_TOGGLE_TASK, "Toggle Check&box\tCtrl+Enter");
            crate::menus::add_item(menu, CMD_ADD_ATTACHMENT, "Add Attac&hment…");
            let (x, y) = util::point_from_lparam(l);
            let pt = if x == -1 && y == -1 { crate::menus::cursor_pos() } else { POINT { x, y } };
            let cmd = crate::menus::track(menu, h, pt);
            if cmd != 0 {
                util::post(crate::app::main_hwnd(), WM_COMMAND, cmd as usize, 0);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}

thread_local! {
    /// Set when the next WM_CHAR '\r' belongs to an Enter the editor already handled.
    static SWALLOW_CR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// ---------------------------------------------------------------------------------------------------------------
// Find and Replace

/// The state of the modeless Find / Replace dialog.
pub struct Find {
    pub dialog: HWND,
    fr: Box<FINDREPLACEW>,
    what: Box<[u16; 256]>,
    with: Box<[u16; 256]>,
    pub message: u32,
}

impl Find {
    pub fn new() -> Find {
        let message = unsafe { RegisterWindowMessageW(FINDMSGSTRINGW) };
        Find { dialog: HWND::default(), fr: Box::new(FINDREPLACEW::default()), what: Box::new([0; 256]), with: Box::new([0; 256]), message }
    }

    /// Opens Find (or Replace), seeded with the editor's selection.
    pub fn open(&mut self, owner: HWND, editor: HWND, replace: bool) {
        if !self.dialog.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.dialog);
            }
            self.dialog = HWND::default();
        }
        let (a, b) = selection(editor);
        if a != b && b - a < 200 {
            let text: Vec<u16> = get_text(editor).encode_utf16().collect();
            let s = &text[(a as usize).min(text.len())..(b as usize).min(text.len())];
            if !s.contains(&('\n' as u16)) {
                self.what.fill(0);
                self.what[..s.len()].copy_from_slice(s);
            }
        }
        *self.fr = FINDREPLACEW {
            lStructSize: std::mem::size_of::<FINDREPLACEW>() as u32,
            hwndOwner: owner,
            Flags: FR_DOWN,
            lpstrFindWhat: PWSTR(self.what.as_mut_ptr()),
            lpstrReplaceWith: PWSTR(self.with.as_mut_ptr()),
            wFindWhatLen: 256 * 2,
            wReplaceWithLen: 256 * 2,
            ..Default::default()
        };
        self.dialog = unsafe { if replace { ReplaceTextW(&mut *self.fr) } else { FindTextW(&mut *self.fr) } };
        if !self.dialog.0.is_null() {
            theme::apply_frame(self.dialog, theme::is_dark());
        }
    }

    fn what(&self) -> String {
        util::from_wide(&self.what[..])
    }

    /// Handles a message from the dialog. Returns true when something was found or replaced.
    pub fn handle(&mut self, editor: HWND) -> bool {
        let flags = self.fr.Flags;
        if flags.contains(FR_DIALOGTERM) {
            self.dialog = HWND::default();
            return false;
        }
        if flags.contains(FR_REPLACEALL) {
            let mut n = 0;
            set_selection(editor, 0, 0);
            while self.find(editor, true) {
                replace_selection(editor, &util::from_wide(&self.with[..]), true);
                n += 1;
                if n > 100_000 {
                    break;
                }
            }
            return n > 0;
        }
        if flags.contains(FR_REPLACE) {
            let (a, b) = selection(editor);
            if a != b {
                replace_selection(editor, &util::from_wide(&self.with[..]), true);
            }
            return self.find(editor, true);
        }
        if flags.contains(FR_FINDNEXT) {
            return self.find(editor, flags.contains(FR_DOWN));
        }
        false
    }

    /// Finds the next match (F3 repeats the last search).
    pub fn find(&mut self, editor: HWND, down: bool) -> bool {
        let what = self.what();
        if what.is_empty() {
            return false;
        }
        let w = util::wide(&what);
        let (a, b) = selection(editor);
        let range = if down { CHARRANGE { cpMin: b, cpMax: -1 } } else { CHARRANGE { cpMin: a, cpMax: 0 } };
        let mut ft = FINDTEXTEXW { chrg: range, lpstrText: PCWSTR(w.as_ptr()), chrgText: CHARRANGE::default() };
        let mut flags = 0u32;
        if down {
            flags |= FR_DOWN.0;
        }
        if self.fr.Flags.contains(FR_MATCHCASE) {
            flags |= FR_MATCHCASE.0;
        }
        if self.fr.Flags.contains(FR_WHOLEWORD) {
            flags |= FR_WHOLEWORD.0;
        }
        let r = send(editor, EM_FINDTEXTEXW, flags as usize, &mut ft as *mut _ as isize);
        if r < 0 {
            return false;
        }
        set_selection(editor, ft.chrgText.cpMin, ft.chrgText.cpMax);
        send(editor, EM_SCROLLCARET, 0, 0);
        true
    }
}
