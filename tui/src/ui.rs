// SPDX-License-Identifier: Apache-2.0
//! Rendering of the [`App`] into a ratatui frame (any backend, including `TestBackend`).

use crate::app::{key_note, App, FolderEntry, Input, Modal, Pane, ReviewView, SettingsView, ViewMode, SETTINGS_ROWS};
use crate::markdown::{truncate, wrap_spans};
use planner_core::settings;
use planner_core::ItemFilter;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use std::path::PathBuf;
use unicode_width::UnicodeWidthStr;

const IMAGE_ROWS: usize = 10;

fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

fn pane_block(title: Line<'static>, focused: bool) -> Block<'static> {
    let style = if focused { Style::default().fg(Color::Cyan) } else { Style::default().fg(Color::Gray) };
    Block::default().borders(Borders::ALL).border_type(if focused { BorderType::Thick } else { BorderType::Plain }).border_style(style).title(title)
}

fn title(text: impl Into<String>, focused: bool) -> Line<'static> {
    let st = if focused { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().add_modifier(Modifier::BOLD) };
    Line::from(Span::styled(format!(" {} ", text.into()), st))
}

fn filter_label(f: ItemFilter) -> &'static str {
    match f {
        ItemFilter::All => "All",
        ItemFilter::Open => "Open",
        ItemFilter::Done => "Done",
    }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let mut banners: Vec<Line> = Vec::new();
    if app.needs_setup {
        banners.push(Line::from(vec![
            Span::styled(" Set Up ", Style::default().fg(Color::Black).bg(Color::Yellow).add_modifier(Modifier::BOLD)),
            Span::raw(" This repo has no spec.md or .plans/ folder. Press "),
            Span::styled("S", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(" to create them (.plans/ gets features/, bugs/, tasks/)."),
        ]));
    }
    if app.legacy {
        banners.push(Line::from(vec![
            Span::styled(" Move to .plans ", Style::default().fg(Color::Black).bg(Color::Yellow).add_modifier(Modifier::BOLD)),
            Span::raw(" This repo keeps its items in plans/. Press "),
            Span::styled("M", Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(" to rename it to .plans (items stay as they are; commit the rename)."),
        ]));
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(banners.len() as u16), Constraint::Min(5), Constraint::Length(1)])
        .split(area);

    // Title bar.
    let web = app.web_access();
    let bar = Line::from(vec![
        Span::styled(" Planner Explorer ", Style::default().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {} ", app.name), Style::default().add_modifier(Modifier::BOLD)),
        Span::styled(format!(" Filter: {} ", filter_label(app.filter)), dim()),
        Span::styled(format!(" View: {} ", app.mode.label()), dim()),
        Span::styled(format!(" Web: {} ", if web { "on" } else { "off" }), dim()),
        Span::styled(" ?: help ", dim()),
    ]);
    f.render_widget(Paragraph::new(bar), rows[0]);
    f.render_widget(Paragraph::new(banners), rows[1]);

    let cols = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(32), Constraint::Percentage(68)]).split(rows[2]);
    let left = Layout::default().direction(Direction::Vertical).constraints([Constraint::Percentage(42), Constraint::Percentage(58)]).split(cols[0]);
    let right = Layout::default().direction(Direction::Vertical).constraints([Constraint::Percentage(62), Constraint::Percentage(38)]).split(cols[1]);
    draw_folders(f, app, left[0]);
    draw_items(f, app, left[1]);
    draw_editor(f, app, right[0]);
    draw_assistant(f, app, right[1]);

    // Status line.
    let status = Line::from(vec![Span::styled(format!(" {}", app.status), Style::default().fg(Color::Yellow))]);
    f.render_widget(Paragraph::new(status), rows[3]);

    if let Some(m) = app.modal.take() {
        draw_modal(f, app, &m, area);
        app.modal = Some(m);
    }
}

fn list_window(sel: usize, len: usize, height: usize) -> usize {
    if height == 0 || len <= height {
        return 0;
    }
    sel.saturating_sub(height / 2).min(len - height)
}

fn draw_folders(f: &mut Frame, app: &App, area: Rect) {
    let focused = app.pane == Pane::Folders;
    let block = pane_block(title("1 Folders", focused), focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let h = inner.height as usize;
    let top = list_window(app.folder_sel, app.folders.len(), h);
    let mut lines = Vec::new();
    for (i, e) in app.folders.iter().enumerate().skip(top).take(h) {
        let (text, style) = match e {
            FolderEntry::AllItems => ("★ All items".to_string(), Style::default().add_modifier(Modifier::BOLD)),
            FolderEntry::Spec(s) => (format!("◆ {}", s.md_path), Style::default().fg(Color::LightBlue)),
            FolderEntry::Folder(n) => {
                let indent = "  ".repeat(n.depth as usize);
                if n.is_planner {
                    let count = n.feature_count + n.bug_count + n.task_count + n.unknown_count;
                    let count = if count > 0 { format!(" ({count})") } else { String::new() };
                    (format!("{indent}▸ {}/{count}", n.name), Style::default().fg(Color::Green))
                } else {
                    (format!("{indent}  {}/", n.name), dim())
                }
            }
        };
        let mut style = style;
        if i == app.folder_sel {
            style = style.add_modifier(Modifier::REVERSED);
        }
        lines.push(Line::from(Span::styled(truncate(&text, inner.width as usize), style)));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_items(f: &mut Frame, app: &App, area: Rect) {
    let focused = app.pane == Pane::Items;
    let label = match app.folders.get(app.folder_sel) {
        Some(FolderEntry::AllItems) => "All items".to_string(),
        Some(FolderEntry::Spec(s)) => s.md_path.clone(),
        Some(FolderEntry::Folder(n)) => format!("{}/", n.rel_path),
        None => String::new(),
    };
    let block = pane_block(title(format!("2 Items · {label} · {}", filter_label(app.filter)), focused), focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let w = inner.width as usize;
    let mut lines = Vec::new();
    if app.items.is_empty() {
        let msg = match app.folders.get(app.folder_sel) {
            Some(FolderEntry::Spec(_)) => "The spec is open in the editor.".to_string(),
            Some(FolderEntry::Folder(n)) if !n.is_planner => format!("{}/ isn't a planner folder. New items still go to .plans/ (n).", n.rel_path),
            _ if app.filter != ItemFilter::All => format!("No {} items. Press h to change the filter.", filter_label(app.filter).to_lowercase()),
            _ => "No items yet. Press n to create one.".to_string(),
        };
        for l in wrap_spans(&[Span::styled(msg, dim())], w) {
            lines.push(Line::from(l));
        }
        f.render_widget(Paragraph::new(lines), inner);
        return;
    }
    let h = inner.height as usize;
    let top = list_window(app.item_sel, app.items.len(), h / 2);
    for (i, it) in app.items.iter().enumerate().skip(top) {
        if lines.len() + 2 > h {
            break;
        }
        let selected = i == app.item_sel;
        let mark = if app.marked.contains(&it.md_path) { "●" } else { " " };
        let approved = if it.approved == Some(true) { Span::styled("✓", Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)) } else { Span::raw(" ") };
        let kind_color = match it.item_type {
            Some(planner_core::ItemType::Feature) => Color::Cyan,
            Some(planner_core::ItemType::Bug) => Color::Red,
            Some(planner_core::ItemType::Task) => Color::Yellow,
            None => Color::Gray,
        };
        let id = it.id.clone().unwrap_or_else(|| "(no id)".into());
        let mut first = vec![Span::raw(mark.to_string()), approved, Span::raw(" "), Span::styled(id, Style::default().fg(kind_color).add_modifier(Modifier::BOLD))];
        let status = it.status.clone().unwrap_or_default();
        let progress = if it.task_count > 0 { format!(" {}/{}", it.done_count, it.task_count) } else { String::new() };
        first.push(Span::styled(format!("  {status}{progress}"), dim()));
        let second = vec![Span::raw("   "), Span::raw(truncate(&it.title, w.saturating_sub(3)))];
        let mut l1 = Line::from(first);
        let mut l2 = Line::from(second);
        if selected {
            let st = if focused { Style::default().bg(Color::DarkGray) } else { Style::default().add_modifier(Modifier::UNDERLINED) };
            l1 = l1.patch_style(st);
            l2 = l2.patch_style(st);
        }
        lines.push(l1);
        lines.push(l2);
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn mode_tabs(mode: ViewMode, focused: bool) -> Vec<Span<'static>> {
    let mut v = Vec::new();
    for m in [ViewMode::Source, ViewMode::Split, ViewMode::Preview] {
        let st = if m == mode {
            Style::default().fg(Color::Black).bg(if focused { Color::Cyan } else { Color::Gray }).add_modifier(Modifier::BOLD)
        } else {
            dim()
        };
        v.push(Span::styled(format!(" {} ", m.label()), st));
    }
    v
}

fn draw_editor(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.pane == Pane::Editor;
    let Some(doc) = app.doc.as_mut() else {
        let block = pane_block(title("3 Editor", focused), focused);
        let inner = block.inner(area);
        f.render_widget(block, area);
        f.render_widget(Paragraph::new(Line::from(Span::styled("Select an item or a spec.", dim()))), inner);
        return;
    };
    let dirty = if doc.dirty() { " *" } else { "" };
    let bold = if focused { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().add_modifier(Modifier::BOLD) };
    let mut t = vec![Span::styled(" 3", bold)];
    t.extend(mode_tabs(app.mode, focused));
    t.push(Span::styled(format!(" {}{dirty} ", doc.md_path), bold));
    let block = pane_block(Line::from(t), focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 2 {
        return;
    }
    // The item header.
    let header = match &doc.summary {
        Some(s) => {
            let mut v = vec![Span::styled(s.id.clone().unwrap_or_else(|| "(no id)".into()), Style::default().fg(Color::LightCyan).add_modifier(Modifier::BOLD))];
            v.push(Span::raw(format!(" · {}", s.status.clone().unwrap_or_default())));
            v.push(Span::raw(" · "));
            if s.approved == Some(true) {
                v.push(Span::styled(format!("approved {}", s.approved_on.clone().unwrap_or_default()).trim_end().to_string(), Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)));
            } else {
                v.push(Span::styled("not approved", Style::default().fg(Color::Yellow)));
            }
            v.push(Span::styled(format!(" · {}/{} checked · {} attachment{}", s.done_count, s.task_count, doc.attachments, if doc.attachments == 1 { "" } else { "s" }), dim()));
            Line::from(v)
        }
        None => Line::from(vec![
            Span::styled("Spec", Style::default().fg(Color::LightBlue).add_modifier(Modifier::BOLD)),
            Span::styled(format!(" · {} attachment{} in spec-assets/", doc.attachments, if doc.attachments == 1 { "" } else { "s" }), dim()),
        ]),
    };
    f.render_widget(Paragraph::new(header), Rect { height: 1, ..inner });
    let body = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };
    let typing = focused && app.mode != ViewMode::Preview;
    match app.mode {
        ViewMode::Source => doc.editor.render(body, f.buffer_mut(), typing),
        ViewMode::Preview => {
            let scroll = app.preview_scroll;
            draw_preview(f, app, body, scroll);
        }
        ViewMode::Split => {
            let w = ((body.width as f64) * app.split) as u16;
            let left = Rect { width: w.saturating_sub(1), ..body };
            let sep = Rect { x: body.x + w.saturating_sub(1), width: 1, ..body };
            let right = Rect { x: body.x + w, width: body.width - w, ..body };
            doc.editor.render(left, f.buffer_mut(), typing);
            let top_line = doc.editor.top_line;
            let lines = doc.preview(right.width).to_vec();
            let scroll = lines.iter().position(|l| l.src >= top_line).unwrap_or(lines.len().saturating_sub(1)).saturating_sub(if top_line == 0 { 0 } else { 1 });
            let scroll = if top_line == 0 { 0 } else { scroll };
            for y in sep.y..sep.y + sep.height {
                f.buffer_mut()[(sep.x, y)].set_char('│').set_style(dim());
            }
            draw_preview(f, app, right, scroll);
        }
    }
}

fn draw_preview(f: &mut Frame, app: &mut App, area: Rect, scroll: usize) {
    let Some(doc) = app.doc.as_mut() else { return };
    let lines = doc.preview(area.width).to_vec();
    let base = app.repo.absolute(doc.md_path.clone()).ok().map(PathBuf::from).and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let graphics = app.picker.is_some();
    let mut y = area.y;
    let bottom = area.y + area.height;
    for l in lines.iter().skip(scroll) {
        if y >= bottom {
            break;
        }
        f.render_widget(Paragraph::new(l.line.clone()), Rect { y, height: 1, ..area });
        y += 1;
        if let (true, Some(img), Some(base)) = (graphics, &l.image, &base) {
            let path = base.join(img.replace("%20", " "));
            let rows = (IMAGE_ROWS as u16).min(bottom.saturating_sub(y));
            if rows >= 3 {
                let picker = app.picker.as_ref().unwrap();
                let state = app.images.entry(path.clone()).or_insert_with(|| image::ImageReader::open(&path).ok().and_then(|r| r.decode().ok()).map(|i| picker.new_resize_protocol(i)));
                if let Some(state) = state.as_mut() {
                    let r = Rect { y, height: rows, ..area };
                    f.render_stateful_widget(ratatui_image::StatefulImage::default(), r, state);
                }
            }
            y += IMAGE_ROWS as u16;
        }
    }
}

fn draw_assistant(f: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.pane == Pane::Assistant;
    let web = app.web_access();
    let running = if app.ai_running { " · working…" } else { "" };
    let t = Line::from(vec![
        Span::styled(" 4 Assistant ", if focused { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().add_modifier(Modifier::BOLD) }),
        Span::styled(format!(" Web: {} ", if web { "on" } else { "off" }), if web { Style::default().fg(Color::Black).bg(Color::Green) } else { Style::default().fg(Color::Black).bg(Color::Gray) }),
        Span::styled(format!(" ${:.4}{running} ", app.cost), Style::default().fg(Color::Yellow)),
        Span::styled(format!("· {} ", app.model_label()), Style::default().fg(Color::White)),
    ]);
    let block = pane_block(t, focused);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 2 {
        return;
    }
    let w = inner.width as usize;
    let mut lines: Vec<Line> = Vec::new();
    let push_wrapped = |lines: &mut Vec<Line>, spans: Vec<Span<'static>>| {
        for l in wrap_spans(&spans, w) {
            lines.push(Line::from(l));
        }
    };
    if let Some(e) = &app.ai_unavailable {
        push_wrapped(&mut lines, vec![Span::styled(format!("The assistant isn't available: {e}"), Style::default().fg(Color::Red))]);
    } else if !app.has_key() {
        push_wrapped(&mut lines, vec![Span::raw("The assistant needs your OpenRouter API key. Everything else works without one.")]);
        push_wrapped(&mut lines, vec![Span::raw("Get a key at "), Span::styled("https://openrouter.ai/keys", Style::default().fg(Color::Blue).add_modifier(Modifier::UNDERLINED)), Span::raw(", then press , (Settings) and paste it, or run: planner-explorer config set-key")]);
        push_wrapped(&mut lines, vec![Span::styled("Without a secret store (for example on a headless Linux box), set the OPENROUTER_API_KEY environment variable instead.", dim())]);
    } else {
        if let Some(n) = key_note(&app.key) {
            push_wrapped(&mut lines, vec![Span::styled(n, dim())]);
        }
        let transcript = app.ai.as_ref().map(|a| a.transcript()).unwrap_or_default();
        if transcript.is_empty() {
            push_wrapped(&mut lines, vec![Span::styled("Ask about the open item or spec, or press c (Complete with AI), x (Expand Spec) or p (Check Progress) in another pane. ? explains the model choice.", dim())]);
        }
        for e in transcript {
            match e.role.as_str() {
                "user" => push_wrapped(&mut lines, vec![Span::styled("You: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)), Span::raw(e.text)]),
                "assistant" => {
                    for para in e.text.trim().split('\n') {
                        push_wrapped(&mut lines, vec![Span::raw(para.to_string())]);
                    }
                }
                "tool" => push_wrapped(&mut lines, vec![Span::styled(format!("· {}", e.text), dim())]),
                "notice" => push_wrapped(&mut lines, vec![Span::styled(e.text, Style::default().fg(Color::Yellow))]),
                "error" => push_wrapped(&mut lines, vec![Span::styled(e.text, Style::default().fg(Color::Red))]),
                _ => {}
            }
        }
    }
    let body_h = inner.height as usize - 1;
    let max_scroll = lines.len().saturating_sub(body_h);
    let scroll = app.ai_scroll.min(max_scroll);
    let start = lines.len().saturating_sub(body_h + scroll);
    let visible: Vec<Line> = lines.into_iter().skip(start).take(body_h).collect();
    f.render_widget(Paragraph::new(visible), Rect { height: body_h as u16, ..inner });
    let prompt = if focused {
        let shown = app.ai_input.clone();
        let avail = w.saturating_sub(3);
        let tail: String = if shown.width() > avail { shown.chars().rev().take(avail).collect::<Vec<_>>().into_iter().rev().collect() } else { shown };
        Line::from(vec![Span::styled("> ", Style::default().fg(Color::Cyan)), Span::raw(tail), Span::styled(" ", Style::default().add_modifier(Modifier::REVERSED))])
    } else {
        Line::from(Span::styled("> press 4 or Tab here to chat", dim()))
    };
    f.render_widget(Paragraph::new(prompt), Rect { y: inner.y + inner.height - 1, height: 1, ..inner });
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2));
    let h = h.min(area.height.saturating_sub(2));
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h }
}

fn modal_block(t: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Double)
        .border_style(Style::default().fg(Color::Cyan))
        .title(Span::styled(format!(" {t} "), Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)))
}

fn input_lines(i: &Input, w: usize) -> Vec<Line<'static>> {
    let mut v = vec![Line::from(i.label.clone())];
    let shown = i.display();
    let avail = w.saturating_sub(3);
    let tail: String = if shown.width() > avail { shown.chars().rev().take(avail).collect::<Vec<_>>().into_iter().rev().collect() } else { shown };
    v.push(Line::from(vec![Span::styled("> ", Style::default().fg(Color::Cyan)), Span::styled(tail, Style::default().add_modifier(Modifier::BOLD)), Span::styled(" ", Style::default().add_modifier(Modifier::REVERSED))]));
    v.push(Line::from(Span::styled("Enter: OK · Esc: cancel · Ctrl+U: clear", dim())));
    v
}

fn draw_modal(f: &mut Frame, app: &App, m: &Modal, area: Rect) {
    match m {
        Modal::NewType(_) => {
            let r = centered(area, 44, 7);
            f.render_widget(Clear, r);
            let lines = vec![
                Line::from(vec![Span::styled("f", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)), Span::raw("  Feature")]),
                Line::from(vec![Span::styled("b", Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)), Span::raw("  Bug")]),
                Line::from(vec![Span::styled("t", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)), Span::raw("  Task")]),
                Line::from(Span::styled("It goes in .plans/<type>/ (rule 4.1).", dim())),
            ];
            f.render_widget(Paragraph::new(lines).block(modal_block("New")), r);
        }
        Modal::Input(i) => {
            let r = centered(area, 72, 5);
            f.render_widget(Clear, r);
            f.render_widget(Paragraph::new(input_lines(i, r.width as usize - 2)).block(modal_block(&i.title)), r);
        }
        Modal::Help => draw_help(f, area),
        Modal::AutoRule => {
            let r = centered(area, 76, 14);
            f.render_widget(Clear, r);
            let s = settings::load_ai_settings();
            let text = app.header.as_ref().map(|h| h.explanation.clone()).unwrap_or_else(|| planner_core::ai::models::auto_explanation(s.blend_input_weight, s.blend_output_weight));
            let mut lines = vec![Line::from(Span::styled(format!("Model: {}", app.model_label()), Style::default().add_modifier(Modifier::BOLD))), Line::from("")];
            lines.push(Line::from(text));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("Pick another model in Settings (,). Any key closes this.", dim())));
            f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(modal_block("How the model is chosen")), r);
        }
        Modal::Questions(q) => {
            let r = centered(area, 72, 16);
            f.render_widget(Clear, r);
            let Some(cur) = q.questions.get(q.index) else { return };
            let w = r.width as usize - 2;
            let mut lines: Vec<Line> = Vec::new();
            for l in wrap_spans(&[Span::styled(cur.question.clone(), Style::default().add_modifier(Modifier::BOLD))], w) {
                lines.push(Line::from(l));
            }
            lines.push(Line::from(""));
            for (i, o) in cur.options.iter().enumerate() {
                let sel = i == q.choice;
                let st = if sel { Style::default().fg(Color::Black).bg(Color::Cyan) } else { Style::default() };
                lines.push(Line::from(Span::styled(truncate(&format!("{} {}. {o}", if sel { ">" } else { " " }, i + 1), w), st)));
            }
            let sel = q.choice == cur.options.len();
            let st = if sel { Style::default().fg(Color::Black).bg(Color::Cyan) } else { Style::default() };
            let other = if sel { format!("> Other: {}▏", q.other) } else { "  Other: (type your own answer)".to_string() };
            lines.push(Line::from(Span::styled(truncate(&other, w), st)));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled("↑↓ or 1–4: choose · Enter: answer · Esc: stop the run", dim())));
            let t = format!("The assistant asks ({} of {})", q.index + 1, q.questions.len());
            f.render_widget(Paragraph::new(lines).block(modal_block(&t)), r);
        }
        Modal::Review(rv) => draw_review(f, rv, area),
        Modal::Settings(s) => draw_settings(f, app, s, area),
    }
}

fn draw_help(f: &mut Frame, area: Rect) {
    let r = centered(area, 96, 34);
    f.render_widget(Clear, r);
    let banner = include_str!("../../assets/icon/icon-tui.txt");
    let mut lines: Vec<Line> = banner.lines().map(|l| Line::from(Span::styled(l.to_string(), Style::default().fg(Color::Cyan)))).collect();
    let k = |key: &str, what: &str| Line::from(vec![Span::styled(format!("  {key:<16}"), Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)), Span::raw(what.to_string())]);
    lines.push(Line::from(""));
    lines.extend([
        k("Tab / Shift+Tab", "next / previous pane (1–4 jump to a pane); in the editor, Tab cycles Source / Split / Preview"),
        k("↑ ↓ Enter", "move in lists; Enter opens the folder or item; Space marks items for approval"),
        k("n then f/b/t", "new feature, bug or task (always in .plans/<type>/)"),
        k("a", "approve for implementation / revoke approval (marked items too)"),
        k("v", "verify a fixed bug"),
        k("h", "item filter: All → Open → Done (remembered for this repo)"),
        k("e", "edit in $VISUAL / $EDITOR, then reload"),
        k("c / x", "Complete with AI / Expand Spec (instruction in Settings)"),
        k("p / P", "Check Progress / Check Folder"),
        k("w", "web access on/off for the assistant"),
        k("o", "open the preview in the browser (or the image on the cursor's line)"),
        k("i", "attach a file to the open item or spec"),
        k("R", "reopen the review of proposed changes"),
        k(", / ? / q", "settings / help / quit"),
        k("S / M", "Set Up the repo / move plans/ to .plans (when the banner shows)"),
        k("< >", "move the split divider"),
        k("Editor", "type to edit · Ctrl+S save · Ctrl+T toggle checkbox · Ctrl+F find · Ctrl+G next · Ctrl+R replace · Ctrl+Z/Y undo/redo · Esc leave"),
        k("Assistant", "type and Enter to send · Ctrl+R retry · Ctrl+N new conversation · Ctrl+W web · ? model rule · Ctrl+C stop"),
        k("Review", "y / n accept / reject hunk · Y / N all · ↑↓ hunk · Enter apply"),
    ]);
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Press ? again for how the model is chosen; any other key closes this.", dim())));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(modal_block("Help")), r);
}

fn draw_review(f: &mut Frame, rv: &ReviewView, area: Rect) {
    let r = Rect { x: area.x + 1, y: area.y + 1, width: area.width.saturating_sub(2), height: area.height.saturating_sub(2) };
    f.render_widget(Clear, r);
    let Some(file) = rv.review.files.get(rv.file) else { return };
    let w = r.width as usize - 2;
    let mut lines: Vec<Line> = Vec::new();
    let mut cursor_line = 0;
    let decided = |d: Option<bool>| match d {
        Some(true) => Span::styled(" accepted ", Style::default().fg(Color::Black).bg(Color::Green)),
        Some(false) => Span::styled(" rejected ", Style::default().fg(Color::Black).bg(Color::Red)),
        None => Span::styled(" undecided ", Style::default().fg(Color::Black).bg(Color::Gray)),
    };
    let new = if file.is_new { " (new item)" } else { "" };
    lines.push(Line::from(vec![
        Span::styled(format!("File {} of {}: {}{new}", rv.file + 1, rv.review.files.len(), file.path), Style::default().add_modifier(Modifier::BOLD)),
    ]));
    if file.changed_on_disk {
        lines.push(Line::from(Span::styled("This file changed on disk after the run started; accepting won't overwrite it. Re-run the assistant (Ctrl+R in its pane).", Style::default().fg(Color::Red))));
    }
    if file.hunks.is_empty() {
        let sel = rv.hunk == 0;
        lines.push(Line::from(vec![Span::styled(if sel { "▶ whole file " } else { "  whole file " }, Style::default().add_modifier(Modifier::BOLD)), decided(rv.decisions[rv.file][0])]));
        for l in file.proposed.lines() {
            lines.push(Line::from(Span::styled(truncate(&format!("+{l}"), w), Style::default().fg(Color::Green))));
        }
    }
    for (hi, h) in file.hunks.iter().enumerate() {
        let sel = hi == rv.hunk;
        if sel {
            cursor_line = lines.len();
        }
        let head = Style::default().fg(if sel { Color::Cyan } else { Color::Blue }).add_modifier(Modifier::BOLD);
        lines.push(Line::from(vec![Span::styled(format!("{}hunk {} {}  ", if sel { "▶ " } else { "  " }, hi + 1, h.header), head), decided(rv.decisions[rv.file][hi])]));
        for l in &h.lines {
            let st = match l.tag.as_str() {
                "+" => Style::default().fg(Color::Green),
                "-" => Style::default().fg(Color::Red),
                _ => dim(),
            };
            let st = if sel { st } else { st.add_modifier(Modifier::DIM) };
            lines.push(Line::from(Span::styled(truncate(&format!("{}{}", l.tag, l.text.trim_end_matches('\n')), w), st)));
        }
    }
    let body_h = r.height as usize - 3;
    let top = cursor_line.saturating_sub(2).min(lines.len().saturating_sub(body_h));
    let mut shown: Vec<Line> = lines.into_iter().skip(top).take(body_h).collect();
    while shown.len() < body_h {
        shown.push(Line::from(""));
    }
    shown.push(Line::from(""));
    shown.push(Line::from(Span::styled("y accept hunk · n reject hunk · Y accept all · N reject all · ↑↓ move · Enter apply (undecided = rejected) · Esc later", dim())));
    f.render_widget(Paragraph::new(shown).block(modal_block("Review proposed changes")), r);
}

fn draw_settings(f: &mut Frame, app: &App, s: &SettingsView, area: Rect) {
    let r = centered(area, 84, 21);
    f.render_widget(Clear, r);
    let st = settings::load_ai_settings();
    let key = if app.key.present { format!("…{}  ({})", app.key.last4, app.key.description) } else { "not set".into() };
    let rows: [(String, String); SETTINGS_ROWS] = [
        ("OpenRouter API key".into(), key),
        ("Test the key".into(), "Enter calls GET /api/v1/key".into()),
        ("Model".into(), if st.is_auto() { "auto".into() } else { st.model.clone() }),
        ("Web access".into(), if st.web_access { "on".into() } else { "off".into() }),
        ("Blend weight, prompt".into(), format!("{}", st.blend_input_weight)),
        ("Blend weight, completion".into(), format!("{}", st.blend_output_weight)),
        ("Expand Spec instruction".into(), clip_line(&st.expand_instruction_or_default(), 52)),
        ("Remove the stored key".into(), String::new()),
    ];
    let mut lines = Vec::new();
    for (i, (k, v)) in rows.iter().enumerate() {
        let sel = i == s.row;
        let st = if sel { Style::default().fg(Color::Black).bg(Color::Cyan) } else { Style::default() };
        lines.push(Line::from(vec![Span::styled(format!("{} {k:<26}", if sel { ">" } else { " " }), st.add_modifier(Modifier::BOLD)), Span::styled(format!(" {v}"), if sel { st } else { Style::default() })]));
    }
    lines.push(Line::from(""));
    let w = r.width as usize - 2;
    if let Some(i) = &s.input {
        lines.extend(input_lines(i, w));
    } else if let Some(mp) = &s.models {
        lines.push(Line::from(vec![Span::raw("Search models: "), Span::styled(format!("{}▏", mp.query), Style::default().add_modifier(Modifier::BOLD))]));
        if mp.loading {
            lines.push(Line::from(Span::styled("Loading OpenRouter's model list…", dim())));
        } else if let Some(e) = &mp.error {
            lines.push(Line::from(Span::styled(format!("Couldn't load the list: {e}"), Style::default().fg(Color::Red))));
        }
        let vis = mp.visible();
        let top = list_window(mp.sel, vis.len(), 6);
        for (i, (id, desc)) in vis.iter().enumerate().skip(top).take(6) {
            let sel = i == mp.sel;
            let stl = if sel { Style::default().fg(Color::Black).bg(Color::Cyan) } else { Style::default() };
            lines.push(Line::from(Span::styled(truncate(&format!("{} {id} — {desc}", if sel { ">" } else { " " }), w), stl)));
        }
    } else {
        for l in wrap_spans(&[Span::styled(s.message.clone(), Style::default().fg(Color::Yellow))], w) {
            lines.push(Line::from(l));
        }
    }
    let hint = if s.models.is_some() { "type to search · ↑↓ choose · Enter select · Esc back" } else { "↑↓ choose · Enter change · Esc close" };
    while lines.len() < r.height as usize - 3 {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(hint, dim())));
    f.render_widget(Paragraph::new(lines).block(modal_block("Settings")), r);
}

/// The first line of `s`, cut to `max` characters with "…".
fn clip_line(s: &str, max: usize) -> String {
    let line = s.lines().next().unwrap_or("");
    if line.chars().count() <= max && !s.contains('\n') {
        line.to_string()
    } else {
        format!("{}…", line.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}
