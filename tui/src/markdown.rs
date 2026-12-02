// SPDX-License-Identifier: Apache-2.0
//! The terminal preview: Markdown rendered to styled, wrapped lines. Mermaid and SVG blocks show their source with
//! a "diagram" badge (`o` opens the rendered page in the browser); images show as `[image: path]` lines, which the
//! app replaces with the picture when the terminal supports Kitty, iTerm2 or Sixel graphics.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// One rendered (already wrapped) line of the preview.
#[derive(Debug, Clone)]
pub struct PreviewLine {
    pub line: Line<'static>,
    /// The source line (0-based, in the whole document) the block started on, for scroll sync.
    pub src: usize,
    /// Set on `[image: …]` lines: the image's link target.
    pub image: Option<String>,
}

pub const DIAGRAM_BADGE: &str = " diagram ";

pub fn badge_style() -> Style {
    Style::default().fg(Color::Black).bg(Color::Magenta).add_modifier(Modifier::BOLD)
}

struct ListState {
    next: Option<u64>,
}

struct Renderer {
    width: usize,
    out: Vec<PreviewLine>,
    spans: Vec<Span<'static>>,
    styles: Vec<Style>,
    /// Prefixes for nested block quotes and list items: (first line, following lines).
    prefixes: Vec<(String, String)>,
    pending_first: Vec<bool>,
    lists: Vec<ListState>,
    src: usize,
    code: Option<(String, bool)>,
    code_text: String,
    image: Option<(String, String)>,
    link: Option<String>,
    table: Option<Table>,
    tight_item: bool,
    in_comment: bool,
}

#[derive(Default)]
struct Table {
    rows: Vec<Vec<String>>,
    cell: String,
    row: Vec<String>,
    header_rows: usize,
    in_head: bool,
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            v.push(i + 1);
        }
    }
    v
}

fn line_of(starts: &[usize], offset: usize) -> usize {
    match starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    }
}

impl Renderer {
    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or_default()
    }

    fn push_style(&mut self, f: impl FnOnce(Style) -> Style) {
        let s = f(self.style());
        self.styles.push(s);
    }

    fn pop_style(&mut self) {
        self.styles.pop();
    }

    fn text(&mut self, t: &str) {
        if let Some(tab) = self.table.as_mut() {
            tab.cell.push_str(t);
            return;
        }
        if let Some((_, alt)) = self.image.as_mut() {
            alt.push_str(t);
            return;
        }
        let style = self.style();
        self.spans.push(Span::styled(t.to_string(), style));
    }

    fn prefix(&mut self) -> (String, String) {
        let mut first = String::new();
        let mut rest = String::new();
        for (i, (f, r)) in self.prefixes.iter().enumerate() {
            if self.pending_first[i] {
                first.push_str(f);
            } else {
                first.push_str(r);
            }
            rest.push_str(r);
        }
        (first, rest)
    }

    /// Wraps the current spans into lines.
    fn flush(&mut self) {
        if self.spans.is_empty() {
            return;
        }
        let spans = std::mem::take(&mut self.spans);
        let (first, rest) = self.prefix();
        for p in self.pending_first.iter_mut() {
            *p = false;
        }
        let prefix_style = Style::default().fg(Color::DarkGray);
        let lines = wrap_spans(&spans, self.width.saturating_sub(first.width().max(rest.width())).max(8));
        for (i, l) in lines.into_iter().enumerate() {
            let p = if i == 0 { first.clone() } else { rest.clone() };
            let mut v = vec![Span::styled(p, prefix_style)];
            v.extend(l);
            self.out.push(PreviewLine { line: Line::from(v), src: self.src, image: None });
        }
    }

    fn blank(&mut self) {
        if self.out.last().is_some_and(|l| l.line.width() > 0 && l.image.is_none() || l.image.is_some()) {
            let (_, rest) = self.prefix();
            let rest = rest.trim_end().to_string();
            self.out.push(PreviewLine { line: Line::from(Span::styled(rest, Style::default().fg(Color::DarkGray))), src: self.src, image: None });
        }
    }

    fn raw_line(&mut self, spans: Vec<Span<'static>>) {
        let (first, _) = self.prefix();
        let mut v = vec![Span::styled(first, Style::default().fg(Color::DarkGray))];
        v.extend(spans);
        self.out.push(PreviewLine { line: Line::from(v), src: self.src, image: None });
    }

    fn finish_table(&mut self) {
        let Some(t) = self.table.take() else { return };
        let cols = t.rows.iter().map(|r| r.len()).max().unwrap_or(0);
        let mut widths = vec![0usize; cols];
        for r in &t.rows {
            for (i, c) in r.iter().enumerate() {
                widths[i] = widths[i].max(c.width());
            }
        }
        // Shrink the widest columns until the table fits.
        let avail = self.width.saturating_sub(3 * cols.saturating_sub(1)).max(cols * 3);
        while widths.iter().sum::<usize>() > avail {
            let (i, _) = widths.iter().enumerate().max_by_key(|(_, w)| **w).unwrap();
            if widths[i] <= 3 {
                break;
            }
            widths[i] -= 1;
        }
        let border = Style::default().fg(Color::DarkGray);
        for (ri, r) in t.rows.iter().enumerate() {
            let mut spans = Vec::new();
            for (i, w) in widths.iter().enumerate() {
                if i > 0 {
                    spans.push(Span::styled(" │ ", border));
                }
                let c = r.get(i).cloned().unwrap_or_default();
                let c = truncate(&c, *w);
                let pad = w.saturating_sub(c.width());
                let st = if ri < t.header_rows { Style::default().add_modifier(Modifier::BOLD) } else { Style::default() };
                spans.push(Span::styled(format!("{c}{}", " ".repeat(pad)), st));
            }
            self.raw_line(spans);
            if ri + 1 == t.header_rows {
                let sep: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
                self.raw_line(vec![Span::styled(sep.join("─┼─"), border)]);
            }
        }
    }

    fn event(&mut self, ev: Event, start_line: usize) {
        match ev {
            Event::Start(tag) => self.start(tag, start_line),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => {
                if self.code.is_some() {
                    self.code_text.push_str(&t);
                } else {
                    self.text(&t);
                }
            }
            Event::Code(t) => {
                if let Some(tab) = self.table.as_mut() {
                    tab.cell.push_str(&t);
                } else {
                    let s = self.style().fg(Color::Yellow);
                    self.spans.push(Span::styled(t.to_string(), s));
                }
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                // HTML comments are hidden, as in the rendered preview.
                if self.in_comment || t.trim_start().starts_with("<!--") {
                    let after = if self.in_comment { t.as_ref() } else { &t[t.find("<!--").unwrap_or(0)..] };
                    self.in_comment = !after.contains("-->");
                    return;
                }
                let s = self.style().fg(Color::DarkGray);
                for (i, l) in t.lines().enumerate() {
                    if i > 0 {
                        self.flush();
                    }
                    self.spans.push(Span::styled(l.to_string(), s));
                }
                if t.ends_with('\n') {
                    self.flush();
                }
            }
            Event::SoftBreak => self.text(" "),
            Event::HardBreak => self.flush(),
            Event::Rule => {
                self.src = start_line;
                self.flush();
                let w = self.width.min(60);
                self.raw_line(vec![Span::styled("─".repeat(w), Style::default().fg(Color::DarkGray))]);
                self.blank();
            }
            Event::TaskListMarker(checked) => {
                // Replace the bullet of the item with a checkbox.
                if let Some(last) = self.prefixes.last_mut() {
                    let indent = " ".repeat(last.1.width());
                    let mark = if checked { "[x] " } else { "[ ] " };
                    last.0 = format!("{}{mark}", &indent[..indent.len().saturating_sub(2)]);
                    last.1 = " ".repeat(last.0.width());
                }
                if checked {
                    self.styles.push(self.style().fg(Color::DarkGray).add_modifier(Modifier::CROSSED_OUT));
                    self.tight_item = true;
                }
            }
            Event::FootnoteReference(name) => self.text(&format!("[^{name}]")),
            Event::InlineMath(t) | Event::DisplayMath(t) => {
                let s = self.style().fg(Color::Yellow);
                self.spans.push(Span::styled(t.to_string(), s));
            }
        }
    }

    fn start(&mut self, tag: Tag, line: usize) {
        match tag {
            Tag::Paragraph => {
                self.src = line;
            }
            Tag::Heading { level, .. } => {
                self.src = line;
                let st = match level {
                    HeadingLevel::H1 => Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
                    HeadingLevel::H2 => Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                    _ => Style::default().fg(Color::Blue).add_modifier(Modifier::BOLD),
                };
                self.styles.push(st);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.src = line;
                self.prefixes.push(("│ ".into(), "│ ".into()));
                self.pending_first.push(true);
                self.push_style(|s| s.fg(Color::Gray).add_modifier(Modifier::ITALIC));
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.src = line;
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.split_whitespace().next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                let diagram = matches!(lang.to_ascii_lowercase().as_str(), "mermaid" | "svg");
                self.code = Some((lang, diagram));
                self.code_text.clear();
            }
            Tag::List(start) => {
                self.flush();
                if self.lists.is_empty() {
                    self.src = line;
                }
                self.lists.push(ListState { next: start });
            }
            Tag::Item => {
                self.flush();
                self.src = line;
                let depth = self.lists.len().saturating_sub(1);
                let bullet = match self.lists.last_mut() {
                    Some(ListState { next: Some(n) }) => {
                        let b = format!("{n}. ");
                        *n += 1;
                        b
                    }
                    _ => ["• ", "◦ ", "▪ "][depth % 3].to_string(),
                };
                let _ = depth;
                let first = format!("  {bullet}");
                let rest = " ".repeat(first.width());
                self.prefixes.push((first, rest));
                self.pending_first.push(true);
                self.tight_item = false;
            }
            Tag::Emphasis => self.push_style(|s| s.add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.push_style(|s| s.add_modifier(Modifier::BOLD)),
            Tag::Strikethrough => self.push_style(|s| s.add_modifier(Modifier::CROSSED_OUT)),
            Tag::Link { dest_url, .. } => {
                self.link = Some(dest_url.to_string());
                self.push_style(|s| s.fg(Color::Blue).add_modifier(Modifier::UNDERLINED));
            }
            Tag::Image { dest_url, .. } => {
                self.image = Some((dest_url.to_string(), String::new()));
            }
            Tag::Table(_) => {
                self.flush();
                self.src = line;
                self.table = Some(Table::default());
            }
            Tag::TableHead => {
                if let Some(t) = self.table.as_mut() {
                    t.in_head = true;
                }
            }
            Tag::TableRow => {}
            Tag::TableCell => {
                if let Some(t) = self.table.as_mut() {
                    t.cell.clear();
                }
            }
            Tag::FootnoteDefinition(name) => {
                self.flush();
                self.src = line;
                self.text(&format!("[^{name}]: "));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush();
                if self.prefixes.is_empty() || self.lists.is_empty() {
                    self.blank();
                }
            }
            TagEnd::Heading(_) => {
                self.flush();
                self.pop_style();
                self.blank();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.prefixes.pop();
                self.pending_first.pop();
                self.pop_style();
                self.blank();
            }
            TagEnd::CodeBlock => {
                let (lang, diagram) = self.code.take().unwrap_or_default();
                let text = std::mem::take(&mut self.code_text);
                let border = Style::default().fg(Color::DarkGray);
                if diagram {
                    self.raw_line(vec![
                        Span::styled(DIAGRAM_BADGE, badge_style()),
                        Span::styled(format!(" {lang} · press o to open the rendered preview"), border),
                    ]);
                } else if !lang.is_empty() {
                    self.raw_line(vec![Span::styled(format!("┌ {lang}"), border)]);
                }
                let code_style = if diagram { Style::default().fg(Color::Magenta) } else { Style::default().fg(Color::Green) };
                for l in text.trim_end_matches('\n').split('\n') {
                    let l = l.replace('\t', "    ");
                    let w = self.width.saturating_sub(2);
                    self.raw_line(vec![Span::styled("│ ", border), Span::styled(truncate(&l, w), code_style)]);
                }
                self.blank();
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.blank();
                }
            }
            TagEnd::Item => {
                self.flush();
                // An empty item still shows its bullet or checkbox.
                if self.pending_first.last() == Some(&true) {
                    let (first, _) = self.prefix();
                    self.out.push(PreviewLine { line: Line::from(Span::styled(first, Style::default().fg(Color::DarkGray))), src: self.src, image: None });
                }
                if self.tight_item {
                    self.pop_style();
                    self.tight_item = false;
                }
                self.prefixes.pop();
                self.pending_first.pop();
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => self.pop_style(),
            TagEnd::Link => {
                self.pop_style();
                self.link = None;
            }
            TagEnd::Image => {
                if let Some((dest, _alt)) = self.image.take() {
                    if let Some(t) = self.table.as_mut() {
                        t.cell.push_str(&format!("[image: {dest}]"));
                        return;
                    }
                    self.flush();
                    let (first, _) = self.prefix();
                    self.out.push(PreviewLine {
                        line: Line::from(vec![
                            Span::styled(first, Style::default().fg(Color::DarkGray)),
                            Span::styled(format!("[image: {dest}]"), Style::default().fg(Color::LightMagenta)),
                        ]),
                        src: self.src,
                        image: Some(dest),
                    });
                }
            }
            TagEnd::TableCell => {
                if let Some(t) = self.table.as_mut() {
                    let c = std::mem::take(&mut t.cell);
                    t.row.push(c.trim().to_string());
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = self.table.as_mut() {
                    let r = std::mem::take(&mut t.row);
                    t.rows.push(r);
                    t.header_rows = t.rows.len();
                    t.in_head = false;
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    let r = std::mem::take(&mut t.row);
                    t.rows.push(r);
                }
            }
            TagEnd::Table => {
                self.finish_table();
                self.blank();
            }
            TagEnd::FootnoteDefinition => {
                self.flush();
                self.blank();
            }
            _ => {}
        }
    }
}

/// Cuts `s` to `w` columns, with `…` when it was longer.
pub fn truncate(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw + 1 > w {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

/// Word-wraps styled spans to `width` columns.
pub fn wrap_spans(spans: &[Span<'static>], width: usize) -> Vec<Vec<Span<'static>>> {
    let width = width.max(1);
    let mut lines: Vec<Vec<Span<'static>>> = vec![Vec::new()];
    let mut used = 0usize;
    // Split into words (keeping the whitespace that follows each word) with their style.
    let mut words: Vec<(String, Style)> = Vec::new();
    for s in spans {
        let mut cur = String::new();
        let mut in_space = false;
        for ch in s.content.chars() {
            if ch == ' ' {
                in_space = true;
                cur.push(ch);
            } else {
                if in_space {
                    words.push((std::mem::take(&mut cur), s.style));
                    in_space = false;
                }
                cur.push(ch);
            }
        }
        if !cur.is_empty() {
            words.push((cur, s.style));
        }
    }
    for (word, style) in words {
        let trimmed = word.trim_end();
        let tw = trimmed.width();
        if used > 0 && used + tw > width {
            lines.push(Vec::new());
            used = 0;
        }
        let mut word = if used == 0 { word.trim_start().to_string() } else { word };
        // A word longer than the line is broken by characters.
        while word.trim_end().width() > width {
            let mut head = String::new();
            let mut hw = 0;
            for ch in word.chars() {
                let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                if hw + cw > width.saturating_sub(used) {
                    break;
                }
                head.push(ch);
                hw += cw;
            }
            if head.is_empty() {
                lines.push(Vec::new());
                used = 0;
                continue;
            }
            word = word[head.len()..].to_string();
            lines.last_mut().unwrap().push(Span::styled(head, style));
            lines.push(Vec::new());
            used = 0;
        }
        used += word.width();
        lines.last_mut().unwrap().push(Span::styled(word, style));
    }
    lines
}

/// Renders a document (front matter is skipped; the editor header shows its fields).
pub fn render(text: &str, width: u16) -> Vec<PreviewLine> {
    let width = (width as usize).max(10);
    let body_start = planner_core::frontmatter::find(text).map(|b| b.end).unwrap_or(0);
    let starts = line_starts(text);
    let body = &text[body_start..];
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_FOOTNOTES);
    let mut r = Renderer {
        width,
        out: Vec::new(),
        spans: Vec::new(),
        styles: Vec::new(),
        prefixes: Vec::new(),
        pending_first: Vec::new(),
        lists: Vec::new(),
        src: line_of(&starts, body_start),
        code: None,
        code_text: String::new(),
        image: None,
        link: None,
        table: None,
        tight_item: false,
        in_comment: false,
    };
    for (ev, range) in Parser::new_ext(body, opts).into_offset_iter() {
        let line = line_of(&starts, range.start + body_start);
        r.event(ev, line);
    }
    r.flush();
    while r.out.last().is_some_and(|l| l.line.width() == 0 && l.image.is_none()) {
        r.out.pop();
    }
    if r.out.is_empty() {
        r.out.push(PreviewLine { line: Line::from(Span::styled("(empty)", Style::default().fg(Color::DarkGray))), src: 0, image: None });
    }
    r.out
}

/// The image link on a line of Markdown source, if there is one (`![alt](images/x.png)`).
pub fn image_on_line(line: &str) -> Option<String> {
    let start = line.find("![")?;
    let rest = &line[start..];
    let open = rest.find("](")?;
    let close = rest[open + 2..].find(')')?;
    let target = rest[open + 2..open + 2 + close].trim();
    let target = target.split_whitespace().next().unwrap_or(target);
    (!target.is_empty()).then(|| target.trim_matches(['<', '>']).replace("%20", " "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[PreviewLine]) -> Vec<String> {
        lines.iter().map(|l| l.line.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect()
    }

    #[test]
    fn renders_blocks() {
        let doc = "---\nid: FEAT-0001\n---\n# Title\n\nSome *text* here.\n\n- [ ] one\n- [x] two\n\n```mermaid\ngraph TD\n  A-->B\n```\n\n![shot](images/x.png)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let out = render(doc, 60);
        let text = plain(&out);
        assert_eq!(text[0], "Title");
        assert!(text.iter().any(|l| l.contains("[ ] one")));
        assert!(text.iter().any(|l| l.contains("[x] two")));
        assert!(text.iter().any(|l| l.starts_with(DIAGRAM_BADGE)));
        assert!(text.iter().any(|l| l.contains("A-->B")));
        let img = out.iter().find(|l| l.image.is_some()).unwrap();
        assert_eq!(img.image.as_deref(), Some("images/x.png"));
        assert!(text.iter().any(|l| l.contains("a │ b")));
        assert_eq!(out[0].src, 3);
    }

    #[test]
    fn wraps_words() {
        let l = wrap_spans(&[Span::raw("aaa bbb ccc ddd")], 7);
        let s: Vec<String> = l.iter().map(|v| v.iter().map(|s| s.content.as_ref()).collect::<String>()).collect();
        assert_eq!(s, vec!["aaa bbb ", "ccc ddd"]);
    }

    #[test]
    fn finds_images() {
        assert_eq!(image_on_line("see ![](images/a%20b.png) here").as_deref(), Some("images/a b.png"));
        assert_eq!(image_on_line("no image"), None);
    }
}
