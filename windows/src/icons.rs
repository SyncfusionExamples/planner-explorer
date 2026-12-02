// SPDX-License-Identifier: Apache-2.0
//! Monochrome icons drawn from the system icon font (FEAT-smart-lotus-Z5FD): Segoe Fluent Icons on Windows 11,
//! Segoe MDL2 Assets on Windows 10. Both ship with Windows, so the app bundles no image files for them.
//!
//! A glyph is drawn white on black into a 32-bit top-down DIB section with grayscale antialiasing
//! (`ANTIALIASED_QUALITY`). The result is a coverage mask, which becomes the alpha channel of a premultiplied
//! bitmap in the requested colour. Menus (`hbmpItem`), toolbar image lists (`ILC_COLOR32`) and buttons
//! (`BM_SETIMAGE`) all draw such bitmaps with per-pixel alpha.
//!
//! Bitmaps are cached by icon, size, colour and alpha. [`retire_all`] (called from `theme::rebuild` on a DPI or
//! light/dark change) moves the cache aside rather than deleting it, because menus and buttons still reference the
//! old bitmaps; [`free_retired`] deletes them once every user has been given new ones.

use crate::ids::*;
use crate::util::wide;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::*;

/// One icon. The code points are the same in Segoe Fluent Icons and Segoe MDL2 Assets.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Add,
    Accept,
    Completed,
    Code,
    Split,
    View,
    Filter,
    Chat,
    Attach,
    Send,
    Stop,
    Folder,
    Save,
    Settings,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Find,
    Refresh,
    Favorite,
    Help,
    // The editor action strip (FEAT-fair-clover-UR5X).
    Photo,
    Zip,
    Document,
    Pdf,
    Page,
    // Attach Markdown (FEAT-royal-cougar-M8RU).
    Markdown,
}

#[cfg(test)]
pub const ALL: &[Icon] = &[
    Icon::Add,
    Icon::Accept,
    Icon::Completed,
    Icon::Code,
    Icon::Split,
    Icon::View,
    Icon::Filter,
    Icon::Chat,
    Icon::Attach,
    Icon::Send,
    Icon::Stop,
    Icon::Folder,
    Icon::Save,
    Icon::Settings,
    Icon::Undo,
    Icon::Redo,
    Icon::Cut,
    Icon::Copy,
    Icon::Paste,
    Icon::Find,
    Icon::Refresh,
    Icon::Favorite,
    Icon::Help,
    Icon::Photo,
    Icon::Zip,
    Icon::Document,
    Icon::Pdf,
    Icon::Page,
    Icon::Markdown,
];

pub fn glyph(icon: Icon) -> char {
    match icon {
        Icon::Add => '\u{E710}',
        Icon::Accept => '\u{E8FB}',
        Icon::Completed => '\u{E930}',
        Icon::Code => '\u{E943}',
        Icon::Split => '\u{E89F}',
        Icon::View => '\u{E890}',
        Icon::Filter => '\u{E71C}',
        Icon::Chat => '\u{E8BD}',
        Icon::Attach => '\u{E723}',
        Icon::Send => '\u{E724}',
        Icon::Stop => '\u{E71A}',
        Icon::Folder => '\u{E838}',
        Icon::Save => '\u{E74E}',
        Icon::Settings => '\u{E713}',
        Icon::Undo => '\u{E7A7}',
        Icon::Redo => '\u{E7A6}',
        Icon::Cut => '\u{E8C6}',
        Icon::Copy => '\u{E8C8}',
        Icon::Paste => '\u{E77F}',
        Icon::Find => '\u{E721}',
        Icon::Refresh => '\u{E72C}',
        Icon::Favorite => '\u{E734}',
        Icon::Help => '\u{E897}',
        Icon::Photo => '\u{EB9F}',
        Icon::Zip => '\u{F012}',
        Icon::Document => '\u{E8A5}',
        Icon::Pdf => '\u{EA90}',
        Icon::Page => '\u{E7C3}',
        Icon::Markdown => '\u{F000}',
    }
}

/// The icon a command shows in menus (menu bar, New ▾ and context menus).
pub fn for_command(cmd: u16) -> Option<Icon> {
    Some(match cmd {
        CMD_NEW_MENU | CMD_NEW_FEATURE | CMD_NEW_BUG | CMD_NEW_TASK => Icon::Add,
        CMD_APPROVE | CMD_APPROVE_TOGGLE => Icon::Accept,
        CMD_VERIFY => Icon::Completed,
        CMD_VIEW_SOURCE => Icon::Code,
        CMD_VIEW_SPLIT => Icon::Split,
        CMD_VIEW_PREVIEW => Icon::View,
        CMD_HIDE_DONE => Icon::Filter,
        CMD_TOGGLE_ASSISTANT | CMD_COMPLETE_AI | CMD_EXPAND_SPEC => Icon::Chat,
        CMD_ADD_ATTACHMENT => Icon::Attach,
        c if c == IDC_ATT_ADD as u16 => Icon::Attach,
        CMD_OPEN_REPO | CMD_REVEAL_REPO | CMD_REVEAL_ITEM => Icon::Folder,
        c if c == IDC_ATT_REVEAL as u16 => Icon::Folder,
        CMD_SAVE => Icon::Save,
        CMD_SETTINGS => Icon::Settings,
        CMD_UNDO => Icon::Undo,
        CMD_REDO => Icon::Redo,
        CMD_CUT => Icon::Cut,
        CMD_COPY => Icon::Copy,
        CMD_PASTE => Icon::Paste,
        CMD_FIND | CMD_FIND_NEXT | CMD_REPLACE => Icon::Find,
        CMD_REFRESH | CMD_CHECK_PROGRESS | CMD_CHECK_FOLDER => Icon::Refresh,
        CMD_ADD_FAVORITE => Icon::Favorite,
        CMD_ABOUT | CMD_LICENSES => Icon::Help,
        _ => return None,
    })
}

/// Icon size in buttons, in device-independent pixels.
pub const BUTTON_DIP: i32 = 16;

/// The icon font's face name, or None when neither font is installed (for example on Server Core). Logged once.
pub fn face() -> Option<&'static str> {
    static FACE: OnceLock<Option<&'static str>> = OnceLock::new();
    *FACE.get_or_init(|| {
        let f = ["Segoe Fluent Icons", "Segoe MDL2 Assets"].into_iter().find(|f| crate::theme::font_exists(f));
        if f.is_none() {
            crate::util::debug_log("Planner Explorer: no icon font (Segoe Fluent Icons or Segoe MDL2 Assets); showing text only.");
        }
        f
    })
}

/// True when the icon font is installed.
pub fn available() -> bool {
    face().is_some()
}

/// True when Windows' high contrast mode is on.
pub fn high_contrast() -> bool {
    crate::theme::high_contrast()
}

/// The colour and alpha of an icon: the theme's text colour, or 40 % of it when disabled. In high contrast mode the
/// system's button text and grey text colours.
pub fn color(disabled: bool) -> (COLORREF, u8) {
    if high_contrast() {
        let c = unsafe { GetSysColor(if disabled { COLOR_GRAYTEXT } else { COLOR_BTNTEXT }) };
        (COLORREF(c), 255)
    } else {
        (crate::theme::palette().text, if disabled { 102 } else { 255 })
    }
}

type Key = (Icon, i32, u32, u8);

#[derive(Default)]
struct Cache {
    live: HashMap<Key, HBITMAP>,
    retired: Vec<HBITMAP>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// The icon in the normal (enabled) colour at `size_px` square.
pub fn themed(icon: Icon, size_px: i32) -> Option<HBITMAP> {
    let (c, a) = color(false);
    bitmap_alpha(icon, size_px, c, a)
}

/// A button icon (`BUTTON_DIP` at the current DPI, normal colour) for `BM_SETIMAGE`.
pub fn button_bitmap(icon: Icon) -> Option<HBITMAP> {
    themed(icon, crate::theme::px(BUTTON_DIP))
}

/// A premultiplied 32-bit bitmap of the icon, centred, `size_px` square, on a transparent background.
#[allow(dead_code)]
pub fn bitmap(icon: Icon, size_px: i32, color: COLORREF) -> Option<HBITMAP> {
    bitmap_alpha(icon, size_px, color, 255)
}

/// Like [`bitmap`], with the whole icon at `alpha` (for disabled icons).
pub fn bitmap_alpha(icon: Icon, size_px: i32, color: COLORREF, alpha: u8) -> Option<HBITMAP> {
    let face = face()?;
    let key = (icon, size_px, color.0, alpha);
    if let Some(b) = CACHE.with(|c| c.borrow().live.get(&key).copied()) {
        return Some(b);
    }
    let b = render(face, glyph(icon), size_px, color, alpha, None)?;
    CACHE.with(|c| c.borrow_mut().live.insert(key, b));
    Some(b)
}

/// The icon for a checked menu item: a slightly smaller glyph on a rounded square tinted with the accent colour.
/// Themed dark menus draw nothing for `MFS_CHECKED` once an item has a bitmap, so the bitmap carries the state.
pub fn checked(icon: Icon, size_px: i32) -> Option<HBITMAP> {
    let face = face()?;
    let (color, _) = self::color(false);
    // Alpha 1 marks the checked variant in the cache key (no other icon uses it).
    let key = (icon, size_px, color.0, 1);
    if let Some(b) = CACHE.with(|c| c.borrow().live.get(&key).copied()) {
        return Some(b);
    }
    let accent = if high_contrast() { COLORREF(unsafe { GetSysColor(COLOR_HIGHLIGHT) }) } else { crate::theme::palette().accent };
    let b = render(face, glyph(icon), size_px, color, 255, Some(accent))?;
    CACHE.with(|c| c.borrow_mut().live.insert(key, b));
    Some(b)
}

/// Moves every cached bitmap aside (on a DPI or theme change). They stay valid until [`free_retired`].
pub fn retire_all() {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let old: Vec<HBITMAP> = c.live.drain().map(|(_, b)| b).collect();
        c.retired.extend(old);
    });
}

/// Deletes bitmaps retired by [`retire_all`]. Call once menus, toolbars and buttons use new ones.
pub fn free_retired() {
    let old = CACHE.with(|c| std::mem::take(&mut c.borrow_mut().retired));
    for b in old {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(b.0));
        }
    }
}

/// Coverage (0–255) of pixel (x, y) by a `size` square with corners rounded at a quarter of its size.
fn rounded_square_coverage(x: i32, y: i32, size: i32) -> u32 {
    let r = (size as f32 / 4.0).max(1.0);
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let s = size as f32;
    let cx = fx.clamp(r, s - r);
    let cy = fy.clamp(r, s - r);
    let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
    ((r + 0.5 - d).clamp(0.0, 1.0) * 255.0) as u32
}

fn icon_font(face: &str, size_px: i32) -> HFONT {
    let f = wide(face);
    unsafe {
        CreateFontW(-size_px, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, PCWSTR(f.as_ptr()))
    }
}

/// Draws a glyph into a premultiplied bitmap. With a `backdrop`, the glyph is drawn at three quarters of the size
/// over a rounded square of that colour at 55 % alpha.
fn render(face: &str, ch: char, size_px: i32, color: COLORREF, alpha: u8, backdrop: Option<COLORREF>) -> Option<HBITMAP> {
    let size = size_px.max(1);
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(HGDIOBJ(dib.0));
            return None;
        }
        let dc = CreateCompatibleDC(None);
        let old_bmp = SelectObject(dc, HGDIOBJ(dib.0));
        let font = icon_font(face, if backdrop.is_some() { (size * 3 / 4).max(1) } else { size });
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        // White on black: the red channel is the glyph's coverage.
        let mut r = RECT { left: 0, top: 0, right: size, bottom: size };
        FillRect(dc, &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        SetBkMode(dc, TRANSPARENT);
        let mut text: Vec<u16> = ch.to_string().encode_utf16().collect();
        DrawTextW(dc, &mut text, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts_mut(bits as *mut [u8; 4], (size * size) as usize);
        let (cr, cg, cb) = (color.0 & 0xFF, (color.0 >> 8) & 0xFF, (color.0 >> 16) & 0xFF);
        for (i, p) in px.iter_mut().enumerate() {
            let coverage = p[0].max(p[1]).max(p[2]) as u32;
            let a = coverage * alpha as u32 / 255;
            let (mut b, mut g, mut r, mut out_a) = (cb * a / 255, cg * a / 255, cr * a / 255, a);
            if let Some(bd) = backdrop {
                // Glyph over the backdrop (both premultiplied): out = glyph + backdrop × (1 − glyph alpha).
                let (x, y) = ((i as i32) % size, (i as i32) / size);
                let ba = rounded_square_coverage(x, y, size) * 140 / 255;
                let inv = 255 - a;
                b += (((bd.0 >> 16) & 0xFF) * ba / 255) * inv / 255;
                g += (((bd.0 >> 8) & 0xFF) * ba / 255) * inv / 255;
                r += ((bd.0 & 0xFF) * ba / 255) * inv / 255;
                out_a += ba * inv / 255;
            }
            p[0] = b.min(255) as u8;
            p[1] = g.min(255) as u8;
            p[2] = r.min(255) as u8;
            p[3] = out_a.min(255) as u8;
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
        Some(dib)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon's code point exists in both icon fonts (where the font is installed), and no two icons share one.
    #[test]
    fn every_icon_is_in_both_fonts() {
        assert_eq!(ALL.len(), ALL.iter().map(|i| glyph(*i)).collect::<std::collections::HashSet<_>>().len(), "two icons share a glyph");
        for face in ["Segoe Fluent Icons", "Segoe MDL2 Assets"] {
            if !crate::theme::font_exists(face) {
                eprintln!("{face} is not installed; skipped");
                continue;
            }
            unsafe {
                let dc = CreateCompatibleDC(None);
                let font = icon_font(face, 16);
                let old = SelectObject(dc, HGDIOBJ(font.0));
                for icon in ALL {
                    let text: Vec<u16> = glyph(*icon).to_string().encode_utf16().collect();
                    let mut idx = [0u16; 1];
                    let n = GetGlyphIndicesW(dc, PCWSTR(text.as_ptr()), 1, idx.as_mut_ptr(), GGI_MARK_NONEXISTING_GLYPHS);
                    assert_eq!(n, 1, "{face}: GetGlyphIndicesW failed for {icon:?}");
                    assert_ne!(idx[0], 0xFFFF, "{face} has no glyph for {icon:?} (U+{:04X})", glyph(*icon) as u32);
                }
                SelectObject(dc, old);
                let _ = DeleteObject(HGDIOBJ(font.0));
                let _ = DeleteDC(dc);
            }
        }
    }

    #[test]
    fn bitmaps_have_alpha_and_are_cached() {
        if face().is_none() {
            return;
        }
        let a = bitmap(Icon::Send, 20, COLORREF(0x00FF0000)).expect("bitmap");
        let b = bitmap(Icon::Send, 20, COLORREF(0x00FF0000)).expect("bitmap");
        assert_eq!(a, b, "cached");
        let mut bm = BITMAP::default();
        unsafe {
            GetObjectW(HGDIOBJ(a.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
            assert_eq!((bm.bmWidth, bm.bmHeight, bm.bmBitsPixel), (20, 20, 32));
            let px = std::slice::from_raw_parts(bm.bmBits as *const [u8; 4], 20 * 20);
            let opaque = px.iter().filter(|p| p[3] > 128).count();
            let clear = px.iter().filter(|p| p[3] == 0).count();
            assert!(opaque > 10 && clear > 100, "a glyph on a transparent background ({opaque} opaque, {clear} clear)");
            // Premultiplied: no channel exceeds alpha; the colour is blue (COLORREF 0x00BBGGRR).
            assert!(px.iter().all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
            assert!(px.iter().filter(|p| p[3] > 200).all(|p| p[0] > 200 && p[2] < 30));
        }
        retire_all();
        free_retired();
    }
}
