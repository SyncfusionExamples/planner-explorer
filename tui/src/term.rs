// SPDX-License-Identifier: Apache-2.0
//! The real terminal: raw mode, the alternate screen, the event loop, and the effects the app asks for
//! (`$EDITOR`, opening files, quitting).

use crate::app::{App, AppOptions, Effect};
use crossterm::event::{self, Event};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::Terminal;
use std::io::{self, Stdout};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

type Term = Terminal<CrosstermBackend<Stdout>>;

fn setup() -> io::Result<Term> {
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    Terminal::new(CrosstermBackend::new(io::stdout()))
}

fn restore() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, crossterm::cursor::Show);
}

/// The editor command: `$VISUAL`, then `$EDITOR`, then `vi` (`notepad` on Windows).
pub fn editor_command() -> Vec<String> {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(v) = std::env::var(var) {
            let parts: Vec<String> = v.split_whitespace().map(str::to_string).collect();
            if !parts.is_empty() {
                return parts;
            }
        }
    }
    vec![if cfg!(windows) { "notepad".into() } else { "vi".into() }]
}

fn run_editor(path: &Path) -> io::Result<()> {
    let cmd = editor_command();
    let status = Command::new(&cmd[0]).args(&cmd[1..]).arg(path).status()?;
    if !status.success() {
        return Err(io::Error::other(format!("{} exited with {status}", cmd[0])));
    }
    Ok(())
}

fn splash(term: &mut Term) {
    let banner = include_str!("../../assets/icon/icon-tui.txt");
    let _ = term.draw(|f| {
        let a = f.area();
        let lines: Vec<Line> = banner.lines().map(|l| Line::styled(l.to_string(), Style::default().fg(Color::Cyan))).collect();
        let h = lines.len() as u16;
        let w = banner.lines().map(|l| l.chars().count()).max().unwrap_or(0) as u16;
        let r = Rect { x: a.width.saturating_sub(w) / 2, y: a.height.saturating_sub(h) / 2, width: w.min(a.width), height: h.min(a.height) };
        f.render_widget(Paragraph::new(lines), r);
    });
}

/// Runs the interactive app on `root` until the user quits.
pub fn run(root: &str) -> Result<(), String> {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        default_hook(info);
    }));
    // Kitty, iTerm2 or Sixel graphics for images; half blocks don't count (images then show as text). The query
    // switches raw mode on and off by itself, so it runs before the app takes over the terminal.
    // Windows consoles aren't queried (ratatui-image can only guess there), nor dumb terminals.
    let queryable = !cfg!(windows) && std::env::var("TERM").map(|t| !t.is_empty() && t != "dumb").unwrap_or(false);
    let picker = if queryable { ratatui_image::picker::Picker::from_query_stdio().ok().filter(|p| p.protocol_type() != ratatui_image::picker::ProtocolType::Halfblocks) } else { None };
    let mut term = setup().map_err(|e| format!("Couldn't start the terminal UI: {e}"))?;
    splash(&mut term);
    let shown = Instant::now();
    let app = App::new(root, AppOptions { picker, provider: None, watch: true });
    let mut app = match app {
        Ok(a) => a,
        Err(e) => {
            restore();
            return Err(e);
        }
    };
    if let Some(left) = Duration::from_millis(400).checked_sub(shown.elapsed()) {
        std::thread::sleep(left);
    }
    let result = event_loop(&mut term, &mut app);
    restore();
    result
}

fn handle_event(app: &mut App, ev: Event) {
    match ev {
        Event::Key(k) => app.handle_key(k),
        Event::Paste(s) => {
            for c in s.chars().filter(|c| *c != '\r') {
                if c == '\n' {
                    app.handle_key(crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Enter));
                } else {
                    app.type_str(&c.to_string());
                }
            }
        }
        _ => {}
    }
}

fn event_loop(term: &mut Term, app: &mut App) -> Result<(), String> {
    loop {
        term.draw(|f| crate::ui::draw(f, app)).map_err(|e| e.to_string())?;
        if event::poll(Duration::from_millis(50)).map_err(|e| e.to_string())? {
            // Handle every event that is already queued before drawing again: a Windows console delivers a paste as
            // a press and a release per character, and redrawing after each one made long pastes crawl. Stop early
            // when the app asks for an effect, so keys typed after (say) `e` don't reach it before the editor runs.
            loop {
                handle_event(app, event::read().map_err(|e| e.to_string())?);
                if !app.effects.is_empty() || !event::poll(Duration::ZERO).map_err(|e| e.to_string())? {
                    break;
                }
            }
        }
        app.tick();
        for e in std::mem::take(&mut app.effects) {
            match e {
                Effect::Quit => return Ok(()),
                Effect::ExternalEdit(path) => {
                    restore();
                    let r = run_editor(&path);
                    *term = setup().map_err(|e| e.to_string())?;
                    term.clear().map_err(|e| e.to_string())?;
                    match r {
                        Ok(()) => app.status = format!("Reloaded {} after editing", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
                        Err(e) => app.status = format!("The editor failed: {e}"),
                    }
                    app.reload_doc();
                    app.refresh_items();
                }
                Effect::Open(path) => {
                    if let Err(e) = crate::browser::open_external(&path) {
                        app.status = format!("Couldn't open {}: {e}", path.display());
                    }
                }
            }
        }
    }
}
