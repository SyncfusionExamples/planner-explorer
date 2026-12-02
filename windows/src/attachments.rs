// SPDX-License-Identifier: Apache-2.0
//! The Attachments tab of items and specs (spec 7.2): a list with icon, name, kind, size, date added and
//! description, and Add…, Open, Reveal in Explorer, Insert Link, Edit Description, Rename and Remove.
//!
//! Files arrive by the Add… picker, by drag and drop (an `IDropTarget` on the list), and by pasting files copied
//! in Explorer or image data. The core stores them (`images/` or `attachments/`, or `spec-assets/` for a spec),
//! lists them in the front matter or `attachments.yaml`, and reconciles the list with the folders.

use crate::app::{create_panel, App};
use crate::clipboard::{self, DropTarget, DropZone, Payload};
use crate::docs::{self, Page};
use crate::ids::*;
use crate::theme::{self, Kind, Surface};
use crate::util::{self, send};
use crate::{dialogs, editor, menus};
use planner_core::{AttachmentInfo, AttachmentKind};
use std::path::Path;
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Ole::RegisterDragDrop;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_SMALLICON, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES};
use windows::Win32::UI::WindowsAndMessaging::*;

const IDC_ATT_PANEL: i32 = 159;

pub struct AttPage {
    pub panel: HWND,
    pub list: HWND,
    pub buttons: Vec<HWND>,
    pub hint: HWND,
    pub rows: Vec<AttachmentInfo>,
}

const BUTTONS: &[(i32, &str, &str)] = &[
    (IDC_ATT_ADD, "Add…", "AddAttachment"),
    (IDC_ATT_OPEN, "Open", "OpenAttachment"),
    (IDC_ATT_REVEAL, "Reveal in Explorer", "RevealAttachment"),
    (IDC_ATT_INSERT, "Insert Link", "InsertLink"),
    (IDC_ATT_DESCRIBE, "Edit Description", "EditDescription"),
    (IDC_ATT_RENAME, "Rename", "RenameAttachment"),
    (IDC_ATT_REMOVE, "Remove", "RemoveAttachment"),
];

const COLUMNS: &[(&str, i32)] = &[("Name", 230), ("Kind", 90), ("Size", 80), ("Added", 96), ("Description", 260)];

pub fn create(doc_panel: HWND) -> AttPage {
    let panel = create_panel(doc_panel, IDC_ATT_PANEL, Surface::Panel, "Attachments");
    let list = util::create_child(
        WC_LISTVIEWW,
        "",
        WS_TABSTOP | WINDOW_STYLE(LVS_REPORT | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS),
        WINDOW_EX_STYLE(0),
        panel,
        IDC_ATT_LIST,
    );
    util::set_accessible(list, "Attachments", "AttachmentList");
    send(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
    for (i, (name, w)) in COLUMNS.iter().enumerate() {
        let mut t = util::wide(name);
        let col = LVCOLUMNW { mask: LVCF_TEXT | LVCF_WIDTH, cx: theme::px(*w), pszText: PWSTR(t.as_mut_ptr()), ..Default::default() };
        send(list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
    }
    // The system's small file icons.
    let mut sfi = SHFILEINFOW::default();
    let il = unsafe { SHGetFileInfoW(&HSTRING::from("x.txt"), FILE_ATTRIBUTE_NORMAL, Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES) };
    send(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il as isize);
    let buttons: Vec<HWND> = BUTTONS
        .iter()
        .map(|(id, text, auto)| {
            let b = util::button(panel, *id, text);
            util::set_accessible(b, text.trim_end_matches('…'), auto);
            b
        })
        .collect();
    let hint = util::label(panel, IDC_ATT_HINT, "Drop files here, paste files or images (Ctrl+V), or use Add…");
    util::set_accessible(hint, "Attachments hint", "AttachmentsHint");
    unsafe {
        let _ = RegisterDragDrop(list, &DropTarget::create(DropZone::Attachments));
        let _ = RegisterDragDrop(panel, &DropTarget::create(DropZone::Attachments));
    }
    AttPage { panel, list, buttons, hint, rows: Vec::new() }
}

pub fn layout(a: &AttPage) {
    let r = util::client_rect(a.panel);
    let px = theme::px;
    let mut x = px(10);
    let y = px(8);
    for (i, b) in a.buttons.iter().enumerate() {
        let w = match BUTTONS[i].0 {
            IDC_ATT_REVEAL => px(130),
            IDC_ATT_DESCRIBE => px(120),
            IDC_ATT_INSERT => px(92),
            _ => px(74),
        };
        util::move_window(*b, x, y, w, px(28));
        x += w + px(6);
    }
    util::move_window(a.list, px(10), px(44), r.right - px(20), r.bottom - px(44) - px(30));
    util::move_window(a.hint, px(12), r.bottom - px(24), r.right - px(24), px(20));
}

pub fn apply_theme(a: &AttPage) {
    let p = theme::palette();
    theme::style_control(a.list, Kind::Explorer);
    let header = HWND(send(a.list, LVM_GETHEADER, 0, 0) as *mut _);
    theme::style_control(header, Kind::Header);
    send(a.list, LVM_SETBKCOLOR, 0, p.panel.0 as isize);
    send(a.list, LVM_SETTEXTBKCOLOR, 0, p.panel.0 as isize);
    send(a.list, LVM_SETTEXTCOLOR, 0, p.text.0 as isize);
    for b in &a.buttons {
        theme::style_control(*b, Kind::Explorer);
    }
    for (i, (_, w)) in COLUMNS.iter().enumerate() {
        send(a.list, LVM_SETCOLUMNWIDTH, i, theme::px(*w) as isize);
    }
}

fn kind_label(k: AttachmentKind) -> &'static str {
    match k {
        AttachmentKind::Image => "Image",
        AttachmentKind::Word => "Word",
        AttachmentKind::Excel => "Excel",
        AttachmentKind::PowerPoint => "PowerPoint",
        AttachmentKind::Pdf => "PDF",
        AttachmentKind::Markdown => "Markdown",
        AttachmentKind::Archive => "Archive",
        AttachmentKind::Text => "Text",
        AttachmentKind::Log => "Log",
        AttachmentKind::Other => "Other",
    }
}

fn icon_index(file: &str) -> i32 {
    let mut sfi = SHFILEINFOW::default();
    unsafe {
        SHGetFileInfoW(&HSTRING::from(file), FILE_ATTRIBUTE_NORMAL, Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES);
    }
    sfi.iIcon
}

/// Reloads the list for the active document, reconciling it with the folders when the document has no unsaved
/// edits (reconciling may rewrite the front matter).
pub fn reload(app: &mut App) {
    let (Some(repo), Some(d)) = (app.repo.clone(), app.docs.active_doc()) else {
        app.atts.rows.clear();
        fill(app);
        return;
    };
    let md = d.md.clone();
    let rows = if d.dirty { repo.list_attachments(md) } else { repo.reconcile_attachments(md) };
    app.atts.rows = rows.unwrap_or_default();
    fill(app);
    docs::attachments_changed(app);
}

fn fill(app: &mut App) {
    let list = app.atts.list;
    send(list, WM_SETREDRAW, 0, 0);
    send(list, LVM_DELETEALLITEMS, 0, 0);
    for (i, a) in app.atts.rows.iter().enumerate() {
        let name = Path::new(&a.file).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(a.file.clone());
        let mut w = util::wide(&name);
        let item = LVITEMW { mask: LVIF_TEXT | LVIF_IMAGE | LVIF_PARAM, iItem: i as i32, pszText: PWSTR(w.as_mut_ptr()), iImage: icon_index(&name), lParam: LPARAM(i as isize), ..Default::default() };
        send(list, LVM_INSERTITEMW, 0, &item as *const _ as isize);
        let cells = [kind_label(a.kind).to_string(), util::format_size(a.size), a.added.clone(), a.description.clone()];
        for (c, text) in cells.iter().enumerate() {
            let mut t = util::wide(text);
            let it = LVITEMW { iSubItem: c as i32 + 1, pszText: PWSTR(t.as_mut_ptr()), ..Default::default() };
            send(list, LVM_SETITEMTEXTW, i, &it as *const _ as isize);
        }
    }
    send(list, WM_SETREDRAW, 1, 0);
    update_buttons(app);
}

fn selected(app: &App) -> Option<AttachmentInfo> {
    let i = send(app.atts.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
    (i >= 0).then(|| app.atts.rows.get(i as usize).cloned()).flatten()
}

fn update_buttons(app: &App) {
    let has = selected(app).is_some();
    for (i, b) in app.atts.buttons.iter().enumerate() {
        util::enable(*b, BUTTONS[i].0 == IDC_ATT_ADD || has);
    }
}

pub fn on_notify(app: &mut App, nm: &NMHDR, l: LPARAM) -> Option<LRESULT> {
    match nm.code {
        LVN_ITEMCHANGED => {
            update_buttons(app);
            Some(LRESULT(0))
        }
        LVN_ITEMACTIVATE => {
            on_button(app, IDC_ATT_OPEN);
            Some(LRESULT(0))
        }
        LVN_KEYDOWN => {
            let k = unsafe { &*(l.0 as *const NMLVKEYDOWN) };
            let ctrl = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) } < 0;
            match k.wVKey {
                0x2E => on_button(app, IDC_ATT_REMOVE),      // Delete
                0x71 => on_button(app, IDC_ATT_RENAME),      // F2
                0x56 if ctrl => paste(app),                  // Ctrl+V
                _ => {}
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

pub fn context_menu(app: &mut App, pt: POINT) {
    let has = selected(app).is_some();
    let menu = menus::popup();
    if has {
        for (id, text, _) in BUTTONS.iter().skip(1) {
            menus::add_item(menu, *id as u16, text);
        }
        menus::add_sep(menu);
    }
    menus::add_item(menu, IDC_ATT_ADD as u16, "Add…");
    const PASTE: u16 = 9101;
    menus::add_item(menu, PASTE, "Paste\tCtrl+V");
    let cmd = menus::track(menu, app.hwnd, pt);
    match cmd {
        0 => {}
        PASTE => paste(app),
        c => on_button(app, c as i32),
    }
}

pub fn on_button(app: &mut App, id: i32) {
    let (Some(repo), Some(d)) = (app.repo.clone(), app.docs.active_doc()) else { return };
    let md = d.md.clone();
    if id == IDC_ATT_ADD {
        add_with_picker(app);
        return;
    }
    let Some(a) = selected(app) else { return };
    let abs = repo.attachment_path(md.clone(), a.file.clone()).unwrap_or_default();
    let name = Path::new(&a.file).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(a.file.clone());
    match id {
        IDC_ATT_OPEN => util::shell_open(&abs),
        IDC_ATT_REVEAL => util::reveal_in_explorer(Path::new(&abs)),
        IDC_ATT_INSERT => {
            let link = repo.attachment_link(md, a.file.clone()).unwrap_or(a.file.clone()).replace(' ', "%20");
            let text = if a.kind == AttachmentKind::Image { format!("![]({link})") } else { format!("[{name}]({link})") };
            docs::set_page(app, Page::Text);
            if app.view == crate::app::ViewMode::Preview {
                app.set_view(crate::app::ViewMode::Split);
            }
            editor::insert(app.docs.editor, &text);
            docs::after_edit(app);
            util::focus(app.docs.editor);
        }
        IDC_ATT_DESCRIBE => {
            let Some(desc) = dialogs::prompt(app.hwnd, "Edit Description", &format!("Description of {name}:"), &a.description, "Save", "AttachmentDescription") else { return };
            docs::save_active(app);
            if let Err(e) = repo.set_attachment_description(md, a.file.clone(), desc) {
                util::error(app.hwnd, &e.to_string());
            }
            app.refresh();
        }
        IDC_ATT_RENAME => {
            let Some(new) = dialogs::prompt(app.hwnd, "Rename Attachment", "New name:", &name, "Rename", "AttachmentName") else { return };
            if new.trim().is_empty() || new.trim() == name {
                return;
            }
            docs::save_active(app);
            match repo.rename_attachment(md, a.file.clone(), new) {
                Ok(f) => app.flash(&format!("Renamed to {f}; links in the document were updated.")),
                Err(e) => util::error(app.hwnd, &e.to_string()),
            }
            app.refresh();
        }
        IDC_ATT_REMOVE => {
            docs::save_active(app);
            let linked = repo.attachment_is_linked(md.clone(), a.file.clone()).unwrap_or(false);
            let doc_name = if repo.is_spec_file(md.clone()) { "spec.md" } else { "README.md" };
            let mut q = format!("Remove “{name}”? The file is deleted from the item's folder.");
            if linked {
                q.push_str(&format!("\n\n{doc_name} still links to it; that link will break."));
            }
            if !util::confirm(app.hwnd, &q) {
                return;
            }
            if let Err(e) = repo.remove_attachment(md, a.file.clone()) {
                util::error(app.hwnd, &e.to_string());
            }
            app.refresh();
        }
        _ => {}
    }
}

/// Add…: a multi-select file picker.
pub fn add_with_picker(app: &mut App) {
    if app.docs.active.is_none() {
        app.flash("Open an item or a spec first.");
        return;
    }
    let files = util::pick_files(app.hwnd, "Add attachments");
    if files.is_empty() {
        return;
    }
    let payload = Payload { files: files.into_iter().map(|p| p.to_string_lossy().to_string()).collect(), png: None };
    add_payload(app, payload, false);
}

/// Ctrl+V in the Attachments tab: files copied in Explorer, or image data.
pub fn paste(app: &mut App) {
    let payload = clipboard::read(app.hwnd);
    if payload.is_empty() {
        app.flash("Nothing to attach: copy files in Explorer, or an image, first.");
        return;
    }
    add_payload(app, payload, false);
}

/// Adds dropped, pasted or picked files and image data to the active document. With `insert_links` (the editor
/// had focus, or the drop was on the editor), links to the files are inserted at the caret. Pasted image data is
/// always inserted inline (spec 7.1).
pub fn add_payload(app: &mut App, payload: Payload, insert_links: bool) {
    let (Some(repo), Some(d)) = (app.repo.clone(), app.docs.active_doc()) else {
        app.flash("Open an item or a spec to attach files to it.");
        return;
    };
    let md = d.md.clone();
    if !docs::save_active(app) {
        return;
    }
    let mut links: Vec<String> = Vec::new();
    let mut added = 0;
    for f in &payload.files {
        let name = Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if planner_core::planning::needs_confirmation(&name) && !util::confirm(app.hwnd, &format!("“{name}” isn't one of the usual attachment types. Add it as kind “other”?")) {
            continue;
        }
        match repo.add_attachment(md.clone(), f.clone()) {
            Ok(a) => {
                added += 1;
                if insert_links {
                    links.push(a.markdown);
                }
            }
            Err(e) => util::error(app.hwnd, &e.to_string()),
        }
    }
    if let Some(png) = payload.png {
        match repo.paste_image(md.clone(), png) {
            Ok(a) => {
                added += 1;
                links.push(a.markdown);
            }
            Err(e) => util::error(app.hwnd, &e.to_string()),
        }
    }
    if added == 0 {
        return;
    }
    // The front matter's attachment list changed on disk: reload, then insert the links.
    app.refresh();
    if !links.is_empty() && app.docs.active.is_some() {
        editor::insert(app.docs.editor, &links.join("\n"));
        docs::after_edit(app);
    }
    app.flash(&format!("Added {added} attachment{}.", if added == 1 { "" } else { "s" }));
}
