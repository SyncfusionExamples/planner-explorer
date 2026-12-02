// SPDX-License-Identifier: Apache-2.0
//! DPI scaling, fonts, colours and dark mode.
//!
//! Dark mode follows the system setting (`AppsUseLightTheme`). The title bar uses `DWMWA_USE_IMMERSIVE_DARK_MODE`
//! and, on Windows 11, the Mica backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`). Common controls get the system's dark
//! themes through `SetWindowTheme("DarkMode_Explorer")` and friends; menus and scroll bars follow once the app
//! opts in with uxtheme's `SetPreferredAppMode`. Plain controls are coloured through `WM_CTLCOLOR*`, which panels
//! and dialogs answer with [`ctl_color`].
//!
//! The current theme lives in a thread-local so window procedures can read it without borrowing the app state.

use crate::util::{send, wide};
use std::cell::RefCell;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

/// Colours for one appearance.
#[derive(Clone, Copy)]
pub struct Palette {
    pub window: COLORREF,
    pub panel: COLORREF,
    pub sidebar: COLORREF,
    pub editor: COLORREF,
    pub text: COLORREF,
    pub subtle: COLORREF,
    pub border: COLORREF,
    pub accent: COLORREF,
    pub selection: COLORREF,
    pub banner: COLORREF,
    pub error: COLORREF,
}

const LIGHT: Palette = Palette {
    window: COLORREF(0x00F9F9F9),
    panel: COLORREF(0x00FFFFFF),
    sidebar: COLORREF(0x00F3F3F3),
    editor: COLORREF(0x00FFFFFF),
    text: COLORREF(0x001B1B1B),
    subtle: COLORREF(0x00666666),
    border: COLORREF(0x00E0E0E0),
    accent: COLORREF(0x008C8C1C), // #1C8C8C
    selection: COLORREF(0x00F0E6CC),
    banner: COLORREF(0x00D9F2FF), // #FFF2D9
    error: COLORREF(0x002B1BC4),
};

const DARK: Palette = Palette {
    window: COLORREF(0x00202020),
    panel: COLORREF(0x00272727),
    sidebar: COLORREF(0x001F1F1F),
    editor: COLORREF(0x001E1E1E),
    text: COLORREF(0x00E8E8E8),
    subtle: COLORREF(0x00A8A8A8),
    border: COLORREF(0x003C3C3C),
    accent: COLORREF(0x00C2C24C), // #4CC2C2
    selection: COLORREF(0x00504A2A),
    banner: COLORREF(0x00203A4A),
    error: COLORREF(0x006B6BFF),
};

/// Fonts and brushes for the current DPI and appearance.
pub struct Theme {
    pub dark: bool,
    pub dpi: u32,
    pub p: Palette,
    pub ui_face: String,
    pub font: HFONT,
    pub font_bold: HFONT,
    pub font_title: HFONT,
    pub font_small: HFONT,
    pub font_mono: HFONT,
    pub font_icons: HFONT,
    pub brush_window: HBRUSH,
    pub brush_panel: HBRUSH,
    pub brush_sidebar: HBRUSH,
    pub brush_editor: HBRUSH,
    pub brush_banner: HBRUSH,
    pub brush_border: HBRUSH,
    pub brush_accent: HBRUSH,
}

thread_local! {
    static THEME: RefCell<Option<Theme>> = const { RefCell::new(None) };
}

/// Runs `f` with the current theme.
pub fn with<R>(f: impl FnOnce(&Theme) -> R) -> R {
    THEME.with(|t| {
        let mut t = t.borrow_mut();
        if t.is_none() {
            *t = Some(Theme::new(96, system_is_dark()));
        }
        f(t.as_ref().unwrap())
    })
}

pub fn is_dark() -> bool {
    with(|t| t.dark)
}

pub fn palette() -> Palette {
    with(|t| t.p)
}

/// Scales a length in device-independent pixels to the current DPI.
pub fn px(dip: i32) -> i32 {
    with(|t| scale(dip, t.dpi))
}

pub fn scale(dip: i32, dpi: u32) -> i32 {
    (dip as i64 * dpi as i64 / 96) as i32
}

/// Rebuilds fonts and brushes for a new DPI or appearance. Icon bitmaps are drawn again on next use.
pub fn rebuild(dpi: u32, dark: bool) {
    // Icon bitmaps are drawn for one size and colour; menus and buttons still hold the old ones until the app
    // gives them new ones (App::apply_theme), which then frees these.
    crate::icons::retire_all();
    // High contrast mode supplies its own colours: don't force dark styling.
    let dark = dark && !high_contrast();
    THEME.with(|t| {
        let old = t.borrow_mut().take();
        *t.borrow_mut() = Some(Theme::new(dpi, dark));
        if let Some(old) = old {
            old.destroy();
        }
    });
}

pub fn dpi_of(hwnd: HWND) -> u32 {
    let d = unsafe { GetDpiForWindow(hwnd) };
    if d == 0 {
        96
    } else {
        d
    }
}

fn make_font(face: &str, pt: i32, weight: i32, dpi: u32) -> HFONT {
    let f = wide(face);
    let height = -(pt as i64 * dpi as i64 / 72) as i32;
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(f.as_ptr()),
        )
    }
}

/// True when the system has a font with this face name (no substitution happened).
pub fn font_exists(face: &str) -> bool {
    unsafe {
        let font = make_font(face, 9, 400, 96);
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, HGDIOBJ(font.0));
        let mut buf = [0u16; 64];
        let n = GetTextFaceW(dc, Some(&mut buf));
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(HGDIOBJ(font.0));
        n > 0 && String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1).min(63)]).eq_ignore_ascii_case(face)
    }
}

pub fn pick_face(candidates: &[&str]) -> String {
    for c in candidates {
        if font_exists(c) {
            return c.to_string();
        }
    }
    candidates.last().unwrap().to_string()
}

impl Theme {
    fn new(dpi: u32, dark: bool) -> Theme {
        // Segoe UI Variable on Windows 11, Segoe UI on Windows 10.
        let ui = pick_face(&["Segoe UI Variable Text", "Segoe UI"]);
        let title = if ui == "Segoe UI Variable Text" { "Segoe UI Variable Display".to_string() } else { ui.clone() };
        let mono = pick_face(&["Cascadia Mono", "Consolas"]);
        let icons = pick_face(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]);
        let p = if dark { DARK } else { LIGHT };
        unsafe {
            Theme {
                dark,
                dpi,
                p,
                font: make_font(&ui, 9, 400, dpi),
                font_bold: make_font(&ui, 9, 600, dpi),
                font_title: make_font(&title, 13, 600, dpi),
                font_small: make_font(&ui, 8, 400, dpi),
                font_mono: make_font(&mono, 10, 400, dpi),
                font_icons: make_font(&icons, 10, 400, dpi),
                ui_face: ui,
                brush_window: CreateSolidBrush(p.window),
                brush_panel: CreateSolidBrush(p.panel),
                brush_sidebar: CreateSolidBrush(p.sidebar),
                brush_editor: CreateSolidBrush(p.editor),
                brush_banner: CreateSolidBrush(p.banner),
                brush_border: CreateSolidBrush(p.border),
                brush_accent: CreateSolidBrush(p.accent),
            }
        }
    }

    fn destroy(self) {
        unsafe {
            for f in [self.font, self.font_bold, self.font_title, self.font_small, self.font_mono, self.font_icons] {
                let _ = DeleteObject(HGDIOBJ(f.0));
            }
            for b in [self.brush_window, self.brush_panel, self.brush_sidebar, self.brush_editor, self.brush_banner, self.brush_border, self.brush_accent] {
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// System appearance

/// True when a high contrast theme is on. The app then uses system colours and doesn't force dark styling or Mica.
pub fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let ok = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok();
    ok && (hc.dwFlags & HCF_HIGHCONTRASTON) == HCF_HIGHCONTRASTON
}

/// True when Windows is set to dark mode for apps (never in high contrast, which has its own colours).
pub fn system_is_dark() -> bool {
    if high_contrast() {
        return false;
    }
    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = wide("AppsUseLightTheme");
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok() && value == 0
}

type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
type AllowDarkModeForWindow = unsafe extern "system" fn(HWND, i32) -> i32;
type RefreshPolicy = unsafe extern "system" fn();

fn uxtheme_ordinal(ordinal: u16) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe {
        let lib = LoadLibraryW(windows::core::w!("uxtheme.dll")).ok()?;
        GetProcAddress(lib, PCSTR(ordinal as usize as *const u8))
    }
}

/// Lets menus, scroll bars and context menus follow the system's dark mode (uxtheme ordinals 135 and 104; they
/// exist on Windows 10 1903 and later and are ignored where missing).
pub fn init_app_dark_mode() {
    unsafe {
        if let Some(f) = uxtheme_ordinal(135) {
            let set: SetPreferredAppMode = std::mem::transmute(f);
            set(1); // AllowDark: follow the system
        }
        if let Some(f) = uxtheme_ordinal(104) {
            let refresh: RefreshPolicy = std::mem::transmute(f);
            refresh();
        }
    }
}

fn allow_dark_for_window(hwnd: HWND, dark: bool) {
    unsafe {
        if let Some(f) = uxtheme_ordinal(133) {
            let allow: AllowDarkModeForWindow = std::mem::transmute(f);
            allow(hwnd, dark as i32);
        }
    }
}

/// The dark title bar and, on Windows 11, the Mica backdrop for a top-level window.
pub fn apply_frame(hwnd: HWND, dark: bool) {
    allow_dark_for_window(hwnd, dark);
    let on: i32 = dark as i32;
    unsafe {
        // Attribute 20 on Windows 10 20H1+ and Windows 11; 19 on earlier Windows 10 builds.
        if DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const i32 as *const _, 4).is_err() {
            let _ = DwmSetWindowAttribute(hwnd, windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(19), &on as *const i32 as *const _, 4);
        }
        // DWMSBT_MAINWINDOW (Mica), or DWMSBT_AUTO in high contrast mode. Fails harmlessly on Windows 10.
        let mica: i32 = if high_contrast() { 0 } else { 2 };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &mica as *const i32 as *const _, 4);
    }
}

/// What kind of control a window is, for picking its visual style.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Tree views, list views, list boxes, scroll bars and push buttons.
    Explorer,
    /// Combo boxes and edits.
    Cfd,
    /// List view headers.
    Header,
    /// Check boxes, radio buttons and group boxes: their text colour can't be changed under visual styles, so in
    /// dark mode they use the classic look and `WM_CTLCOLORSTATIC` colours.
    CheckLike,
}

/// Gives a control the visual style for the current appearance.
pub fn style_control(hwnd: HWND, kind: Kind) {
    let dark = is_dark();
    allow_dark_for_window(hwnd, dark);
    unsafe {
        let _ = match (kind, dark) {
            (Kind::Explorer, true) => SetWindowTheme(hwnd, windows::core::w!("DarkMode_Explorer"), PCWSTR::null()),
            (Kind::Explorer, false) => SetWindowTheme(hwnd, windows::core::w!("Explorer"), PCWSTR::null()),
            (Kind::Cfd, true) => SetWindowTheme(hwnd, windows::core::w!("DarkMode_CFD"), PCWSTR::null()),
            (Kind::Cfd, false) => SetWindowTheme(hwnd, PCWSTR::null(), PCWSTR::null()),
            (Kind::Header, true) => SetWindowTheme(hwnd, windows::core::w!("DarkMode_ItemsView"), PCWSTR::null()),
            (Kind::Header, false) => SetWindowTheme(hwnd, windows::core::w!("ItemsView"), PCWSTR::null()),
            (Kind::CheckLike, true) => SetWindowTheme(hwnd, windows::core::w!(""), windows::core::w!("")),
            (Kind::CheckLike, false) => SetWindowTheme(hwnd, PCWSTR::null(), PCWSTR::null()),
        };
    }
    send(hwnd, WM_THEMECHANGED, 0, 0);
}

/// Answers `WM_CTLCOLORSTATIC`, `WM_CTLCOLOREDIT`, `WM_CTLCOLORLISTBOX`, `WM_CTLCOLORBTN` and `WM_CTLCOLORDLG`
/// with the theme's colours. `background` picks the brush for statics and buttons on that surface.
pub fn ctl_color(msg: u32, wparam: WPARAM, background: Surface) -> LRESULT {
    let hdc = HDC(wparam.0 as *mut _);
    with(|t| unsafe {
        let (bg, brush) = match msg {
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => (t.p.editor, t.brush_editor),
            _ => match background {
                Surface::Window => (t.p.window, t.brush_window),
                Surface::Panel => (t.p.panel, t.brush_panel),
                Surface::Sidebar => (t.p.sidebar, t.brush_sidebar),
                Surface::Banner => (t.p.banner, t.brush_banner),
                Surface::Border => (t.p.border, t.brush_border),
            },
        };
        SetTextColor(hdc, t.p.text);
        SetBkColor(hdc, bg);
        SetBkMode(hdc, OPAQUE);
        LRESULT(brush.0 as isize)
    })
}

/// The background a panel paints, so its child statics match.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Window,
    Panel,
    Sidebar,
    Banner,
    /// A 1 px divider line.
    Border,
}

pub fn surface_brush(s: Surface) -> HBRUSH {
    with(|t| match s {
        Surface::Window => t.brush_window,
        Surface::Panel => t.brush_panel,
        Surface::Sidebar => t.brush_sidebar,
        Surface::Banner => t.brush_banner,
        Surface::Border => t.brush_border,
    })
}

pub fn is_ctl_color(msg: u32) -> bool {
    matches!(msg, WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN | WM_CTLCOLORDLG)
}

/// The colour of a status badge: grey for not started, blue for planned, orange for in progress, green for done.
pub fn status_color(status: &str) -> COLORREF {
    let dark = is_dark();
    match status {
        "planned" | "confirmed" => if dark { rgb(110, 170, 255) } else { rgb(0, 95, 184) },
        "in-progress" => if dark { rgb(255, 170, 80) } else { rgb(196, 98, 0) },
        "partial" => if dark { rgb(230, 200, 90) } else { rgb(150, 115, 0) },
        "done" | "fixed" | "verified" => if dark { rgb(110, 210, 120) } else { rgb(16, 124, 16) },
        "dropped" | "wont-fix" | "duplicate" => if dark { rgb(140, 140, 140) } else { rgb(130, 130, 130) },
        _ => palette().subtle,
    }
}

pub fn priority_color(priority: &str) -> COLORREF {
    let dark = is_dark();
    match priority {
        "critical" => if dark { rgb(255, 110, 110) } else { rgb(196, 27, 43) },
        "high" => if dark { rgb(255, 170, 80) } else { rgb(196, 98, 0) },
        "low" => palette().subtle,
        _ => palette().text,
    }
}

/// The sidebar colour of a folder kind (the Mac app's colours: features yellow, bugs red, tasks teal, mixed
/// purple, other grey).
pub fn kind_color(kind: planner_core::FolderKind) -> COLORREF {
    use planner_core::FolderKind::*;
    match kind {
        Features => rgb(232, 172, 0),
        Bugs => rgb(232, 64, 56),
        Tasks => rgb(40, 170, 180),
        Mixed => rgb(150, 90, 210),
        Other => if is_dark() { rgb(130, 130, 130) } else { rgb(150, 150, 150) },
    }
}

/// Fills a rectangle with a colour.
pub fn fill(hdc: HDC, r: &windows::Win32::Foundation::RECT, c: COLORREF) {
    unsafe {
        let b = CreateSolidBrush(c);
        FillRect(hdc, r, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
}

