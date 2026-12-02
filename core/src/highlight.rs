// SPDX-License-Identifier: Apache-2.0
//! Markdown syntax highlighting for the Windows (RichEdit) and terminal editors, driven by `pulldown-cmark`.
//! The Mac app has its own highlighter in Swift.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum SpanKind {
    FrontMatter,
    Heading1,
    Heading2,
    Heading3,
    Emphasis,
    Strong,
    Strikethrough,
    InlineCode,
    CodeBlock,
    /// A ```mermaid or ```svg block (the TUI shows a "diagram" badge).
    DiagramBlock,
    Link,
    Image,
    ListMarker,
    TaskUnchecked,
    TaskChecked,
    BlockQuote,
    Rule,
    Html,
    /// An item id such as `FEAT-brave-otter-7K2M` or `BUG-0012`.
    ItemId,
    TableRow,
}

/// A highlighted range. Offsets are bytes into the text; `utf16_start` / `utf16_end` are the same range in
/// UTF-16 code units (for Windows text controls).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct HighlightSpan {
    pub start: u32,
    pub end: u32,
    pub utf16_start: u32,
    pub utf16_end: u32,
    pub kind: SpanKind,
}

fn id_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\b(?:FEAT|BUG|TASK)-(?:\d{1,6}|[a-z]{2,12}-[a-z]{2,12}-[A-Z0-9]{4})\b").unwrap())
}

/// Highlights Markdown text (front matter included).
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn highlight_markdown(text: String) -> Vec<HighlightSpan> {
    let mut raw: Vec<(usize, usize, SpanKind)> = Vec::new();
    let body_start = crate::frontmatter::find(&text).map(|b| b.end).unwrap_or(0);
    if body_start > 0 {
        raw.push((0, body_start, SpanKind::FrontMatter));
    }
    let body = &text[body_start..];
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    let mut code_block: Option<(usize, bool)> = None;
    for (ev, range) in Parser::new_ext(body, opts).into_offset_iter() {
        let (s, e) = (range.start + body_start, range.end + body_start);
        match ev {
            Event::Start(Tag::Heading { level, .. }) => raw.push((s, e, match level {
                HeadingLevel::H1 => SpanKind::Heading1,
                HeadingLevel::H2 => SpanKind::Heading2,
                _ => SpanKind::Heading3,
            })),
            Event::Start(Tag::Emphasis) => raw.push((s, e, SpanKind::Emphasis)),
            Event::Start(Tag::Strong) => raw.push((s, e, SpanKind::Strong)),
            Event::Start(Tag::Strikethrough) => raw.push((s, e, SpanKind::Strikethrough)),
            Event::Start(Tag::Link { .. }) => raw.push((s, e, SpanKind::Link)),
            Event::Start(Tag::Image { .. }) => raw.push((s, e, SpanKind::Image)),
            Event::Start(Tag::BlockQuote(_)) => raw.push((s, e, SpanKind::BlockQuote)),
            Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => raw.push((s, e, SpanKind::TableRow)),
            Event::Start(Tag::CodeBlock(kind)) => {
                let diagram = match &kind {
                    pulldown_cmark::CodeBlockKind::Fenced(lang) => {
                        let l = lang.trim().to_ascii_lowercase();
                        l == "mermaid" || l == "svg"
                    }
                    _ => false,
                };
                code_block = Some((s, diagram));
                raw.push((s, e, if diagram { SpanKind::DiagramBlock } else { SpanKind::CodeBlock }));
            }
            Event::End(TagEnd::CodeBlock) => code_block = None,
            Event::Start(Tag::Item) => {
                // The list marker: `-`, `*`, `+` or `1.` at the start of the item.
                let line = &text[s..e];
                let n = line.find(|c: char| c.is_whitespace()).unwrap_or(0);
                if n > 0 {
                    raw.push((s, s + n, SpanKind::ListMarker));
                }
            }
            Event::TaskListMarker(checked) => raw.push((s, e, if checked { SpanKind::TaskChecked } else { SpanKind::TaskUnchecked })),
            Event::Code(_) => raw.push((s, e, SpanKind::InlineCode)),
            Event::Html(_) | Event::InlineHtml(_) => raw.push((s, e, SpanKind::Html)),
            Event::Rule => raw.push((s, e, SpanKind::Rule)),
            Event::Text(_) if code_block.is_none() => {
                for m in id_re().find_iter(&text[s..e]) {
                    raw.push((s + m.start(), s + m.end(), SpanKind::ItemId));
                }
            }
            _ => {}
        }
    }
    // Ids inside front matter too (`id:` line).
    if body_start > 0 {
        for m in id_re().find_iter(&text[..body_start]) {
            raw.push((m.start(), m.end(), SpanKind::ItemId));
        }
    }
    raw.sort_by_key(|r| (r.0, std::cmp::Reverse(r.1)));
    // Byte → UTF-16 offsets in one pass.
    let mut points: Vec<usize> = raw.iter().flat_map(|r| [r.0, r.1]).collect();
    points.sort_unstable();
    points.dedup();
    let mut map = std::collections::HashMap::new();
    let (mut b, mut u) = (0usize, 0u32);
    let mut it = points.iter().peekable();
    for ch in text.chars() {
        while let Some(&&p) = it.peek() {
            if p <= b {
                map.insert(p, u);
                it.next();
            } else {
                break;
            }
        }
        b += ch.len_utf8();
        u += ch.len_utf16() as u32;
    }
    for p in it {
        map.insert(*p, u);
    }
    raw.into_iter()
        .map(|(s, e, kind)| HighlightSpan { start: s as u32, end: e as u32, utf16_start: map[&s], utf16_end: map[&e], kind })
        .collect()
}

/// Smart list continuation: the text to insert after pressing Enter at the end of `line`, or None for a plain
/// newline. An empty list item ends the list (returns Some("") so the caller removes the marker).
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn list_continuation(line: String) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let re = R.get_or_init(|| Regex::new(r"^(\s*)([-*+]|\d+[.)])(\s+)(\[[ xX]\]\s+)?(.*)$").unwrap());
    let c = re.captures(&line)?;
    let indent = c.get(1).map(|m| m.as_str()).unwrap_or("");
    let marker = c.get(2).unwrap().as_str();
    let space = c.get(3).unwrap().as_str();
    let task = c.get(4).is_some();
    let rest = c.get(5).map(|m| m.as_str()).unwrap_or("");
    if rest.trim().is_empty() {
        return Some(String::new());
    }
    let next = if let Some(n) = marker.strip_suffix('.').or_else(|| marker.strip_suffix(')')) {
        let d: u64 = n.parse().unwrap_or(0);
        format!("{}{}", d + 1, &marker[n.len()..])
    } else {
        marker.to_string()
    };
    Some(format!("{indent}{next}{space}{}", if task { "[ ] " } else { "" }))
}

/// Toggles a task checkbox on `line` (`- [ ]` ↔ `- [x]`). None when the line has no checkbox.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn toggle_task_line(line: String) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let re = R.get_or_init(|| Regex::new(r"^(\s*(?:[-*+]|\d+[.)])\s+)\[([ xX])\]").unwrap());
    let c = re.captures(&line)?;
    let prefix = c.get(1).unwrap();
    let mark = c.get(2).unwrap().as_str();
    let new = if mark == " " { "x" } else { " " };
    Some(format!("{}[{}]{}", prefix.as_str(), new, &line[c.get(0).unwrap().end()..]))
}

/// Toggles the `index`-th task checkbox (0-based, outside code blocks) in a document — for clicks in the preview.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn toggle_task_in_text(text: String, index: u32) -> String {
    let mut n = 0u32;
    let mut in_fence = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
        }
        if !in_fence {
            let content = line.trim_end_matches(['\n', '\r']);
            if let Some(toggled) = toggle_task_line(content.to_string()) {
                if n == index {
                    out.push_str(&toggled);
                    out.push_str(&line[content.len()..]);
                    n += 1;
                    continue;
                }
                n += 1;
            }
        }
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans() {
        let t = "---\nid: FEAT-0001\n---\n# Title\n\nSee BUG-brave-otter-7K2M and `code`.\n\n- [ ] a\n- [x] b\n\n```mermaid\ngraph TD\n```\n";
        let s = highlight_markdown(t.into());
        let kinds: Vec<SpanKind> = s.iter().map(|x| x.kind).collect();
        for k in [SpanKind::FrontMatter, SpanKind::Heading1, SpanKind::ItemId, SpanKind::InlineCode, SpanKind::TaskChecked, SpanKind::TaskUnchecked, SpanKind::DiagramBlock, SpanKind::ListMarker] {
            assert!(kinds.contains(&k), "{k:?} missing in {kinds:?}");
        }
        let id = s.iter().find(|x| x.kind == SpanKind::ItemId && x.start > 20).unwrap();
        assert_eq!(&t[id.start as usize..id.end as usize], "BUG-brave-otter-7K2M");
        let u = highlight_markdown("é **b**".into());
        let strong = u.iter().find(|x| x.kind == SpanKind::Strong).unwrap();
        assert_eq!((strong.start, strong.utf16_start), (3, 2));
    }

    #[test]
    fn lists_and_tasks() {
        assert_eq!(list_continuation("- a".into()).as_deref(), Some("- "));
        assert_eq!(list_continuation("  3. a".into()).as_deref(), Some("  4. "));
        assert_eq!(list_continuation("- [x] done".into()).as_deref(), Some("- [ ] "));
        assert_eq!(list_continuation("- ".into()).as_deref(), Some(""));
        assert_eq!(list_continuation("text".into()), None);
        assert_eq!(toggle_task_line("- [ ] a".into()).as_deref(), Some("- [x] a"));
        assert_eq!(toggle_task_line("- [X] a".into()).as_deref(), Some("- [ ] a"));
        let doc = "- [ ] a\n```\n- [ ] code\n```\n- [ ] b\n";
        assert_eq!(toggle_task_in_text(doc.into(), 1), "- [ ] a\n```\n- [ ] code\n```\n- [x] b\n");
    }
}
