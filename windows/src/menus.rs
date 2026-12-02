// SPDX-License-Identifier: Apache-2.0
//! The menu bar, context menus and keyboard accelerators.

use crate::icons::{self, Icon};
use crate::ids::*;
use crate::util::wide;
use planner_core::ItemType;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::*;

/// One keyboard shortcut. The same table builds the accelerator table and answers shortcuts pressed inside the
/// WebView2 preview (which doesn't go through `TranslateAccelerator`).
struct Shortcut {
    key: u16,
    ctrl: bool,
    shift: bool,
    alt: bool,
    cmd: u16,
}

const fn sc(key: u16, ctrl: bool, shift: bool, alt: bool, cmd: u16) -> Shortcut {
    Shortcut { key, ctrl, shift, alt, cmd }
}

const VK_SLASH: u16 = 0xBF; // VK_OEM_2: "/?" on US keyboards
const VK_COMMA: u16 = 0xBC; // VK_OEM_COMMA

const SHORTCUTS: &[Shortcut] = &[
    sc(b'O' as u16, true, false, false, CMD_OPEN_REPO),
    sc(b'S' as u16, true, false, false, CMD_SAVE),
    sc(b'W' as u16, true, false, false, CMD_CLOSE_TAB),
    sc(VK_COMMA, true, false, false, CMD_SETTINGS),
    sc(b'D' as u16, true, false, false, CMD_ADD_FAVORITE),
    sc(0x74 /* F5 */, false, false, false, CMD_REFRESH),
    sc(b'F' as u16, true, false, false, CMD_FIND),
    sc(b'H' as u16, true, false, false, CMD_REPLACE),
    sc(0x72 /* F3 */, false, false, false, CMD_FIND_NEXT),
    sc(0x0D /* Enter */, true, false, false, CMD_TOGGLE_TASK),
    sc(VK_SLASH, true, false, false, CMD_TOGGLE_PREVIEW),
    sc(VK_SLASH, true, true, false, CMD_TOGGLE_SPLIT),
    sc(b'D' as u16, true, false, true, CMD_HIDE_DONE),
    sc(b'L' as u16, true, true, false, CMD_TOGGLE_ASSISTANT),
    sc(b'N' as u16, true, false, false, CMD_NEW_FEATURE),
    sc(b'B' as u16, true, true, false, CMD_NEW_BUG),
    sc(b'T' as u16, true, true, false, CMD_NEW_TASK),
    sc(b'A' as u16, true, false, true, CMD_APPROVE_TOGGLE),
    sc(b'V' as u16, true, false, true, CMD_VERIFY),
    sc(b'I' as u16, true, false, true, CMD_COMPLETE_AI),
    sc(b'E' as u16, true, false, true, CMD_EXPAND_SPEC),
    sc(b'P' as u16, true, false, true, CMD_CHECK_PROGRESS),
    sc(b'A' as u16, true, true, false, CMD_SHOW_ATTACHMENTS),
];

/// The command for a key pressed with these modifiers, if it is one of the app's shortcuts.
pub fn command_for_key(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<u16> {
    SHORTCUTS.iter().find(|s| s.key == vk && s.ctrl == ctrl && s.shift == shift && s.alt == alt).map(|s| s.cmd)
}

pub fn accelerators() -> HACCEL {
    let table: Vec<ACCEL> = SHORTCUTS
        .iter()
        .map(|s| {
            let mut f = FVIRTKEY;
            if s.ctrl {
                f |= FCONTROL;
            }
            if s.shift {
                f |= FSHIFT;
            }
            if s.alt {
                f |= FALT;
            }
            ACCEL { fVirt: f, key: s.key, cmd: s.cmd }
        })
        .collect();
    unsafe { CreateAcceleratorTableW(&table).unwrap_or_default() }
}

/// Gives the last item of `menu` an icon (a 16 DIP premultiplied bitmap in `hbmpItem`). Checked items keep their
/// checked state (`MFS_CHECKED`), which the menu draws behind the icon. Items without an icon line up with the
/// others because the menu reserves the bitmap column for all of them.
fn set_last_icon(menu: HMENU, icon: Option<Icon>) {
    let Some(bmp) = icon.and_then(|i| icons::themed(i, crate::theme::px(16))) else { return };
    unsafe {
        let pos = GetMenuItemCount(Some(menu)) - 1;
        if pos < 0 {
            return;
        }
        let mii = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_BITMAP, hbmpItem: bmp, ..Default::default() };
        let _ = SetMenuItemInfoW(menu, pos as u32, true, &mii);
    }
}

fn add(menu: HMENU, cmd: u16, text: &str) {
    let w = wide(text);
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING, cmd as usize, PCWSTR(w.as_ptr()));
    }
    set_last_icon(menu, icons::for_command(cmd));
}

fn sep(menu: HMENU) {
    unsafe {
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
}

fn sub(menu: HMENU, submenu: HMENU, text: &str) {
    sub_icon(menu, submenu, text, None);
}

fn sub_icon(menu: HMENU, submenu: HMENU, text: &str, icon: Option<Icon>) {
    let w = wide(text);
    unsafe {
        let _ = AppendMenuW(menu, MF_POPUP, submenu.0 as usize, PCWSTR(w.as_ptr()));
    }
    set_last_icon(menu, icon);
}

/// Every item of `menu` and its submenus whose command has an icon, with whether its `hbmpItem` is set
/// (self-test).
pub fn icon_report(menu: HMENU, out: &mut Vec<(u16, bool)>) {
    unsafe {
        for pos in 0..GetMenuItemCount(Some(menu)).max(0) {
            let mut mii = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_BITMAP | MIIM_ID | MIIM_SUBMENU, ..Default::default() };
            if GetMenuItemInfoW(menu, pos as u32, true, &mut mii).is_err() {
                continue;
            }
            if !mii.hSubMenu.is_invalid() {
                icon_report(mii.hSubMenu, out);
            } else if icons::for_command(mii.wID as u16).is_some() {
                out.push((mii.wID as u16, !mii.hbmpItem.is_invalid()));
            }
        }
    }
}

pub fn popup() -> HMENU {
    unsafe { CreatePopupMenu().unwrap_or_default() }
}

/// The Status ▸ submenu for an item type.
pub fn status_menu(t: ItemType) -> HMENU {
    let m = popup();
    for (i, s) in t.statuses().iter().enumerate() {
        add(m, CMD_STATUS_BASE + i as u16, s);
    }
    m
}

pub fn priority_menu() -> HMENU {
    let m = popup();
    for (i, p) in planner_core::priorities().iter().enumerate() {
        add(m, CMD_PRIORITY_BASE + i as u16, p);
    }
    m
}

/// The New ▾ menu (toolbar and context menus).
pub fn new_menu() -> HMENU {
    let m = popup();
    add(m, CMD_NEW_FEATURE, "New &Feature\tCtrl+N");
    add(m, CMD_NEW_BUG, "New &Bug\tCtrl+Shift+B");
    add(m, CMD_NEW_TASK, "New &Task\tCtrl+Shift+T");
    m
}

/// Builds the menu bar. `recents` fills File › Recent Repositories.
pub fn menu_bar(recents: &[String]) -> HMENU {
    unsafe {
        let bar = CreateMenu().unwrap_or_default();

        let file = popup();
        add(file, CMD_OPEN_REPO, "&Open Repository…\tCtrl+O");
        let recent = popup();
        fill_recents(recent, recents);
        sub(file, recent, "Recent &Repositories");
        add(file, CMD_ADD_FAVORITE, "Add to &Favorites\tCtrl+D");
        add(file, CMD_REVEAL_REPO, "Show Repository in &Explorer");
        sep(file);
        add(file, CMD_SAVE, "&Save\tCtrl+S");
        add(file, CMD_CLOSE_TAB, "&Close Tab\tCtrl+W");
        sep(file);
        add(file, CMD_SETTINGS, "Se&ttings…\tCtrl+,");
        sep(file);
        add(file, CMD_EXIT, "E&xit");
        sub(bar, file, "&File");

        let edit = popup();
        add(edit, CMD_UNDO, "&Undo\tCtrl+Z");
        add(edit, CMD_REDO, "&Redo\tCtrl+Y");
        sep(edit);
        add(edit, CMD_CUT, "Cu&t\tCtrl+X");
        add(edit, CMD_COPY, "&Copy\tCtrl+C");
        add(edit, CMD_PASTE, "&Paste\tCtrl+V");
        add(edit, CMD_SELECT_ALL, "Select &All\tCtrl+A");
        sep(edit);
        add(edit, CMD_FIND, "&Find…\tCtrl+F");
        add(edit, CMD_FIND_NEXT, "Find &Next\tF3");
        add(edit, CMD_REPLACE, "R&eplace…\tCtrl+H");
        sep(edit);
        add(edit, CMD_TOGGLE_TASK, "Toggle Check&box\tCtrl+Enter");
        add(edit, CMD_ADD_ATTACHMENT, "Add Attac&hment…");
        sub(bar, edit, "&Edit");

        let view = popup();
        add(view, CMD_VIEW_SOURCE, "&Source");
        add(view, CMD_VIEW_SPLIT, "S&plit\tCtrl+Shift+/");
        add(view, CMD_VIEW_PREVIEW, "Pre&view\tCtrl+/");
        sep(view);
        add(view, CMD_SHOW_DOCUMENT, "&Document");
        add(view, CMD_SHOW_ATTACHMENTS, "&Attachments\tCtrl+Shift+A");
        sep(view);
        add(view, CMD_HIDE_DONE, "&Hide Done Items\tCtrl+Alt+D");
        let filter = popup();
        add(filter, CMD_FILTER_ALL, "&All");
        add(filter, CMD_FILTER_OPEN, "&Open");
        add(filter, CMD_FILTER_DONE, "&Done");
        sub_icon(view, filter, "&Filter", Some(Icon::Filter));
        sep(view);
        add(view, CMD_TOGGLE_ASSISTANT, "A&ssistant\tCtrl+Shift+L");
        add(view, CMD_REFRESH, "&Refresh\tF5");
        sub(bar, view, "&View");

        let item = popup();
        add(item, CMD_NEW_FEATURE, "New &Feature\tCtrl+N");
        add(item, CMD_NEW_BUG, "New &Bug\tCtrl+Shift+B");
        add(item, CMD_NEW_TASK, "New &Task\tCtrl+Shift+T");
        sep(item);
        add(item, CMD_APPROVE, "&Approve for Implementation\tCtrl+Alt+A");
        add(item, CMD_REVOKE, "&Revoke Approval");
        add(item, CMD_VERIFY, "Mark as &Verified\tCtrl+Alt+V");
        sep(item);
        sub(item, status_menu(ItemType::Feature), "&Status");
        sub(item, priority_menu(), "&Priority");
        sep(item);
        add(item, CMD_COMPLETE_AI, "&Complete with AI\tCtrl+Alt+I");
        add(item, CMD_EXPAND_SPEC, "E&xpand Spec\tCtrl+Alt+E");
        add(item, CMD_CHECK_PROGRESS, "Check &Progress\tCtrl+Alt+P");
        add(item, CMD_CHECK_FOLDER, "Check F&older");
        sep(item);
        add(item, CMD_NEW_ID, "New &ID for Newer Duplicates…");
        add(item, CMD_REVEAL_ITEM, "Show in &Explorer");
        sub(bar, item, "&Item");

        let repo = popup();
        add(repo, CMD_SET_UP, "&Set Up…");
        add(repo, CMD_MOVE_PLANS, "&Move plans/ to .plans/");
        add(repo, CMD_OPEN_SPEC, "Open &Spec");
        sub(bar, repo, "&Repository");

        let help = popup();
        add(help, CMD_LICENSES, "&Third-Party Licenses");
        add(help, CMD_ABOUT, "&About Planner Explorer");
        sub(bar, help, "&Help");

        bar
    }
}

/// Refills File › Recent Repositories.
pub fn fill_recents(menu: HMENU, recents: &[String]) {
    unsafe {
        while GetMenuItemCount(Some(menu)) > 0 {
            let _ = DeleteMenu(menu, 0, MF_BYPOSITION);
        }
    }
    if recents.is_empty() {
        let w = wide("(none)");
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(w.as_ptr()));
        }
    }
    for (i, r) in recents.iter().take(10).enumerate() {
        add(menu, CMD_RECENT_BASE + i as u16, &format!("&{} {}", (i + 1) % 10, r.replace('&', "&&")));
    }
}

/// The position of Item › Status (Priority follows it), counting separators.
pub const STATUS_POSITION: u32 = 8;

/// The Status submenu inside the Item menu, rebuilt for the open item's type.
pub fn replace_status_submenu(bar: HMENU, t: ItemType) {
    unsafe {
        // Item is the fourth top-level menu.
        let item = GetSubMenu(bar, 3);
        if item.is_invalid() {
            return;
        }
        let w = wide("&Status");
        let _ = DeleteMenu(item, STATUS_POSITION, MF_BYPOSITION);
        let _ = InsertMenuW(item, STATUS_POSITION, MF_BYPOSITION | MF_POPUP, status_menu(t).0 as usize, PCWSTR(w.as_ptr()));
    }
}

/// The File › Recent Repositories submenu.
pub fn recent_submenu(bar: HMENU) -> HMENU {
    unsafe {
        let file = GetSubMenu(bar, 0);
        GetSubMenu(file, 1)
    }
}

/// Sets an item's checked state (`MFS_CHECKED`, which screen readers report). An item with an icon also shows the
/// state in its bitmap ([`icons::checked`]), since themed menus draw no check beside an item bitmap.
pub fn check(bar: HMENU, cmd: u16, on: bool) {
    unsafe {
        CheckMenuItem(bar, cmd as u32, (if on { MF_CHECKED } else { MF_UNCHECKED }).0);
        if let Some(icon) = icons::for_command(cmd) {
            let size = crate::theme::px(16);
            let bmp = if on { icons::checked(icon, size) } else { icons::themed(icon, size) };
            if let Some(bmp) = bmp {
                let mii = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_BITMAP, hbmpItem: bmp, ..Default::default() };
                let _ = SetMenuItemInfoW(bar, cmd as u32, false, &mii);
            }
        }
    }
}

pub fn enable(bar: HMENU, cmd: u16, on: bool) {
    unsafe {
        let _ = EnableMenuItem(bar, cmd as u32, if on { MF_ENABLED } else { MF_GRAYED });
    }
}

/// Shows a context menu at a screen point and returns the chosen command (0 when dismissed).
pub fn track(menu: HMENU, owner: HWND, pt: POINT) -> u16 {
    unsafe {
        let r = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, owner, None);
        let _ = DestroyMenu(menu);
        r.0 as u16
    }
}

pub fn add_item(menu: HMENU, cmd: u16, text: &str) {
    add(menu, cmd, text);
}

pub fn add_sep(menu: HMENU) {
    sep(menu);
}

pub fn add_sub(menu: HMENU, submenu: HMENU, text: &str) {
    sub(menu, submenu, text);
}

/// The cursor position, for context menus opened from the keyboard.
pub fn cursor_pos() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The self-test of FEAT-smart-lotus-Z5FD: every menu item whose command is in the icon table has a bitmap.
    #[test]
    fn menu_items_in_the_icon_table_have_bitmaps() {
        if !icons::available() {
            return;
        }
        let mut items = Vec::new();
        for m in [menu_bar(&["C:\\repo".to_string()]), new_menu()] {
            icon_report(m, &mut items);
        }
        // Guards against a menu that failed to build (no items means nothing is missing).
        assert!(items.len() >= 20, "only {} menu items with icons found", items.len());
        let missing: Vec<u16> = items.iter().filter(|(_, has)| !has).map(|(c, _)| *c).collect();
        assert!(missing.is_empty(), "no bitmap for commands {missing:?}");
    }
}
