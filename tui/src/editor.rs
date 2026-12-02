// SPDX-License-Identifier: Apache-2.0
//! The built-in editor: `tui-textarea` keeps the text, cursor, selection and undo history; this module draws it
//! with soft wrapping and Markdown highlighting from the core's highlighter (the same one the Windows editor uses),
//! and adds the Planner's smart lists and task toggling.

use crate::markdown::{badge_style, DIAGRAM_BADGE};
use planner_core::highlight::{highlight_markdown, list_continuation, toggle_task_line, SpanKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use tui_textarea::{CursorMove, TextArea};
use unicode_width::UnicodeWidthChar;

pub struct Editor {
    pub ta: TextArea<'static>,
    trailing_newline: bool,
    crlf: bool,
    /// The first visual row shown.
    pub scroll: usize,
    /// The first logical line shown (for the split view's scroll sync).
    pub top_line: usize,
}

pub fn kind_style(k: SpanKind) -> Style {
    let s = Style::default();
    match k {
        SpanKind::FrontMatter => s.fg(Color::DarkGray),
        SpanKind::Heading1 | SpanKind::Heading2 => s.fg(Color::Cyan).add_modifier(Modifier::BOLD),
        SpanKind::Heading3 => s.fg(Color::Blue).add_modifier(Modifier::BOLD),
        SpanKind::Emphasis => s.add_modifier(Modifier::ITALIC),
        SpanKind::Strong => s.add_modifier(Modifier::BOLD),
        SpanKind::Strikethrough => s.add_modifier(Modifier::CROSSED_OUT),
        SpanKind::InlineCode => s.fg(Color::Yellow),
        SpanKind::CodeBlock => s.fg(Color::Green),
        SpanKind::DiagramBlock => s.fg(Color::Magenta),
        SpanKind::Link => s.fg(Color::Blue).add_modifier(Modifier::UNDERLINED),
        SpanKind::Image => s.fg(Color::LightMagenta),
        SpanKind::ListMarker => s.fg(Color::Yellow),
        SpanKind::TaskUnchecked => s.fg(Color::Yellow).add_modifier(Modifier::BOLD),
        SpanKind::TaskChecked => s.fg(Color::Green).add_modifier(Modifier::BOLD),
        SpanKind::BlockQuote => s.fg(Color::Gray).add_modifier(Modifier::ITALIC),
        SpanKind::Rule => s.fg(Color::DarkGray),
        SpanKind::Html => s.fg(Color::DarkGray),
        SpanKind::ItemId => s.fg(Color::LightCyan).add_modifier(Modifier::BOLD),
        SpanKind::TableRow => s,
    }
}

impl Editor {
    pub fn new(text: &str) -> Editor {
        let crlf = text.contains("\r\n");
        let trailing_newline = text.ends_with('\n') || text.is_empty();
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        let mut ta = TextArea::new(if lines.is_empty() { vec![String::new()] } else { lines });
        ta.set_max_histories(200);
        ta.set_selection_style(Style::default().bg(Color::Blue).fg(Color::White));
        ta.set_search_style(Style::default().bg(Color::Yellow).fg(Color::Black));
        Editor { ta, trailing_newline, crlf, scroll: 0, top_line: 0 }
    }

    /// The text as it would be saved (line endings and the final newline as in the file).
    pub fn text(&self) -> String {
        let nl = if self.crlf { "\r\n" } else { "\n" };
        let mut t = self.ta.lines().join(nl);
        if self.trailing_newline {
            t.push_str(nl);
        }
        t
    }

    /// The text with `\n` line endings, as the highlighter and the preview see it.
    pub fn plain_text(&self) -> String {
        let mut t = self.ta.lines().join("\n");
        if self.trailing_newline {
            t.push('\n');
        }
        t
    }

    pub fn cursor_line(&self) -> String {
        let (r, _) = self.ta.cursor();
        self.ta.lines().get(r).cloned().unwrap_or_default()
    }

    /// Enter with smart lists: continues `- `, `1. ` and `- [ ] ` items; Enter on an empty item ends the list.
    pub fn newline(&mut self) {
        let (r, c) = self.ta.cursor();
        let line = self.ta.lines()[r].clone();
        if c == line.chars().count() {
            if let Some(cont) = list_continuation(line.clone()) {
                if cont.is_empty() {
                    self.ta.move_cursor(CursorMove::Head);
                    self.ta.delete_line_by_end();
                    return;
                }
                self.ta.insert_newline();
                self.ta.insert_str(cont);
                return;
            }
        }
        self.ta.insert_newline();
    }

    /// Toggles the checkbox on the cursor's line (`- [ ]` ↔ `- [x]`). Returns false when the line has none.
    pub fn toggle_task(&mut self) -> bool {
        let (r, c) = self.ta.cursor();
        let line = self.ta.lines()[r].clone();
        let Some(new) = toggle_task_line(line) else { return false };
        self.ta.move_cursor(CursorMove::Head);
        self.ta.delete_line_by_end();
        self.ta.insert_str(&new);
        self.ta.move_cursor(CursorMove::Jump(r as u16, c as u16));
        true
    }

    /// Inserts a line of text after the cursor's line, or at the end when the cursor is in the front matter.
    pub fn insert_line_below(&mut self, text: &str) {
        let (r, _) = self.ta.cursor();
        let fm_end = planner_core::frontmatter::find(&self.plain_text()).map(|b| self.plain_text()[..b.end].matches('\n').count()).unwrap_or(0);
        if r < fm_end {
            self.ta.move_cursor(CursorMove::Bottom);
            self.ta.move_cursor(CursorMove::End);
            if !self.cursor_line().is_empty() {
                self.ta.insert_newline();
            }
        } else {
            self.ta.move_cursor(CursorMove::End);
            self.ta.insert_newline();
        }
        self.ta.insert_str(text);
    }

    /// Replaces every occurrence of `find` with `with`. Returns how many were replaced.
    pub fn replace_all(&mut self, find: &str, with: &str) -> usize {
        if find.is_empty() {
            return 0;
        }
        let text = self.ta.lines().join("\n");
        let n = text.matches(find).count();
        if n == 0 {
            return 0;
        }
        let (r, c) = self.ta.cursor();
        let new = text.replace(find, with);
        self.ta.select_all();
        self.ta.cut();
        self.ta.insert_str(new);
        self.ta.move_cursor(CursorMove::Jump(r as u16, c as u16));
        n
    }

    /// Draws the editor with highlighting and soft wrapping. `focused` shows the cursor.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, focused: bool) {
        if area.width < 2 || area.height == 0 {
            return;
        }
        let width = area.width as usize;
        let text = self.ta.lines().join("\n");
        // A style per byte, outer spans first so inner ones win.
        let mut kinds: Vec<Option<SpanKind>> = vec![None; text.len() + 1];
        let mut diagram_lines = Vec::new();
        let spans = highlight_markdown(text.clone());
        for s in &spans {
            for k in kinds.iter_mut().take((s.end as usize).min(text.len())).skip(s.start as usize) {
                *k = Some(s.kind);
            }
            if s.kind == SpanKind::DiagramBlock {
                diagram_lines.push(text[..s.start as usize].matches('\n').count());
            }
        }
        let selection = self.ta.selection_range();
        let search = self.ta.search_pattern().cloned();
        let (cur_r, cur_c) = self.ta.cursor();

        // Visual rows: (logical line, start char, end char).
        let mut rows: Vec<(usize, usize, usize)> = Vec::new();
        let mut cursor_row = 0;
        let mut cursor_col = 0;
        for (li, line) in self.ta.lines().iter().enumerate() {
            let chars: Vec<char> = line.chars().collect();
            let mut start = 0;
            let mut w = 0;
            let first_row = rows.len();
            for (ci, ch) in chars.iter().enumerate() {
                let cw = UnicodeWidthChar::width(*ch).unwrap_or(0);
                if w + cw > width {
                    rows.push((li, start, ci));
                    start = ci;
                    w = 0;
                }
                w += cw;
            }
            rows.push((li, start, chars.len()));
            if li == cur_r {
                for (i, r) in rows.iter().enumerate().skip(first_row) {
                    if cur_c >= r.1 && (cur_c < r.2 || i + 1 == rows.len()) {
                        cursor_row = i;
                        cursor_col = chars[r.1..cur_c.min(chars.len())].iter().map(|c| UnicodeWidthChar::width(*c).unwrap_or(0)).sum();
                        break;
                    }
                }
                // A cursor at the very end of a full row moves to the next row's start.
                if cursor_col >= width {
                    cursor_col = width - 1;
                }
            }
        }
        let height = area.height as usize;
        if cursor_row < self.scroll {
            self.scroll = cursor_row;
        } else if cursor_row >= self.scroll + height {
            self.scroll = cursor_row + 1 - height;
        }
        self.scroll = self.scroll.min(rows.len().saturating_sub(1));
        self.top_line = rows.get(self.scroll).map(|r| r.0).unwrap_or(0);

        // Byte offsets of each line start.
        let mut line_start = Vec::with_capacity(self.ta.lines().len());
        let mut off = 0;
        for l in self.ta.lines() {
            line_start.push(off);
            off += l.len() + 1;
        }
        let in_selection = |r: usize, c: usize| -> bool {
            match selection {
                Some(((sr, sc), (er, ec))) => (r, c) >= (sr, sc) && (r, c) < (er, ec),
                None => false,
            }
        };
        for (vi, &(li, s, e)) in rows.iter().enumerate().skip(self.scroll).take(height) {
            let y = area.y + (vi - self.scroll) as u16;
            let line = &self.ta.lines()[li];
            let matches: Vec<(usize, usize)> = search.as_ref().map(|re| re.find_iter(line).map(|m| (m.start(), m.end())).collect()).unwrap_or_default();
            let mut x = area.x;
            let mut byte = line.char_indices().nth(s).map(|(b, _)| b).unwrap_or(line.len());
            for (ci, ch) in line.chars().enumerate().skip(s).take(e - s) {
                let mut style = kinds.get(line_start[li] + byte).copied().flatten().map(kind_style).unwrap_or_default();
                if matches.iter().any(|(a, b)| byte >= *a && byte < *b) {
                    style = style.bg(Color::Yellow).fg(Color::Black);
                }
                if in_selection(li, ci) {
                    style = style.bg(Color::Blue).fg(Color::White);
                }
                if focused && li == cur_r && ci == cur_c {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0) as u16;
                if x + cw > area.x + area.width {
                    break;
                }
                let sym = if ch == '\t' { ' ' } else { ch };
                buf[(x, y)].set_char(sym).set_style(style);
                x += cw.max(1);
                byte += ch.len_utf8();
            }
            let last_row_of_line = rows.get(vi + 1).is_none_or(|r| r.0 != li);
            if focused && vi == cursor_row && cur_c >= e && last_row_of_line {
                let cx = area.x + cursor_col as u16;
                if cx < area.x + area.width {
                    buf[(cx, y)].set_char(' ').set_style(Style::default().add_modifier(Modifier::REVERSED));
                }
                x = x.max(cx + 1);
            }
            // The "diagram" badge after the opening fence of a Mermaid or SVG block.
            if last_row_of_line && diagram_lines.contains(&li) {
                let bx = x + 1;
                if bx + DIAGRAM_BADGE.len() as u16 <= area.x + area.width {
                    buf.set_string(bx, y, DIAGRAM_BADGE, badge_style());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_line_endings() {
        assert_eq!(Editor::new("a\nb\n").text(), "a\nb\n");
        assert_eq!(Editor::new("a\r\nb\r\n").text(), "a\r\nb\r\n");
        assert_eq!(Editor::new("a").text(), "a");
    }

    #[test]
    fn smart_lists() {
        let mut e = Editor::new("- [ ] one");
        e.ta.move_cursor(CursorMove::End);
        e.newline();
        assert_eq!(e.ta.lines(), &["- [ ] one", "- [ ] "]);
        e.newline();
        assert_eq!(e.ta.lines(), &["- [ ] one", ""]);
        e.ta.move_cursor(CursorMove::Top);
        assert!(e.toggle_task());
        assert_eq!(e.ta.lines()[0], "- [x] one");
    }

    #[test]
    fn replaces() {
        let mut e = Editor::new("a b a\n");
        assert_eq!(e.replace_all("a", "c"), 2);
        assert_eq!(e.text(), "c b c\n");
    }
}
