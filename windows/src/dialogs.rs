// SPDX-License-Identifier: Apache-2.0
//! Small modal dialogs: a one-line text prompt (new item title, rename, description) and the Third-Party
//! Licenses viewer. They use an in-memory dialog template with no controls; the controls are created in
//! `WM_INITDIALOG`, so there is no resource script to keep in sync.

use crate::theme::{self, Kind, Surface};
use crate::util::{self, send, wide};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::WindowsAndMessaging::*;

/// An empty dialog template (title, font and size in dialog units) for `DialogBoxIndirectParamW` and property
/// sheet pages. Returned as `u32`s so it is DWORD-aligned.
pub fn template(title: &str, cx: i16, cy: i16, style: u32) -> Vec<u32> {
    let mut w: Vec<u16> = Vec::new();
    // Property sheet pages are child dialogs; everything else is a modal popup.
    let style = if style & WS_CHILD.0 != 0 {
        style | DS_SETFONT as u32 | DS_CONTROL as u32
    } else {
        style | DS_SETFONT as u32 | DS_MODALFRAME as u32 | WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0
    };
    w.extend_from_slice(&[(style & 0xFFFF) as u16, (style >> 16) as u16]);
    w.extend_from_slice(&[0, 0]); // extended style
    w.push(0); // no controls
    w.extend_from_slice(&[0, 0, cx as u16, cy as u16]); // x, y, cx, cy
    w.push(0); // no menu
    w.push(0); // default class
    w.extend(title.encode_utf16());
    w.push(0);
    w.push(9); // point size
    let face = theme::with(|t| t.ui_face.clone());
    w.extend(face.encode_utf16());
    w.push(0);
    if w.len() % 2 == 1 {
        w.push(0);
    }
    w.chunks(2).map(|c| c[0] as u32 | (c[1] as u32) << 16).collect()
}

struct Prompt {
    label: String,
    value: String,
    ok_text: String,
    result: Option<String>,
    automation: String,
}

const ID_LABEL: i32 = 100;
const ID_EDIT: i32 = 101;

/// Asks for one line of text. Returns None when cancelled.
pub fn prompt(owner: HWND, title: &str, label: &str, initial: &str, ok_text: &str, automation: &str) -> Option<String> {
    let mut state = Prompt { label: label.into(), value: initial.into(), ok_text: ok_text.into(), result: None, automation: automation.into() };
    let tpl = template(title, 260, 70, 0);
    unsafe {
        DialogBoxIndirectParamW(Some(util::hinstance()), tpl.as_ptr() as *const DLGTEMPLATE, Some(owner), Some(prompt_proc), LPARAM(&mut state as *mut Prompt as isize));
    }
    state.result
}

fn center_on_owner(h: HWND, w: i32, hgt: i32) {
    unsafe {
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        let mut r = RECT::default();
        if owner.0.is_null() || GetWindowRect(owner, &mut r).is_err() {
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
        let x = r.left + (r.right - r.left - w) / 2;
        let y = r.top + (r.bottom - r.top - hgt) / 3;
        let _ = SetWindowPos(h, None, x, y, w, hgt, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Sizes a dialog so its client area is `cw` × `ch` pixels and centres it on its owner.
pub fn size_dialog(h: HWND, cw: i32, ch: i32) {
    unsafe {
        let mut r = RECT { left: 0, top: 0, right: cw, bottom: ch };
        let style = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        let _ = windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi(&mut r, style, false, ex, theme::dpi_of(h));
        center_on_owner(h, r.right - r.left, r.bottom - r.top);
    }
}

unsafe extern "system" fn prompt_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            unsafe { SetWindowLongPtrW(h, GWLP_USERDATA, l.0) };
            let st = unsafe { &mut *(l.0 as *mut Prompt) };
            theme::apply_frame(h, theme::is_dark());
            let font = theme::with(|t| t.font);
            let px = theme::px;
            let (cw, ch) = (px(420), px(128));
            size_dialog(h, cw, ch);
            let lab = util::create_child(windows::core::w!("STATIC"), &st.label, WINDOW_STYLE(0), WINDOW_EX_STYLE(0), h, ID_LABEL);
            util::move_window(lab, px(12), px(12), cw - px(24), px(20));
            let edit = util::create_child(
                windows::core::w!("EDIT"),
                &st.value,
                WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                WINDOW_EX_STYLE(0),
                h,
                ID_EDIT,
            );
            util::move_window(edit, px(12), px(36), cw - px(24), px(26));
            util::set_accessible(edit, st.label.trim_end_matches(':'), &st.automation);
            theme::style_control(edit, Kind::Cfd);
            let ok = util::create_child(windows::core::w!("BUTTON"), &st.ok_text, WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), WINDOW_EX_STYLE(0), h, IDOK.0);
            let cancel = util::button(h, IDCANCEL.0, "Cancel");
            util::move_window(ok, cw - px(12 + 90 + 8 + 90), ch - px(42), px(90), px(30));
            util::move_window(cancel, cw - px(12 + 90), ch - px(42), px(90), px(30));
            for c in [lab, edit, ok, cancel] {
                util::set_font(c, font);
            }
            for c in [ok, cancel] {
                theme::style_control(c, Kind::Explorer);
            }
            util::focus(edit);
            send(edit, EM_SETSEL, 0, -1);
            0 // focus set manually
        }
        WM_COMMAND => {
            let id = util::loword(w.0) as i32;
            let st = unsafe { &mut *(GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Prompt) };
            if id == IDOK.0 {
                let edit = unsafe { GetDlgItem(Some(h), ID_EDIT).unwrap_or_default() };
                st.result = Some(util::get_text(edit));
                unsafe {
                    let _ = EndDialog(h, 1);
                }
                return 1;
            }
            if id == IDCANCEL.0 {
                unsafe {
                    let _ = EndDialog(h, 0);
                }
                return 1;
            }
            0
        }
        m if theme::is_ctl_color(m) => theme::ctl_color(m, w, Surface::Window).0,
        WM_ERASEBKGND => {
            let r = util::client_rect(h);
            theme::fill(windows::Win32::Graphics::Gdi::HDC(w.0 as *mut _), &r, theme::palette().window);
            1
        }
        _ => 0,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Third-Party Licenses

const LICENSES: &str = include_str!("../../THIRD_PARTY_LICENSES.md");

/// Help › Third-Party Licenses: the generated `THIRD_PARTY_LICENSES.md`, read-only.
pub fn show_licenses(owner: HWND) {
    let tpl = template("Third-Party Licenses", 400, 300, WS_THICKFRAME.0);
    unsafe {
        DialogBoxIndirectParamW(Some(util::hinstance()), tpl.as_ptr() as *const DLGTEMPLATE, Some(owner), Some(licenses_proc), LPARAM(0));
    }
}

const ID_TEXT: i32 = 100;

fn layout_licenses(h: HWND) {
    let r = util::client_rect(h);
    let px = theme::px;
    unsafe {
        if let Ok(t) = GetDlgItem(Some(h), ID_TEXT) {
            util::move_window(t, px(10), px(10), r.right - px(20), r.bottom - px(60));
        }
        if let Ok(b) = GetDlgItem(Some(h), IDOK.0) {
            util::move_window(b, r.right - px(100), r.bottom - px(42), px(90), px(30));
        }
    }
}

unsafe extern "system" fn licenses_proc(h: HWND, msg: u32, w: WPARAM, _l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            theme::apply_frame(h, theme::is_dark());
            size_dialog(h, theme::px(760), theme::px(560));
            let text = LICENSES.replace("\r\n", "\n").replace('\n', "\r\n");
            let edit = util::create_child(
                windows::core::w!("EDIT"),
                "",
                WS_TABSTOP | WS_VSCROLL | WS_BORDER | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32),
                WINDOW_EX_STYLE(0),
                h,
                ID_TEXT,
            );
            send(edit, EM_SETLIMITTEXT, 0, 0);
            let wtext = wide(&text);
            unsafe {
                let _ = SetWindowTextW(edit, PCWSTR(wtext.as_ptr()));
            }
            util::set_accessible(edit, "Third-party licenses", "LicensesText");
            let ok = util::create_child(windows::core::w!("BUTTON"), "Close", WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), WINDOW_EX_STYLE(0), h, IDOK.0);
            let mono = theme::with(|t| t.font_mono);
            util::set_font(edit, mono);
            util::set_font(ok, theme::with(|t| t.font));
            theme::style_control(edit, Kind::Explorer);
            theme::style_control(ok, Kind::Explorer);
            layout_licenses(h);
            1
        }
        WM_SIZE => {
            layout_licenses(h);
            0
        }
        WM_COMMAND => {
            let id = util::loword(w.0) as i32;
            if id == IDOK.0 || id == IDCANCEL.0 {
                unsafe {
                    let _ = EndDialog(h, 0);
                }
                return 1;
            }
            0
        }
        m if theme::is_ctl_color(m) => theme::ctl_color(m, w, Surface::Window).0,
        _ => 0,
    }
}
