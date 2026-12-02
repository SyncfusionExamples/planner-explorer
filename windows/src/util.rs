// SPDX-License-Identifier: Apache-2.0
//! Small Win32 helpers: wide strings, window text, message boxes, control creation, shell actions, file pickers,
//! accessibility names and the console for `--selftest`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Console::{AllocConsole, AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{AutomationId_Property_GUID, CAccPropServices, IAccPropServices, PROPID_ACC_HELP, PROPID_ACC_NAME};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, ShellExecuteW, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A NUL-terminated UTF-16 copy of `s`.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The text of a NUL-terminated (or full) UTF-16 buffer.
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Reads a `PWSTR` allocated with `CoTaskMemAlloc` and frees it.
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

pub fn hinstance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|h| HINSTANCE(h.0)).unwrap_or_default() }
}

pub fn loword(v: usize) -> u16 {
    (v & 0xFFFF) as u16
}

pub fn hiword(v: usize) -> u16 {
    ((v >> 16) & 0xFFFF) as u16
}

/// Signed x and y from an `LPARAM` (mouse messages).
pub fn point_from_lparam(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32)
}

pub fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

pub fn post(h: HWND, msg: u32, w: usize, l: isize) -> bool {
    unsafe { PostMessageW(Some(h), msg, WPARAM(w), LPARAM(l)).is_ok() }
}

pub fn get_text(h: HWND) -> String {
    let n = unsafe { GetWindowTextLengthW(h) };
    if n <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; n as usize + 1];
    let got = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..got.max(0) as usize])
}

pub fn set_text(h: HWND, s: &str) {
    let w = wide(s);
    unsafe {
        let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
    }
}

/// Sets the text only when it differs (avoids flicker and needless change notifications).
pub fn set_text_if_changed(h: HWND, s: &str) {
    if get_text(h) != s {
        set_text(h, s);
    }
}

pub fn show(h: HWND, visible: bool) {
    unsafe {
        let _ = ShowWindow(h, if visible { SW_SHOWNA } else { SW_HIDE });
    }
}

pub fn is_visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

pub fn enable(h: HWND, on: bool) {
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(h, on);
    }
}

pub fn move_window(h: HWND, x: i32, y: i32, w: i32, hgt: i32) {
    unsafe {
        let _ = SetWindowPos(h, None, x, y, w.max(0), hgt.max(0), SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub fn client_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut r);
    }
    r
}

pub fn set_font(h: HWND, font: windows::Win32::Graphics::Gdi::HFONT) {
    send(h, WM_SETFONT, font.0 as usize, 1);
}

pub fn focus(h: HWND) {
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(h));
    }
}

pub fn focused() -> HWND {
    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() }
}

/// Creates a child control. `id` becomes the control id (and its default AutomationId).
pub fn create_child(class: PCWSTR, text: &str, style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, parent: HWND, id: i32) -> HWND {
    let t = wide(text);
    unsafe {
        CreateWindowExW(
            ex,
            class,
            PCWSTR(t.as_ptr()),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as isize as *mut _)),
            Some(hinstance()),
            None,
        )
        .unwrap_or_default()
    }
}

pub fn button(parent: HWND, id: i32, text: &str) -> HWND {
    create_child(windows::core::w!("BUTTON"), text, WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), WINDOW_EX_STYLE(0), parent, id)
}

pub fn label(parent: HWND, id: i32, text: &str) -> HWND {
    create_child(windows::core::w!("STATIC"), text, WINDOW_STYLE(0x0100 /* SS_NOTIFY: tooltips and clicks */), WINDOW_EX_STYLE(0), parent, id)
}

/// Writes a line to the debugger output (the app has no console).
pub fn debug_log(text: &str) {
    let w = wide(&format!("{text}\n"));
    unsafe { windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(PCWSTR(w.as_ptr())) };
}

pub fn control_id(h: HWND) -> i32 {
    unsafe { GetDlgCtrlID(h) }
}

// ---------------------------------------------------------------------------------------------------------------
// Message boxes

pub fn message(owner: HWND, text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let t = wide(text);
    let c = wide("Planner Explorer");
    unsafe { MessageBoxW(Some(owner), PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), flags) }
}

pub fn info(owner: HWND, text: &str) {
    message(owner, text, MB_OK | MB_ICONINFORMATION);
}

pub fn error(owner: HWND, text: &str) {
    message(owner, text, MB_OK | MB_ICONWARNING);
}

/// OK/Cancel question; true when the user chose OK (or Yes).
pub fn confirm(owner: HWND, text: &str) -> bool {
    let r = message(owner, text, MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2);
    r == IDOK || r == IDYES
}

pub fn yes_no(owner: HWND, text: &str) -> bool {
    message(owner, text, MB_YESNO | MB_ICONQUESTION) == IDYES
}

// ---------------------------------------------------------------------------------------------------------------
// Shell

/// Opens a file, folder or URL with its default app.
pub fn shell_open(target: &str) {
    let t = HSTRING::from(target);
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), &t, None, None, SW_SHOWNORMAL);
    }
}

/// Opens Explorer with `path` selected.
pub fn reveal_in_explorer(path: &Path) {
    let args = HSTRING::from(format!("/select,\"{}\"", path.display()));
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), windows::core::w!("explorer.exe"), &args, None, SW_SHOWNORMAL);
    }
}

/// A folder picker (repo selection).
pub fn pick_folder(owner: HWND, title: &str) -> Option<PathBuf> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dlg.GetOptions().ok()?;
        dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        dlg.SetTitle(&HSTRING::from(title)).ok()?;
        dlg.Show(Some(owner)).ok()?;
        let item = dlg.GetResult().ok()?;
        let p = take_pwstr(item.GetDisplayName(SIGDN_FILESYSPATH).ok()?);
        (!p.is_empty()).then(|| PathBuf::from(p))
    }
}

/// A multi-select file picker that offers one file type entry (`type_name` with `extensions`, without dots) and
/// "All files". `note` is shown as a line of text in the dialog.
pub fn pick_files_typed(owner: HWND, title: &str, note: &str, type_name: &str, extensions: &[&str]) -> Vec<PathBuf> {
    use windows::core::Interface;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::IFileDialogCustomize;
    let mut out = Vec::new();
    let spec: String = extensions.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
    let name = wide(&format!("{type_name} ({})", extensions.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(", ")));
    let spec_w = wide(&spec);
    let all_name = wide("All files (*.*)");
    let all_spec = wide("*.*");
    let filters = [
        COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec_w.as_ptr()) },
        COMDLG_FILTERSPEC { pszName: PCWSTR(all_name.as_ptr()), pszSpec: PCWSTR(all_spec.as_ptr()) },
    ];
    unsafe {
        let Ok(dlg) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        let Ok(opts) = dlg.GetOptions() else { return out };
        let _ = dlg.SetOptions(opts | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        let _ = dlg.SetTitle(&HSTRING::from(title));
        let _ = dlg.SetFileTypes(&filters);
        let _ = dlg.SetFileTypeIndex(1);
        if !note.is_empty() {
            if let Ok(c) = dlg.cast::<IFileDialogCustomize>() {
                let _ = c.AddText(1, &HSTRING::from(note));
            }
        }
        if dlg.Show(Some(owner)).is_err() {
            return out;
        }
        let Ok(items) = dlg.GetResults() else { return out };
        let n = items.GetCount().unwrap_or(0);
        for i in 0..n {
            if let Ok(item) = items.GetItemAt(i) {
                if let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                    let s = take_pwstr(p);
                    if !s.is_empty() {
                        out.push(PathBuf::from(s));
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Tooltips

/// A tooltip control for the children of `parent`.
pub fn tooltip(parent: HWND) -> HWND {
    use windows::Win32::UI::Controls::{TOOLTIPS_CLASSW, TTM_SETMAXTIPWIDTH, TTS_ALWAYSTIP, TTS_NOPREFIX};
    let tip = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            PCWSTR::null(),
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            Some(parent),
            None,
            Some(hinstance()),
            None,
        )
        .unwrap_or_default()
    };
    send(tip, TTM_SETMAXTIPWIDTH, 0, crate::theme::px(420) as isize);
    tip
}

/// Adds `ctrl` (a child of `parent`) to `tip` with `text`, or updates its text.
pub fn set_tooltip(tip: HWND, parent: HWND, ctrl: HWND, text: &str) {
    use windows::Win32::UI::Controls::{TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_UPDATETIPTEXTW, TTTOOLINFOW};
    let mut t = wide(text);
    let ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_IDISHWND | TTF_SUBCLASS,
        hwnd: parent,
        uId: ctrl.0 as usize,
        lpszText: PWSTR(t.as_mut_ptr()),
        ..Default::default()
    };
    // Adding a tool that exists fails; then its text is updated.
    if send(tip, TTM_ADDTOOLW, 0, &ti as *const _ as isize) == 0 {
        send(tip, TTM_UPDATETIPTEXTW, 0, &ti as *const _ as isize);
    }
}

/// The width of `text` in `font`, in pixels.
pub fn text_width(text: &str, font: windows::Win32::Graphics::Gdi::HFONT) -> i32 {
    use windows::Win32::Graphics::Gdi::*;
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut sz = windows::Win32::Foundation::SIZE::default();
    unsafe {
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let _ = GetTextExtentPoint32W(dc, &w, &mut sz);
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
    }
    sz.cx
}

/// Shows `bitmap` (a premultiplied 32-bit icon) on a push button, left of its text, or centred when the button has
/// no text; `None` removes the image. An image list keeps the alpha channel: with `BM_SETIMAGE`, themed buttons
/// whose text is empty (the icon-only quick actions and attach buttons) drew nothing at all.
pub fn set_button_bitmap(button: HWND, bitmap: Option<windows::Win32::Graphics::Gdi::HBITMAP>) {
    use windows::Win32::Graphics::Gdi::{GetObjectW, BITMAP, HGDIOBJ};
    use windows::Win32::UI::Controls::{ImageList_Add, ImageList_Create, ImageList_Destroy, BCM_GETIMAGELIST, BCM_SETIMAGELIST, BUTTON_IMAGELIST, ILC_COLOR32};
    let mut old = BUTTON_IMAGELIST::default();
    send(button, BCM_GETIMAGELIST, 0, &mut old as *mut _ as isize);
    let mut new = BUTTON_IMAGELIST::default();
    if let Some(b) = bitmap {
        let mut bm = BITMAP::default();
        unsafe {
            GetObjectW(HGDIOBJ(b.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
            let il = ImageList_Create(bm.bmWidth, bm.bmHeight, ILC_COLOR32, 1, 0);
            if !il.is_invalid() && ImageList_Add(il, b, None) >= 0 {
                new.himl = il;
            }
        }
    }
    new.uAlign = image_align(button);
    send(button, BCM_SETIMAGELIST, 0, &new as *const _ as isize);
    if !old.himl.is_invalid() {
        unsafe {
            let _ = ImageList_Destroy(Some(old.himl));
        }
    }
}

fn image_align(button: HWND) -> windows::Win32::UI::Controls::BUTTON_IMAGELIST_ALIGN {
    use windows::Win32::UI::Controls::{BUTTON_IMAGELIST_ALIGN_CENTER, BUTTON_IMAGELIST_ALIGN_LEFT};
    if get_text(button).is_empty() {
        BUTTON_IMAGELIST_ALIGN_CENTER
    } else {
        BUTTON_IMAGELIST_ALIGN_LEFT
    }
}

/// Sets a button's text (when it differs) and keeps its image beside the text, or centred when the text is empty.
pub fn set_button_text(button: HWND, s: &str) {
    use windows::Win32::UI::Controls::{BCM_GETIMAGELIST, BCM_SETIMAGELIST, BUTTON_IMAGELIST};
    if get_text(button) == s {
        return;
    }
    set_text(button, s);
    let mut il = BUTTON_IMAGELIST::default();
    if send(button, BCM_GETIMAGELIST, 0, &mut il as *mut _ as isize) != 0 && !il.himl.is_invalid() {
        il.uAlign = image_align(button);
        send(button, BCM_SETIMAGELIST, 0, &il as *const _ as isize);
    }
}

/// A multi-select file picker (attachments, files for the assistant).
pub fn pick_files(owner: HWND, title: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let Ok(dlg) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        let Ok(opts) = dlg.GetOptions() else { return out };
        let _ = dlg.SetOptions(opts | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        let _ = dlg.SetTitle(&HSTRING::from(title));
        if dlg.Show(Some(owner)).is_err() {
            return out;
        }
        let Ok(items) = dlg.GetResults() else { return out };
        let n = items.GetCount().unwrap_or(0);
        for i in 0..n {
            if let Ok(item) = items.GetItemAt(i) {
                if let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                    let s = take_pwstr(p);
                    if !s.is_empty() {
                        out.push(PathBuf::from(s));
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Accessibility

thread_local! {
    static ACC: RefCell<Option<IAccPropServices>> = const { RefCell::new(None) };
}

const OBJID_CLIENT: u32 = 0xFFFF_FFFC;
const CHILDID_SELF: u32 = 0;

/// Sets the accessible Name and the UI Automation AutomationId of a control (Direct Annotation). UI tests find
/// controls by these. Controls also keep their numeric control id, which UIA reports when no AutomationId is set.
pub fn set_accessible(h: HWND, name: &str, automation_id: &str) {
    ACC.with(|acc| {
        let mut acc = acc.borrow_mut();
        if acc.is_none() {
            *acc = unsafe { CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER).ok() };
        }
        if let Some(a) = acc.as_ref() {
            unsafe {
                let _ = a.SetHwndPropStr(h, OBJID_CLIENT, CHILDID_SELF, PROPID_ACC_NAME, &HSTRING::from(name));
                let _ = a.SetHwndPropStr(h, OBJID_CLIENT, CHILDID_SELF, AutomationId_Property_GUID, &HSTRING::from(automation_id));
            }
        }
    });
}

/// Sets a control's accessible Help (UI Automation HelpText), for example to the text of its tooltip, so screen
/// readers and UI tests can read it without hovering.
pub fn set_accessible_help(h: HWND, help: &str) {
    ACC.with(|acc| {
        let mut acc = acc.borrow_mut();
        if acc.is_none() {
            *acc = unsafe { CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER).ok() };
        }
        if let Some(a) = acc.as_ref() {
            unsafe {
                let _ = a.SetHwndPropStr(h, OBJID_CLIENT, CHILDID_SELF, PROPID_ACC_HELP, &HSTRING::from(help));
            }
        }
    });
}

/// Sets only the UI Automation AutomationId of a control. Use it for labels whose text changes (status bar, banner,
/// cost): their accessible Name then stays the live window text, which screen readers and UI tests read.
pub fn set_automation_id(h: HWND, automation_id: &str) {
    ACC.with(|acc| {
        let mut acc = acc.borrow_mut();
        if acc.is_none() {
            *acc = unsafe { CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER).ok() };
        }
        if let Some(a) = acc.as_ref() {
            unsafe {
                let _ = a.SetHwndPropStr(h, OBJID_CLIENT, CHILDID_SELF, AutomationId_Property_GUID, &HSTRING::from(automation_id));
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------
// Console for --selftest

fn handle_ok(h: windows::core::Result<HANDLE>) -> bool {
    matches!(h, Ok(h) if !h.is_invalid() && !h.0.is_null())
}

/// Makes `println!` reach a console: the parent's (when started from cmd or PowerShell) or a new one. When stdout
/// is already redirected (a pipe from Git Bash, a file), it is left alone.
pub fn attach_console() {
    unsafe {
        if handle_ok(GetStdHandle(STD_OUTPUT_HANDLE)) {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            let _ = AllocConsole();
        }
        let out = CreateFileW(
            windows::core::w!("CONOUT$"),
            (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        );
        if let Ok(h) = out {
            let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
            let _ = SetStdHandle(STD_ERROR_HANDLE, h);
        }
    }
    // Start on a fresh line after the shell prompt the parent console already printed.
    println!();
}

/// Formats a byte count for the attachment list.
pub fn format_size(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

