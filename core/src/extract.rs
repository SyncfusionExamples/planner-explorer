// SPDX-License-Identifier: Apache-2.0
//! Turning attachments into something the AI can read (spec 6.6).
//!
//! - Images (png, jpg, gif, webp) are sent as image parts; svg is rasterised to png; heic is converted to png
//!   where the OS can do it (macOS `sips`), otherwise the AI gets the name and size.
//! - PDF is sent as a file part, or as extracted text when the model can't take files.
//! - Word, Excel and PowerPoint (OOXML) are unzipped and their text extracted here.
//! - Zip files: first the list of files, then text files inside on request (up to 1 MB each).
//! - Markdown and text files are read as text, up to 1 MB.
//! - Legacy `.doc`, `.xls` and `.ppt` are not supported, and the AI is told so.

use quick_xml::events::{BytesRef, Event};
use quick_xml::{Reader, XmlVersion};
use std::io::Read;
use std::path::Path;

pub const TEXT_LIMIT: usize = 1024 * 1024;

/// What an attachment becomes for the AI.
#[derive(Debug, Clone, PartialEq)]
pub enum Extracted {
    Text(String),
    /// Image bytes with their MIME type (always a type models accept: png, jpeg, gif or webp).
    Image { mime: String, bytes: Vec<u8> },
    /// A PDF: its bytes, and its text for models that can't take files.
    Pdf { bytes: Vec<u8>, text: String },
    /// A zip file's entries: (name, uncompressed size).
    ZipListing(Vec<(String, u64)>),
    /// Something the AI can't read; the message says why (with the name and size).
    Unsupported(String),
}

fn ext_of(name: &str) -> String {
    Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn human_size(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / 1048576.0)
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} bytes")
    }
}

/// Extracts a file on disk.
pub fn extract_file(path: &Path) -> Extracted {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let ext = ext_of(&name);
    if ext == "heic" || ext == "heif" {
        return match heic_to_png(path) {
            Some(bytes) => Extracted::Image { mime: "image/png".into(), bytes },
            None => Extracted::Unsupported(format!("{name} is a HEIC image ({}) that couldn't be converted on this system.", human_size(size))),
        };
    }
    if is_text_ext(&ext) && size > TEXT_LIMIT as u64 {
        let text = crate::util::read_prefix(path, TEXT_LIMIT).unwrap_or_default();
        return Extracted::Text(format!("{text}\n\n[Truncated: {name} is {}; only the first 1 MB is shown.]", human_size(size)));
    }
    match std::fs::read(path) {
        Ok(bytes) => extract_bytes(&name, &bytes),
        Err(e) => Extracted::Unsupported(format!("{name} couldn't be read: {e}")),
    }
}

fn is_text_ext(ext: &str) -> bool {
    matches!(ext, "md" | "markdown" | "txt" | "log" | "json" | "yaml" | "yml" | "toml" | "csv" | "xml" | "html" | "htm" | "ini" | "cfg" | "conf" | "rs" | "swift" | "py" | "js" | "ts" | "c" | "h" | "cpp" | "sh" | "jsonl")
}

/// Extracts bytes, given the file's name (for its type).
pub fn extract_bytes(name: &str, bytes: &[u8]) -> Extracted {
    let size = bytes.len() as u64;
    let ext = ext_of(name);
    match ext.as_str() {
        "png" => Extracted::Image { mime: "image/png".into(), bytes: bytes.to_vec() },
        "jpg" | "jpeg" => Extracted::Image { mime: "image/jpeg".into(), bytes: bytes.to_vec() },
        "gif" => Extracted::Image { mime: "image/gif".into(), bytes: bytes.to_vec() },
        "webp" => Extracted::Image { mime: "image/webp".into(), bytes: bytes.to_vec() },
        "svg" => match svg_to_png(bytes) {
            Some(png) => Extracted::Image { mime: "image/png".into(), bytes: png },
            None => Extracted::Text(String::from_utf8_lossy(&bytes[..bytes.len().min(TEXT_LIMIT)]).to_string()),
        },
        "pdf" => Extracted::Pdf { bytes: bytes.to_vec(), text: pdf_text(bytes) },
        "docx" => ooxml(bytes, docx_text, name),
        "xlsx" => ooxml(bytes, xlsx_text, name),
        "pptx" => ooxml(bytes, pptx_text, name),
        "zip" => match zip_list(bytes) {
            Ok(list) => Extracted::ZipListing(list),
            Err(e) => Extracted::Unsupported(format!("{name} isn't a readable zip file: {e}")),
        },
        "doc" | "xls" | "ppt" => Extracted::Unsupported(format!(
            "{name} ({}) is a legacy binary Office file. This format is not supported; ask the user for a .docx, .xlsx or .pptx copy.",
            human_size(size)
        )),
        e if is_text_ext(e) => {
            let s = String::from_utf8_lossy(&bytes[..bytes.len().min(TEXT_LIMIT)]).to_string();
            if bytes.len() > TEXT_LIMIT {
                Extracted::Text(format!("{s}\n\n[Truncated: {name} is {}; only the first 1 MB is shown.]", human_size(size)))
            } else {
                Extracted::Text(s)
            }
        }
        _ => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                if bytes.len() <= TEXT_LIMIT && !s.contains('\0') {
                    return Extracted::Text(s.to_string());
                }
            }
            Extracted::Unsupported(format!("{name} ({}) is a file type the assistant can't read.", human_size(size)))
        }
    }
}

fn ooxml(bytes: &[u8], f: fn(&[u8]) -> Result<String, String>, name: &str) -> Extracted {
    match f(bytes) {
        Ok(t) => Extracted::Text(t),
        Err(e) => Extracted::Unsupported(format!("{name} couldn't be read: {e}")),
    }
}

fn open_zip(bytes: &[u8]) -> Result<zip::ZipArchive<std::io::Cursor<&[u8]>>, String> {
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())
}

fn zip_entry(bytes: &[u8], name: &str, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let mut z = open_zip(bytes)?;
    let r = match z.by_name(name) {
        Ok(mut f) => {
            let mut buf = Vec::new();
            f.by_ref().take(limit as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
            Ok(Some(buf))
        }
        Err(_) => Ok(None),
    };
    r
}

/// The entries of a zip file.
pub fn zip_list(bytes: &[u8]) -> Result<Vec<(String, u64)>, String> {
    let mut z = open_zip(bytes)?;
    let mut out = Vec::new();
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(|e| e.to_string())?;
        if !f.is_dir() {
            let name = f.name().map(|n| n.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(f.name_raw()).into_owned());
            out.push((name, f.size()));
        }
    }
    Ok(out)
}

/// A text file inside a zip, up to 1 MB.
pub fn zip_read(bytes: &[u8], inner: &str) -> Result<String, String> {
    let data = zip_entry(bytes, inner, TEXT_LIMIT + 1)?.ok_or_else(|| format!("“{inner}” isn't in the zip file."))?;
    let truncated = data.len() > TEXT_LIMIT;
    let data = &data[..data.len().min(TEXT_LIMIT)];
    if data.contains(&0) {
        return Err(format!("“{inner}” isn't a text file."));
    }
    let mut s = String::from_utf8_lossy(data).to_string();
    if truncated {
        s.push_str("\n\n[Truncated at 1 MB.]");
    }
    Ok(s)
}

/// The text an entity or character reference stands for (`&amp;` → `&`, `&#x2013;` → `–`). quick-xml reports
/// references as their own events, apart from the text around them.
fn ref_text(r: &BytesRef) -> String {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        return c.to_string();
    }
    quick_xml::escape::resolve_predefined_entity(&r.xml10_content()).unwrap_or_default().to_string()
}

fn local(name: &str) -> &str {
    match name.find(':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// Paragraph text of a WordprocessingML or DrawingML part: `t` runs, joined per `p`.
fn xml_paragraphs(xml: &[u8], para: &str, text: &str) -> Vec<String> {
    let mut r = Reader::from_reader(xml);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_t = false;
    let mut buf = Vec::new();
    loop {
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let n = e.name();
                let l = local(n.as_ref());
                if l == text {
                    in_t = true;
                } else if l == "tab" {
                    cur.push('\t');
                }
            }
            Ok(Event::Empty(e)) => {
                let n = e.name();
                let l = local(n.as_ref());
                if l == "tab" {
                    cur.push('\t');
                } else if l == "br" {
                    cur.push('\n');
                }
            }
            Ok(Event::Text(t)) if in_t => cur.push_str(&t.xml10_content()),
            Ok(Event::GeneralRef(r)) if in_t => cur.push_str(&ref_text(&r)),
            Ok(Event::End(e)) => {
                let n = e.name();
                let l = local(n.as_ref());
                if l == text {
                    in_t = false;
                } else if l == para {
                    out.push(std::mem::take(&mut cur));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The paragraphs of a `.docx`.
pub fn docx_text(bytes: &[u8]) -> Result<String, String> {
    let xml = zip_entry(bytes, "word/document.xml", 64 * 1024 * 1024)?.ok_or("word/document.xml is missing")?;
    let paras = xml_paragraphs(&xml, "p", "t");
    Ok(paras.join("\n").trim().to_string())
}

/// `ppt/slides/slide12.xml` → 12, so slides and sheets sort in order.
fn natural_key(name: &str) -> u32 {
    let stem = name.trim_end_matches(".xml");
    let digits: String = stem.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse().unwrap_or(0)
}

/// The text of each slide of a `.pptx`.
pub fn pptx_text(bytes: &[u8]) -> Result<String, String> {
    let mut names: Vec<String> = zip_list(bytes)?.into_iter().map(|(n, _)| n).filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")).collect();
    names.sort_by_key(|n| natural_key(n));
    let mut out = String::new();
    for (i, n) in names.iter().enumerate() {
        let xml = zip_entry(bytes, n, 16 * 1024 * 1024)?.unwrap_or_default();
        let paras: Vec<String> = xml_paragraphs(&xml, "p", "t").into_iter().filter(|p| !p.trim().is_empty()).collect();
        out.push_str(&format!("## Slide {}\n{}\n\n", i + 1, paras.join("\n")));
    }
    Ok(out.trim().to_string())
}

/// Cell values of each sheet of an `.xlsx`, one row per line (tab-separated).
pub fn xlsx_text(bytes: &[u8]) -> Result<String, String> {
    // Shared strings.
    let mut shared = Vec::new();
    if let Some(xml) = zip_entry(bytes, "xl/sharedStrings.xml", 64 * 1024 * 1024)? {
        shared = xml_paragraphs(&xml, "si", "t");
    }
    // Sheet names in workbook order.
    let mut sheet_names = Vec::new();
    if let Some(xml) = zip_entry(bytes, "xl/workbook.xml", 4 * 1024 * 1024)? {
        let mut r = Reader::from_reader(xml.as_slice());
        let mut buf = Vec::new();
        loop {
            match r.read_event_into(&mut buf) {
                Ok(Event::Empty(e)) | Ok(Event::Start(e)) if local(e.name().as_ref()) == "sheet" => {
                    for a in e.attributes().flatten() {
                        if a.key.as_ref() == "name" {
                            sheet_names.push(a.normalized_value(XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default());
                        }
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            buf.clear();
        }
    }
    let mut files: Vec<String> = zip_list(bytes)?.into_iter().map(|(n, _)| n).filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml")).collect();
    files.sort_by_key(|n| natural_key(n));
    let mut out = String::new();
    for (i, f) in files.iter().enumerate() {
        let xml = zip_entry(bytes, f, 64 * 1024 * 1024)?.unwrap_or_default();
        let title = sheet_names.get(i).cloned().unwrap_or_else(|| format!("Sheet {}", i + 1));
        out.push_str(&format!("## {title}\n"));
        let mut r = Reader::from_reader(xml.as_slice());
        let mut buf = Vec::new();
        let mut row: Vec<String> = Vec::new();
        let mut cell_type = String::new();
        let mut in_v = false;
        let mut in_is_t = false;
        let mut value = String::new();
        loop {
            match r.read_event_into(&mut buf) {
                Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                    "c" => {
                        cell_type.clear();
                        value.clear();
                        for a in e.attributes().flatten() {
                            if a.key.as_ref() == "t" {
                                cell_type = a.normalized_value(XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default();
                            }
                        }
                    }
                    "v" => in_v = true,
                    "t" => in_is_t = true,
                    _ => {}
                },
                Ok(Event::Text(t)) if in_v || in_is_t => value.push_str(&t.xml10_content()),
                Ok(Event::GeneralRef(r)) if in_v || in_is_t => value.push_str(&ref_text(&r)),
                Ok(Event::End(e)) => match local(e.name().as_ref()) {
                    "v" => in_v = false,
                    "t" => in_is_t = false,
                    "c" => {
                        let v = if cell_type == "s" { value.trim().parse::<usize>().ok().and_then(|i| shared.get(i).cloned()).unwrap_or_default() } else { value.clone() };
                        row.push(v);
                    }
                    "row" => {
                        if row.iter().any(|c| !c.is_empty()) {
                            out.push_str(&row.join("\t"));
                            out.push('\n');
                        }
                        row.clear();
                    }
                    _ => {}
                },
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            buf.clear();
        }
        out.push('\n');
    }
    Ok(out.trim().to_string())
}

/// The text of a PDF (best effort).
pub fn pdf_text(bytes: &[u8]) -> String {
    let Ok(doc) = lopdf::Document::load_mem(bytes) else { return String::new() };
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap_or_default().trim().to_string()
}

/// Rasterises an SVG to PNG (at most 2048 px on the long side).
pub fn svg_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut opt = resvg::usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = resvg::usvg::Tree::from_data(bytes, &opt).ok()?;
    let size = tree.size();
    let scale = (2048.0 / size.width().max(size.height())).min(2.0);
    let w = (size.width() * scale).ceil().max(1.0) as u32;
    let h = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap.encode_png().ok()
}

/// Converts HEIC to PNG with the OS converter where there is one (macOS `sips`).
fn heic_to_png(path: &Path) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        let out = std::env::temp_dir().join(format!("planner-explorer-{}.png", crate::util::random_u64()));
        let ok = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "png"])
            .arg(path)
            .arg("--out")
            .arg(&out)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let bytes = if ok { std::fs::read(&out).ok() } else { None };
        let _ = std::fs::remove_file(&out);
        bytes
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        None
    }
}

/// A plain-text description of an extraction, for models or contexts that only take text.
pub fn describe_as_text(name: &str, e: &Extracted) -> String {
    match e {
        Extracted::Text(t) => t.clone(),
        Extracted::Image { mime, bytes } => format!("[{name}: image, {mime}, {}]", human_size(bytes.len() as u64)),
        Extracted::Pdf { text, .. } => {
            if text.is_empty() {
                format!("[{name}: PDF with no extractable text]")
            } else {
                text.clone()
            }
        }
        Extracted::ZipListing(list) => {
            let mut s = format!("{name} is a zip file with {} files. Read a text file inside with read_attachment(\"<zip path>!<file inside>\"):\n", list.len());
            for (n, size) in list {
                s.push_str(&format!("- {n} ({})\n", human_size(*size)));
            }
            s
        }
        Extracted::Unsupported(m) => m.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_office_is_unsupported() {
        match extract_bytes("old.doc", b"\xd0\xcf\x11\xe0") {
            Extracted::Unsupported(m) => assert!(m.contains("not supported")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn text_and_svg() {
        assert_eq!(extract_bytes("a.md", b"# Hi"), Extracted::Text("# Hi".into()));
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#;
        match extract_bytes("a.svg", svg) {
            Extracted::Image { mime, bytes } => {
                assert_eq!(mime, "image/png");
                assert_eq!(&bytes[1..4], b"PNG");
            }
            other => panic!("{other:?}"),
        }
    }
}
