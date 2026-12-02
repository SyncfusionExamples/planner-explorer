// SPDX-License-Identifier: Apache-2.0
//! UI Automation tests of the Windows app (spec 10.3).
//!
//! Each test copies a fixture repo to a temporary folder, launches `planner-explorer-win.exe --ui-test --repo
//! <copy>` with the mock AI provider (`PLANNER_EXPLORER_AI_MOCK`), a temporary config folder and no keyring, and
//! drives the window through UI Automation: controls are found by AutomationId or Name, buttons are invoked,
//! text is set through the Value pattern and shortcuts are sent with `SendInput`. Results are checked on disk.
//!
//! The exe comes from `PLANNER_EXPLORER_WIN_EXE` (set by `./build.sh test`) or Cargo's build of the binary. Run
//! them one at a time: `cargo test -p planner-explorer-win --test ui -- --test-threads=1`. They need an
//! interactive desktop session.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows::core::BSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, PAGE_READWRITE};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE};
use windows::Win32::UI::Controls::{BTNS_SEP, TBBUTTON, TB_BUTTONCOUNT, TB_GETBUTTON};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BSTR, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetAncestor, GetForegroundWindow, GetScrollBarInfo, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SendMessageW, SetForegroundWindow, SetWindowPos, GA_ROOTOWNER,
    OBJID_VSCROLL, SCROLLBARINFO, SWP_NOMOVE, SWP_NOZORDER,
};

const TIMEOUT: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------------------------------------------
// Fixtures

struct Fixture {
    dir: PathBuf,
    repo: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture(name: &str, set_up: bool) -> Fixture {
    let dir = std::env::temp_dir().join(format!("pe-ui-{name}-{}-{}", std::process::id(), Instant::now().elapsed().as_nanos()));
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::create_dir_all(dir.join("config")).unwrap();
    if set_up {
        let r = planner_core::PlannerRepo::open(repo.to_string_lossy().to_string()).unwrap();
        r.set_up().unwrap();
        let mut spec = String::from("# Spec\n\n## Purpose\n\nLine A: the purpose.\n\n");
        for i in 0..12 {
            spec.push_str(&format!("Filler paragraph {i}.\n\n"));
        }
        spec.push_str("Line B: the users.\n\n```mermaid\ngraph TD\n  A[Spec] --> B[Items]\n```\n");
        std::fs::write(repo.join("spec.md"), spec).unwrap();
        // A finished feature for the done filter.
        let done = repo.join(".plans/features/FEAT-0001-old-thing");
        std::fs::create_dir_all(&done).unwrap();
        std::fs::write(
            done.join("README.md"),
            "---\nid: FEAT-0001\ntype: feature\ntitle: Old thing\nstatus: done\nimplementation: done\napproved: yes\npriority: low\ncreated: 2026-01-01\nupdated: 2026-01-01\nattachments: []\n---\n\n# Old thing\n",
        )
        .unwrap();
    }
    Fixture { dir, repo }
}

/// OpenRouter's model list in the mock: the Auto pair (Claude Sonnet 5.5 at $3/$15 per M, GPT 6.1 Sol at $2/$12 per M,
/// so Sol wins at $4.50 blended) and an Opus and an Astra model as distractors that Auto must ignore.
fn mock_models() -> serde_json::Value {
    serde_json::json!({"data": [
        {"id": "anthropic/claude-sonnet-5.5", "name": "Claude Sonnet 5.5", "created": 300, "pricing": {"prompt": "0.000003", "completion": "0.000015"}, "architecture": {"input_modalities": ["text", "image", "file"]}},
        {"id": "openai/gpt-6.1-sol", "name": "GPT 6.1 Sol", "created": 310, "pricing": {"prompt": "0.000002", "completion": "0.000012"}, "architecture": {"input_modalities": ["text", "image"]}},
        {"id": "anthropic/claude-opus-5.5", "name": "Claude Opus 5.5", "created": 330, "pricing": {"prompt": "0.0000001", "completion": "0.0000001"}, "architecture": {"input_modalities": ["text", "image"]}},
        {"id": "openai/gpt-6.1-astra", "name": "GPT 6.1 Astra", "created": 340, "pricing": {"prompt": "0.0000001", "completion": "0.0000001"}}
    ]})
}

fn mock_script(dir: &Path, new_spec: &str) -> PathBuf {
    write_mock(dir, serde_json::json!([
        {"tool_calls": [{"name": "write_file", "arguments": {"path": "spec.md", "content": new_spec}}]},
        {"text": "I tightened the purpose and the users.", "cost": 0.0012}
    ]), 0)
}

/// A mock script with these responses and the model list above.
fn write_mock(dir: &Path, responses: serde_json::Value, chunk_delay_ms: u64) -> PathBuf {
    let script = serde_json::json!({"models": mock_models(), "responses": responses, "chunk_delay_ms": chunk_delay_ms});
    let p = dir.join("mock.json");
    std::fs::write(&p, script.to_string()).unwrap();
    p
}

// ---------------------------------------------------------------------------------------------------------------
// The app under test

fn exe() -> PathBuf {
    std::env::var_os("PLANNER_EXPLORER_WIN_EXE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_planner-explorer-win")))
}

struct App {
    child: Child,
    uia: IUIAutomation,
    window: IUIAutomationElement,
    hwnd: HWND,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct KillOnDrop(Option<Child>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Panics with a clear message when the tests run where no window can be shown: a service session (Session 0,
/// for example under an SSH server, a CI agent running as a service or a remote shell). Without this, every test
/// spends its full timeout waiting for a main window that Windows never shows.
fn require_interactive_desktop() {
    use windows::Win32::System::StationsAndDesktops::{GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS};
    unsafe {
        let mut flags = USEROBJECTFLAGS::default();
        let ok = GetProcessWindowStation()
            .ok()
            .map(|ws| {
                GetUserObjectInformationW(windows::Win32::Foundation::HANDLE(ws.0), UOI_FLAGS, Some(&mut flags as *mut _ as *mut _), std::mem::size_of::<USEROBJECTFLAGS>() as u32, None)
                    .is_ok()
            })
            .unwrap_or(false);
        // WSF_VISIBLE (1): the window station has visible display surfaces, which only the interactive WinSta0 does.
        if ok && flags.dwFlags & 1 == 0 {
            panic!(
                "these UI tests need an interactive desktop, but this process runs in a non-interactive window station \
                 (a service session such as an SSH or CI-service shell). Run them from a terminal on the signed-in desktop."
            );
        }
    }
}

fn variant_str(s: &str) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 { vt: VT_BSTR, Anonymous: VARIANT_0_0_0 { bstrVal: std::mem::ManuallyDrop::new(BSTR::from(s)) }, ..Default::default() }),
        },
    }
}

fn variant_i4(v: i32) -> VARIANT {
    VARIANT { Anonymous: VARIANT_0 { Anonymous: std::mem::ManuallyDrop::new(VARIANT_0_0 { vt: VT_I4, Anonymous: VARIANT_0_0_0 { lVal: v }, ..Default::default() }) } }
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        if start.elapsed() > TIMEOUT {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn launch(fx: &Fixture, mock: Option<&Path>) -> App {
    launch_env(fx, mock, &[])
}

/// The request log of the mock provider (one JSON body per line), set for every launch.
fn mock_log(fx: &Fixture) -> Vec<String> {
    std::fs::read_to_string(fx.dir.join("mock-log.jsonl")).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default()
}

fn launch_env(fx: &Fixture, mock: Option<&Path>, env: &[(&str, &str)]) -> App {
    require_interactive_desktop();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut cmd = Command::new(exe());
    cmd.arg("--ui-test").arg("--repo").arg(&fx.repo);
    cmd.env("PLANNER_EXPLORER_CONFIG_DIR", fx.dir.join("config"));
    cmd.env("PLANNER_EXPLORER_KEYRING", "off");
    cmd.env("PLANNER_EXPLORER_AI_MOCK_LOG", fx.dir.join("mock-log.jsonl"));
    for (k, v) in env {
        cmd.env(k, v);
    }
    // A private LOCALAPPDATA: the WebView2 profile and the extracted preview page live in the fixture, never in the
    // user's own app data (whose files may belong to another run or carry other permissions).
    std::fs::create_dir_all(fx.dir.join("localappdata")).unwrap();
    cmd.env("LOCALAPPDATA", fx.dir.join("localappdata"));
    match mock {
        Some(m) => cmd.env("PLANNER_EXPLORER_AI_MOCK", m),
        None => cmd.env("PLANNER_EXPLORER_AI_MOCK", mock_script(&fx.dir, "# Spec\n")),
    };
    // Until `App` owns the child, this guard kills it if a wait below panics: an orphaned app would keep running and
    // hold the test's stdout pipe open, which hangs `cargo test | ...`.
    let mut guard = KillOnDrop(Some(cmd.spawn().expect("launch planner-explorer-win.exe")));
    let uia: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    let root = unsafe { uia.GetRootElement().unwrap() };
    let pid = guard.0.as_ref().unwrap().id() as i32;
    let cond = unsafe { uia.CreatePropertyCondition(UIA_ProcessIdPropertyId, &variant_i4(pid)).unwrap() };
    let window = wait("the main window", || unsafe { root.FindFirst(TreeScope_Children, &cond).ok() });
    let hwnd = unsafe { window.CurrentNativeWindowHandle().unwrap_or_default() };
    let app = App { child: guard.0.take().unwrap(), uia, window, hwnd };
    // The repo is open once the folder tree has its root.
    app.find("FolderTree");
    app
}

impl App {
    fn condition(&self, key: &str) -> IUIAutomationCondition {
        unsafe {
            let by_id = self.uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &variant_str(key)).unwrap();
            let by_name = self.uia.CreatePropertyCondition(UIA_NamePropertyId, &variant_str(key)).unwrap();
            self.uia.CreateOrCondition(&by_id, &by_name).unwrap()
        }
    }

    fn try_find_in(&self, scope: &IUIAutomationElement, key: &str) -> Option<IUIAutomationElement> {
        unsafe { scope.FindFirst(TreeScope_Descendants, &self.condition(key)).ok() }
    }

    /// A control of the main window (or a window it owns) by AutomationId or Name.
    fn find(&self, key: &str) -> IUIAutomationElement {
        wait(key, || self.try_find_in(&self.window, key))
    }

    /// A top-level window of the app (a dialog) by name.
    fn find_window(&self, name: &str) -> IUIAutomationElement {
        wait(name, || unsafe {
            let root = self.uia.GetRootElement().ok()?;
            let pid = self.uia.CreatePropertyCondition(UIA_ProcessIdPropertyId, &variant_i4(self.child.id() as i32)).ok()?;
            let n = self.uia.CreatePropertyCondition(UIA_NamePropertyId, &variant_str(name)).ok()?;
            let both = self.uia.CreateAndCondition(&pid, &n).ok()?;
            root.FindFirst(TreeScope_Descendants, &both).ok()
        })
    }

    fn invoke(&self, key: &str) {
        let el = self.find(key);
        invoke(&el);
    }

    fn name_of(&self, key: &str) -> String {
        unsafe { self.find(key).CurrentName().map(|b| b.to_string()).unwrap_or_default() }
    }

    fn select_item(&self, scope: &IUIAutomationElement, name: &str) {
        // The folder tree is rebuilt when the repo watcher reports changes (right after launch, too), which leaves a
        // found row stale; find it again until Select succeeds.
        wait(name, || unsafe {
            let el = self.try_find_in(scope, name)?;
            let p: IUIAutomationSelectionItemPattern = el.GetCurrentPatternAs(UIA_SelectionItemPatternId).ok()?;
            p.Select().ok()?;
            p.CurrentIsSelected().ok()?.as_bool().then_some(())
        });
    }

    /// Makes the app window the foreground window, so `SendInput` keystrokes reach it. Windows refuses
    /// `SetForegroundWindow` from a process that doesn't own the foreground (another app was clicked meanwhile), so
    /// this asks UI Automation to focus the window, attaches to the foreground thread's input as a fallback, and
    /// checks the result.
    fn bring_to_front(&self) {
        wait("the app window in the foreground (is the desktop locked?)", || unsafe {
            if self.is_foreground() {
                return Some(());
            }
            let _ = self.window.SetFocus();
            let fg = GetForegroundWindow();
            let fg_thread = GetWindowThreadProcessId(fg, None);
            let me = GetCurrentThreadId();
            let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
            let _ = BringWindowToTop(self.hwnd);
            let _ = SetForegroundWindow(self.hwnd);
            if attached {
                let _ = AttachThreadInput(me, fg_thread, false);
            }
            std::thread::sleep(Duration::from_millis(100));
            self.is_foreground().then_some(())
        });
    }

    /// The main window, or a window it owns (a WebView2 popup), is the foreground window.
    fn is_foreground(&self) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            !fg.0.is_null() && (fg == self.hwnd || GetAncestor(fg, GA_ROOTOWNER) == self.hwnd)
        }
    }

    fn keys(&self, mods: &[VIRTUAL_KEY], key: VIRTUAL_KEY) {
        self.bring_to_front();
        std::thread::sleep(Duration::from_millis(200));
        let mut inputs = Vec::new();
        let ev = |vk: VIRTUAL_KEY, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
        };
        for m in mods {
            inputs.push(ev(*m, false));
        }
        inputs.push(ev(key, false));
        inputs.push(ev(key, true));
        for m in mods.iter().rev() {
            inputs.push(ev(*m, true));
        }
        unsafe {
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
        std::thread::sleep(Duration::from_millis(300));
    }

    /// Picks `file` in an open file dialog titled `title`.
    fn pick_in_dialog(&self, title: &str, file: &Path) {
        let dialog = self.find_window(title);
        // The file name box is an Edit (AutomationId 1148) inside a ComboBox with the same AutomationId; set the Edit.
        let name = wait("the file name box", || unsafe {
            let id = self.uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &variant_str("1148")).ok()?;
            let edit = self.uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &variant_i4(UIA_EditControlTypeId.0)).ok()?;
            dialog.FindFirst(TreeScope_Descendants, &self.uia.CreateAndCondition(&id, &edit).ok()?).ok()
        });
        set_value(&name, &file.to_string_lossy());
        let open = wait("the Open button", || unsafe { dialog.FindFirst(TreeScope_Children, &self.condition("1")).ok() });
        invoke(&open);
    }

    /// Picks several files in one folder: the file name box takes them as quoted names.
    fn pick_many_in_dialog(&self, title: &str, files: &[&Path]) {
        let dialog = self.find_window(title);
        let name = wait("the file name box", || unsafe {
            let id = self.uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &variant_str("1148")).ok()?;
            let edit = self.uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &variant_i4(UIA_EditControlTypeId.0)).ok()?;
            dialog.FindFirst(TreeScope_Descendants, &self.uia.CreateAndCondition(&id, &edit).ok()?).ok()
        });
        // First go to the folder, then name the files in it.
        let folder = files[0].parent().unwrap();
        set_value(&name, &folder.to_string_lossy());
        let open = wait("the Open button", || unsafe { dialog.FindFirst(TreeScope_Children, &self.condition("1")).ok() });
        invoke(&open);
        let names: Vec<String> = files.iter().map(|f| format!("\"{}\"", f.file_name().unwrap().to_string_lossy())).collect();
        set_value(&name, &names.join(" "));
        invoke(&open);
    }

    /// The window's DPI scale (1.0 at 96 DPI).
    fn scale(&self) -> f64 {
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd) };
        if dpi == 0 {
            1.0
        } else {
            dpi as f64 / 96.0
        }
    }

    /// An element's height in DIP.
    fn height_dip(&self, key: &str) -> f64 {
        let r = rect(&self.find(key));
        (r.bottom - r.top) as f64 / self.scale()
    }

    /// Creates an item with a shortcut and the title prompt.
    fn new_item(&self, mods: &[VIRTUAL_KEY], key: VIRTUAL_KEY, title: &str) {
        self.keys(mods, key);
        let edit = self.find("NewItemTitle");
        set_value(&edit, title);
        self.invoke("Create");
    }
}

fn invoke(el: &IUIAutomationElement) {
    unsafe {
        if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            p.Invoke().unwrap();
        } else if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
            p.Toggle().unwrap();
        } else {
            panic!("element can't be invoked");
        }
    }
    std::thread::sleep(Duration::from_millis(250));
}

fn rect(el: &IUIAutomationElement) -> RECT {
    unsafe { el.CurrentBoundingRectangle().unwrap() }
}

fn value_of(el: &IUIAutomationElement) -> String {
    unsafe {
        let p: IUIAutomationValuePattern = el.GetCurrentPatternAs(UIA_ValuePatternId).expect("value pattern");
        p.CurrentValue().map(|b| b.to_string()).unwrap_or_default()
    }
}

/// The whole text of a RichEdit (TextPattern) or an edit (ValuePattern).
fn text_of(el: &IUIAutomationElement) -> String {
    unsafe {
        if let Ok(p) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            if let Ok(r) = p.DocumentRange() {
                return r.GetText(-1).map(|b| b.to_string()).unwrap_or_default();
            }
        }
    }
    value_of(el)
}

fn window_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}

fn native(el: &IUIAutomationElement) -> HWND {
    unsafe { el.CurrentNativeWindowHandle().unwrap_or_default() }
}

/// Mouse input at screen coordinates. Each event carries its own absolute position (a move plus `flags`), so a
/// button press lands where it was aimed even if something else (the user's mouse, a remote desktop client) moved
/// the cursor since the last event.
fn mouse_at(at: (i32, i32), flags: MOUSE_EVENT_FLAGS) {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
    let (left, top, w, h) = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
    // Absolute coordinates run from 0 to 65535 across the virtual desktop; aim at the pixel's centre.
    let norm = |v: i32, origin: i32, size: i32| ((((v - origin) as i64 * 2 + 1) * 65536) / (size.max(1) as i64 * 2)) as i32;
    let mi = MOUSEINPUT { dx: norm(at.0, left, w), dy: norm(at.1, top, h), dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | flags, ..Default::default() };
    let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
    unsafe {
        SendInput(&[i], std::mem::size_of::<INPUT>() as i32);
    }
}

fn drag(from: (i32, i32), to: (i32, i32)) {
    mouse_at(from, MOUSE_EVENT_FLAGS(0));
    std::thread::sleep(Duration::from_millis(100));
    mouse_at(from, MOUSEEVENTF_LEFTDOWN);
    for k in 1..=10 {
        std::thread::sleep(Duration::from_millis(30));
        mouse_at((from.0 + (to.0 - from.0) * k / 10, from.1 + (to.1 - from.1) * k / 10), MOUSE_EVENT_FLAGS(0));
    }
    std::thread::sleep(Duration::from_millis(100));
    mouse_at(to, MOUSEEVENTF_LEFTUP);
    std::thread::sleep(Duration::from_millis(400));
}

fn double_click(at: (i32, i32)) {
    mouse_at(at, MOUSE_EVENT_FLAGS(0));
    std::thread::sleep(Duration::from_millis(100));
    for _ in 0..2 {
        mouse_at(at, MOUSEEVENTF_LEFTDOWN);
        mouse_at(at, MOUSEEVENTF_LEFTUP);
        std::thread::sleep(Duration::from_millis(60));
    }
    std::thread::sleep(Duration::from_millis(400));
}

fn center(r: RECT) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn set_value(el: &IUIAutomationElement, text: &str) {
    unsafe {
        let p: IUIAutomationValuePattern = el.GetCurrentPatternAs(UIA_ValuePatternId).expect("value pattern");
        p.SetValue(&BSTR::from(text)).unwrap();
    }
}

fn find_file(dir: &Path, f: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(hit) = find_file(&p, f) {
                return Some(hit);
            }
        } else if f(&p) {
            return Some(p);
        }
    }
    None
}

fn item_readme(repo: &Path, type_dir: &str, slug: &str) -> Option<PathBuf> {
    let dir = repo.join(".plans").join(type_dir);
    std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(slug))).map(|p| p.join("README.md")).filter(|p| p.is_file())
}

// ---------------------------------------------------------------------------------------------------------------
// Scenarios (spec 10.3)

#[test]
fn set_up_creates_spec_and_plans() {
    let fx = fixture("setup", false);
    let app = launch(&fx, None);
    let banner = app.find("BannerAction");
    assert_eq!(unsafe { banner.CurrentName().unwrap().to_string() }, "Set Up");
    invoke(&banner);
    // Set Up writes the folders one after another, and Invoke returns before it finishes: wait for every file.
    let expected: Vec<PathBuf> = std::iter::once(fx.repo.join("spec.md"))
        .chain(["features", "bugs", "tasks"].iter().flat_map(|t| ["AGENTS.md", ".planner.toml", "CLAUDE.md"].map(|f| fx.repo.join(".plans").join(t).join(f))))
        .collect();
    wait("spec.md and .plans/{features,bugs,tasks}", || expected.iter().all(|p| p.is_file()).then_some(()));
}

#[test]
fn new_items_ignore_an_unrelated_selected_folder() {
    let fx = fixture("new", true);
    let app = launch(&fx, None);
    let tree = app.find("FolderTree");
    app.select_item(&tree, "src");
    app.new_item(&[VK_CONTROL], VK_N, "Login form");
    app.new_item(&[VK_CONTROL, VK_SHIFT], VK_B, "Crash on save");
    app.new_item(&[VK_CONTROL, VK_SHIFT], VK_T, "Upgrade tokio");
    wait("the feature", || item_readme(&fx.repo, "features", "login-form"));
    wait("the bug", || item_readme(&fx.repo, "bugs", "crash-on-save"));
    wait("the task", || item_readme(&fx.repo, "tasks", "upgrade-tokio"));
    assert!(std::fs::read_dir(fx.repo.join("src")).unwrap().count() == 1, "nothing was created in src/");
}

#[test]
fn approve_sets_approved_and_date() {
    let fx = fixture("approve", true);
    let app = launch(&fx, None);
    app.new_item(&[VK_CONTROL], VK_N, "Export to PDF");
    let readme = wait("the feature", || item_readme(&fx.repo, "features", "export-to-pdf"));
    app.invoke("Approve");
    wait("approval", || {
        let t = std::fs::read_to_string(&readme).ok()?;
        (t.contains("approved: yes") && t.contains("approved-on:")).then_some(())
    });
    // Ctrl+Alt+A revokes it again.
    app.keys(&[VK_CONTROL, VK_MENU], VK_A);
    wait("revoked", || {
        let t = std::fs::read_to_string(&readme).ok()?;
        (t.contains("approved: no") && !t.contains("approved-on:")).then_some(())
    });
}

#[test]
fn hide_done_hides_finished_items() {
    let fx = fixture("done", true);
    let app = launch(&fx, None);
    let list = app.find("ItemList");
    wait("the done feature listed", || app.try_find_in(&list, "FEAT-0001"));
    app.invoke("Hide Done");
    wait("the done feature hidden", || app.try_find_in(&list, "FEAT-0001").is_none().then_some(()));
    assert!(app.name_of("ItemCount").contains("open"), "the count says open items");
    app.invoke("Hide Done");
    wait("the done feature back", || app.try_find_in(&list, "FEAT-0001"));
}

#[test]
fn source_split_preview_render_mermaid_as_svg() {
    let fx = fixture("preview", true);
    let app = launch(&fx, None);
    let tree = app.find("FolderTree");
    app.select_item(&tree, "spec.md");
    app.find("Editor");
    app.invoke("Preview");
    wait("a Mermaid diagram rendered as SVG", || app.name_of("PreviewStatus").contains("1 diagram").then_some(()));
    app.invoke("Split");
    app.find("Editor");
    app.invoke("Source");
    // Ctrl+/ toggles Preview, Ctrl+Shift+/ toggles Split.
    app.keys(&[VK_CONTROL], VK_OEM_2);
    app.keys(&[VK_CONTROL], VK_OEM_2);
    app.keys(&[VK_CONTROL, VK_SHIFT], VK_OEM_2);
}

#[test]
fn add_attachment_in_spec_attachments_tab() {
    let fx = fixture("attach", true);
    let file = fx.dir.join("notes.txt");
    std::fs::write(&file, "meeting notes\n").unwrap();
    let app = launch(&fx, None);
    let tree = app.find("FolderTree");
    app.select_item(&tree, "spec.md");
    app.find("Editor");
    // View › Attachments.
    app.keys(&[VK_CONTROL, VK_SHIFT], VK_A);
    app.invoke("AddAttachment");
    app.pick_in_dialog("Add attachments", &file);
    wait("the attachment stored", || fx.repo.join("spec-assets/attachments/notes.txt").is_file().then_some(()));
    wait("the attachment listed", || std::fs::read_to_string(fx.repo.join("spec-assets/attachments.yaml")).ok().filter(|t| t.contains("notes.txt")));
    let list = app.find("AttachmentList");
    wait("the row", || app.try_find_in(&list, "notes.txt"));
}

/// Puts a 2×2 24-bit DIB on the clipboard.
fn put_image_on_clipboard() {
    let mut dib: Vec<u8> = Vec::new();
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&2i32.to_le_bytes());
    dib.extend_from_slice(&2i32.to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&24u16.to_le_bytes());
    dib.extend_from_slice(&[0u8; 24]);
    for _ in 0..2 {
        dib.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]); // two pixels + padding to 8 bytes
    }
    unsafe {
        OpenClipboard(None).unwrap();
        EmptyClipboard().unwrap();
        let h = GlobalAlloc(GMEM_MOVEABLE, dib.len()).unwrap();
        let p = GlobalLock(h) as *mut u8;
        std::ptr::copy_nonoverlapping(dib.as_ptr(), p, dib.len());
        let _ = GlobalUnlock(h);
        SetClipboardData(8 /* CF_DIB */, Some(HANDLE(h.0))).unwrap();
        CloseClipboard().unwrap();
    }
}

#[test]
fn pasting_an_image_saves_a_png_and_links_it() {
    let fx = fixture("paste", true);
    let app = launch(&fx, None);
    app.new_item(&[VK_CONTROL], VK_N, "Screenshot bug");
    let readme = wait("the feature", || item_readme(&fx.repo, "features", "screenshot-bug"));
    let editor = app.find("Editor");
    unsafe {
        let _ = editor.SetFocus();
    }
    put_image_on_clipboard();
    app.keys(&[VK_CONTROL], VK_V);
    let item_dir = readme.parent().unwrap().to_path_buf();
    wait("images/pasted-*.png", || find_file(&item_dir.join("images"), &|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("pasted-") && n.to_string_lossy().ends_with(".png"))));
    // Autosave writes the inline link a second after the paste.
    wait("the inline image link", || std::fs::read_to_string(&readme).ok().filter(|t| t.contains("![](images/pasted-")));
}

#[test]
fn mock_ai_run_accepts_and_rejects_hunks() {
    let fx = fixture("ai", true);
    let original = std::fs::read_to_string(fx.repo.join("spec.md")).unwrap();
    let proposed = original.replace("Line A: the purpose.", "Line A: a sharper purpose.").replace("Line B: the users.", "Line B: named users.");
    let mock = mock_script(&fx.dir, &proposed);
    let app = launch(&fx, Some(&mock));
    let tree = app.find("FolderTree");
    app.select_item(&tree, "spec.md");
    app.find("Editor");
    app.invoke("Assistant");
    let input = app.find("AssistantInput");
    set_value(&input, "Tighten the purpose and the users.");
    app.invoke("Send");
    // FEAT-trusty-robin-K62K: Auto picks GPT Sol, the cheaper of the Sonnet/Sol pair; Opus and Astra are ignored.
    wait("the Auto header", || app.name_of("ModelHeader").starts_with("Auto · openai/gpt-6.1-sol · $4.50").then_some(()));
    let review = app.find_window("Review Proposed Changes");
    let hunks = wait("the hunk list", || app.try_find_in(&review, "ReviewHunks"));
    let rows = wait("two hunks", || unsafe {
        let c = app.uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &variant_i4(UIA_ListItemControlTypeId.0)).ok()?;
        let all = hunks.FindAll(TreeScope_Children, &c).ok()?;
        (all.Length().ok()? >= 2).then_some(all)
    });
    unsafe {
        let first: IUIAutomationSelectionItemPattern = rows.GetElement(0).unwrap().GetCurrentPatternAs(UIA_SelectionItemPatternId).unwrap();
        first.Select().unwrap();
    }
    invoke(&app.try_find_in(&review, "AcceptHunk").unwrap());
    unsafe {
        let second: IUIAutomationSelectionItemPattern = rows.GetElement(1).unwrap().GetCurrentPatternAs(UIA_SelectionItemPatternId).unwrap();
        second.Select().unwrap();
    }
    invoke(&app.try_find_in(&review, "RejectHunk").unwrap());
    invoke(&app.try_find_in(&review, "ApplyReview").unwrap());
    wait("only the accepted hunk written", || {
        let t = std::fs::read_to_string(fx.repo.join("spec.md")).ok()?;
        (t.contains("a sharper purpose") && t.contains("Line B: the users.")).then_some(())
    });
    assert!(app.name_of("Transcript").len() < 100_000);
}

#[test]
fn toolbar_buttons_have_images() {
    let fx = fixture("toolbar", true);
    let app = launch(&fx, None);
    let tb = unsafe { app.find("Toolbar").CurrentNativeWindowHandle().unwrap() };
    // TB_GETBUTTON writes into the app's memory: read it back from there.
    unsafe {
        let process = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, false, app.child.id()).unwrap();
        let size = std::mem::size_of::<TBBUTTON>();
        let remote = VirtualAllocEx(process, None, size, MEM_COMMIT, PAGE_READWRITE);
        assert!(!remote.is_null());
        let count = SendMessageW(tb, TB_BUTTONCOUNT, None, None).0;
        let mut with_images = 0;
        for i in 0..count {
            SendMessageW(tb, TB_GETBUTTON, Some(WPARAM(i as usize)), Some(LPARAM(remote as isize)));
            let mut b = TBBUTTON::default();
            ReadProcessMemory(process, remote, &mut b as *mut _ as *mut _, size, None).unwrap();
            if b.fsStyle as u32 & BTNS_SEP != 0 {
                continue;
            }
            assert!(b.iBitmap >= 0, "toolbar button {} has an image (iBitmap {})", b.idCommand, b.iBitmap);
            with_images += 1;
        }
        let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        let _ = CloseHandle(process);
        assert!(with_images >= 8, "{with_images} toolbar buttons");
    }
}

#[test]
fn web_toggle_persists() {
    let fx = fixture("web", true);
    let app = launch(&fx, None);
    app.invoke("Assistant");
    let toggle = app.find("WebToggle");
    let state = || unsafe { toggle.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).unwrap().CurrentToggleState().unwrap() };
    assert_ne!(state(), ToggleState_Off, "web access is on by default");
    invoke(&toggle);
    wait("web access off in config.toml", || std::fs::read_to_string(fx.dir.join("config/config.toml")).ok().filter(|t| t.contains("web_access = false")));
    assert_eq!(state(), ToggleState_Off);
    invoke(&toggle);
    wait("web access on again", || std::fs::read_to_string(fx.dir.join("config/config.toml")).ok().filter(|t| t.contains("web_access = true")));
}


// ---------------------------------------------------------------------------------------------------------------
// FEAT-smart-lotus-Z5FD: composer layout, scroll bars on demand, Stop in Send's place, toolbar icons

#[test]
fn composer_button_row_sits_under_a_full_width_message_box() {
    let fx = fixture("composer", true);
    let app = launch(&fx, None);
    app.invoke("Assistant");
    let input = rect(&app.find("AssistantInput"));
    let send = rect(&app.find("Send"));
    let panel = rect(&app.find("Assistant panel"));
    assert!(send.top >= input.bottom, "Send ({send:?}) isn't below the message box ({input:?})");
    assert!(input.right - input.left >= panel.right - panel.left - (24.0 * app.scale()) as i32, "the message box isn't full width");
    // FEAT-fair-clover-UR5X: no attach button; the caption says the box is for custom instructions.
    assert!(app.try_find_in(&app.window, "AttachFiles").is_none(), "the conversation attach button is still there");
    assert_eq!(app.name_of("ComposerCaption"), "Custom instructions");
}

/// `STATE_SYSTEM_INVISIBLE` (oleacc).
const STATE_SYSTEM_INVISIBLE: u32 = 0x8000;

fn vscroll_visible(h: HWND) -> bool {
    let mut sbi = SCROLLBARINFO { cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32, ..Default::default() };
    sbi.rgstate[0] = STATE_SYSTEM_INVISIBLE;
    // An edit without WS_VSCROLL may report no scroll bar at all: that counts as invisible.
    let ok = unsafe { GetScrollBarInfo(h, OBJID_VSCROLL, &mut sbi) }.is_ok();
    ok && sbi.rgstate[0] & STATE_SYSTEM_INVISIBLE == 0
}

#[test]
fn message_box_scroll_bar_shows_only_when_the_text_overflows() {
    let fx = fixture("scroll", true);
    let app = launch(&fx, None);
    app.invoke("Assistant");
    let input = app.find("AssistantInput");
    let h = native(&input);
    assert!(!vscroll_visible(h), "an empty message box shows a scroll bar");
    let lines: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
    set_value(&input, &lines.join("\r\n"));
    wait("the scroll bar", || vscroll_visible(h).then_some(()));
    set_value(&input, "");
    wait("no scroll bar", || (!vscroll_visible(h)).then_some(()));
}

#[test]
fn stop_takes_sends_place_during_a_run() {
    let fx = fixture("stop", true);
    let long: String = (0..60).map(|i| format!("word{i} ")).collect();
    let mock = write_mock(&fx.dir, serde_json::json!([{"text": long}]), 150);
    let app = launch(&fx, Some(&mock));
    app.invoke("Assistant");
    let send = native(&app.find("Send"));
    let send_rect = window_rect(send);
    set_value(&app.find("AssistantInput"), "Talk for a while.");
    app.invoke("Send");
    // Stop is hidden until the run starts, so it is found only now.
    let stop = native(&app.find("Stop"));
    wait("Stop shown", || unsafe { IsWindowVisible(stop).as_bool() }.then_some(()));
    assert!(!unsafe { IsWindowVisible(send).as_bool() }, "Send is still visible during the run");
    let stop_rect = window_rect(stop);
    assert_eq!((stop_rect.left, stop_rect.top), (send_rect.left, send_rect.top), "Stop isn't where Send was");
    wait("Send back after the run", || unsafe { IsWindowVisible(send).as_bool() && !IsWindowVisible(stop).as_bool() }.then_some(()));
}

// ---------------------------------------------------------------------------------------------------------------
// FEAT-sunny-swan-RE5T: the resizable message box

#[test]
fn composer_splitter_drags_persists_and_resets() {
    let fx = fixture("splitter", true);
    {
        let app = launch(&fx, None);
        app.invoke("Assistant");
        let h = app.height_dip("AssistantInput");
        assert!((h - 120.0).abs() <= 2.0, "fresh height {h}");
        let split = center(rect(&app.find("ComposerSplitter")));
        app.bring_to_front();
        drag(split, (split.0, split.1 - (80.0 * app.scale()) as i32));
        wait("the dragged height", || ((app.height_dip("AssistantInput") - 200.0).abs() <= 2.0).then_some(()));
    }
    // Relaunched: the height is remembered.
    let app = launch(&fx, None);
    app.invoke("Assistant");
    let h = app.height_dip("AssistantInput");
    assert!((h - 200.0).abs() <= 2.0, "height after relaunch {h}");
    app.bring_to_front();
    double_click(center(rect(&app.find("ComposerSplitter"))));
    wait("the default height", || ((app.height_dip("AssistantInput") - 120.0).abs() <= 2.0).then_some(()));
}

#[test]
fn shift_return_adds_a_line_and_return_sends() {
    let fx = fixture("keys", true);
    let mock = write_mock(&fx.dir, serde_json::json!([{"text": "ok"}, {"text": "ok"}]), 0);
    let app = launch(&fx, Some(&mock));
    app.invoke("Assistant");
    let input = app.find("AssistantInput");
    unsafe {
        let _ = input.SetFocus();
    }
    app.keys(&[], VK_A);
    app.keys(&[VK_SHIFT], VK_RETURN);
    app.keys(&[], VK_B);
    wait("the two-line draft", || (value_of(&input) == "a\r\nb").then_some(()));
    assert!(mock_log(&fx).is_empty(), "the draft was sent");
    app.keys(&[], VK_RETURN);
    wait("the draft sent", || mock_log(&fx).first().filter(|r| r.contains("a\\r\\nb") || r.contains("a\\nb")).cloned());
    // FEAT-fair-clover-UR5X: Ctrl+Enter sends too.
    set_value(&input, "second message");
    unsafe {
        let _ = input.SetFocus();
    }
    app.keys(&[VK_CONTROL], VK_RETURN);
    wait("Ctrl+Enter sent", || (mock_log(&fx).len() == 2 && mock_log(&fx)[1].contains("second message")).then_some(()));
}

#[test]
fn composer_splitter_is_a_range_value() {
    let fx = fixture("range", true);
    let app = launch(&fx, None);
    app.invoke("Assistant");
    // A 700 DIP tall window.
    let r = window_rect(app.hwnd);
    unsafe {
        let _ = SetWindowPos(app.hwnd, None, 0, 0, r.right - r.left, (700.0 * app.scale()) as i32, SWP_NOMOVE | SWP_NOZORDER);
    }
    std::thread::sleep(Duration::from_millis(500));
    let split = app.find("ComposerSplitter");
    let p: IUIAutomationRangeValuePattern = unsafe { split.GetCurrentPatternAs(UIA_RangeValuePatternId) }.expect("RangeValue pattern");
    unsafe { p.SetValue(300.0).unwrap() };
    // The largest height that leaves the transcript 120 DIP.
    wait("the transcript at its minimum", || ((app.height_dip("Transcript") - 120.0).abs() <= 3.0).then_some(()));
    let h = app.height_dip("AssistantInput");
    assert!(h < 300.0, "the message box took {h} DIP");
    let v = unsafe { p.CurrentValue().unwrap() };
    assert!((v - h).abs() <= 2.0, "RangeValue {v} vs height {h}");
}

// ---------------------------------------------------------------------------------------------------------------
// BUG-kind-narwhal-3X5U: the model list in Settings, and switching models mid-conversation

fn write_config(fx: &Fixture, toml: &str) {
    std::fs::write(fx.dir.join("config/config.toml"), toml).unwrap();
}

#[test]
fn settings_show_the_full_list_with_the_current_model_selected() {
    let fx = fixture("models", true);
    write_config(&fx, "model = \"openai/gpt-6.1-sol\"\n");
    let app = launch(&fx, None);
    app.keys(&[VK_CONTROL], VK_OEM_COMMA);
    let sheet = app.find_window("Settings");
    let search = wait("the search box", || app.try_find_in(&sheet, "Search models"));
    assert_eq!(value_of(&search), "", "the search box is prefilled");
    let list = wait("the model list", || app.try_find_in(&sheet, "Models"));
    let rows = wait("four models", || unsafe {
        let c = app.uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &variant_i4(UIA_ListItemControlTypeId.0)).ok()?;
        let all = list.FindAll(TreeScope_Children, &c).ok()?;
        (all.Length().ok()? == 4).then_some(all)
    });
    let selected = (0..4).find(|i| unsafe {
        rows.GetElement(*i).ok().and_then(|e| e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).ok()).and_then(|p| p.CurrentIsSelected().ok()).is_some_and(|b| b.as_bool())
    });
    let name = unsafe { rows.GetElement(selected.expect("no row selected")).unwrap().CurrentName().unwrap().to_string() };
    assert!(name.contains("openai/gpt-6.1-sol"), "selected {name}");
    invoke(&app.try_find_in(&sheet, "Cancel").unwrap());
}

#[test]
fn changing_the_model_switches_the_open_conversation() {
    let fx = fixture("switch", true);
    let mock = write_mock(&fx.dir, serde_json::json!([{"text": "First answer.", "cost": 0.01}, {"text": "Second answer.", "cost": 0.02}]), 0);
    let app = launch(&fx, Some(&mock));
    app.invoke("Assistant");
    set_value(&app.find("AssistantInput"), "remember kiwi");
    app.invoke("Send");
    wait("the first reply", || (mock_log(&fx).len() == 1 && app.name_of("Cost").contains("0.0100")).then_some(()));
    // Settings › AI: pick Opus, OK.
    app.keys(&[VK_CONTROL], VK_OEM_COMMA);
    let sheet = app.find_window("Settings");
    let list = wait("the model list", || app.try_find_in(&sheet, "Models"));
    app.select_item(&list, "Claude Opus 5.5 — anthropic/claude-opus-5.5 — $0.10 / $0.10 per M tokens");
    invoke(&app.try_find_in(&sheet, "OK").unwrap());
    wait("the new header", || app.name_of("ModelHeader").starts_with("anthropic/claude-opus-5.5").then_some(()));
    wait("the switch notice", || text_of(&app.find("Transcript")).contains("Switched to anthropic/claude-opus-5.5.").then_some(()));
    set_value(&app.find("AssistantInput"), "which fruit?");
    app.invoke("Send");
    let second = wait("the second request", || mock_log(&fx).get(1).cloned());
    assert!(second.contains("\"model\":\"anthropic/claude-opus-5.5\""), "sent to the old model");
    assert!(second.contains("remember kiwi"), "the history was lost");
    wait("the cost keeps adding up", || app.name_of("Cost").contains("0.0300").then_some(()));
    assert!(text_of(&app.find("Transcript")).contains("First answer."), "the transcript was cleared");
}

// ---------------------------------------------------------------------------------------------------------------
// FEAT-fair-clover-UR5X: the editor action strip, Expand Spec, quick actions above the filter

#[test]
fn attach_pdf_and_image_from_the_strip() {
    let fx = fixture("strip", true);
    let pdf = fx.dir.join("report.pdf");
    std::fs::write(&pdf, planner_core::testdata::pdf("Report")).unwrap();
    let png = fx.dir.join("shot.png");
    std::fs::write(&png, planner_core::testdata::png()).unwrap();
    let app = launch(&fx, None);
    app.new_item(&[VK_CONTROL], VK_N, "Export report");
    let readme = wait("the feature", || item_readme(&fx.repo, "features", "export-report"));
    let dir = readme.parent().unwrap().to_path_buf();
    app.invoke("AttachPdf");
    app.pick_in_dialog("Attach PDF", &pdf);
    wait("the PDF copied", || dir.join("attachments/report.pdf").is_file().then_some(()));
    wait("the PDF listed and linked", || {
        std::fs::read_to_string(&readme).ok().filter(|t| t.contains("file: attachments/report.pdf") && t.contains("kind: pdf") && t.contains("[report.pdf](attachments/report.pdf)"))
    });
    app.invoke("AttachImage");
    app.pick_in_dialog("Attach Image", &png);
    wait("the image copied", || dir.join("images/shot.png").is_file().then_some(()));
    wait("the image listed and inline", || std::fs::read_to_string(&readme).ok().filter(|t| t.contains("kind: image") && t.contains("![](images/shot.png)")));
    // The Attachments tab lists both.
    app.keys(&[VK_CONTROL, VK_SHIFT], VK_A);
    let list = app.find("AttachmentList");
    wait("the rows", || app.try_find_in(&list, "report.pdf").and(app.try_find_in(&list, "shot.png")));
}

/// FEAT-royal-cougar-M8RU: Attach Markdown takes Markdown and HTML together; its tooltip lists the types.
#[test]
fn attach_markdown_from_the_strip() {
    let fx = fixture("stripmd", true);
    let md = fx.dir.join("sample.md");
    std::fs::write(&md, "# Sample notes\n").unwrap();
    let html = fx.dir.join("sample.html");
    std::fs::write(&html, "<!doctype html><p>Sample</p>\n").unwrap();
    let app = launch(&fx, None);
    app.new_item(&[VK_CONTROL], VK_N, "Import notes");
    let readme = wait("the feature", || item_readme(&fx.repo, "features", "import-notes"));
    let dir = readme.parent().unwrap().to_path_buf();
    let help = unsafe { app.find("AttachMarkdown").CurrentHelpText().map(|b| b.to_string()).unwrap_or_default() };
    for ext in ["md", "html", "txt"] {
        assert!(help.contains(ext), "the tooltip lacks {ext}: {help}");
    }
    app.invoke("AttachMarkdown");
    app.pick_many_in_dialog("Attach Markdown", &[&md, &html]);
    wait("both files copied", || (dir.join("attachments/sample.md").is_file() && dir.join("attachments/sample.html").is_file()).then_some(()));
    wait("both listed with their kinds and linked", || {
        std::fs::read_to_string(&readme).ok().filter(|t| {
            let md_kind = t.find("file: attachments/sample.md").is_some_and(|i| t[i..].lines().nth(1).is_some_and(|l| l.contains("kind: markdown")));
            let html_kind = t.find("file: attachments/sample.html").is_some_and(|i| t[i..].lines().nth(1).is_some_and(|l| l.contains("kind: text")));
            md_kind && html_kind && t.contains("[sample.md](attachments/sample.md)") && t.contains("[sample.html](attachments/sample.html)")
        })
    });
}

#[test]
fn attach_zip_to_the_spec() {
    let fx = fixture("stripzip", true);
    let zip = fx.dir.join("logs.zip");
    std::fs::write(&zip, planner_core::testdata::zip(&[("a.log", "x")])).unwrap();
    let app = launch(&fx, None);
    let tree = app.find("FolderTree");
    app.select_item(&tree, "spec.md");
    app.find("Editor");
    app.invoke("AttachZip");
    app.pick_in_dialog("Attach Zip", &zip);
    wait("the zip stored", || fx.repo.join("spec-assets/attachments/logs.zip").is_file().then_some(()));
    wait("the zip listed", || std::fs::read_to_string(fx.repo.join("spec-assets/attachments.yaml")).ok().filter(|t| t.contains("logs.zip")));
}

#[test]
fn quick_actions_sit_above_the_filter() {
    let fx = fixture("quick", true);
    let app = launch(&fx, None);
    let quick = rect(&app.find("CompleteWithAI"));
    let filter = rect(&app.find("ItemFilter"));
    assert!(quick.bottom <= filter.top, "Complete with AI ({quick:?}) isn't above the filter ({filter:?})");
    let panel = rect(&app.find("Items"));
    assert!(quick.left >= panel.left && quick.right <= panel.right, "the quick actions aren't in the item list column");
    app.invoke("Assistant");
    let assistant = rect(&app.find("Assistant panel"));
    assert!(quick.right <= assistant.left, "Complete with AI is still in the assistant panel");
}

#[test]
fn expand_spec_sends_the_custom_instruction() {
    let fx = fixture("expand", true);
    let mock = write_mock(&fx.dir, serde_json::json!([{"text": "Questions follow."}]), 0);
    let app = launch(&fx, Some(&mock));
    // Settings › AI: a custom instruction.
    app.keys(&[VK_CONTROL], VK_OEM_COMMA);
    let sheet = app.find_window("Settings");
    // By AutomationId: the label above the box has the same name.
    let edit = wait("the instruction box", || app.try_find_in(&sheet, "ExpandSpecinstruction"));
    set_value(&edit, "List every edge case.");
    invoke(&app.try_find_in(&sheet, "OK").unwrap());
    wait("the instruction saved", || std::fs::read_to_string(fx.dir.join("config/config.toml")).ok().filter(|t| t.contains("List every edge case.")));
    let tree = app.find("FolderTree");
    app.select_item(&tree, "spec.md");
    app.find("Editor");
    app.invoke("ExpandSpec");
    let req = wait("the expand request", || mock_log(&fx).first().cloned());
    assert!(req.contains("List every edge case.\\n\\nThe file is `spec.md`"), "{req}");
    wait("the instruction in the transcript", || text_of(&app.find("Transcript")).contains("List every edge case.").then_some(()));
}

// ---------------------------------------------------------------------------------------------------------------
// README screenshot

/// Takes `docs/screenshots/windows.png` for the README: the same scene as the macOS screenshot (an item in Split view
/// with the assistant asking a clarifying question). Not a check, so it only runs when asked for:
/// `cargo test -p planner-explorer-win --test ui -- --ignored --exact readme_screenshot`. It needs an interactive
/// desktop and uses the system's light or dark mode.
#[test]
#[ignore]
fn readme_screenshot() {
    use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    unsafe {
        // Real pixels, not the 96-DPI virtualised ones.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let fx = fixture("screenshot", false);
    let r = planner_core::PlannerRepo::open(fx.repo.to_string_lossy().to_string()).unwrap();
    r.set_up().unwrap();
    std::fs::write(fx.repo.join("spec.md"), "# Fixture App\n\n## Purpose\n\nA small app to show Planner Explorer.\n").unwrap();
    let item = |dir: &str, front: &str, body: &str| {
        let d = fx.repo.join(dir);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("README.md"), format!("---\n{front}created: 2026-11-20\nupdated: 2026-11-20\nattachments: []\n---\n\n{body}")).unwrap();
    };
    item(
        ".plans/features/FEAT-0001-login",
        "id: FEAT-0001\ntype: feature\ntitle: Login\nstatus: proposed\nimplementation: none\napproved: no\npriority: medium\n",
        "# Login\n\n## Summary\n\n<!-- One or two sentences: what this feature does and who it is for. -->\n\n## Motivation\n\n## Requirements\n\n- [ ] Users sign in with email and password\n\n## Acceptance criteria\n\n- [ ] A wrong password shows an error\n\n## Design notes\n\n## Out of scope\n\n## Implementation log\n",
    );
    item(
        ".plans/features/FEAT-0002-done-thing",
        "id: FEAT-0002\ntype: feature\ntitle: Done thing\nstatus: done\nimplementation: done\napproved: yes\npriority: low\n",
        "# Done thing\n\n## Requirements\n\n- [x] It works\n",
    );
    let mock = write_mock(
        &fx.dir,
        serde_json::json!([
            {"text": "Let me ask first.", "tool_calls": [{"name": "ask_user", "arguments": {"questions": [{"question": "How do users sign in?", "options": ["Email and password", "Single sign-on"]}]}}], "cost": 0.0010}
        ]),
        0,
    );
    let app = launch(&fx, Some(&mock));
    let list = app.find("ItemList");
    app.select_item(&list, "FEAT-0001");
    app.find("Editor");
    app.invoke("Split");
    app.invoke("CompleteWithAI");
    app.find("Question1Option1");
    app.bring_to_front();
    // Let the preview and the question card finish drawing.
    std::thread::sleep(Duration::from_millis(2500));
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/screenshots/windows.png");
    capture_window(app.hwnd, &out);
    println!("wrote {}", out.display());
}

/// Saves the window as it is on screen as a PNG, cropped to the visible frame (without the invisible resize borders).
fn capture_window(hwnd: HWND, out: &Path) {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let outer = window_rect(hwnd);
        let mut frame = RECT::default();
        DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).unwrap();
        let (w, h) = (outer.right - outer.left, outer.bottom - outer.top);
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(dc, HGDIOBJ(bmp.0));
        // What is on screen (the window is in front), WebView2 content included.
        BitBlt(dc, 0, 0, w, h, Some(screen), outer.left, outer.top, SRCCOPY).unwrap();

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        SelectObject(dc, old);
        GetDIBits(dc, bmp, 0, h as u32, Some(bgra.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        let (x0, y0) = (frame.left - outer.left, frame.top - outer.top);
        let (cw, ch) = (frame.right - frame.left, frame.bottom - frame.top);
        let mut rgba = Vec::with_capacity((cw * ch * 4) as usize);
        for y in y0..y0 + ch {
            for x in x0..x0 + cw {
                let i = ((y * w + x) * 4) as usize;
                rgba.extend_from_slice(&[bgra[i + 2], bgra[i + 1], bgra[i], 255]);
            }
        }
        let file = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
        let mut enc = png::Encoder::new(file, cw as u32, ch as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&rgba).unwrap();
    }
}
