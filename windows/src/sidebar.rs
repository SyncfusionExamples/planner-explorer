// SPDX-License-Identifier: Apache-2.0
//! The sidebar: Folders / Favorites / Recents tabs.
//!
//! Folders is a tree of the repo's folders and specs with the Mac app's icon per folder kind (features: a yellow
//! light bulb, bugs: a red bug, tasks: a teal checklist, mixed: a purple stack, other folders: grey). The glyphs
//! come from the system icon font (Segoe Fluent Icons, or Segoe MDL2 Assets on Windows 10) tinted per kind.
//! Favorites and Recents list repos that open with one click.

use crate::app::{create_panel, App};
use crate::ids::*;
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use crate::{items, menus, tabs};
use planner_core::FolderKind;
use windows::core::PWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What a tree node stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Root,
    Folder { rel: String, kind: FolderKind, planner: bool, legacy_plans: bool },
    Spec { md: String },
}

impl Node {
    fn key(&self) -> String {
        match self {
            Node::Root => "root".into(),
            Node::Folder { rel, .. } => format!("f:{rel}"),
            Node::Spec { md } => format!("s:{md}"),
        }
    }
}

pub struct Sidebar {
    pub panel: HWND,
    pub tabs: HWND,
    pub tree: HWND,
    pub favorites: HWND,
    pub recents: HWND,
    pub images: HIMAGELIST,
    pub nodes: Vec<(Node, HTREEITEM)>,
    pub selected: Node,
}

const IMG_ROOT: i32 = 0;
const IMG_SPEC: i32 = 6;

fn image_for(kind: FolderKind) -> i32 {
    match kind {
        FolderKind::Features => 1,
        FolderKind::Bugs => 2,
        FolderKind::Tasks => 3,
        FolderKind::Mixed => 4,
        FolderKind::Other => 5,
    }
}

pub fn create(main: HWND) -> Sidebar {
    let panel = create_panel(main, IDC_SIDEBAR, Surface::Sidebar, "Sidebar");
    let tabs = tabs::create(panel, IDC_SIDEBAR_TABS, false, "Sidebar tabs");
    tabs::set_items(tabs, &["Folders".into(), "Favorites".into(), "Recents".into()], 0);
    let tree = util::create_child(
        WC_TREEVIEWW,
        "",
        WS_TABSTOP | WINDOW_STYLE(TVS_HASBUTTONS | TVS_LINESATROOT | TVS_SHOWSELALWAYS | TVS_FULLROWSELECT | TVS_TRACKSELECT),
        WINDOW_EX_STYLE(0),
        panel,
        IDC_TREE,
    );
    util::set_accessible(tree, "Folders", "FolderTree");
    send(tree, TVM_SETEXTENDEDSTYLE, TVS_EX_DOUBLEBUFFER as usize, TVS_EX_DOUBLEBUFFER as isize);
    let list_style = WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE((LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32);
    let favorites = util::create_child(windows::core::w!("LISTBOX"), "", list_style, WINDOW_EX_STYLE(0), panel, IDC_FAVORITES);
    util::set_accessible(favorites, "Favorite repositories", "FavoritesList");
    let recents = util::create_child(windows::core::w!("LISTBOX"), "", list_style, WINDOW_EX_STYLE(0), panel, IDC_RECENTS);
    util::set_accessible(recents, "Recent repositories", "RecentsList");
    util::show(favorites, false);
    util::show(recents, false);
    let images = build_images();
    send(tree, TVM_SETIMAGELIST, TVSIL_NORMAL as usize, images.0);
    Sidebar { panel, tabs, tree, favorites, recents, images, nodes: Vec::new(), selected: Node::Root }
}

pub fn layout(s: &Sidebar) {
    let r = util::client_rect(s.panel);
    let px = theme::px;
    util::move_window(s.tabs, 0, 0, r.right, px(32));
    let body = RECT { left: px(4), top: px(36), right: r.right - px(2), bottom: r.bottom - px(4) };
    for h in [s.tree, s.favorites, s.recents] {
        util::move_window(h, body.left, body.top, body.right - body.left, body.bottom - body.top);
    }
}

pub fn apply_theme(app: &mut App) {
    let s = &mut app.sidebar;
    let p = theme::palette();
    theme::style_control(s.tree, Kind::Explorer);
    send(s.tree, TVM_SETBKCOLOR, 0, p.sidebar.0 as isize);
    send(s.tree, TVM_SETTEXTCOLOR, 0, p.text.0 as isize);
    send(s.tree, TVM_SETITEMHEIGHT, theme::px(26) as usize, 0);
    for l in [s.favorites, s.recents] {
        theme::style_control(l, Kind::Explorer);
        send(l, LB_SETITEMHEIGHT, 0, theme::px(24) as isize);
    }
    // Icons are drawn for the current DPI.
    let old = s.images;
    s.images = build_images();
    send(s.tree, TVM_SETIMAGELIST, TVSIL_NORMAL as usize, s.images.0);
    unsafe {
        let _ = ImageList_Destroy(Some(old));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Icons

/// Draws one glyph of the icon font, tinted, as a 32-bit premultiplied-alpha bitmap.
fn glyph_bitmap(ch: char, color: COLORREF, size: i32) -> HBITMAP {
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dc = CreateCompatibleDC(None);
        let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        let old = SelectObject(dc, HGDIOBJ(bmp.0));
        let face = theme::with(|t| {
            let mut lf = LOGFONTW::default();
            GetObjectW(HGDIOBJ(t.font_icons.0), std::mem::size_of::<LOGFONTW>() as i32, Some(&mut lf as *mut _ as *mut _));
            lf.lfFaceName
        });
        // Grey-scale antialiasing (no ClearType colour fringes) so the coverage can become alpha.
        let lf = LOGFONTW { lfHeight: -(size * 7 / 8), lfWeight: 400, lfQuality: ANTIALIASED_QUALITY, lfFaceName: face, ..Default::default() };
        let font = CreateFontIndirectW(&lf);
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        let r = RECT { left: 0, top: 0, right: size, bottom: size };
        FillRect(dc, &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
        SetTextColor(dc, COLORREF(0x00FFFFFF));
        SetBkMode(dc, TRANSPARENT);
        let mut s: Vec<u16> = ch.to_string().encode_utf16().collect();
        let mut rr = r;
        DrawTextW(dc, &mut s, &mut rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
        let (cr, cg, cb) = (color.0 & 0xFF, (color.0 >> 8) & 0xFF, (color.0 >> 16) & 0xFF);
        for p in px.chunks_mut(4) {
            let a = p[0].max(p[1]).max(p[2]) as u32;
            p[0] = (cb * a / 255) as u8;
            p[1] = (cg * a / 255) as u8;
            p[2] = (cr * a / 255) as u8;
            p[3] = a as u8;
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
        bmp
    }
}

fn build_images() -> HIMAGELIST {
    let size = theme::px(16);
    let p = theme::palette();
    let glyphs: [(char, COLORREF); 7] = [
        ('\u{E80F}', p.accent),                          // repo (Home)
        ('\u{E82F}', theme::kind_color(FolderKind::Features)), // Lightbulb
        ('\u{EBE8}', theme::kind_color(FolderKind::Bugs)),     // Bug
        ('\u{E9D5}', theme::kind_color(FolderKind::Tasks)),    // Checklist
        ('\u{E8F1}', theme::kind_color(FolderKind::Mixed)),    // Library (a stack)
        ('\u{E8B7}', theme::kind_color(FolderKind::Other)),    // Folder
        ('\u{E8A5}', p.accent),                          // spec (Document)
    ];
    unsafe {
        let il = ImageList_Create(size, size, ILC_COLOR32, glyphs.len() as i32, 0);
        for (ch, c) in glyphs {
            let bmp = glyph_bitmap(ch, c, size);
            ImageList_Add(il, bmp, None);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
        }
        il
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The tree

fn insert(tree: HWND, parent: HTREEITEM, text: &str, image: i32, param: usize) -> HTREEITEM {
    let mut w = util::wide(text);
    let ins = TVINSERTSTRUCTW {
        hParent: parent,
        hInsertAfter: TVI_LAST,
        Anonymous: TVINSERTSTRUCTW_0 {
            itemex: TVITEMEXW {
                mask: TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_PARAM,
                pszText: PWSTR(w.as_mut_ptr()),
                iImage: image,
                iSelectedImage: image,
                lParam: LPARAM(param as isize),
                ..Default::default()
            },
        },
    };
    HTREEITEM(send(tree, TVM_INSERTITEMW, 0, &ins as *const _ as isize))
}

/// Rebuilds the tree from a scan, keeping the selection.
pub fn populate(app: &mut App) {
    let Some(repo) = app.repo.clone() else { return };
    let scan = repo.scan();
    let tree = app.sidebar.tree;
    let keep = app.sidebar.selected.key();
    send(tree, WM_SETREDRAW, 0, 0);
    send(tree, TVM_DELETEITEM, 0, TVI_ROOT.0);
    let mut nodes: Vec<(Node, HTREEITEM)> = Vec::new();
    let root_name = std::path::Path::new(&scan.root).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| scan.root.clone());
    let root = insert(tree, TVI_ROOT, &root_name, IMG_ROOT, 0);
    nodes.push((Node::Root, root));
    let parent_item = |nodes: &Vec<(Node, HTREEITEM)>, dir: &str| -> HTREEITEM {
        if dir.is_empty() {
            return root;
        }
        nodes.iter().find(|(n, _)| matches!(n, Node::Folder { rel, .. } if rel == dir)).map(|(_, h)| *h).unwrap_or(root)
    };
    // Specs at the repo root first, then folders by depth so parents exist before children.
    for s in scan.specs.iter().filter(|s| s.dir.is_empty()) {
        let h = insert(tree, root, "spec.md", IMG_SPEC, nodes.len());
        nodes.push((Node::Spec { md: s.md_path.clone() }, h));
    }
    let mut folders = scan.folders.clone();
    folders.sort_by(|a, b| a.depth.cmp(&b.depth).then(a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase())));
    for f in &folders {
        let parent = parent_item(&nodes, f.parent.as_deref().unwrap_or(""));
        let count = f.feature_count + f.bug_count + f.task_count;
        let label = if f.is_planner && count > 0 { format!("{}  ({count})", f.name) } else { f.name.clone() };
        let kind = if f.is_planner { f.kind } else { FolderKind::Other };
        let legacy_plans = f.is_planner && f.name == "plans";
        let h = insert(tree, parent, &label, image_for(kind), nodes.len());
        nodes.push((Node::Folder { rel: f.rel_path.clone(), kind, planner: f.is_planner, legacy_plans }, h));
        for s in scan.specs.iter().filter(|s| s.dir == f.rel_path) {
            let hs = insert(tree, h, "spec.md", IMG_SPEC, nodes.len());
            nodes.push((Node::Spec { md: s.md_path.clone() }, hs));
        }
    }
    // Expand the root and every planner folder.
    send(tree, TVM_EXPAND, TVE_EXPAND.0 as usize, root.0);
    for (n, h) in &nodes {
        if matches!(n, Node::Folder { planner: true, .. }) {
            send(tree, TVM_EXPAND, TVE_EXPAND.0 as usize, h.0);
        }
    }
    let sel = nodes.iter().find(|(n, _)| n.key() == keep).cloned().unwrap_or((Node::Root, root));
    app.sidebar.nodes = nodes;
    app.sidebar.selected = sel.0.clone();
    send(tree, TVM_SELECTITEM, TVGN_CARET as usize, sel.1 .0);
    send(tree, WM_SETREDRAW, 1, 0);
    unsafe {
        let _ = InvalidateRect(Some(tree), None, true);
    }
}

/// The selection for rule 4.1 (a folder or spec path, None for the repo root).
pub fn selection_path(app: &App) -> Option<String> {
    match &app.sidebar.selected {
        Node::Root => None,
        Node::Folder { rel, .. } => Some(rel.clone()),
        Node::Spec { md } => Some(md.clone()),
    }
}

/// The selected planner folder, if any (for Check Folder).
pub fn selected_planner_folder(app: &App) -> Option<String> {
    match &app.sidebar.selected {
        Node::Folder { rel, planner: true, .. } => Some(rel.clone()),
        _ => None,
    }
}

fn node_of(app: &App, h: HTREEITEM) -> Option<Node> {
    app.sidebar.nodes.iter().find(|(_, x)| *x == h).map(|(n, _)| n.clone())
}

pub fn on_notify(app: &mut App, nm: &NMHDR, l: LPARAM) -> Option<LRESULT> {
    match nm.code {
        TVN_SELCHANGEDW => {
            let tv = unsafe { &*(l.0 as *const NMTREEVIEWW) };
            if let Some(n) = node_of(app, tv.itemNew.hItem) {
                select_node(app, n);
            }
            Some(LRESULT(0))
        }
        NM_RCLICK => {
            let pt = menus::cursor_pos();
            let mut local = pt;
            unsafe {
                let _ = ScreenToClient(app.sidebar.tree, &mut local);
            }
            let mut hit = TVHITTESTINFO { pt: local, ..Default::default() };
            let h = HTREEITEM(send(app.sidebar.tree, TVM_HITTEST, 0, &mut hit as *mut _ as isize));
            if h.0 != 0 {
                send(app.sidebar.tree, TVM_SELECTITEM, TVGN_CARET as usize, h.0);
                if let Some(n) = node_of(app, h) {
                    select_node(app, n);
                }
            }
            tree_context_menu(app, pt);
            Some(LRESULT(1))
        }
        _ => None,
    }
}

fn select_node(app: &mut App, n: Node) {
    if app.sidebar.selected == n {
        return;
    }
    app.sidebar.selected = n.clone();
    items::populate(app);
    if let Node::Spec { md } = n {
        crate::docs::open(app, &md);
    }
    app.update_ui();
}

fn tree_context_menu(app: &mut App, pt: POINT) {
    let menu = menus::popup();
    menus::add_sub(menu, menus::new_menu(), "&New");
    match &app.sidebar.selected {
        Node::Spec { .. } => menus::add_item(menu, CMD_OPEN_SPEC, "&Open Spec"),
        Node::Folder { planner: true, legacy_plans, .. } => {
            menus::add_item(menu, CMD_CHECK_FOLDER, "Check &Folder with AI");
            if *legacy_plans {
                menus::add_item(menu, CMD_MOVE_PLANS, "&Move to .plans");
            }
        }
        _ => {}
    }
    menus::add_sep(menu);
    const REVEAL: u16 = 9001;
    menus::add_item(menu, REVEAL, "Show in &Explorer");
    menus::add_item(menu, CMD_REFRESH, "&Refresh\tF5");
    let cmd = menus::track(menu, app.hwnd, pt);
    if cmd == REVEAL {
        if let Some(repo) = &app.repo {
            let rel = selection_path(app).unwrap_or_default();
            if let Ok(abs) = repo.absolute(rel) {
                util::reveal_in_explorer(std::path::Path::new(&abs));
            }
        }
    } else if cmd != 0 {
        util::post(app.hwnd, WM_COMMAND, cmd as usize, 0);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Favorites and Recents

pub fn on_tab(app: &mut App) {
    let i = tabs::selected(app.sidebar.tabs);
    let s = &app.sidebar;
    util::show(s.tree, i == 0);
    util::show(s.favorites, i == 1);
    util::show(s.recents, i == 2);
    fill_lists(app);
}

pub fn fill_lists(app: &mut App) {
    let fill = |h: HWND, list: &[String]| {
        send(h, LB_RESETCONTENT, 0, 0);
        for r in list {
            let w = util::wide(r);
            send(h, LB_ADDSTRING, 0, w.as_ptr() as isize);
        }
        send(h, LB_SETCURSEL, usize::MAX, 0);
    };
    fill(app.sidebar.favorites, &app.prefs.favorites);
    fill(app.sidebar.recents, &app.prefs.recents);
}

pub fn on_list_click(app: &mut App, id: i32) {
    let (h, list) = if id == IDC_FAVORITES { (app.sidebar.favorites, app.prefs.favorites.clone()) } else { (app.sidebar.recents, app.prefs.recents.clone()) };
    let i = send(h, LB_GETCURSEL, 0, 0);
    if i < 0 {
        return;
    }
    if let Some(r) = list.get(i as usize) {
        let current = app.repo.as_ref().map(|r| r.root()).unwrap_or_default();
        if !r.eq_ignore_ascii_case(&current) {
            let r = r.clone();
            app.open_repo(&r);
        }
    }
}

thread_local! {
    static MENU_TARGET: std::cell::Cell<isize> = const { std::cell::Cell::new(-1) };
}

pub fn list_context_menu(app: &mut App, target: HWND, pt: POINT) {
    let mut local = pt;
    unsafe {
        let _ = ScreenToClient(target, &mut local);
    }
    let hit = send(target, LB_ITEMFROMPOINT, 0, ((local.y as isize) << 16) | (local.x as isize & 0xFFFF));
    let index = if (hit >> 16) & 0xFFFF == 0 { hit & 0xFFFF } else { -1 };
    MENU_TARGET.with(|m| m.set(index));
    let menu = menus::popup();
    if target == app.sidebar.favorites {
        if index >= 0 {
            menus::add_item(menu, CMD_REMOVE_FAVORITE, "&Remove from Favorites");
        }
        menus::add_item(menu, CMD_ADD_FAVORITE, "&Add Current Repository to Favorites");
    } else {
        if index >= 0 {
            menus::add_item(menu, CMD_REMOVE_RECENT, "&Remove from Recents");
        }
        menus::add_item(menu, CMD_CLEAR_RECENTS, "&Clear Recents");
    }
    let cmd = menus::track(menu, app.hwnd, pt);
    if cmd != 0 {
        util::post(app.hwnd, WM_COMMAND, cmd as usize, 0);
    }
}

pub fn list_command(app: &mut App, cmd: u16) {
    let index = MENU_TARGET.with(|m| m.get());
    match cmd {
        CMD_REMOVE_FAVORITE if index >= 0 && (index as usize) < app.prefs.favorites.len() => {
            app.prefs.favorites.remove(index as usize);
        }
        CMD_REMOVE_RECENT if index >= 0 && (index as usize) < app.prefs.recents.len() => {
            app.prefs.recents.remove(index as usize);
        }
        CMD_CLEAR_RECENTS => app.prefs.recents.clear(),
        _ => return,
    }
    app.prefs.save();
    fill_lists(app);
    menus::fill_recents(menus::recent_submenu(app.menu), &app.prefs.recents);
}
