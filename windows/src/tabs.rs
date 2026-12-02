// SPDX-License-Identifier: Apache-2.0
//! Tab controls with a flat look in light and dark mode. The standard tab control has no dark theme, so a
//! subclass paints it: the labels, an accent bar under the selected tab and, for closable tabs (open documents),
//! a × that closes the tab. Keyboard handling, hit testing and UI Automation stay those of the real control.

use crate::app::{push_event, UiEvent};
use crate::theme;
use crate::util::{self, send};
use windows::core::PWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

const SUBCLASS_ID: usize = 0x7AB5;

/// Creates a tab control. Closable tabs show a × and close on a middle click.
pub fn create(parent: HWND, id: i32, closable: bool, name: &str) -> HWND {
    let h = util::create_child(WC_TABCONTROLW, "", WS_TABSTOP | WS_CLIPSIBLINGS | WINDOW_STYLE(TCS_FOCUSONBUTTONDOWN), WINDOW_EX_STYLE(0), parent, id);
    unsafe {
        let _ = SetWindowSubclass(h, Some(proc), SUBCLASS_ID, closable as usize);
    }
    util::set_accessible(h, name, name.replace(' ', "").as_str());
    let pad_x = theme::px(if closable { 14 } else { 10 });
    send(h, TCM_SETPADDING, 0, ((theme::px(5) as isize) << 16) | pad_x as isize);
    h
}

/// Replaces the tabs with `labels`, keeping `selected` (clamped) selected.
pub fn set_items(h: HWND, labels: &[String], selected: i32) {
    let count = send(h, TCM_GETITEMCOUNT, 0, 0) as usize;
    let same = count == labels.len() && labels.iter().enumerate().all(|(i, l)| label(h, i as i32) == *l);
    if !same {
        send(h, TCM_DELETEALLITEMS, 0, 0);
        for (i, l) in labels.iter().enumerate() {
            let mut w = util::wide(l);
            let item = TCITEMW { mask: TCIF_TEXT, pszText: PWSTR(w.as_mut_ptr()), ..Default::default() };
            send(h, TCM_INSERTITEMW, i, &item as *const _ as isize);
        }
    }
    if !labels.is_empty() {
        send(h, TCM_SETCURSEL, selected.clamp(0, labels.len() as i32 - 1) as usize, 0);
    }
    unsafe {
        let _ = InvalidateRect(Some(h), None, true);
    }
}

pub fn selected(h: HWND) -> i32 {
    send(h, TCM_GETCURSEL, 0, 0) as i32
}

fn label(h: HWND, i: i32) -> String {
    let mut buf = [0u16; 260];
    let mut item = TCITEMW { mask: TCIF_TEXT, pszText: PWSTR(buf.as_mut_ptr()), cchTextMax: 260, ..Default::default() };
    if send(h, TCM_GETITEMW, i as usize, &mut item as *mut _ as isize) == 0 {
        return String::new();
    }
    util::from_wide(&buf)
}

fn item_rect(h: HWND, i: i32) -> RECT {
    let mut r = RECT::default();
    send(h, TCM_GETITEMRECT, i as usize, &mut r as *mut _ as isize);
    r
}

fn close_rect(r: &RECT) -> RECT {
    let s = theme::px(16);
    let cy = (r.top + r.bottom) / 2;
    RECT { left: r.right - s - theme::px(4), top: cy - s / 2, right: r.right - theme::px(4), bottom: cy + s / 2 }
}

fn hit(h: HWND, x: i32, y: i32) -> i32 {
    let mut info = TCHITTESTINFO { pt: POINT { x, y }, flags: TCHITTESTINFO_FLAGS(0) };
    send(h, TCM_HITTEST, 0, &mut info as *mut _ as isize) as i32
}

fn paint(h: HWND, closable: bool) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(h, &mut ps);
        let rc = util::client_rect(h);
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, rc.right.max(1), rc.bottom.max(1));
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));
        let p = theme::palette();
        theme::fill(mem, &rc, p.panel);
        let old_font = SelectObject(mem, HGDIOBJ(theme::with(|t| t.font).0));
        SetBkMode(mem, TRANSPARENT);
        let sel = selected(h);
        let count = send(h, TCM_GETITEMCOUNT, 0, 0) as i32;
        // Bottom border across the strip.
        theme::fill(mem, &RECT { left: 0, top: rc.bottom - 1, right: rc.right, bottom: rc.bottom }, p.border);
        for i in 0..count {
            let mut r = item_rect(h, i);
            r.bottom = rc.bottom;
            if i == sel {
                theme::fill(mem, &RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom - 1 }, p.editor);
                theme::fill(mem, &RECT { left: r.left + theme::px(4), top: r.bottom - theme::px(3), right: r.right - theme::px(4), bottom: r.bottom }, p.accent);
            }
            SetTextColor(mem, if i == sel { p.text } else { p.subtle });
            let mut text = util::wide(&label(h, i));
            text.pop();
            let mut tr = RECT { left: r.left + theme::px(10), top: r.top, right: if closable { r.right - theme::px(22) } else { r.right - theme::px(6) }, bottom: r.bottom };
            DrawTextW(mem, &mut text, &mut tr, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS | DT_NOPREFIX);
            if closable {
                let cr = close_rect(&r);
                let mut x = util::wide("×");
                x.pop();
                let mut xr = cr;
                SetTextColor(mem, p.subtle);
                DrawTextW(mem, &mut x, &mut xr, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX);
            }
        }
        let _ = BitBlt(hdc, 0, 0, rc.right, rc.bottom, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_font);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
        let _ = EndPaint(h, &ps);
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _id: usize, closable: usize) -> LRESULT {
    let closable = closable != 0;
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            paint(h, closable);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN if closable => {
            let (x, y) = util::point_from_lparam(l);
            let i = hit(h, x, y);
            if i >= 0 {
                let cr = close_rect(&item_rect(h, i));
                if x >= cr.left && x < cr.right && y >= cr.top && y < cr.bottom {
                    push_event(UiEvent::CloseTab(i as usize));
                    return LRESULT(0);
                }
            }
        }
        WM_MBUTTONUP if closable => {
            let (x, y) = util::point_from_lparam(l);
            let i = hit(h, x, y);
            if i >= 0 {
                push_event(UiEvent::CloseTab(i as usize));
                return LRESULT(0);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}
