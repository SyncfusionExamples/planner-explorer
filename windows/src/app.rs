// SPDX-License-Identifier: Apache-2.0
//! The main window: app state, the window procedure, layout, commands and the repo.
//!
//! # State and re-entrancy
//!
//! All state lives in one [`App`] in a thread-local `RefCell`. The window procedure borrows it for each message.
//! Win32 often calls back into the window procedure while a handler runs (setting a control's text sends a change
//! notification, a message box runs a nested message loop). Those nested messages find the state already borrowed
//! and fall back to default handling, which is what we want for change notifications we caused ourselves. Work that
//! must not be lost (inbox events, layout) is retried by a short timer once the state is free.
//!
//! # Events from elsewhere
//!
//! WebView2 callbacks, drops, the editor's paste callback and the panes' custom controls push a [`UiEvent`] onto
//! the inbox and post `WM_APP_INBOX`. Background threads (the file watcher) push a [`BgEvent`]. The assistant's
//! events arrive on its channel, which a timer polls.

use crate::clipboard::{DropZone, Payload};
use crate::docs::{self, DocArea};
use crate::icons::{self, Icon};
use crate::ids::*;
use crate::items::{self, ItemList};
use crate::prefs::Prefs;
use crate::sidebar::{self, Sidebar};
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use crate::webview::{ScriptTag, Slot};
use crate::{assistant, attachments, dialogs, menus, preview, review, settings, webview};
use planner_core::ai::staging::FileDecision;
use planner_core::{ItemFilter, ItemType, PlannerRepo};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient, HBRUSH, HDC};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------------------------------------------------------------------------------------------------------------
// Events

/// Work for the UI thread from callbacks that must not touch the app state directly.
pub enum UiEvent {
    WebEnvReady(bool),
    WebControllerReady(Slot, Option<webview::Host>),
    WebMessage(Slot, String),
    ScriptResult(ScriptTag, String),
    /// A command from somewhere without access to `WM_COMMAND` (shortcuts in the preview).
    Command(u16),
    CloseTab(usize),
    /// Files or image data dropped on the Attachments tab.
    Dropped(DropZone, Payload),
    /// Files or image data pasted or dropped into the editor.
    EditorPaste(Payload),
    /// A splitter was dragged: its id and new position in its parent's client coordinates (x, or y for the
    /// horizontal composer splitter).
    Splitter(i32, i32),
    /// A splitter drag ended (the composer height is saved then, not on every mouse move).
    SplitterDone(i32),
    /// A horizontal splitter was double-clicked: back to the default.
    SplitterReset(i32),
    /// Up/Down on a focused horizontal splitter: change by this many DIP.
    SplitterStep(i32, i32),
    /// The review dialog closed: the decisions to apply, or None when the changes were discarded.
    ReviewDone(Option<Vec<FileDecision>>),
}

/// Work for the UI thread from background threads.
pub enum BgEvent {
    RepoChanged(Vec<String>),
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static INBOX: RefCell<VecDeque<UiEvent>> = const { RefCell::new(VecDeque::new()) };
    static NEEDS_LAYOUT: Cell<bool> = const { Cell::new(false) };
    /// The modeless Find/Replace dialog, for `IsDialogMessage` in the message loop.
    pub static FIND_DIALOG: Cell<isize> = const { Cell::new(0) };
}

static MAIN: AtomicIsize = AtomicIsize::new(0);

/// The composer splitter's range value for UI Automation (DIP): current, minimum and maximum, kept by the layout,
/// and a value set through the RangeValue pattern (-1 when none), applied on the UI thread. UI Automation may call
/// the provider on another thread, so these are atomics, not app state.
pub static COMPOSER_VALUE: AtomicI32 = AtomicI32::new(120);
pub static COMPOSER_RANGE_MIN: AtomicI32 = AtomicI32::new(56);
pub static COMPOSER_RANGE_MAX: AtomicI32 = AtomicI32::new(120);
static COMPOSER_REQUEST: AtomicI32 = AtomicI32::new(-1);
static BG: Mutex<Vec<BgEvent>> = Mutex::new(Vec::new());

pub fn main_hwnd() -> HWND {
    HWND(MAIN.load(Ordering::Relaxed) as *mut _)
}

/// Queues an event for the UI thread (call on the UI thread).
pub fn push_event(e: UiEvent) {
    INBOX.with(|q| q.borrow_mut().push_back(e));
    util::post(main_hwnd(), WM_APP_INBOX, 0, 0);
}

/// Queues an event from any thread.
pub fn push_bg(e: BgEvent) {
    if let Ok(mut q) = BG.lock() {
        q.push(e);
    }
    util::post(main_hwnd(), WM_APP_INBOX, 0, 0);
}

/// Runs `f` with the app state, or returns None when it is busy (a nested message) or not created yet.
pub fn try_with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| {
        let mut guard = a.try_borrow_mut().ok()?;
        let app = guard.as_mut()?;
        Some(f(app))
    })
}

// ---------------------------------------------------------------------------------------------------------------
// The view mode

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    Source,
    Split,
    Preview,
}

impl ViewMode {
    pub fn parse(s: &str) -> ViewMode {
        match s {
            "split" => ViewMode::Split,
            "preview" => ViewMode::Preview,
            _ => ViewMode::Source,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            ViewMode::Source => "source",
            ViewMode::Split => "split",
            ViewMode::Preview => "preview",
        }
    }
}

/// What the banner under the toolbar offers.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum BannerKind {
    None,
    SetUp,
    MovePlans,
    WebViewMissing,
    Notice(String),
}

// ---------------------------------------------------------------------------------------------------------------
// The app

pub struct App {
    pub hwnd: HWND,
    pub ui_test: bool,
    pub accel: HACCEL,
    pub menu: HMENU,
    pub prefs: Prefs,
    pub repo: Option<Arc<PlannerRepo>>,
    pub filter: ItemFilter,
    pub view: ViewMode,
    pub split_fraction: f64,
    pub rebar: HWND,
    pub toolbar: HWND,
    pub status_panel: HWND,
    pub status_text: HWND,
    pub status_preview: HWND,
    pub status_count: HWND,
    pub banner: HWND,
    pub banner_text: HWND,
    pub banner_button: HWND,
    pub banner_close: HWND,
    pub banner_kind: BannerKind,
    pub notice: Option<String>,
    pub sidebar: Sidebar,
    pub items: ItemList,
    pub docs: DocArea,
    pub atts: attachments::AttPage,
    pub preview: preview::Preview,
    pub assistant: assistant::Panel,
    pub splitters: [HWND; 3],
    pub watcher: Option<Arc<planner_core::watch::RepoWatcher>>,
    pub find: crate::editor::Find,
}

const MAIN_CLASS: PCWSTR = windows::core::w!("PlannerExplorerMain");
pub const PANEL_CLASS: PCWSTR = windows::core::w!("PlannerExplorerPanel");
pub const SPLITTER_CLASS: PCWSTR = windows::core::w!("PlannerExplorerSplitter");

fn init_common_controls() {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_WIN95_CLASSES | ICC_BAR_CLASSES | ICC_COOL_CLASSES | ICC_LINK_CLASS | ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
    }
}

/// The Windows app's own self-test steps, run after the core's by `--selftest`: every menu item whose command has
/// an icon carries a bitmap, and every toolbar button has an image. Prints PASS/FAIL lines; true when all pass.
pub fn ui_selftest() -> bool {
    init_common_controls();
    theme::rebuild(96, false);
    let font = icons::face();
    let mut ok = true;
    let mut report = |n: u32, name: &str, r: Result<(), String>| {
        match &r {
            Ok(()) => println!("PASS W{n} {name}"),
            Err(e) => println!("FAIL W{n} {name}: {e}"),
        }
        ok &= r.is_ok();
    };
    report(1, "Icon font present", font.map(|_| ()).ok_or_else(|| "neither Segoe Fluent Icons nor Segoe MDL2 Assets is installed".to_string()));
    // Menu bar, New ▾ and a context menu built from the same helper.
    let mut items = Vec::new();
    let bar = menus::menu_bar(&["C:\\repo".to_string()]);
    let new = menus::new_menu();
    let ctx = menus::popup();
    menus::add_item(ctx, CMD_REVEAL_ITEM, "Show in Explorer");
    for m in [bar, new, ctx] {
        menus::icon_report(m, &mut items);
        unsafe {
            let _ = DestroyMenu(m);
        }
    }
    let missing: Vec<String> = items.iter().filter(|(_, has)| !has).map(|(c, _)| c.to_string()).collect();
    report(2, "Menu items show icons", if items.len() < 20 { Err(format!("only {} items with icons found", items.len())) } else if missing.is_empty() { Ok(()) } else { Err(format!("no bitmap on commands {}", missing.join(", "))) });
    // The toolbar in a hidden window.
    let host = util::create_child(windows::core::w!("STATIC"), "", WINDOW_STYLE(0), WINDOW_EX_STYLE(0), HWND_MESSAGE, 0);
    let (rebar, tb) = create_toolbar(host);
    let mut bad = Vec::new();
    for i in 0..send(tb, TB_BUTTONCOUNT, 0, 0) {
        let mut b = TBBUTTON::default();
        send(tb, TB_GETBUTTON, i as usize, &mut b as *mut _ as isize);
        if b.fsStyle as u32 & BTNS_SEP == 0 && b.iBitmap < 0 {
            bad.push(b.idCommand.to_string());
        }
    }
    report(3, "Toolbar buttons show icons", if bad.is_empty() { Ok(()) } else { Err(format!("no image on commands {}", bad.join(", "))) });
    unsafe {
        let _ = DestroyWindow(rebar);
        let _ = DestroyWindow(host);
    }
    ok
}

/// Starts the app and runs the message loop. Returns the exit code.
pub fn run(repo: Option<String>, ui_test: bool) -> i32 {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = OleInitialize(None);
    }
    init_common_controls();
    theme::init_app_dark_mode();
    register_classes();

    let mut prefs = Prefs::load();
    if ui_test {
        // UI tests start from a known layout. The composer height is kept: the tests check it survives a relaunch.
        prefs = Prefs { recents: prefs.recents, favorites: prefs.favorites, composer_height: prefs.composer_height, ..Prefs::default() };
    }
    let hwnd = unsafe {
        let title = util::wide("Planner Explorer");
        let (x, y, w, h) = match (ui_test, prefs.window) {
            (false, Some([x, y, w, h])) if w > 200 && h > 200 => (x, y, w, h),
            _ => (CW_USEDEFAULT, CW_USEDEFAULT, 1400, 900),
        };
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            MAIN_CLASS,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(util::hinstance()),
            None,
        )
        .unwrap_or_default()
    };
    if hwnd.0.is_null() {
        return 2;
    }
    MAIN.store(hwnd.0 as isize, Ordering::Relaxed);
    let dpi = theme::dpi_of(hwnd);
    theme::rebuild(dpi, theme::system_is_dark());
    theme::apply_frame(hwnd, theme::is_dark());

    let app = App::create(hwnd, prefs, ui_test);
    APP.with(|a| *a.borrow_mut() = Some(app));
    try_with_app(|app| {
        app.apply_theme();
        app.layout();
        app.update_banner();
        app.update_ui();
    });
    unsafe {
        let maximized = try_with_app(|a| a.prefs.maximized && !a.ui_test).unwrap_or(false);
        let _ = ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
    }
    webview::start_environment();

    // Which repo to open: the flag, else the last one.
    let initial = repo.or_else(|| try_with_app(|a| if a.prefs.reopen_last_repo && !a.ui_test { a.prefs.recents.first().cloned() } else { None }).flatten());
    if let Some(r) = initial {
        try_with_app(|a| a.open_repo(&r));
    }

    unsafe {
        SetTimer(Some(hwnd), TIMER_ASSISTANT, 60, None);
    }
    let accel = try_with_app(|a| a.accel).unwrap_or_default();
    let input = try_with_app(|a| a.assistant.input).unwrap_or_default();
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let find = HWND(FIND_DIALOG.with(|f| f.get()) as *mut _);
            if !find.0.is_null() && IsDialogMessageW(find, &msg).as_bool() {
                continue;
            }
            if review::is_dialog_message(&msg) {
                continue;
            }
            // Return in the message box (plain or with Ctrl) goes to its subclass, which sends. Through the accelerator
            // table, Ctrl+Return would be Toggle Checkbox, which is disabled (and so swallowed) while no document is open.
            let return_in_input = msg.hwnd == input && msg.message == WM_KEYDOWN && msg.wParam.0 == 0x0D;
            let root = GetAncestor(msg.hwnd, GA_ROOT);
            if root == hwnd && !return_in_input && TranslateAcceleratorW(hwnd, accel, &msg) != 0 {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    msg.wParam.0 as i32
}

fn register_classes() {
    unsafe {
        let icon = LoadImageW(Some(util::hinstance()), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED)
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        let small = LoadImageW(Some(util::hinstance()), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, 16, 16, LR_SHARED).map(|h| HICON(h.0)).unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let main = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: util::hinstance(),
            hIcon: icon,
            hIconSm: small,
            hCursor: cursor,
            hbrBackground: HBRUSH::default(),
            lpszClassName: MAIN_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&main);
        let panel = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(panel_proc),
            hInstance: util::hinstance(),
            hCursor: cursor,
            lpszClassName: PANEL_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&panel);
        let splitter = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // Double clicks reset the horizontal composer splitter; vertical splitters treat them as a press.
            style: CS_DBLCLKS,
            lpfnWndProc: Some(splitter_proc),
            hInstance: util::hinstance(),
            hCursor: LoadCursorW(None, IDC_SIZEWE).unwrap_or_default(),
            lpszClassName: SPLITTER_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&splitter);
        review::register_class(icon, small);
    }
}

/// A plain container window that paints `surface` and passes its children's notifications to the main window.
pub fn create_panel(parent: HWND, id: i32, surface: Surface, name: &str) -> HWND {
    let h = util::create_child(PANEL_CLASS, "", WS_CLIPCHILDREN | WS_CLIPSIBLINGS, WINDOW_EX_STYLE(WS_EX_CONTROLPARENT.0), parent, id);
    unsafe {
        SetWindowLongPtrW(h, GWLP_USERDATA, surface as isize);
    }
    util::set_accessible(h, name, name.replace(' ', "").as_str());
    h
}

fn surface_of(h: HWND) -> Surface {
    match unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } {
        1 => Surface::Panel,
        2 => Surface::Sidebar,
        3 => Surface::Banner,
        4 => Surface::Border,
        _ => Surface::Window,
    }
}

unsafe extern "system" fn panel_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            let r = util::client_rect(h);
            unsafe {
                windows::Win32::Graphics::Gdi::FillRect(HDC(w.0 as *mut _), &r, theme::surface_brush(surface_of(h)));
            }
            LRESULT(1)
        }
        m if theme::is_ctl_color(m) => theme::ctl_color(m, w, surface_of(h)),
        WM_COMMAND | WM_NOTIFY | WM_CONTEXTMENU | WM_DRAWITEM | WM_MEASUREITEM => unsafe { SendMessageW(main_hwnd(), msg, Some(w), Some(l)) },
        _ => unsafe { DefWindowProcW(h, msg, w, l) },
    }
}

thread_local! {
    static DRAG_OFFSET: Cell<i32> = const { Cell::new(0) };
}

/// `GWLP_USERDATA` of a horizontal splitter (it tracks y and resizes up and down).
const SPLIT_HORIZONTAL: isize = 1;

fn is_horizontal(h: HWND) -> bool {
    unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) == SPLIT_HORIZONTAL }
}

/// The splitter's position in its parent: x for vertical splitters, y for horizontal ones, minus where in the
/// splitter the drag started.
fn drag_position(h: HWND) -> i32 {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let parent = GetParent(h).unwrap_or_default();
        let _ = ScreenToClient(parent, &mut pt);
    }
    (if is_horizontal(h) { pt.y } else { pt.x }) - DRAG_OFFSET.with(|d| d.get())
}

unsafe extern "system" fn splitter_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let horizontal = is_horizontal(h);
    match msg {
        WM_SETCURSOR => {
            unsafe {
                let cursor = LoadCursorW(None, if horizontal { IDC_SIZENS } else { IDC_SIZEWE }).unwrap_or_default();
                SetCursor(Some(cursor));
            }
            LRESULT(1)
        }
        WM_LBUTTONDBLCLK if horizontal => {
            push_event(UiEvent::SplitterReset(util::control_id(h)));
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = util::point_from_lparam(l);
            DRAG_OFFSET.with(|d| d.set(if horizontal { y } else { x }));
            unsafe {
                if horizontal {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(h));
                }
                SetCapture(h);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE | WM_LBUTTONUP => {
            if unsafe { GetCapture() } == h {
                push_event(UiEvent::Splitter(util::control_id(h), drag_position(h)));
                if msg == WM_LBUTTONUP {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    push_event(UiEvent::SplitterDone(util::control_id(h)));
                }
            }
            LRESULT(0)
        }
        WM_GETDLGCODE if horizontal => LRESULT(DLGC_WANTARROWS as isize),
        WM_KEYDOWN if horizontal => {
            let step = match w.0 as u16 {
                0x26 => 10,  // Up: taller
                0x28 => -10, // Down: shorter
                _ => return unsafe { DefWindowProcW(h, msg, w, l) },
            };
            push_event(UiEvent::SplitterStep(util::control_id(h), step));
            push_event(UiEvent::SplitterDone(util::control_id(h)));
            LRESULT(0)
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            unsafe {
                let _ = InvalidateRect(Some(h), None, true);
            }
            LRESULT(0)
        }
        WM_GETOBJECT if horizontal && l.0 as i32 == windows::Win32::UI::Accessibility::UiaRootObjectId => {
            let provider: windows::Win32::UI::Accessibility::IRawElementProviderSimple = SplitterProvider { hwnd: h.0 as isize }.into();
            unsafe { windows::Win32::UI::Accessibility::UiaReturnRawElementProvider(h, w, l, &provider) }
        }
        WM_ERASEBKGND => {
            let r = util::client_rect(h);
            let hdc = HDC(w.0 as *mut _);
            let p = theme::palette();
            let surface = if horizontal { theme::palette().panel } else { p.window };
            theme::fill(hdc, &r, surface);
            if horizontal {
                // A 1 px divider; 2 px in the accent colour while it has keyboard focus.
                let focused = util::focused() == h;
                let mid = r.bottom / 2;
                let (t, c) = if focused { (2, p.accent) } else { (1, p.border) };
                theme::fill(hdc, &RECT { left: r.left, top: mid, right: r.right, bottom: mid + t }, c);
            } else {
                let mid = r.right / 2;
                theme::fill(hdc, &RECT { left: mid, top: r.top, right: mid + 1, bottom: r.bottom }, p.border);
            }
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(h, msg, w, l) },
    }
}

pub fn create_splitter(parent: HWND, id: i32) -> HWND {
    let h = util::create_child(SPLITTER_CLASS, "", WINDOW_STYLE(0), WINDOW_EX_STYLE(0), parent, id);
    util::set_accessible(h, "Splitter", &format!("Splitter{id}"));
    h
}

/// A horizontal splitter (FEAT-sunny-swan-RE5T): it tracks the mouse's y, shows the up-down cursor, takes the
/// keyboard focus (Up/Down change the height) and is a UI Automation slider with the RangeValue pattern.
pub fn create_hsplitter(parent: HWND, id: i32) -> HWND {
    let h = util::create_child(SPLITTER_CLASS, "", WS_TABSTOP, WINDOW_EX_STYLE(0), parent, id);
    unsafe {
        SetWindowLongPtrW(h, GWLP_USERDATA, SPLIT_HORIZONTAL);
    }
    h
}

/// The UI Automation provider of the composer splitter: a slider named "Resize message box" whose value is the
/// message box height in DIP.
#[windows::core::implement(windows::Win32::UI::Accessibility::IRawElementProviderSimple, windows::Win32::UI::Accessibility::IRangeValueProvider)]
struct SplitterProvider {
    hwnd: isize,
}

impl windows::Win32::UI::Accessibility::IRawElementProviderSimple_Impl for SplitterProvider_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<windows::Win32::UI::Accessibility::ProviderOptions> {
        Ok(windows::Win32::UI::Accessibility::ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, id: windows::Win32::UI::Accessibility::UIA_PATTERN_ID) -> windows::core::Result<windows::core::IUnknown> {
        use windows::core::Interface;
        if id == windows::Win32::UI::Accessibility::UIA_RangeValuePatternId {
            let p: windows::Win32::UI::Accessibility::IRangeValueProvider = SplitterProvider { hwnd: self.hwnd }.into();
            return p.cast();
        }
        // No such pattern: S_OK with no object.
        Err(windows::core::Error::empty())
    }

    #[allow(non_upper_case_globals)]
    fn GetPropertyValue(&self, id: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID) -> windows::core::Result<windows::Win32::System::Variant::VARIANT> {
        use windows::Win32::System::Variant::VARIANT;
        use windows::Win32::UI::Accessibility::*;
        Ok(match id {
            UIA_ControlTypePropertyId => VARIANT::from(UIA_SliderControlTypeId.0),
            UIA_NamePropertyId => VARIANT::from("Resize message box"),
            UIA_AutomationIdPropertyId => VARIANT::from("ComposerSplitter"),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(true),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<windows::Win32::UI::Accessibility::IRawElementProviderSimple> {
        unsafe { windows::Win32::UI::Accessibility::UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) }
    }
}

impl windows::Win32::UI::Accessibility::IRangeValueProvider_Impl for SplitterProvider_Impl {
    fn SetValue(&self, val: f64) -> windows::core::Result<()> {
        COMPOSER_REQUEST.store(val.round().max(0.0) as i32, Ordering::Relaxed);
        util::post(main_hwnd(), WM_APP_INBOX, 0, 0);
        Ok(())
    }
    fn Value(&self) -> windows::core::Result<f64> {
        Ok(COMPOSER_VALUE.load(Ordering::Relaxed) as f64)
    }
    fn IsReadOnly(&self) -> windows::core::Result<windows::core::BOOL> {
        Ok(false.into())
    }
    fn Maximum(&self) -> windows::core::Result<f64> {
        Ok(COMPOSER_RANGE_MAX.load(Ordering::Relaxed) as f64)
    }
    fn Minimum(&self) -> windows::core::Result<f64> {
        Ok(COMPOSER_RANGE_MIN.load(Ordering::Relaxed) as f64)
    }
    fn LargeChange(&self) -> windows::core::Result<f64> {
        Ok(40.0)
    }
    fn SmallChange(&self) -> windows::core::Result<f64> {
        Ok(10.0)
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Messages answered without the app state (they also arrive while it is busy).
    match msg {
        m if theme::is_ctl_color(m) => return theme::ctl_color(m, w, Surface::Window),
        WM_ERASEBKGND => {
            let r = util::client_rect(h);
            theme::fill(HDC(w.0 as *mut _), &r, theme::palette().window);
            return LRESULT(1);
        }
        WM_NOTIFY => {
            let nm = unsafe { &*(l.0 as *const NMHDR) };
            if nm.code == NM_CUSTOMDRAW {
                if let Some(r) = custom_draw(nm, l) {
                    return r;
                }
            }
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => {}
    }
    if let Some(Some(r)) = try_with_app(|app| app.handle(msg, w, l)) {
        return r;
    }
    // The state was busy: retry what must not be lost.
    match msg {
        WM_SIZE | WM_APP_RELAYOUT => {
            NEEDS_LAYOUT.with(|n| n.set(true));
            unsafe {
                SetTimer(Some(h), TIMER_INBOX, 50, None);
            }
        }
        WM_APP_INBOX => unsafe {
            SetTimer(Some(h), TIMER_INBOX, 50, None);
        },
        _ => {}
    }
    unsafe { DefWindowProcW(h, msg, w, l) }
}

/// Custom draw for the toolbar and the item list, which must work even while the state is busy.
fn custom_draw(nm: &NMHDR, l: LPARAM) -> Option<LRESULT> {
    match nm.idFrom as i32 {
        IDC_TOOLBAR => {
            let cd = unsafe { &mut *(l.0 as *mut NMTBCUSTOMDRAW) };
            match cd.nmcd.dwDrawStage {
                CDDS_PREPAINT => Some(LRESULT(CDRF_NOTIFYITEMDRAW as isize)),
                CDDS_ITEMPREPAINT if theme::is_dark() => {
                    // The themed toolbar draws light buttons whatever colours we ask for: draw them ourselves.
                    draw_toolbar_button(cd);
                    Some(LRESULT(CDRF_SKIPDEFAULT as isize))
                }
                CDDS_ITEMPREPAINT => {
                    let p = theme::palette();
                    cd.clrText = p.text;
                    cd.clrTextHighlight = p.text;
                    cd.clrBtnFace = p.window;
                    cd.clrHighlightHotTrack = p.selection;
                    cd.nStringBkMode = windows::Win32::Graphics::Gdi::TRANSPARENT.0 as i32;
                    Some(LRESULT((CDRF_DODEFAULT | TBCDRF_HILITEHOTTRACK) as isize))
                }
                _ => None,
            }
        }
        IDC_ITEM_LIST => Some(items::custom_draw(l)),
        _ => None,
    }
}

impl App {
    fn create(hwnd: HWND, prefs: Prefs, ui_test: bool) -> App {
        let menu = menus::menu_bar(&prefs.recents);
        unsafe {
            let _ = SetMenu(hwnd, Some(menu));
        }
        let (rebar, toolbar) = create_toolbar(hwnd);

        let status_panel = create_panel(hwnd, IDC_STATUS, Surface::Window, "Status bar");
        let status_text = util::label(status_panel, IDC_STATUS + 1000, "Ready");
        // The status labels keep their live text as the accessible Name (only the AutomationId is annotated).
        util::set_automation_id(status_text, "StatusMessage");
        let status_preview = util::label(status_panel, IDC_STATUS + 1001, "");
        util::set_automation_id(status_preview, "PreviewStatus");
        let status_count = util::label(status_panel, IDC_STATUS + 1002, "");
        util::set_automation_id(status_count, "ItemCount");

        let banner = create_panel(hwnd, IDC_BANNER, Surface::Banner, "Banner");
        let banner_text = util::label(banner, IDC_BANNER_TEXT, "");
        util::set_automation_id(banner_text, "BannerText");
        let banner_button = util::button(banner, IDC_BANNER_BUTTON, "Set Up");
        util::set_accessible(banner_button, "Set Up", "BannerAction");
        let banner_close = util::button(banner, IDC_BANNER_CLOSE, "×");
        util::set_accessible(banner_close, "Dismiss", "BannerDismiss");

        let sidebar = sidebar::create(hwnd);
        let items = items::create(hwnd);
        let docs = docs::create(hwnd);
        let atts = attachments::create(docs.panel);
        let assistant = assistant::create(hwnd);
        let splitters = [create_splitter(hwnd, IDC_SPLIT_SIDEBAR), create_splitter(hwnd, IDC_SPLIT_LIST), create_splitter(hwnd, IDC_SPLIT_ASSIST)];
        let view = ViewMode::parse(&prefs.view);
        App {
            hwnd,
            ui_test,
            accel: menus::accelerators(),
            menu,
            prefs,
            repo: None,
            filter: ItemFilter::All,
            view,
            split_fraction: 0.5,
            rebar,
            toolbar,
            status_panel,
            status_text,
            status_preview,
            status_count,
            banner,
            banner_text,
            banner_button,
            banner_close,
            banner_kind: BannerKind::None,
            notice: None,
            sidebar,
            items,
            docs,
            atts,
            preview: preview::Preview::new(),
            assistant,
            splitters,
            watcher: None,
            find: crate::editor::Find::new(),
        }
    }

    /// Handles a message. None means default handling.
    fn handle(&mut self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SIZE => {
                self.layout();
                Some(LRESULT(0))
            }
            WM_APP_RELAYOUT => {
                self.layout();
                Some(LRESULT(0))
            }
            WM_GETMINMAXINFO => {
                let mm = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                mm.ptMinTrackSize = POINT { x: theme::px(900), y: theme::px(560) };
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                let dpi = util::hiword(w.0) as u32;
                theme::rebuild(dpi, theme::is_dark());
                let r = unsafe { &*(l.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.apply_theme();
                self.layout();
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE => {
                let is_color = l.0 != 0 && unsafe { PCWSTR(l.0 as *const u16).to_string().unwrap_or_default() } == "ImmersiveColorSet";
                if is_color {
                    let dark = theme::system_is_dark();
                    if dark != theme::is_dark() {
                        theme::rebuild(theme::dpi_of(self.hwnd), dark);
                        theme::apply_frame(self.hwnd, dark);
                        self.apply_theme();
                        self.layout();
                    }
                }
                None
            }
            WM_COMMAND => {
                let id = util::loword(w.0);
                let code = util::hiword(w.0) as u32;
                self.on_command(id, code, HWND(l.0 as *mut _));
                Some(LRESULT(0))
            }
            WM_NOTIFY => self.on_notify(l),
            WM_CONTEXTMENU => {
                let target = HWND(w.0 as *mut _);
                let (x, y) = util::point_from_lparam(l);
                let pt = if x == -1 && y == -1 { menus::cursor_pos() } else { POINT { x, y } };
                if self.on_context_menu(target, pt) {
                    Some(LRESULT(0))
                } else {
                    None
                }
            }
            WM_TIMER => {
                self.on_timer(w.0);
                Some(LRESULT(0))
            }
            WM_APP_INBOX => {
                self.drain_inbox();
                Some(LRESULT(0))
            }
            WM_APP_SETTINGS_CHANGED => {
                assistant::settings_changed(self);
                Some(LRESULT(0))
            }
            WM_INITMENUPOPUP => {
                self.update_menus();
                None
            }
            WM_ACTIVATE => {
                if util::loword(w.0) != 0 {
                    self.docs.refocus();
                }
                None
            }
            WM_CLOSE => {
                self.shutdown();
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
                Some(LRESULT(0))
            }
            m if m == self.find.message && m != 0 => {
                if self.find.handle(self.docs.editor) {
                    docs::after_edit(self);
                }
                FIND_DIALOG.with(|f| f.set(self.find.dialog.0 as isize));
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn shutdown(&mut self) {
        docs::save_all(self);
        self.save_window_prefs();
        if let Some(a) = &self.assistant.engine {
            a.stop();
        }
        if let Some(w) = self.watcher.take() {
            w.stop();
        }
        if let Some(h) = self.preview.host.take() {
            h.close();
        }
    }

    fn save_window_prefs(&mut self) {
        if self.ui_test {
            return;
        }
        unsafe {
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(self.hwnd, &mut wp).is_ok() {
                let r = wp.rcNormalPosition;
                self.prefs.window = Some([r.left, r.top, r.right - r.left, r.bottom - r.top]);
                self.prefs.maximized = wp.showCmd == SW_SHOWMAXIMIZED.0 as u32;
            }
        }
        self.prefs.save();
    }

    fn drain_inbox(&mut self) {
        if NEEDS_LAYOUT.with(|n| n.replace(false)) {
            self.layout();
        }
        let request = COMPOSER_REQUEST.swap(-1, Ordering::Relaxed);
        if request >= 0 {
            assistant::set_composer_height(self, request, true);
        }
        let bg: Vec<BgEvent> = BG.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        for e in bg {
            match e {
                BgEvent::RepoChanged(paths) => self.on_repo_changed(paths),
            }
        }
        while let Some(e) = INBOX.with(|q| q.borrow_mut().pop_front()) {
            self.on_event(e);
        }
    }

    fn on_event(&mut self, e: UiEvent) {
        match e {
            UiEvent::WebEnvReady(ok) => preview::on_env_ready(self, ok),
            UiEvent::WebControllerReady(Slot::Preview, host) => preview::on_host(self, host),
            UiEvent::WebControllerReady(Slot::Review, host) => review::on_host(host),
            UiEvent::WebMessage(Slot::Preview, json) => preview::on_message(self, &json),
            UiEvent::WebMessage(Slot::Review, json) => review::on_message(&json),
            UiEvent::ScriptResult(ScriptTag::MermaidCount, json) => preview::on_mermaid_count(self, &json),
            UiEvent::Command(cmd) => self.on_command(cmd, 0, HWND::default()),
            UiEvent::CloseTab(i) => docs::close(self, i),
            UiEvent::Dropped(zone, payload) => attachments::add_payload(self, payload, zone == DropZone::Editor),
            UiEvent::EditorPaste(payload) => attachments::add_payload(self, payload, true),
            UiEvent::Splitter(id, pos) => self.on_splitter(id, pos),
            UiEvent::SplitterDone(id) => {
                if id == IDC_SPLIT_COMPOSER {
                    // Saved even in UI tests (their config folder is temporary): the height must survive a relaunch.
                    self.prefs.save();
                }
            }
            UiEvent::SplitterReset(id) => {
                if id == IDC_SPLIT_COMPOSER {
                    assistant::set_composer_height(self, crate::prefs::COMPOSER_DEFAULT, true);
                }
            }
            UiEvent::SplitterStep(id, step) => {
                if id == IDC_SPLIT_COMPOSER {
                    let h = self.prefs.composer_height + step;
                    assistant::set_composer_height(self, h, false);
                }
            }
            UiEvent::ReviewDone(decisions) => assistant::review_done(self, decisions),
        }
    }

    fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_INBOX => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_INBOX);
                }
                self.drain_inbox();
            }
            TIMER_HIGHLIGHT => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_HIGHLIGHT);
                }
                docs::highlight_now(self);
            }
            TIMER_PREVIEW => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_PREVIEW);
                }
                preview::render(self);
            }
            TIMER_SCROLL_SYNC => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_SCROLL_SYNC);
                }
                preview::sync_scroll(self);
            }
            TIMER_AUTOSAVE => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_AUTOSAVE);
                }
                docs::save_active(self);
            }
            TIMER_ASSISTANT => assistant::poll(self),
            TIMER_STATUS => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_STATUS);
                }
                util::set_text(self.status_text, "Ready");
            }
            _ => {}
        }
    }

    pub fn start_timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(Some(self.hwnd), id, ms, None);
        }
    }

    /// A short message in the status bar that clears itself.
    pub fn flash(&self, text: &str) {
        util::set_text(self.status_text, text);
        self.start_timer(TIMER_STATUS, 6000);
    }

    // -----------------------------------------------------------------------------------------------------------
    // Layout

    pub fn layout(&mut self) {
        let rc = util::client_rect(self.hwnd);
        if rc.right <= 0 || rc.bottom <= 0 {
            return;
        }
        let px = theme::px;
        let dpi = theme::with(|t| t.dpi);
        // Toolbar.
        let bar_h = send(self.rebar, RB_GETBARHEIGHT, 0, 0) as i32;
        let bar_h = if bar_h > 0 { bar_h } else { px(40) };
        util::move_window(self.rebar, 0, 0, rc.right, bar_h);
        let mut top = bar_h;
        // Banner.
        let banner_h = if self.banner_kind != BannerKind::None { px(40) } else { 0 };
        util::show(self.banner, banner_h > 0);
        if banner_h > 0 {
            util::move_window(self.banner, 0, top, rc.right, banner_h);
            util::move_window(self.banner_text, px(12), px(10), rc.right - px(12 + 160 + 40 + 24), px(22));
            let has_button = !matches!(self.banner_kind, BannerKind::Notice(_));
            util::show(self.banner_button, has_button);
            util::move_window(self.banner_button, rc.right - px(160 + 40 + 12), px(5), px(160), px(30));
            util::move_window(self.banner_close, rc.right - px(40 + 6), px(5), px(34), px(30));
            top += banner_h;
        }
        // Status bar.
        let status_h = px(24);
        let bottom = rc.bottom - status_h;
        util::move_window(self.status_panel, 0, bottom, rc.right, status_h);
        let third = rc.right / 3;
        util::move_window(self.status_text, px(10), px(4), rc.right - third - px(20), px(18));
        util::move_window(self.status_preview, rc.right - third, px(4), third / 2, px(18));
        util::move_window(self.status_count, rc.right - third / 2, px(4), third / 2 - px(10), px(18));

        // Panes.
        let split = px(6);
        let width = rc.right;
        let side_w = theme::scale(self.prefs.sidebar_width, dpi).clamp(px(150), (width / 3).max(px(150)));
        let list_w = theme::scale(self.prefs.list_width, dpi).clamp(px(220), (width / 2).max(px(220)));
        let assist_visible = self.prefs.assistant_visible;
        let assist_w = if assist_visible { theme::scale(self.prefs.assistant_width, dpi).clamp(px(280), (width / 2).max(px(280))) } else { 0 };
        let h = bottom - top;
        let mut x = 0;
        util::move_window(self.sidebar.panel, x, top, side_w, h);
        sidebar::layout(&self.sidebar);
        x += side_w;
        util::move_window(self.splitters[0], x, top, split, h);
        x += split;
        util::move_window(self.items.panel, x, top, list_w, h);
        items::layout(&self.items);
        x += list_w;
        util::move_window(self.splitters[1], x, top, split, h);
        x += split;
        let doc_w = (width - x - if assist_visible { assist_w + split } else { 0 }).max(px(200));
        util::move_window(self.docs.panel, x, top, doc_w, h);
        x += doc_w;
        util::show(self.splitters[2], assist_visible);
        util::show(self.assistant.panel, assist_visible);
        if assist_visible {
            util::move_window(self.splitters[2], x, top, split, h);
            x += split;
            util::move_window(self.assistant.panel, x, top, width - x, h);
            assistant::layout(self);
        }
        docs::layout(self);
    }

    fn on_splitter(&mut self, id: i32, pos: i32) {
        let dpi = theme::with(|t| t.dpi) as i32;
        let to_dip = |v: i32| v * 96 / dpi;
        let rc = util::client_rect(self.hwnd);
        match id {
            IDC_SPLIT_SIDEBAR => self.prefs.sidebar_width = to_dip(pos.max(0)),
            IDC_SPLIT_LIST => {
                let side = unsafe {
                    let mut r = RECT::default();
                    let _ = GetWindowRect(self.sidebar.panel, &mut r);
                    r.right - r.left
                };
                self.prefs.list_width = to_dip((pos - side - theme::px(6)).max(0));
            }
            IDC_SPLIT_ASSIST => self.prefs.assistant_width = to_dip((rc.right - pos - theme::px(6)).max(0)),
            IDC_SPLIT_COMPOSER => {
                let dip = assistant::height_for_splitter(self, pos);
                assistant::set_composer_height(self, dip, false);
                return;
            }
            IDC_SPLIT_EDITOR => {
                let r = docs::content_rect(self);
                let w = (r.right - r.left).max(1);
                self.split_fraction = (((pos - r.left) as f64) / w as f64).clamp(0.15, 0.85);
                if let Some(repo) = &self.repo {
                    let mut p = planner_core::settings::load_repo_prefs(repo.root());
                    p.split_fraction = self.split_fraction;
                    let _ = planner_core::settings::save_repo_prefs(repo.root(), p);
                }
            }
            _ => return,
        }
        self.layout();
    }

    // -----------------------------------------------------------------------------------------------------------
    // Theme

    pub fn apply_theme(&mut self) {
        let font = theme::with(|t| t.font);
        unsafe {
            let _ = EnumChildWindows(Some(self.hwnd), Some(set_font_proc), LPARAM(font.0 as isize));
        }
        let p = theme::palette();
        // The themed rebar ignores RB_SETBKCOLOR and stays light; in dark mode it is drawn unthemed so the toolbar
        // strip matches the window.
        unsafe {
            let _ = if theme::is_dark() {
                SetWindowTheme(self.rebar, windows::core::w!(""), windows::core::w!(""))
            } else {
                SetWindowTheme(self.rebar, PCWSTR::null(), PCWSTR::null())
            };
        }
        send(self.rebar, RB_SETBKCOLOR, 0, p.window.0 as isize);
        send(self.rebar, RB_SETTEXTCOLOR, 0, p.text.0 as isize);
        // Icons for the new size and colours: the toolbar's image lists and a rebuilt menu bar.
        set_toolbar_images(self.toolbar);
        send(self.toolbar, TB_AUTOSIZE, 0, 0);
        let menu = menus::menu_bar(&self.prefs.recents);
        unsafe {
            let _ = SetMenu(self.hwnd, Some(menu));
            let _ = DestroyMenu(self.menu);
        }
        self.menu = menu;
        for b in [self.banner_button, self.banner_close] {
            theme::style_control(b, Kind::Explorer);
        }
        sidebar::apply_theme(self);
        items::apply_theme(&self.items);
        docs::apply_theme(self);
        attachments::apply_theme(&self.atts);
        assistant::apply_theme(self);
        preview::apply_theme(self);
        update_rebar_band(self.rebar, self.toolbar);
        // Menus, image lists and buttons now use new bitmaps: free the ones from before the change.
        icons::free_retired();
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, true);
            let _ = windows::Win32::Graphics::Gdi::RedrawWindow(Some(self.hwnd), None, None, windows::Win32::Graphics::Gdi::RDW_ERASE | windows::Win32::Graphics::Gdi::RDW_INVALIDATE | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN | windows::Win32::Graphics::Gdi::RDW_FRAME);
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // The repo

    pub fn open_repo(&mut self, path: &str) {
        let path = path.trim().trim_end_matches(['\\', '/']).to_string();
        let repo = match PlannerRepo::open(path.clone()) {
            Ok(r) => r,
            Err(e) => {
                util::error(self.hwnd, &format!("Couldn't open {path}: {e}"));
                return;
            }
        };
        docs::close_all(self);
        if let Some(w) = self.watcher.take() {
            w.stop();
        }
        let root = repo.root();
        self.filter = planner_core::settings::repo_filter(root.clone());
        let f = planner_core::settings::load_repo_prefs(root.clone()).split_fraction;
        self.split_fraction = if f > 0.05 && f < 0.95 { f } else { 0.5 };
        self.repo = Some(repo);
        self.notice = None;
        self.prefs.add_recent(&root);
        if !self.ui_test {
            self.prefs.save();
        }
        menus::fill_recents(menus::recent_submenu(self.menu), &self.prefs.recents);
        self.watcher = planner_core::watch::RepoWatcher::start_with(std::path::Path::new(&root), |paths| push_bg(BgEvent::RepoChanged(paths))).ok();
        let name = std::path::Path::new(&root).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(root.clone());
        util::set_text(self.hwnd, &format!("{name} — Planner Explorer"));
        sidebar::fill_lists(self);
        sidebar::populate(self);
        items::populate(self);
        assistant::attach_repo(self);
        preview::set_repo(self);
        self.update_banner();
        self.update_ui();
    }

    /// Rescans after a change (ours or from outside).
    pub fn refresh(&mut self) {
        if self.repo.is_none() {
            return;
        }
        sidebar::populate(self);
        items::populate(self);
        docs::reload_unchanged(self);
        attachments::reload(self);
        self.update_banner();
        self.update_ui();
    }

    fn on_repo_changed(&mut self, paths: Vec<String>) {
        // Ignore changes inside folders the app doesn't show.
        if paths.iter().all(|p| p.starts_with(".git/")) {
            return;
        }
        self.refresh();
    }

    pub fn update_banner(&mut self) {
        let kind = match &self.repo {
            Some(r) if r.needs_setup() => BannerKind::SetUp,
            Some(r) if r.uses_legacy_plans() => BannerKind::MovePlans,
            _ if webview::state() == webview::EnvState::Failed => BannerKind::WebViewMissing,
            _ => match &self.notice {
                Some(n) => BannerKind::Notice(n.clone()),
                None => BannerKind::None,
            },
        };
        let (text, button) = match &kind {
            BannerKind::SetUp => ("This repo has no spec.md or .plans folder yet. Set Up creates spec.md and .plans/ with features, bugs and tasks.".to_string(), "Set Up"),
            BannerKind::MovePlans => ("This repo keeps its items in plans/. Planner Explorer now uses .plans/; moving keeps every item.".to_string(), "Move to .plans"),
            BannerKind::WebViewMissing => ("The Microsoft Edge WebView2 Runtime is missing, so Preview and Split can't show. Everything else works.".to_string(), "Get WebView2"),
            BannerKind::Notice(n) => (n.clone(), ""),
            BannerKind::None => (String::new(), ""),
        };
        util::set_text_if_changed(self.banner_text, &text);
        if !button.is_empty() {
            util::set_text_if_changed(self.banner_button, button);
            util::set_accessible(self.banner_button, button, "BannerAction");
        }
        let changed = kind != self.banner_kind;
        self.banner_kind = kind;
        if changed {
            self.layout();
        }
    }

    pub fn set_notice(&mut self, text: Option<String>) {
        self.notice = text;
        self.update_banner();
    }

    /// Enables and checks toolbar buttons and menu items for the current state.
    pub fn update_ui(&mut self) {
        let has_repo = self.repo.is_some();
        let doc = self.docs.active_doc();
        let is_item = doc.is_some_and(|d| !d.is_spec);
        let approved = doc.and_then(|d| d.summary.as_ref()).and_then(|s| s.approved).unwrap_or(false);
        let tb = self.toolbar;
        let set_state = |cmd: u16, enabled: bool, checked: bool| {
            let mut st = 0u8;
            if enabled {
                st |= TBSTATE_ENABLED as u8;
            }
            if checked {
                st |= TBSTATE_CHECKED as u8;
            }
            send(tb, TB_SETSTATE, cmd as usize, st as isize);
        };
        set_state(CMD_NEW_MENU, has_repo, false);
        set_state(CMD_APPROVE_TOGGLE, is_item || self.items.selected_count() > 0, approved);
        set_toolbar_text(tb, CMD_APPROVE_TOGGLE, if approved { "Approved" } else { "Approve" });
        set_state(CMD_VERIFY, has_repo, false);
        set_state(CMD_VIEW_SOURCE, true, self.view == ViewMode::Source);
        set_state(CMD_VIEW_SPLIT, true, self.view == ViewMode::Split);
        set_state(CMD_VIEW_PREVIEW, true, self.view == ViewMode::Preview);
        set_state(CMD_HIDE_DONE, has_repo, self.filter == ItemFilter::Open);
        set_state(CMD_TOGGLE_ASSISTANT, true, self.prefs.assistant_visible);
        items::sync_filter_combo(self);
    }

    fn update_menus(&mut self) {
        let m = self.menu;
        let has_repo = self.repo.is_some();
        let doc = self.docs.active_doc();
        let has_doc = doc.is_some();
        let item_type = doc.and_then(|d| d.summary.as_ref()).and_then(|s| s.item_type);
        for c in [CMD_NEW_FEATURE, CMD_NEW_BUG, CMD_NEW_TASK, CMD_SET_UP, CMD_OPEN_SPEC, CMD_REFRESH, CMD_ADD_FAVORITE, CMD_REVEAL_REPO, CMD_NEW_ID, CMD_HIDE_DONE, CMD_CHECK_FOLDER] {
            menus::enable(m, c, has_repo);
        }
        menus::enable(m, CMD_MOVE_PLANS, self.repo.as_ref().is_some_and(|r| r.uses_legacy_plans()));
        for c in [CMD_SAVE, CMD_CLOSE_TAB, CMD_FIND, CMD_REPLACE, CMD_FIND_NEXT, CMD_TOGGLE_TASK, CMD_ADD_ATTACHMENT, CMD_REVEAL_ITEM, CMD_COMPLETE_AI, CMD_EXPAND_SPEC, CMD_SHOW_ATTACHMENTS, CMD_SHOW_DOCUMENT] {
            menus::enable(m, c, has_doc);
        }
        let targets = !self.approval_targets().is_empty();
        for c in [CMD_APPROVE, CMD_REVOKE, CMD_CHECK_PROGRESS] {
            menus::enable(m, c, targets);
        }
        menus::enable(m, CMD_VERIFY, !self.verify_targets().is_empty());
        menus::check(m, CMD_VIEW_SOURCE, self.view == ViewMode::Source);
        menus::check(m, CMD_VIEW_SPLIT, self.view == ViewMode::Split);
        menus::check(m, CMD_VIEW_PREVIEW, self.view == ViewMode::Preview);
        menus::check(m, CMD_HIDE_DONE, self.filter == ItemFilter::Open);
        menus::check(m, CMD_FILTER_ALL, self.filter == ItemFilter::All);
        menus::check(m, CMD_FILTER_OPEN, self.filter == ItemFilter::Open);
        menus::check(m, CMD_FILTER_DONE, self.filter == ItemFilter::Done);
        menus::check(m, CMD_TOGGLE_ASSISTANT, self.prefs.assistant_visible);
        menus::check(m, CMD_ADD_FAVORITE, self.repo.as_ref().is_some_and(|r| self.prefs.is_favorite(&r.root())));
        menus::replace_status_submenu(m, item_type.unwrap_or(ItemType::Feature));
        let status_ok = item_type.is_some();
        unsafe {
            let item_menu = GetSubMenu(m, 3);
            let _ = EnableMenuItem(item_menu, menus::STATUS_POSITION, MF_BYPOSITION | if status_ok { MF_ENABLED } else { MF_GRAYED });
            let _ = EnableMenuItem(item_menu, menus::STATUS_POSITION + 1, MF_BYPOSITION | if status_ok { MF_ENABLED } else { MF_GRAYED });
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Commands

    fn on_command(&mut self, id: u16, code: u32, ctrl: HWND) {
        // Control notifications first.
        match id as i32 {
            IDC_BANNER_BUTTON if code == BN_CLICKED => return self.banner_action(),
            IDC_BANNER_CLOSE if code == BN_CLICKED => {
                if matches!(self.banner_kind, BannerKind::Notice(_)) {
                    self.set_notice(None);
                } else {
                    self.banner_kind = BannerKind::None;
                    self.layout();
                }
                return;
            }
            IDC_FILTER if code == CBN_SELCHANGE => return items::on_filter_combo(self),
            IDC_FAVORITES | IDC_RECENTS if code == LBN_SELCHANGE => return sidebar::on_list_click(self, id as i32),
            IDC_EDITOR => {
                if code == EN_CHANGE {
                    docs::on_change(self);
                } else if code == EN_VSCROLL {
                    self.start_timer(TIMER_SCROLL_SYNC, 80);
                }
                return;
            }
            x if (IDC_STRIP_IMAGE..=IDC_STRIP_EXPAND).contains(&x) && code == BN_CLICKED => return docs::on_strip(self, x),
            IDC_ASSIST_INPUT if code == EN_CHANGE => return assistant::input_changed(self),
            IDC_HEADER_STATUS if code == CBN_SELCHANGE => return docs::on_status_combo(self),
            IDC_HEADER_PRIORITY if code == CBN_SELCHANGE => return docs::on_priority_combo(self),
            x if (IDC_ATT_ADD..=IDC_ATT_REMOVE).contains(&x) && code == BN_CLICKED => return attachments::on_button(self, x),
            x if (IDC_ASSIST_MODEL..=IDC_ASSIST_REVIEW).contains(&x) || (IDC_QUESTION_BASE..=IDC_QUESTION_LAST).contains(&x) => {
                return assistant::on_command(self, x, code, ctrl);
            }
            _ => {}
        }
        if !ctrl.0.is_null() && ctrl != self.toolbar {
            // A notification from a control we don't handle (for example STN_CLICKED from a label, whose code is
            // 0 like a menu command's).
            return;
        }
        match id {
            CMD_OPEN_REPO => {
                if let Some(p) = util::pick_folder(self.hwnd, "Open a repository") {
                    self.open_repo(&p.to_string_lossy());
                }
            }
            x if (CMD_RECENT_BASE..CMD_RECENT_BASE + 10).contains(&x) => {
                if let Some(r) = self.prefs.recents.get((x - CMD_RECENT_BASE) as usize).cloned() {
                    self.open_repo(&r);
                }
            }
            CMD_SAVE => {
                docs::save_active(self);
            }
            CMD_CLOSE_TAB => {
                if let Some(i) = self.docs.active {
                    docs::close(self, i);
                }
            }
            CMD_SETTINGS => self.open_settings(),
            CMD_EXIT => unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            CMD_ADD_FAVORITE => {
                if let Some(r) = &self.repo {
                    self.prefs.toggle_favorite(&r.root());
                    self.prefs.save();
                    sidebar::fill_lists(self);
                }
            }
            CMD_REVEAL_REPO => {
                if let Some(r) = &self.repo {
                    util::shell_open(&r.root());
                }
            }
            CMD_REFRESH => self.refresh(),
            CMD_UNDO => {
                send(util::focused(), WM_UNDO, 0, 0);
            }
            CMD_REDO => {
                send(util::focused(), windows::Win32::UI::Controls::RichEdit::EM_REDO, 0, 0);
            }
            CMD_CUT => {
                send(util::focused(), WM_CUT, 0, 0);
            }
            CMD_COPY => {
                send(util::focused(), WM_COPY, 0, 0);
            }
            CMD_PASTE => {
                let f = util::focused();
                if f == self.atts.list || (self.docs.page == docs::Page::Attachments && f != self.docs.editor) {
                    attachments::paste(self);
                } else {
                    send(f, WM_PASTE, 0, 0);
                }
            }
            CMD_SELECT_ALL => {
                send(util::focused(), windows::Win32::UI::Controls::EM_SETSEL, 0, -1);
            }
            CMD_FIND | CMD_REPLACE => {
                if self.docs.active.is_some() {
                    docs::ensure_editor_visible(self);
                    self.find.open(self.hwnd, self.docs.editor, id == CMD_REPLACE);
                    FIND_DIALOG.with(|f| f.set(self.find.dialog.0 as isize));
                }
            }
            CMD_FIND_NEXT => {
                if self.docs.active.is_some() {
                    self.find.find(self.docs.editor, true);
                }
            }
            CMD_TOGGLE_TASK => {
                if util::focused() == self.assistant.input {
                    assistant::send_message(self);
                } else if self.docs.active.is_some() && crate::editor::toggle_task(self.docs.editor) {
                    docs::after_edit(self);
                }
            }
            CMD_ADD_ATTACHMENT => attachments::add_with_picker(self),
            CMD_VIEW_SOURCE => self.set_view(ViewMode::Source),
            CMD_VIEW_SPLIT => self.set_view(ViewMode::Split),
            CMD_VIEW_PREVIEW => self.set_view(ViewMode::Preview),
            CMD_TOGGLE_PREVIEW => self.set_view(if self.view == ViewMode::Preview { ViewMode::Source } else { ViewMode::Preview }),
            CMD_TOGGLE_SPLIT => self.set_view(if self.view == ViewMode::Split { ViewMode::Source } else { ViewMode::Split }),
            CMD_HIDE_DONE => self.set_filter(if self.filter == ItemFilter::Open { ItemFilter::All } else { ItemFilter::Open }),
            CMD_FILTER_ALL => self.set_filter(ItemFilter::All),
            CMD_FILTER_OPEN => self.set_filter(ItemFilter::Open),
            CMD_FILTER_DONE => self.set_filter(ItemFilter::Done),
            CMD_TOGGLE_ASSISTANT => {
                self.prefs.assistant_visible = !self.prefs.assistant_visible;
                self.layout();
                self.update_ui();
                if self.prefs.assistant_visible {
                    util::focus(self.assistant.input);
                }
            }
            CMD_SHOW_ATTACHMENTS => docs::set_page(self, docs::Page::Attachments),
            CMD_SHOW_DOCUMENT => docs::set_page(self, docs::Page::Text),
            CMD_NEW_MENU => {
                let r = toolbar_button_rect(self.toolbar, CMD_NEW_MENU);
                let mut pt = POINT { x: r.left, y: r.bottom };
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ClientToScreen(self.toolbar, &mut pt);
                }
                let cmd = menus::track(menus::new_menu(), self.hwnd, pt);
                if cmd != 0 {
                    self.on_command(cmd, 0, HWND::default());
                }
            }
            CMD_NEW_FEATURE => self.new_item(ItemType::Feature),
            CMD_NEW_BUG => self.new_item(ItemType::Bug),
            CMD_NEW_TASK => self.new_item(ItemType::Task),
            CMD_APPROVE => self.set_approval(true),
            CMD_REVOKE => self.set_approval(false),
            CMD_APPROVE_TOGGLE => {
                let targets = self.approval_targets();
                let all_approved = !targets.is_empty() && targets.iter().all(|t| t.approved == Some(true));
                self.set_approval(!all_approved);
            }
            CMD_VERIFY => self.verify(),
            CMD_OPEN_SPEC => self.open_spec(),
            CMD_OPEN_ITEM => items::open_selected(self),
            CMD_REVEAL_ITEM => {
                if let (Some(repo), Some(d)) = (&self.repo, self.docs.active_doc()) {
                    if let Ok(abs) = repo.absolute(d.md.clone()) {
                        util::reveal_in_explorer(std::path::Path::new(&abs));
                    }
                }
            }
            CMD_NEW_ID => self.renumber_duplicates(),
            CMD_COMPLETE_AI => assistant::complete(self),
            CMD_EXPAND_SPEC => assistant::expand(self),
            CMD_CHECK_PROGRESS => assistant::check_progress(self),
            CMD_CHECK_FOLDER => assistant::check_folder(self),
            x if (CMD_STATUS_BASE..CMD_STATUS_BASE + 10).contains(&x) => self.set_status_index((x - CMD_STATUS_BASE) as usize),
            x if (CMD_PRIORITY_BASE..CMD_PRIORITY_BASE + 10).contains(&x) => self.set_priority_index((x - CMD_PRIORITY_BASE) as usize),
            CMD_SET_UP => self.set_up(),
            CMD_MOVE_PLANS => self.move_plans(),
            CMD_REMOVE_FAVORITE | CMD_REMOVE_RECENT | CMD_CLEAR_RECENTS => sidebar::list_command(self, id),
            CMD_LICENSES => dialogs::show_licenses(self.hwnd),
            CMD_ABOUT => util::info(
                self.hwnd,
                &format!(
                    "Planner Explorer {}\n\nSpecs and checklist-driven items, made ready for AI with an OpenRouter assistant.\n\nCopyright 2026 Syncfusion, Inc. Licensed under the Apache License 2.0.\nSee Help › Third-Party Licenses for the libraries it uses.",
                    env!("CARGO_PKG_VERSION")
                ),
            ),
            _ => {}
        }
    }

    fn on_notify(&mut self, l: LPARAM) -> Option<LRESULT> {
        let nm = unsafe { &*(l.0 as *const NMHDR) };
        match nm.idFrom as i32 {
            IDC_TOOLBAR if nm.code == TBN_DROPDOWN => {
                self.on_command(CMD_NEW_MENU, 0, HWND::default());
                Some(LRESULT(TBDDRET_DEFAULT as isize))
            }
            IDC_TREE => sidebar::on_notify(self, nm, l),
            IDC_ITEM_LIST => items::on_notify(self, nm, l),
            IDC_ATT_LIST => attachments::on_notify(self, nm, l),
            IDC_SIDEBAR_TABS if nm.code == TCN_SELCHANGE => {
                sidebar::on_tab(self);
                Some(LRESULT(0))
            }
            IDC_DOC_TABS if nm.code == TCN_SELCHANGE => {
                let i = crate::tabs::selected(self.docs.tabs);
                if i >= 0 {
                    docs::activate(self, i as usize);
                }
                Some(LRESULT(0))
            }
            IDC_PAGE_TABS if nm.code == TCN_SELCHANGE => {
                let page = if crate::tabs::selected(self.docs.page_tabs) == 1 { docs::Page::Attachments } else { docs::Page::Text };
                docs::set_page(self, page);
                Some(LRESULT(0))
            }
            IDC_ASSIST_ERRLINK | IDC_ASSIST_NOKEY_LINK if nm.code == NM_CLICK || nm.code == NM_RETURN => {
                assistant::on_link(self, nm.idFrom as i32, l);
                Some(LRESULT(0))
            }
            IDC_WEBVIEW_MISSING if nm.code == NM_CLICK || nm.code == NM_RETURN => {
                util::shell_open(webview::RUNTIME_DOWNLOAD_URL);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn on_context_menu(&mut self, target: HWND, pt: POINT) -> bool {
        if target == self.sidebar.favorites || target == self.sidebar.recents {
            sidebar::list_context_menu(self, target, pt);
            return true;
        }
        if target == self.items.list {
            items::context_menu(self, pt);
            return true;
        }
        if target == self.atts.list {
            attachments::context_menu(self, pt);
            return true;
        }
        false
    }

    fn banner_action(&mut self) {
        match self.banner_kind.clone() {
            BannerKind::SetUp => self.set_up(),
            BannerKind::MovePlans => self.move_plans(),
            BannerKind::WebViewMissing => util::shell_open(webview::RUNTIME_DOWNLOAD_URL),
            _ => {}
        }
    }

    /// File › Settings.
    pub fn open_settings(&mut self) {
        let general = settings::General { reopen_last_repo: self.prefs.reopen_last_repo, view: self.prefs.view.clone() };
        if let Some(g) = settings::show(self.hwnd, general) {
            self.prefs.reopen_last_repo = g.reopen_last_repo;
            self.prefs.view = g.view;
            if !self.ui_test {
                self.prefs.save();
            }
        }
        assistant::settings_changed(self);
    }

    pub fn set_view(&mut self, mode: ViewMode) {
        self.view = mode;
        self.prefs.view = mode.as_str().into();
        if self.docs.page == docs::Page::Attachments {
            docs::set_page(self, docs::Page::Text);
        }
        docs::layout(self);
        preview::render(self);
        self.update_ui();
    }

    pub fn set_filter(&mut self, f: ItemFilter) {
        self.filter = f;
        if let Some(r) = &self.repo {
            let _ = planner_core::settings::set_repo_filter(r.root(), f);
        }
        items::populate(self);
        self.update_ui();
    }

    // -----------------------------------------------------------------------------------------------------------
    // Planner actions

    fn new_item(&mut self, t: ItemType) {
        let Some(repo) = self.repo.clone() else {
            util::info(self.hwnd, "Open a repository first (File › Open Repository).");
            return;
        };
        let noun = match t {
            ItemType::Feature => "Feature",
            ItemType::Bug => "Bug",
            ItemType::Task => "Task",
        };
        let Some(title) = dialogs::prompt(self.hwnd, &format!("New {noun}"), "Title:", "", "Create", "NewItemTitle") else { return };
        if title.trim().is_empty() {
            return;
        }
        docs::save_all(self);
        // Rule 4.1: the selection only decides which .plans/ (repo or component); never the type folder.
        let selection = sidebar::selection_path(self);
        match repo.create_item_for(t, title.trim().to_string(), selection) {
            Ok(res) => {
                if let Some(n) = res.notice {
                    self.set_notice(Some(n));
                }
                self.refresh();
                docs::open(self, &res.item.md_path);
                self.flash(&format!("Created {} in {}.", res.item.id.clone().unwrap_or_default(), res.item.folder));
            }
            Err(e) => util::error(self.hwnd, &e.to_string()),
        }
    }

    /// The items Approve, Revoke and Check Progress act on: the selected items in the list when the list has
    /// focus or several are selected, else the open item.
    pub fn approval_targets(&self) -> Vec<planner_core::ItemSummary> {
        let selected = self.items.selected_items();
        if selected.len() > 1 || (util::focused() == self.items.list && !selected.is_empty()) {
            return selected.into_iter().filter(|i| i.item_type.is_some()).collect();
        }
        if let Some(s) = self.docs.active_doc().and_then(|d| d.summary.clone()) {
            if s.item_type.is_some() {
                return vec![s];
            }
        }
        selected.into_iter().filter(|i| i.item_type.is_some()).take(1).collect()
    }

    fn verify_targets(&self) -> Vec<planner_core::ItemSummary> {
        self.approval_targets().into_iter().filter(|i| i.item_type == Some(ItemType::Bug)).collect()
    }

    fn set_approval(&mut self, approve: bool) {
        let Some(repo) = self.repo.clone() else { return };
        let targets = self.approval_targets();
        if targets.is_empty() {
            self.flash("Select or open an item to approve.");
            return;
        }
        docs::save_all(self);
        let paths: Vec<String> = targets.iter().map(|t| t.md_path.clone()).collect();
        let r = if approve { repo.approve(paths) } else { repo.revoke(paths) };
        match r {
            Ok(done) => {
                self.refresh();
                let n = done.len();
                self.flash(&match (approve, n) {
                    (true, 1) => "Approved for implementation.".to_string(),
                    (true, _) => format!("Approved {n} items for implementation."),
                    (false, 1) => "Approval revoked.".to_string(),
                    (false, _) => format!("Revoked approval of {n} items."),
                });
            }
            Err(e) => util::error(self.hwnd, &e.to_string()),
        }
    }

    /// Verify (the Mac app's ⌥⌘V): marks the selected or open bugs as verified, or back to fixed when they
    /// already are.
    fn verify(&mut self) {
        let Some(repo) = self.repo.clone() else { return };
        let bugs = self.verify_targets();
        if bugs.is_empty() {
            self.flash("Mark a bug as verified: open or select a bug first.");
            return;
        }
        docs::save_all(self);
        let all_verified = bugs.iter().all(|b| b.status.as_deref() == Some("verified"));
        let status = if all_verified { "fixed" } else { "verified" };
        let mut changed = 0;
        for b in &bugs {
            if b.status.as_deref() == Some(status) {
                continue;
            }
            match repo.set_status(b.md_path.clone(), status.into()) {
                Ok(_) => changed += 1,
                Err(e) => util::error(self.hwnd, &e.to_string()),
            }
        }
        self.refresh();
        self.flash(&match (status, changed) {
            ("verified", 1) => "Marked as verified.".to_string(),
            ("verified", n) => format!("Marked {n} bugs as verified."),
            (_, 1) => "Marked as fixed, not verified.".to_string(),
            (_, n) => format!("Marked {n} bugs as not verified."),
        });
    }

    fn set_status_index(&mut self, index: usize) {
        let Some(t) = self.docs.active_doc().and_then(|d| d.summary.as_ref()).and_then(|s| s.item_type) else { return };
        if let Some(s) = t.statuses().get(index) {
            docs::set_status(self, s);
        }
    }

    fn set_priority_index(&mut self, index: usize) {
        if let Some(p) = planner_core::priorities().get(index).cloned() {
            docs::set_priority(self, &p);
        }
    }

    fn open_spec(&mut self) {
        let Some(repo) = self.repo.clone() else { return };
        let specs = repo.spec_files();
        match specs.iter().find(|s| s.dir.is_empty()).or(specs.first()) {
            Some(s) => docs::open(self, &s.md_path),
            None => {
                if util::confirm(self.hwnd, "This repo has no spec.md yet. Run Set Up to create it?") {
                    self.set_up();
                }
            }
        }
    }

    fn set_up(&mut self) {
        let Some(repo) = self.repo.clone() else { return };
        match repo.set_up() {
            Ok(r) => {
                self.refresh();
                let spec = r.spec.map(|s| s.md_path).or_else(|| repo.spec_files().into_iter().find(|s| s.dir.is_empty()).map(|s| s.md_path));
                if let Some(md) = spec {
                    docs::open(self, &md);
                }
                self.flash("Set Up created spec.md and .plans/ with features, bugs and tasks.");
            }
            Err(e) => util::error(self.hwnd, &e.to_string()),
        }
    }

    fn move_plans(&mut self) {
        let Some(repo) = self.repo.clone() else { return };
        docs::save_all(self);
        docs::close_all(self);
        match repo.migrate_plans_folder(None) {
            Ok(_) => {
                self.refresh();
                self.flash("Moved plans/ to .plans/. Commit the rename when you're ready.");
            }
            Err(e) => util::error(self.hwnd, &e.to_string()),
        }
    }

    fn renumber_duplicates(&mut self) {
        let Some(repo) = self.repo.clone() else { return };
        let dups = repo.duplicate_ids();
        if dups.is_empty() {
            util::info(self.hwnd, "No two items share an id.");
            return;
        }
        let list: Vec<String> = dups.iter().map(|d| format!("{} ({} items)", d.id, d.md_paths.len())).collect();
        if !util::confirm(self.hwnd, &format!("These ids are used more than once:\n\n{}\n\nGive every copy except the oldest a new id?", list.join("\n"))) {
            return;
        }
        docs::save_all(self);
        docs::close_all(self);
        let mut n = 0;
        for d in dups {
            for md in d.md_paths.into_iter().skip(1) {
                match repo.renumber(md) {
                    Ok(_) => n += 1,
                    Err(e) => util::error(self.hwnd, &e.to_string()),
                }
            }
        }
        self.refresh();
        self.flash(&format!("Gave {n} item(s) a new id."));
    }
}

unsafe extern "system" fn set_font_proc(h: HWND, l: LPARAM) -> windows::core::BOOL {
    util::set_font(h, windows::Win32::Graphics::Gdi::HFONT(l.0 as *mut _));
    windows::core::BOOL(1)
}

// ---------------------------------------------------------------------------------------------------------------
// Toolbar

struct TbButton {
    cmd: u16,
    text: &'static str,
    style: u32,
    /// The icon left of the text (FEAT-smart-lotus-Z5FD); its image-list index is its position among the
    /// buttons that have one.
    icon: Option<Icon>,
}

const TOOLBAR: &[TbButton] = &[
    TbButton { cmd: CMD_NEW_MENU, text: "New", style: BTNS_WHOLEDROPDOWN, icon: Some(Icon::Add) },
    TbButton { cmd: 0, text: "", style: BTNS_SEP, icon: None },
    TbButton { cmd: CMD_APPROVE_TOGGLE, text: "Approve", style: BTNS_BUTTON, icon: Some(Icon::Accept) },
    TbButton { cmd: CMD_VERIFY, text: "Verify", style: BTNS_BUTTON, icon: Some(Icon::Completed) },
    TbButton { cmd: 0, text: "", style: BTNS_SEP, icon: None },
    TbButton { cmd: CMD_VIEW_SOURCE, text: "Source", style: (BTNS_CHECK | 0x04), icon: Some(Icon::Code) },
    TbButton { cmd: CMD_VIEW_SPLIT, text: "Split", style: (BTNS_CHECK | 0x04), icon: Some(Icon::Split) },
    TbButton { cmd: CMD_VIEW_PREVIEW, text: "Preview", style: (BTNS_CHECK | 0x04), icon: Some(Icon::View) },
    TbButton { cmd: 0, text: "", style: BTNS_SEP, icon: None },
    TbButton { cmd: CMD_HIDE_DONE, text: "Hide Done", style: BTNS_CHECK, icon: Some(Icon::Filter) },
    TbButton { cmd: 0, text: "", style: BTNS_SEP, icon: None },
    TbButton { cmd: CMD_TOGGLE_ASSISTANT, text: "Assistant", style: BTNS_CHECK, icon: Some(Icon::Chat) },
];

/// The toolbar's image index for each button with an icon, in `TOOLBAR` order.
fn toolbar_icons() -> impl Iterator<Item = Icon> {
    TOOLBAR.iter().filter_map(|b| b.icon)
}

/// (Re)builds the toolbar's normal and disabled image lists at the current DPI and colours (20 DIP icons).
fn set_toolbar_images(tb: HWND) {
    if icons::face().is_none() {
        return;
    }
    let size = theme::px(20);
    for (msg, disabled) in [(TB_SETIMAGELIST, false), (TB_SETDISABLEDIMAGELIST, true)] {
        let (color, alpha) = icons::color(disabled);
        unsafe {
            let list = ImageList_Create(size, size, ILC_COLOR32, TOOLBAR.len() as i32, 0);
            for icon in toolbar_icons() {
                let bmp = icons::bitmap_alpha(icon, size, color, alpha).unwrap_or_default();
                ImageList_Add(list, bmp, None);
            }
            let old = send(tb, msg, 0, list.0 as isize);
            if old != 0 {
                let _ = ImageList_Destroy(Some(HIMAGELIST(old)));
            }
        }
    }
}

fn create_toolbar(parent: HWND) -> (HWND, HWND) {
    let rebar = util::create_child(
        REBARCLASSNAMEW,
        "",
        WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WINDOW_STYLE(RBS_VARHEIGHT | CCS_NODIVIDER as u32 | CCS_NOPARENTALIGN as u32 | CCS_NORESIZE as u32),
        WINDOW_EX_STYLE(0),
        parent,
        IDC_REBAR,
    );
    util::set_accessible(rebar, "Toolbar area", "Rebar");
    let tb = util::create_child(
        TOOLBARCLASSNAMEW,
        "",
        WINDOW_STYLE(TBSTYLE_FLAT | TBSTYLE_LIST | TBSTYLE_TOOLTIPS | TBSTYLE_TRANSPARENT | CCS_NODIVIDER as u32 | CCS_NORESIZE as u32 | CCS_NOPARENTALIGN as u32),
        WINDOW_EX_STYLE(0),
        rebar,
        IDC_TOOLBAR,
    );
    util::set_accessible(tb, "Toolbar", "Toolbar");
    send(tb, TB_BUTTONSTRUCTSIZE, std::mem::size_of::<TBBUTTON>(), 0);
    send(tb, TB_SETEXTENDEDSTYLE, 0, (TBSTYLE_EX_DRAWDDARROWS | TBSTYLE_EX_DOUBLEBUFFER) as isize);
    set_toolbar_images(tb);
    send(tb, TB_SETPADDING, 0, ((theme::px(8) as isize) << 16) | theme::px(12) as isize);
    let has_icons = icons::face().is_some();
    let mut image = 0;
    for b in TOOLBAR {
        let string = if b.text.is_empty() {
            -1isize
        } else {
            let mut w: Vec<u16> = b.text.encode_utf16().collect();
            w.extend_from_slice(&[0, 0]);
            send(tb, TB_ADDSTRINGW, 0, w.as_ptr() as isize)
        };
        let bitmap = if b.style == BTNS_SEP {
            theme::px(8)
        } else if has_icons && b.icon.is_some() {
            image += 1;
            image - 1
        } else {
            I_IMAGENONE
        };
        let btn = TBBUTTON {
            iBitmap: bitmap,
            idCommand: b.cmd as i32,
            fsState: TBSTATE_ENABLED as u8,
            fsStyle: (b.style | if b.style == BTNS_SEP { 0 } else { BTNS_AUTOSIZE | BTNS_SHOWTEXT }) as u8,
            iString: string,
            ..Default::default()
        };
        send(tb, TB_ADDBUTTONSW, 1, &btn as *const _ as isize);
    }
    send(tb, TB_AUTOSIZE, 0, 0);
    update_rebar_band(rebar, tb);
    (rebar, tb)
}

/// Paints one toolbar button in dark mode: a rounded highlight for hot, pressed and checked buttons, the icon from
/// the toolbar's (normal or disabled) image list, the label, and the New ▾ arrow.
fn draw_toolbar_button(cd: &NMTBCUSTOMDRAW) {
    use windows::Win32::Graphics::Gdi::*;
    let hdc = cd.nmcd.hdc;
    let rc = cd.nmcd.rc;
    let tb = cd.nmcd.hdr.hwndFrom;
    let cmd = cd.nmcd.dwItemSpec;
    let st = cd.nmcd.uItemState;
    let p = theme::palette();
    let px = theme::px;
    let disabled = st.0 & CDIS_DISABLED.0 != 0;
    theme::fill(hdc, &rc, p.window);
    let bg = if disabled {
        None
    } else if st.0 & CDIS_SELECTED.0 != 0 {
        Some(theme::rgb(0x4A, 0x4A, 0x4A))
    } else if st.0 & CDIS_CHECKED.0 != 0 {
        Some(p.selection)
    } else if st.0 & CDIS_HOT.0 != 0 {
        Some(theme::rgb(0x3A, 0x3A, 0x3A))
    } else {
        None
    };
    unsafe {
        if let Some(c) = bg {
            let brush = CreateSolidBrush(c);
            let pen = CreatePen(PS_SOLID, 1, c);
            let ob = SelectObject(hdc, HGDIOBJ(brush.0));
            let op = SelectObject(hdc, HGDIOBJ(pen.0));
            let _ = RoundRect(hdc, rc.left + px(1), rc.top + px(2), rc.right - px(1), rc.bottom - px(2), px(6), px(6));
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            let _ = DeleteObject(HGDIOBJ(brush.0));
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
        let mut info = TBBUTTONINFOW { cbSize: std::mem::size_of::<TBBUTTONINFOW>() as u32, dwMask: TBIF_IMAGE | TBIF_STYLE, ..Default::default() };
        send(tb, TB_GETBUTTONINFOW, cmd, &mut info as *mut _ as isize);
        let mut x = rc.left + px(6);
        if info.iImage >= 0 {
            let list = HIMAGELIST(send(tb, if disabled { TB_GETDISABLEDIMAGELIST } else { TB_GETIMAGELIST }, 0, 0));
            let size = px(20);
            let _ = ImageList_Draw(list, info.iImage, hdc, x, rc.top + (rc.bottom - rc.top - size) / 2, ILD_TRANSPARENT);
            x += size + px(4);
        }
        let mut buf = [0u16; 64];
        let n = send(tb, TB_GETBUTTONTEXTW, cmd, buf.as_mut_ptr() as isize).clamp(0, 63) as usize;
        let dropdown = info.fsStyle as u32 & BTNS_WHOLEDROPDOWN != 0;
        let font = HFONT(send(tb, WM_GETFONT, 0, 0) as *mut _);
        let of = SelectObject(hdc, HGDIOBJ(font.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, if disabled { p.subtle } else { p.text });
        let mut tr = RECT { left: x, top: rc.top, right: rc.right - if dropdown { px(16) } else { px(2) }, bottom: rc.bottom };
        DrawTextW(hdc, &mut buf[..n], &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc, of);
        if dropdown {
            // A small down-pointing triangle.
            let cx = rc.right - px(10);
            let cy = (rc.top + rc.bottom) / 2;
            let s = px(3);
            let pts = [POINT { x: cx - s, y: cy - s / 2 }, POINT { x: cx + s, y: cy - s / 2 }, POINT { x: cx, y: cy + s }];
            let c = if disabled { p.subtle } else { p.text };
            let brush = CreateSolidBrush(c);
            let pen = CreatePen(PS_SOLID, 1, c);
            let ob = SelectObject(hdc, HGDIOBJ(brush.0));
            let op = SelectObject(hdc, HGDIOBJ(pen.0));
            let _ = Polygon(hdc, &pts);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            let _ = DeleteObject(HGDIOBJ(brush.0));
            let _ = DeleteObject(HGDIOBJ(pen.0));
        }
    }
}

/// (Re)inserts the toolbar's band, sized to the toolbar's current button height.
fn update_rebar_band(rebar: HWND, tb: HWND) {
    let size = send(tb, TB_GETBUTTONSIZE, 0, 0) as usize;
    let h = util::hiword(size) as u32 + theme::px(6) as u32;
    let mut sz = windows::Win32::Foundation::SIZE::default();
    send(tb, TB_GETMAXSIZE, 0, &mut sz as *mut _ as isize);
    let count = send(rebar, RB_GETBANDCOUNT, 0, 0);
    for _ in 0..count {
        send(rebar, RB_DELETEBAND, 0, 0);
    }
    let band = REBARBANDINFOW {
        cbSize: std::mem::size_of::<REBARBANDINFOW>() as u32,
        fMask: RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_STYLE | RBBIM_SIZE,
        fStyle: RBBS_NOGRIPPER | RBBS_TOPALIGN,
        hwndChild: tb,
        cxMinChild: sz.cx as u32,
        cyMinChild: h,
        cx: sz.cx as u32,
        ..Default::default()
    };
    send(rebar, RB_INSERTBANDW, usize::MAX, &band as *const _ as isize);
}

fn toolbar_button_rect(tb: HWND, cmd: u16) -> RECT {
    let mut r = RECT::default();
    send(tb, TB_GETRECT, cmd as usize, &mut r as *mut _ as isize);
    r
}

fn set_toolbar_text(tb: HWND, cmd: u16, text: &str) {
    let mut w = util::wide(text);
    let info = TBBUTTONINFOW {
        cbSize: std::mem::size_of::<TBBUTTONINFOW>() as u32,
        dwMask: TBIF_TEXT,
        pszText: windows::core::PWSTR(w.as_mut_ptr()),
        ..Default::default()
    };
    send(tb, TB_SETBUTTONINFOW, cmd as usize, &info as *const _ as isize);
}
