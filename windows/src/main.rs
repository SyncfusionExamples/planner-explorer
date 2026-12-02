// SPDX-License-Identifier: Apache-2.0
//! Planner Explorer for Windows: a Win32 + WebView2 front end over `planner-core`.
//!
//! The app is one main window (`app.rs`) whose window procedure handles every command and notification. The
//! panes are child controls grouped in plain panel windows; long-running work (the assistant, file watching,
//! WebView2 callbacks) reports back to the UI thread through an inbox that the window procedure drains.
//!
//! Launch flags: `--repo <path>` opens a repo, `--selftest [--repo <path>]` runs the core self-test (spec 10.2) and
//! prints PASS/FAIL lines, `--ui-test` is set by the UI Automation tests (fresh window state, no restore).
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod assistant;
#[cfg(windows)]
mod attachments;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod dialogs;
#[cfg(windows)]
mod docs;
#[cfg(windows)]
mod editor;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod ids;
#[cfg(windows)]
mod items;
#[cfg(windows)]
mod menus;
#[cfg(windows)]
mod prefs;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod review;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod sidebar;
#[cfg(windows)]
mod tabs;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod util;
#[cfg(windows)]
mod webview;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let repo = arg_value(&args, "--repo");
    if args.iter().any(|a| a == "--selftest") {
        util::attach_console();
        let core_ok = planner_core::selftest::run_and_print(repo.as_deref().map(std::path::Path::new));
        let ui_ok = app::ui_selftest();
        let ok = core_ok && ui_ok;
        if !ui_ok {
            println!("Windows UI self-test FAILED.");
        }
        std::process::exit(if ok { 0 } else { 1 });
    }
    let ui_test = args.iter().any(|a| a == "--ui-test");
    // A bare path (for example from "Open with") opens that repo too.
    let repo = repo.or_else(|| args.iter().find(|a| !a.starts_with("--")).cloned());
    let code = app::run(repo, ui_test);
    std::process::exit(code);
}

#[cfg(windows)]
fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("planner-explorer-win is the Windows app and only runs on Windows. Use the terminal app (planner-explorer) or the macOS app on this system.");
    std::process::exit(1);
}
