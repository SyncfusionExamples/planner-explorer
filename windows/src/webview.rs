// SPDX-License-Identifier: Apache-2.0
//! WebView2 hosting shared by the preview and the review dialog.
//!
//! One environment is created at startup (asynchronously). Each host (the preview, the review dialog's diff)
//! then creates a controller in its parent window. Every WebView2 callback runs on the UI thread; the callbacks
//! here only push a [`UiEvent`] so the app handles them in its window procedure, never from inside WebView2.

use crate::app::{push_event, UiEvent};
use crate::util::{self, take_pwstr};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};

/// Which host a WebView2 event belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Preview,
    Review,
}

/// Tags for script results the app waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptTag {
    /// The number of Mermaid diagrams rendered as SVG in the preview.
    MermaidCount,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EnvState {
    NotStarted,
    Pending,
    Ready,
    /// The runtime is missing or failed to start.
    Failed,
}

thread_local! {
    static ENV: RefCell<Option<ICoreWebView2Environment>> = const { RefCell::new(None) };
    static STATE: Cell<EnvState> = const { Cell::new(EnvState::NotStarted) };
}

pub const RUNTIME_DOWNLOAD_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// The installed WebView2 runtime version, or None when it is missing.
pub fn runtime_version() -> Option<String> {
    let mut v = PWSTR::null();
    unsafe {
        GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut v).ok()?;
    }
    let s = take_pwstr(v);
    (!s.is_empty()).then_some(s)
}

pub fn state() -> EnvState {
    STATE.with(|s| s.get())
}

/// The folder WebView2 keeps its profile in: `%LOCALAPPDATA%\Syncfusion\PlannerExplorer\WebView2`.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Syncfusion").join("PlannerExplorer")
}

/// Starts creating the shared environment. Pushes `UiEvent::WebEnvReady` when done.
pub fn start_environment() {
    if state() != EnvState::NotStarted {
        return;
    }
    if runtime_version().is_none() {
        STATE.with(|s| s.set(EnvState::Failed));
        push_event(UiEvent::WebEnvReady(false));
        return;
    }
    STATE.with(|s| s.set(EnvState::Pending));
    let folder = HSTRING::from(data_dir().join("WebView2").to_string_lossy().as_ref());
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
        let ok = hr.is_ok() && env.is_some();
        ENV.with(|e| *e.borrow_mut() = env);
        STATE.with(|s| s.set(if ok { EnvState::Ready } else { EnvState::Failed }));
        push_event(UiEvent::WebEnvReady(ok));
        Ok(())
    }));
    let started = unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &folder, None::<&ICoreWebView2EnvironmentOptions>, &handler) };
    if started.is_err() {
        STATE.with(|s| s.set(EnvState::Failed));
        push_event(UiEvent::WebEnvReady(false));
    }
}

/// Creates a WebView2 in `parent`. Pushes `UiEvent::WebControllerReady` when done.
pub fn create_controller(slot: Slot, parent: HWND) -> bool {
    let Some(env) = ENV.with(|e| e.borrow().clone()) else { return false };
    let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, controller| {
        let host = if hr.is_ok() { controller.and_then(|c| Host::new(slot, c).ok()) } else { None };
        push_event(UiEvent::WebControllerReady(slot, host));
        Ok(())
    }));
    unsafe { env.CreateCoreWebView2Controller(parent, &handler).is_ok() }
}

/// A WebView2 control and its web view.
pub struct Host {
    pub slot: Slot,
    pub controller: ICoreWebView2Controller,
    pub webview: ICoreWebView2,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Host({:?})", self.slot)
    }
}

impl Host {
    fn new(slot: Slot, controller: ICoreWebView2Controller) -> windows::core::Result<Host> {
        let webview = unsafe { controller.CoreWebView2()? };
        let host = Host { slot, controller, webview };
        host.configure()?;
        Ok(host)
    }

    fn configure(&self) -> windows::core::Result<()> {
        let slot = self.slot;
        unsafe {
            let settings = self.webview.Settings()?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            // The preview keeps the default menu for Copy; the review has nothing to offer there.
            settings.SetAreDefaultContextMenusEnabled(slot == Slot::Preview)?;

            let mut token = 0i64;
            self.webview.add_WebMessageReceived(
                &WebMessageReceivedEventHandler::create(Box::new(move |_wv, args| {
                    if let Some(args) = args {
                        let mut p = PWSTR::null();
                        if args.WebMessageAsJson(&mut p).is_ok() {
                            push_event(UiEvent::WebMessage(slot, take_pwstr(p)));
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            // Links never navigate the web view away from the app's page: they open in the browser.
            self.webview.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_wv, args| {
                    if let Some(args) = args {
                        let mut p = PWSTR::null();
                        if args.Uri(&mut p).is_ok() {
                            let uri = take_pwstr(p);
                            let allowed = uri.starts_with("https://planner-preview.local/") || uri.starts_with("data:") || uri.starts_with("about:");
                            if !allowed {
                                args.SetCancel(true)?;
                                if uri.starts_with("http://") || uri.starts_with("https://") {
                                    util::shell_open(&uri);
                                }
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            self.webview.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_wv, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                        let mut p = PWSTR::null();
                        if args.Uri(&mut p).is_ok() {
                            let uri = take_pwstr(p);
                            if uri.starts_with("http://") || uri.starts_with("https://") {
                                util::shell_open(&uri);
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            // Keyboard shortcuts pressed while the web view has focus go to the app's commands.
            self.controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_c, args| {
                    if let Some(args) = args {
                        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                        let mut vk = 0u32;
                        args.KeyEventKind(&mut kind)?;
                        args.VirtualKey(&mut vk)?;
                        if kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || kind == COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                            let down = |k: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
                            if let Some(cmd) = crate::menus::command_for_key(vk as u16, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU)) {
                                if slot == Slot::Preview {
                                    args.SetHandled(true)?;
                                    push_event(UiEvent::Command(cmd));
                                }
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    pub fn set_bounds(&self, r: RECT) {
        unsafe {
            let _ = self.controller.SetBounds(r);
        }
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            let _ = self.controller.SetIsVisible(visible);
        }
    }

    /// The page background while loading, so dark mode doesn't flash white.
    pub fn set_background(&self, dark: bool) {
        if let Ok(c2) = self.controller.cast::<ICoreWebView2Controller2>() {
            let c = if dark { COREWEBVIEW2_COLOR { A: 255, R: 13, G: 17, B: 23 } } else { COREWEBVIEW2_COLOR { A: 255, R: 255, G: 255, B: 255 } };
            unsafe {
                let _ = c2.SetDefaultBackgroundColor(c);
            }
        }
    }

    /// Serves `folder` at `https://<host>/`.
    pub fn map_folder(&self, host: &str, folder: &Path) {
        if let Ok(w3) = self.webview.cast::<ICoreWebView2_3>() {
            unsafe {
                let _ = w3.ClearVirtualHostNameToFolderMapping(&HSTRING::from(host));
                let _ = w3.SetVirtualHostNameToFolderMapping(
                    &HSTRING::from(host),
                    &HSTRING::from(folder.to_string_lossy().as_ref()),
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
                );
            }
        }
    }

    pub fn navigate(&self, url: &str) {
        unsafe {
            let _ = self.webview.Navigate(&HSTRING::from(url));
        }
    }

    pub fn navigate_to_string(&self, html: &str) {
        unsafe {
            let _ = self.webview.NavigateToString(&HSTRING::from(html));
        }
    }

    /// Runs a script and ignores its result.
    pub fn execute(&self, js: &str) {
        unsafe {
            let _ = self.webview.ExecuteScript(&HSTRING::from(js), None::<&ICoreWebView2ExecuteScriptCompletedHandler>);
        }
    }

    /// Runs a script; its JSON result arrives as `UiEvent::ScriptResult(tag, json)`.
    pub fn execute_with_result(&self, js: &str, tag: ScriptTag) {
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |hr, json| {
            if hr.is_ok() {
                push_event(UiEvent::ScriptResult(tag, json));
            }
            Ok(())
        }));
        unsafe {
            let _ = self.webview.ExecuteScript(&HSTRING::from(js), &handler);
        }
    }

    pub fn close(&self) {
        unsafe {
            let _ = self.controller.Close();
        }
    }
}
