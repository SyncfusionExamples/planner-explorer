// SPDX-License-Identifier: Apache-2.0
//! The item list: a list view in report mode with id, title, status, priority, approval and progress, the
//! All / Open / Done filter drop-down above it (spec 4.3), and multi-selection for Approve and Verify.
//!
//! The assistant's quick actions (Complete with AI, Check Progress, Check Folder) sit in a row above the filter
//! (FEAT-fair-clover-UR5X). When the column is too narrow for their labels they show icons only, with the full
//! title as tooltip and accessible name, so a label is never cut off.

use crate::app::{create_panel, App};
use crate::ids::*;
use crate::sidebar::Node;
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use crate::{docs, menus};
use planner_core::{ItemFilter, ItemSummary, ItemType};
use std::cell::RefCell;
use windows::core::PWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The quick actions: control id, label, automation id, icon.
pub const QUICK: [(i32, &str, &str, crate::icons::Icon); 3] = [
    (IDC_ASSIST_COMPLETE, "Complete with AI", "CompleteWithAI", crate::icons::Icon::Chat),
    (IDC_ASSIST_PROGRESS, "Check Progress", "CheckProgress", crate::icons::Icon::Refresh),
    (IDC_ASSIST_FOLDER, "Check Folder", "CheckFolder", crate::icons::Icon::Refresh),
];

pub struct ItemList {
    pub panel: HWND,
    /// Complete with AI, Check Progress, Check Folder.
    pub quick: [HWND; 3],
    pub quick_divider: HWND,
    /// Kept with the panel: the quick actions' tooltips (their full titles when they show icons only).
    #[allow(dead_code)]
    pub tooltip: HWND,
    pub label: HWND,
    pub filter: HWND,
    pub list: HWND,
    pub rows: Vec<ItemSummary>,
}

thread_local! {
    /// Status and priority colours per row, read by custom draw (which can run while the app state is busy).
    static ROW_COLORS: RefCell<Vec<(COLORREF, COLORREF, bool)>> = const { RefCell::new(Vec::new()) };
}

const COLUMNS: &[(&str, i32)] = &[("ID", 170), ("Title", 240), ("Status", 96), ("Priority", 72), ("Approved", 76), ("Progress", 70)];

pub fn create(main: HWND) -> ItemList {
    let panel = create_panel(main, IDC_ITEMS_PANEL, Surface::Panel, "Items");
    let quick = QUICK.map(|(id, text, auto, _)| {
        let b = util::button(panel, id, text);
        util::set_accessible(b, text, auto);
        b
    });
    let quick_divider = create_panel(panel, IDC_ITEMS_TOOLTIP + 1, Surface::Border, "Divider");
    let tooltip = util::tooltip(panel);
    for (b, (_, text, _, _)) in quick.iter().zip(QUICK) {
        util::set_tooltip(tooltip, panel, *b, text);
    }
    let label = util::label(panel, IDC_FILTER_LABEL, "Show");
    let filter = util::create_child(windows::core::w!("COMBOBOX"), "", WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32), WINDOW_EX_STYLE(0), panel, IDC_FILTER);
    util::set_accessible(filter, "Item filter", "ItemFilter");
    for s in ["All items", "Open items", "Done items"] {
        let w = util::wide(s);
        send(filter, CB_ADDSTRING, 0, w.as_ptr() as isize);
    }
    send(filter, CB_SETCURSEL, 0, 0);
    let list = util::create_child(
        WC_LISTVIEWW,
        "",
        WS_TABSTOP | WINDOW_STYLE(LVS_REPORT | LVS_SHOWSELALWAYS),
        WINDOW_EX_STYLE(0),
        panel,
        IDC_ITEM_LIST,
    );
    util::set_accessible(list, "Items", "ItemList");
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
    for (i, (name, w)) in COLUMNS.iter().enumerate() {
        let mut t = util::wide(name);
        let col = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: theme::px(*w), pszText: PWSTR(t.as_mut_ptr()), ..Default::default() };
        send(list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
    }
    ItemList { panel, quick, quick_divider, tooltip, label, filter, list, rows: Vec::new() }
}

pub fn layout(l: &ItemList) {
    let r = util::client_rect(l.panel);
    let px = theme::px;
    // The quick actions, one row of equal buttons; icons only when a label wouldn't fit.
    let (m, gap, row_h) = (px(8), px(6), px(30));
    let bw = ((r.right - m * 2 - gap * 2) / 3).max(px(32));
    let font = theme::with(|t| t.font);
    let has_icons = crate::icons::available();
    let need = QUICK.iter().map(|(_, t, _, _)| util::text_width(t, font)).max().unwrap_or(0) + px(16) + if has_icons { px(16 + 8) } else { 0 };
    let icon_only = has_icons && bw < need;
    for (i, (b, (_, text, _, _))) in l.quick.iter().zip(QUICK).enumerate() {
        util::set_button_text(*b, if icon_only { "" } else { text });
        util::move_window(*b, m + (bw + gap) * i as i32, px(6), bw, row_h);
    }
    let y = px(6) + row_h + px(6);
    util::move_window(l.quick_divider, 0, y, r.right, 1.max(px(1)));
    let y = y + px(1);
    util::move_window(l.label, px(10), y + px(10), px(40), px(20));
    util::move_window(l.filter, px(52), y + px(5), px(140), px(300));
    util::move_window(l.list, 0, y + px(36), r.right, r.bottom - y - px(36));
}

pub fn apply_theme(l: &ItemList) {
    let p = theme::palette();
    for (b, (_, _, _, icon)) in l.quick.iter().zip(QUICK) {
        theme::style_control(*b, Kind::Explorer);
        util::set_button_bitmap(*b, crate::icons::button_bitmap(icon));
    }
    theme::style_control(l.list, Kind::Explorer);
    theme::style_control(l.filter, Kind::Cfd);
    let header = HWND(send(l.list, LVM_GETHEADER, 0, 0) as *mut _);
    theme::style_control(header, Kind::Header);
    send(l.list, LVM_SETBKCOLOR, 0, p.panel.0 as isize);
    send(l.list, LVM_SETTEXTBKCOLOR, 0, p.panel.0 as isize);
    send(l.list, LVM_SETTEXTCOLOR, 0, p.text.0 as isize);
    for (i, (_, w)) in COLUMNS.iter().enumerate() {
        send(l.list, LVM_SETCOLUMNWIDTH, i, theme::px(*w) as isize);
    }
}

fn set_cell(list: HWND, row: i32, col: i32, text: &str) {
    let mut w = util::wide(text);
    let item = LVITEMW { iSubItem: col, pszText: PWSTR(w.as_mut_ptr()), ..Default::default() };
    send(list, LVM_SETITEMTEXTW, row as usize, &item as *const _ as isize);
}

/// Refills the list for the sidebar selection and the filter, keeping the selection.
pub fn populate(app: &mut App) {
    let Some(repo) = app.repo.clone() else {
        send(app.items.list, LVM_DELETEALLITEMS, 0, 0);
        app.items.rows.clear();
        return;
    };
    let keep: Vec<String> = app.items.selected_items().into_iter().map(|i| i.md_path).collect();
    let rows: Vec<ItemSummary> = match &app.sidebar.selected {
        Node::Folder { rel, planner: true, .. } => repo.items(rel.clone(), app.filter).unwrap_or_default(),
        Node::Folder { rel, .. } => {
            // An ordinary folder: the items of planner folders inside it, if any.
            let prefix = format!("{rel}/");
            repo.all_items(app.filter).into_iter().filter(|i| i.folder.starts_with(&prefix)).collect()
        }
        Node::Spec { md } => {
            // A component spec shows that component's items; the root spec shows all.
            let dir = md.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
            repo.all_items(app.filter).into_iter().filter(|i| i.md_path.starts_with(&dir)).collect()
        }
        Node::Root => repo.all_items(app.filter),
    };
    let list = app.items.list;
    send(list, WM_SETREDRAW, 0, 0);
    send(list, LVM_DELETEALLITEMS, 0, 0);
    let mut colors = Vec::with_capacity(rows.len());
    for (i, it) in rows.iter().enumerate() {
        let id = it.id.clone().unwrap_or_else(|| "—".into());
        let mut w = util::wide(&id);
        let item = LVITEMW { mask: LVIF_TEXT | LVIF_PARAM, iItem: i as i32, pszText: PWSTR(w.as_mut_ptr()), lParam: LPARAM(i as isize), ..Default::default() };
        send(list, LVM_INSERTITEMW, 0, &item as *const _ as isize);
        set_cell(list, i as i32, 1, &it.title);
        set_cell(list, i as i32, 2, it.status.as_deref().unwrap_or(""));
        set_cell(list, i as i32, 3, it.priority.as_deref().unwrap_or(""));
        set_cell(list, i as i32, 4, if it.approved == Some(true) { "✓ yes" } else { "no" });
        set_cell(list, i as i32, 5, &if it.task_count > 0 { format!("{}/{}", it.done_count, it.task_count) } else { String::new() });
        colors.push((
            theme::status_color(it.status.as_deref().unwrap_or("")),
            theme::priority_color(it.priority.as_deref().unwrap_or("")),
            it.approved == Some(true),
        ));
        if keep.contains(&it.md_path) {
            set_selected(list, i as i32, true);
        }
    }
    ROW_COLORS.with(|c| *c.borrow_mut() = colors);
    send(list, WM_SETREDRAW, 1, 0);
    app.items.rows = rows;
    let noun = match app.filter {
        ItemFilter::All => "items",
        ItemFilter::Open => "open items",
        ItemFilter::Done => "done items",
    };
    util::set_text(app.status_count, &format!("{} {noun}", app.items.rows.len()));
}

fn set_selected(list: HWND, row: i32, on: bool) {
    let st = if on { LVIS_SELECTED } else { LIST_VIEW_ITEM_STATE_FLAGS(0) };
    let item = LVITEMW { stateMask: LVIS_SELECTED, state: st, ..Default::default() };
    send(list, LVM_SETITEMSTATE, row as usize, &item as *const _ as isize);
}

impl ItemList {
    pub fn selected_count(&self) -> usize {
        send(self.list, LVM_GETSELECTEDCOUNT, 0, 0).max(0) as usize
    }

    pub fn selected_items(&self) -> Vec<ItemSummary> {
        let mut out = Vec::new();
        let mut i = -1isize;
        loop {
            i = send(self.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 {
                break;
            }
            if let Some(r) = self.rows.get(i as usize) {
                out.push(r.clone());
            }
        }
        out
    }
}

/// Selects the row of an open document (without opening anything).
pub fn select_md(app: &mut App, md: &str) {
    let Some(i) = app.items.rows.iter().position(|r| r.md_path == md) else { return };
    let list = app.items.list;
    if app.items.selected_count() == 1 && app.items.selected_items().first().is_some_and(|r| r.md_path == md) {
        return;
    }
    for r in 0..app.items.rows.len() {
        set_selected(list, r as i32, r == i);
    }
    send(list, LVM_ENSUREVISIBLE, i, 0);
}

pub fn open_selected(app: &mut App) {
    let sel = app.items.selected_items();
    if sel.len() == 1 {
        docs::open(app, &sel[0].md_path);
    }
}

pub fn on_notify(app: &mut App, nm: &NMHDR, l: LPARAM) -> Option<LRESULT> {
    match nm.code {
        LVN_ITEMCHANGED => {
            let lv = unsafe { &*(l.0 as *const NMLISTVIEW) };
            let became_selected = lv.uNewState & LVIS_SELECTED.0 != 0 && lv.uOldState & LVIS_SELECTED.0 == 0;
            if became_selected && app.items.selected_count() == 1 {
                if let Some(r) = app.items.rows.get(lv.iItem as usize).cloned() {
                    docs::open(app, &r.md_path);
                    // Opening moves the focus to the editor; keep it in the list for keyboard navigation.
                    util::focus(app.items.list);
                }
            }
            app.update_ui();
            Some(LRESULT(0))
        }
        LVN_ITEMACTIVATE => {
            open_selected(app);
            Some(LRESULT(0))
        }
        LVN_KEYDOWN => {
            let k = unsafe { &*(l.0 as *const NMLVKEYDOWN) };
            if k.wVKey == 0x41 /* A */ && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) } < 0 {
                for r in 0..app.items.rows.len() {
                    set_selected(app.items.list, r as i32, true);
                }
            }
            Some(LRESULT(0))
        }
        NM_RCLICK => {
            context_menu(app, menus::cursor_pos());
            Some(LRESULT(1))
        }
        _ => None,
    }
}

/// The list's custom draw: coloured status, priority and approval cells.
pub fn custom_draw(l: LPARAM) -> LRESULT {
    let cd = unsafe { &mut *(l.0 as *mut NMLVCUSTOMDRAW) };
    match cd.nmcd.dwDrawStage {
        CDDS_PREPAINT => LRESULT(CDRF_NOTIFYITEMDRAW as isize),
        CDDS_ITEMPREPAINT => LRESULT(CDRF_NOTIFYSUBITEMDRAW as isize),
        s if s.0 == (CDDS_ITEMPREPAINT.0 | CDDS_SUBITEM.0) => {
            let row = cd.nmcd.dwItemSpec;
            let p = theme::palette();
            let color = ROW_COLORS.with(|c| {
                c.borrow().get(row).map(|(status, prio, approved)| match cd.iSubItem {
                    2 => *status,
                    3 => *prio,
                    4 if *approved => theme::status_color("done"),
                    4 => p.subtle,
                    0 | 5 => p.subtle,
                    _ => p.text,
                })
            });
            cd.clrText = color.unwrap_or(p.text);
            LRESULT(CDRF_NEWFONT as isize)
        }
        _ => LRESULT(CDRF_DODEFAULT as isize),
    }
}

pub fn context_menu(app: &mut App, pt: POINT) {
    let sel = app.items.selected_items();
    let menu = menus::popup();
    if sel.len() == 1 {
        menus::add_item(menu, CMD_OPEN_ITEM, "&Open");
        menus::add_sep(menu);
    }
    if !sel.is_empty() {
        let n = sel.len();
        menus::add_item(menu, CMD_APPROVE, &if n > 1 { format!("&Approve {n} Items") } else { "&Approve for Implementation".into() });
        menus::add_item(menu, CMD_REVOKE, &if n > 1 { format!("&Revoke Approval of {n} Items") } else { "&Revoke Approval".into() });
        if sel.iter().any(|i| i.item_type == Some(ItemType::Bug)) {
            menus::add_item(menu, CMD_VERIFY, "Mark as &Verified");
        }
        menus::add_sep(menu);
    }
    if sel.len() == 1 {
        menus::add_item(menu, CMD_COMPLETE_AI, "&Complete with AI");
        menus::add_item(menu, CMD_CHECK_PROGRESS, "Check &Progress");
        menus::add_item(menu, CMD_REVEAL_ITEM, "Show in &Explorer");
        menus::add_sep(menu);
    }
    menus::add_sub(menu, menus::new_menu(), "&New");
    let cmd = menus::track(menu, app.hwnd, pt);
    if cmd == CMD_REVEAL_ITEM || cmd == CMD_COMPLETE_AI || cmd == CMD_CHECK_PROGRESS {
        // These act on the open item: open the selected one first.
        open_selected(app);
    }
    if cmd != 0 {
        util::post(app.hwnd, WM_COMMAND, cmd as usize, 0);
    }
}

pub fn on_filter_combo(app: &mut App) {
    let f = match send(app.items.filter, CB_GETCURSEL, 0, 0) {
        1 => ItemFilter::Open,
        2 => ItemFilter::Done,
        _ => ItemFilter::All,
    };
    app.set_filter(f);
}

pub fn sync_filter_combo(app: &App) {
    let i = match app.filter {
        ItemFilter::All => 0,
        ItemFilter::Open => 1,
        ItemFilter::Done => 2,
    };
    if send(app.items.filter, CB_GETCURSEL, 0, 0) != i {
        send(app.items.filter, CB_SETCURSEL, i as usize, 0);
    }
}
