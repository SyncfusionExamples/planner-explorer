// SPDX-License-Identifier: Apache-2.0
//! Clipboard and drag and drop (spec 7.1, 7.2 and 9).
//!
//! - `CF_HDROP` (files copied in Explorer) becomes attachments.
//! - `PNG`, `CF_DIBV5` and `CF_DIB` (image data such as screenshots) become a PNG saved by the core's
//!   `paste_image` as `images/pasted-<yyyyMMdd-HHmmss>.png`.
//! - Drops onto the Attachments tab go through an `IDropTarget`; pastes and drops into the editor go through the
//!   RichEdit control's `IRichEditOleCallback::QueryAcceptData`, which also forces plain-text pastes.
//! - Copying an image in the preview puts PNG and DIB data on the clipboard.

use crate::app::{push_event, UiEvent};
use crate::util::wide;
use std::cell::Cell;
use std::ffi::c_void;
use windows::core::{implement, interface, IUnknown, IUnknown_Vtbl, Interface, Ref, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, HANDLE, HGLOBAL, HWND, POINTL, S_FALSE, S_OK};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{IDropTarget, IDropTarget_Impl, ReleaseStgMedium, CF_DIB, CF_DIBV5, CF_HDROP, CF_TEXT, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

/// What a paste or drop carried.
#[derive(Default, Debug)]
pub struct Payload {
    pub files: Vec<String>,
    pub png: Option<Vec<u8>>,
}

impl Payload {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.png.is_none()
    }
}

fn png_format() -> u16 {
    let name = wide("PNG");
    unsafe { RegisterClipboardFormatW(PCWSTR(name.as_ptr())) as u16 }
}

fn files_from_hdrop(h: HDROP) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let n = DragQueryFileW(h, 0xFFFF_FFFF, None);
        for i in 0..n {
            let len = DragQueryFileW(h, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(h, i, Some(&mut buf));
            let s = String::from_utf16_lossy(&buf[..len]);
            if std::path::Path::new(&s).is_file() {
                out.push(s);
            }
        }
    }
    out
}

/// Copies the bytes of a global memory block.
fn global_bytes(h: HGLOBAL) -> Vec<u8> {
    unsafe {
        let p = GlobalLock(h) as *const u8;
        if p.is_null() {
            return Vec::new();
        }
        let n = GlobalSize(h);
        let v = std::slice::from_raw_parts(p, n).to_vec();
        let _ = GlobalUnlock(h);
        v
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The system clipboard

/// Reads files or image data from the clipboard.
pub fn read(owner: HWND) -> Payload {
    let mut out = Payload::default();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return out;
        }
        if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
            out.files = files_from_hdrop(HDROP(h.0));
        }
        if out.files.is_empty() {
            let png = png_format();
            if let Ok(h) = GetClipboardData(png as u32) {
                let bytes = global_bytes(HGLOBAL(h.0));
                if bytes.starts_with(b"\x89PNG") {
                    out.png = Some(bytes);
                }
            }
            if out.png.is_none() {
                for f in [CF_DIBV5, CF_DIB] {
                    if let Ok(h) = GetClipboardData(f.0 as u32) {
                        out.png = dib_to_png(&global_bytes(HGLOBAL(h.0)));
                        if out.png.is_some() {
                            break;
                        }
                    }
                }
            }
        }
        let _ = CloseClipboard();
    }
    out
}

fn alloc_global(bytes: &[u8]) -> Option<HANDLE> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(h);
        Some(HANDLE(h.0))
    }
}

/// Puts an image file on the clipboard: PNG and DIB data for PNG files, the file itself otherwise.
pub fn copy_image_file(owner: HWND, path: &std::path::Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else { return false };
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        if bytes.starts_with(b"\x89PNG") {
            if let Some(h) = alloc_global(&bytes) {
                ok |= SetClipboardData(png_format() as u32, Some(h)).is_ok();
            }
            if let Some(dib) = png_to_dib(&bytes) {
                if let Some(h) = alloc_global(&dib) {
                    ok |= SetClipboardData(CF_DIB.0 as u32, Some(h)).is_ok();
                }
            }
        }
        if !ok {
            // DROPFILES header (20 bytes, wide names) followed by a double-NUL-terminated list.
            let mut data: Vec<u8> = Vec::new();
            data.extend_from_slice(&20u32.to_le_bytes());
            data.extend_from_slice(&[0u8; 12]);
            data.extend_from_slice(&1u32.to_le_bytes());
            for u in path.to_string_lossy().encode_utf16().chain([0u16, 0u16]) {
                data.extend_from_slice(&u.to_le_bytes());
            }
            if let Some(h) = alloc_global(&data) {
                ok = SetClipboardData(CF_HDROP.0 as u32, Some(h)).is_ok();
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Data objects (drag and drop, RichEdit paste)

fn format(cf: u16) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
}

fn has_format(d: &IDataObject, cf: u16) -> bool {
    unsafe { d.QueryGetData(&format(cf)) == S_OK }
}

fn get_bytes(d: &IDataObject, cf: u16) -> Option<Vec<u8>> {
    unsafe {
        let mut m = d.GetData(&format(cf)).ok()?;
        let v = global_bytes(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        Some(v)
    }
}

/// Files or image data in a data object.
pub fn from_data_object(d: &IDataObject) -> Payload {
    let mut out = Payload::default();
    unsafe {
        if let Ok(mut m) = d.GetData(&format(CF_HDROP.0)) {
            out.files = files_from_hdrop(HDROP(m.u.hGlobal.0));
            ReleaseStgMedium(&mut m);
        }
    }
    if out.files.is_empty() {
        if let Some(b) = get_bytes(d, png_format()).filter(|b| b.starts_with(b"\x89PNG")) {
            out.png = Some(b);
        } else {
            for f in [CF_DIBV5, CF_DIB] {
                if let Some(png) = get_bytes(d, f.0).and_then(|b| dib_to_png(&b)) {
                    out.png = Some(png);
                    break;
                }
            }
        }
    }
    out
}

fn has_files_or_image_data(d: &IDataObject) -> bool {
    has_format(d, CF_HDROP.0) || has_format(d, png_format()) || has_format(d, CF_DIB.0) || has_format(d, CF_DIBV5.0)
}

/// Where a drop landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    /// The Attachments tab: add the files.
    Attachments,
    /// The editor: add the files and insert links at the caret.
    Editor,
}

/// The drop target of the Attachments list.
#[implement(IDropTarget)]
pub struct DropTarget {
    zone: DropZone,
    accept: Cell<bool>,
}

impl DropTarget {
    pub fn create(zone: DropZone) -> IDropTarget {
        DropTarget { zone, accept: Cell::new(false) }.into()
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let ok = data.as_ref().is_some_and(has_files_or_image_data);
        self.accept.set(ok);
        unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        unsafe { *effect = if self.accept.get() { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.accept.set(false);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, _pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let payload = data.as_ref().map(from_data_object).unwrap_or_default();
        unsafe { *effect = if payload.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT_COPY } };
        if !payload.is_empty() {
            push_event(UiEvent::Dropped(self.zone, payload));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The RichEdit OLE callback

pub use ole_callback::EditorCallback;

/// The RichEdit callback keeps the COM method names of RichOle.h.
#[allow(non_snake_case)]
mod ole_callback {
    use super::*;

    /// `IRichEditOleCallback` from RichOle.h (not in the `windows` crate). Pointer arguments the app doesn't use are
    /// declared as raw pointers, which is ABI-compatible.
    #[interface("00020D03-0000-0000-C000-000000000046")]
    pub unsafe trait IRichEditOleCallback: IUnknown {
        unsafe fn GetNewStorage(&self, storage: *mut *mut c_void) -> HRESULT;
        unsafe fn GetInPlaceContext(&self, frame: *mut *mut c_void, doc: *mut *mut c_void, info: *mut c_void) -> HRESULT;
        unsafe fn ShowContainerUI(&self, show: BOOL) -> HRESULT;
        unsafe fn QueryInsertObject(&self, clsid: *mut GUID, storage: *mut c_void, cp: i32) -> HRESULT;
        unsafe fn DeleteObject(&self, object: *mut c_void) -> HRESULT;
        unsafe fn QueryAcceptData(&self, data: *mut c_void, cf: *mut u16, reco: u32, really: BOOL, metapict: isize) -> HRESULT;
        unsafe fn ContextSensitiveHelp(&self, enter: BOOL) -> HRESULT;
        unsafe fn GetClipboardData(&self, range: *mut c_void, reco: u32, data: *mut *mut c_void) -> HRESULT;
        unsafe fn GetDragDropEffect(&self, drag: BOOL, keys: u32, effect: *mut u32) -> HRESULT;
        unsafe fn GetContextMenu(&self, seltype: u16, object: *mut c_void, range: *mut c_void, menu: *mut isize) -> HRESULT;
    }

    /// Routes file and image pastes and drops in the editor to the app, and makes text pastes plain text.
    #[implement(IRichEditOleCallback)]
    pub struct EditorCallback {
        dragging_files: Cell<bool>,
    }

    impl EditorCallback {
        pub fn create() -> IRichEditOleCallback {
            EditorCallback { dragging_files: Cell::new(false) }.into()
        }
    }

    impl IRichEditOleCallback_Impl for EditorCallback_Impl {
        unsafe fn GetNewStorage(&self, _storage: *mut *mut c_void) -> HRESULT {
            // No embedded OLE objects in a Markdown editor.
            E_NOTIMPL
        }
        unsafe fn GetInPlaceContext(&self, _f: *mut *mut c_void, _d: *mut *mut c_void, _i: *mut c_void) -> HRESULT {
            E_NOTIMPL
        }
        unsafe fn ShowContainerUI(&self, _show: BOOL) -> HRESULT {
            E_NOTIMPL
        }
        unsafe fn QueryInsertObject(&self, _clsid: *mut GUID, _s: *mut c_void, _cp: i32) -> HRESULT {
            S_FALSE
        }
        unsafe fn DeleteObject(&self, _o: *mut c_void) -> HRESULT {
            S_OK
        }
        unsafe fn QueryAcceptData(&self, data: *mut c_void, cf: *mut u16, _reco: u32, really: BOOL, _metapict: isize) -> HRESULT {
            let Some(d) = (unsafe { IDataObject::from_raw_borrowed(&data) }) else { return E_FAIL };
            if has_files_or_image_data(d) {
                self.dragging_files.set(!really.as_bool());
                if really.as_bool() {
                    let payload = from_data_object(d);
                    if !payload.is_empty() {
                        push_event(UiEvent::EditorPaste(payload));
                    }
                    // The app handles it; RichEdit inserts nothing.
                    return E_FAIL;
                }
                return S_OK;
            }
            self.dragging_files.set(false);
            // Text only, never RTF or objects.
            if has_format(d, CF_UNICODETEXT.0) {
                unsafe { *cf = CF_UNICODETEXT.0 };
                S_OK
            } else if has_format(d, CF_TEXT.0) {
                unsafe { *cf = CF_TEXT.0 };
                S_OK
            } else {
                E_FAIL
            }
        }
        unsafe fn ContextSensitiveHelp(&self, _enter: BOOL) -> HRESULT {
            E_NOTIMPL
        }
        unsafe fn GetClipboardData(&self, _r: *mut c_void, _reco: u32, _d: *mut *mut c_void) -> HRESULT {
            E_NOTIMPL
        }
        unsafe fn GetDragDropEffect(&self, drag: BOOL, _keys: u32, effect: *mut u32) -> HRESULT {
            if !drag.as_bool() && self.dragging_files.get() && !effect.is_null() {
                unsafe { *effect = DROPEFFECT_COPY.0 };
            }
            S_OK
        }
        unsafe fn GetContextMenu(&self, _t: u16, _o: *mut c_void, _r: *mut c_void, _m: *mut isize) -> HRESULT {
            E_NOTIMPL
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// DIB <-> PNG

/// Converts a packed DIB (`BITMAPINFOHEADER` or `BITMAPV5HEADER`, then optional masks or palette, then pixels) to
/// PNG. Handles 24- and 32-bit `BI_RGB` / `BI_BITFIELDS` images, top-down and bottom-up.
pub fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |o: usize| dib.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let i32_at = |o: usize| u32_at(o).map(|v| v as i32);
    let header = u32_at(0)? as usize;
    let width = i32_at(4)?;
    let height = i32_at(8)?;
    let bpp = u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]);
    let compression = u32_at(16)?;
    if width <= 0 || height == 0 || !(bpp == 24 || bpp == 32) || !(compression == 0 || compression == 3) {
        return None;
    }
    let (w, h) = (width as usize, height.unsigned_abs() as usize);
    let top_down = height < 0;
    // Masks: inside a V4/V5 header, or three DWORDs after a plain header with BI_BITFIELDS.
    let (mut masks_after, mut rm, mut gm, mut bm, mut am) = (0usize, 0x00FF0000u32, 0x0000FF00u32, 0x000000FFu32, 0u32);
    if compression == 3 {
        if header >= 52 {
            rm = u32_at(40)?;
            gm = u32_at(44)?;
            bm = u32_at(48)?;
            if header >= 56 {
                am = u32_at(52)?;
            }
        } else {
            rm = u32_at(header)?;
            gm = u32_at(header + 4)?;
            bm = u32_at(header + 8)?;
            masks_after = 12;
        }
    } else if bpp == 32 && header >= 56 {
        am = u32_at(52).unwrap_or(0);
    }
    let colors_used = u32_at(32).unwrap_or(0) as usize;
    let offset = header + masks_after + colors_used * 4;
    let stride = (w * bpp as usize / 8 + 3) & !3;
    if dib.len() < offset + stride * h {
        return None;
    }
    // A channel value scaled to 0–255 from its mask.
    let scale = |v: u32, m: u32| -> u8 {
        if m == 0 {
            return 0;
        }
        let s = m.trailing_zeros();
        let max = (m >> s) as u64;
        ((((v & m) >> s) as u64 * 255) / max.max(1)) as u8
    };
    let mut rgba = vec![0u8; w * h * 4];
    let mut any_alpha = false;
    for y in 0..h {
        let src_row = if top_down { y } else { h - 1 - y };
        let row = &dib[offset + src_row * stride..];
        for x in 0..w {
            let o = (y * w + x) * 4;
            if bpp == 24 {
                rgba[o] = row[x * 3 + 2];
                rgba[o + 1] = row[x * 3 + 1];
                rgba[o + 2] = row[x * 3];
                rgba[o + 3] = 255;
            } else {
                let px = u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]);
                rgba[o] = scale(px, rm);
                rgba[o + 1] = scale(px, gm);
                rgba[o + 2] = scale(px, bm);
                let a = if am != 0 { scale(px, am) } else { row[x * 4 + 3] };
                rgba[o + 3] = a;
                any_alpha |= a != 0;
            }
        }
    }
    // 32-bit screenshots usually leave the alpha byte at 0: treat the image as opaque then.
    if bpp == 32 && !any_alpha {
        for px in rgba.chunks_mut(4) {
            px[3] = 255;
        }
    }
    encode_png(w as u32, h as u32, &rgba)
}

fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}

/// Converts PNG bytes to a packed 32-bit bottom-up DIB (`BITMAPINFOHEADER` + BGRA pixels).
pub fn png_to_dib(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return None,
    };
    let mut dib = Vec::with_capacity(40 + w * h * 4);
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(w as i32).to_le_bytes());
    dib.extend_from_slice(&(h as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&((w * h * 4) as u32).to_le_bytes());
    dib.extend_from_slice(&[0u8; 16]);
    for y in (0..h).rev() {
        for x in 0..w {
            let o = (y * w + x) * channels;
            let s = &buf[o..o + channels];
            let (r, g, b, a) = match channels {
                4 => (s[0], s[1], s[2], s[3]),
                3 => (s[0], s[1], s[2], 255),
                2 => (s[0], s[0], s[0], s[1]),
                _ => (s[0], s[0], s[0], 255),
            };
            dib.extend_from_slice(&[b, g, r, a]);
        }
    }
    Some(dib)
}
