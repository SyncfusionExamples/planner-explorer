// SPDX-License-Identifier: Apache-2.0
//! TUI UI tests (spec 10.3): the app is driven with scripted key events and rendered into ratatui's
//! `TestBackend`; screens are checked with `insta` snapshots. The scenarios match the Mac and Windows UI tests
//! (pasting is replaced by `attach`). Dates come from `PLANNER_TODAY` and ids from `PLANNER_EXPLORER_ID_SEED`, so
//! the snapshots are the same on every run.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use planner_core::ai::provider::{MockResponse, MockScript, MockToolCall, Provider};
use planner_core::{ItemType, PlannerRepo};
use planner_tui::app::{App, AppOptions, FolderEntry, Modal, ViewMode};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

static LOCK: Mutex<()> = Mutex::new(());

/// A throwaway repo with its own settings folder. Tests run one at a time because the settings location is an
/// environment variable.
struct Env {
    _guard: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Env {
        let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("demo-repo");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::env::set_var("PLANNER_EXPLORER_CONFIG_DIR", dir.path().join("config"));
        std::env::set_var("PLANNER_EXPLORER_KEYRING", "off");
        std::env::set_var("PLANNER_TODAY", "2026-11-27");
        std::env::set_var("PLANNER_EXPLORER_ID_SEED", "4242");
        std::env::remove_var("OPENROUTER_API_KEY");
        std::env::remove_var("PLANNER_EXPLORER_AI_MOCK");
        Env { _guard: guard, _dir: dir, root }
    }

    fn repo(&self) -> Arc<PlannerRepo> {
        PlannerRepo::open(self.root.to_string_lossy().to_string()).unwrap()
    }

    fn set_up(&self) -> Arc<PlannerRepo> {
        let r = self.repo();
        r.set_up().unwrap();
        r
    }

    fn app(&self, provider: Option<Provider>) -> App {
        App::new(&self.root.to_string_lossy(), AppOptions { picker: None, provider, watch: false }).unwrap()
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap()
    }
}

fn mock(responses: Vec<MockResponse>) -> Provider {
    Provider::mock(MockScript { models: Some(fixture_models()), responses, ..Default::default() })
}

fn fixture_models() -> serde_json::Value {
    json!({"data": [
        {"id": "anthropic/claude-sonnet-5.5", "name": "Claude Sonnet 5.5", "created": 300, "pricing": {"prompt": "0.000003", "completion": "0.000015"}, "architecture": {"input_modalities": ["text", "image", "file"]}},
        {"id": "openai/gpt-6.1-sol", "name": "GPT 6.1 Sol", "created": 310, "pricing": {"prompt": "0.000002", "completion": "0.000012"}, "architecture": {"input_modalities": ["text", "image"]}},
        {"id": "anthropic/claude-opus-5.5", "name": "Claude Opus 5.5", "created": 330, "pricing": {"prompt": "0.0000001", "completion": "0.0000001"}},
        {"id": "openai/gpt-6.1-astra", "name": "GPT 6.1 Astra", "created": 340, "pricing": {"prompt": "0.0000001", "completion": "0.0000001"}}
    ]})
}

fn screen(app: &mut App) -> String {
    let mut t = Terminal::new(TestBackend::new(120, 36)).unwrap();
    t.draw(|f| planner_tui::ui::draw(f, app)).unwrap();
    let buf = t.backend().buffer().clone();
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut line = String::new();
        let mut skip = 0;
        for x in 0..buf.area.width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let s = buf[(x, y)].symbol();
            line.push_str(s);
            skip = unicode_width::UnicodeWidthStr::width(s).saturating_sub(1);
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn key(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn ch(app: &mut App, c: char) {
    key(app, KeyCode::Char(c));
}

/// Selects a folder in the folders pane with arrow keys.
fn select_folder(app: &mut App, rel: &str) {
    ch(app, '1');
    let target = app.folders.iter().position(|f| matches!(f, FolderEntry::Folder(n) if n.rel_path == rel)).unwrap_or_else(|| panic!("no folder {rel}"));
    while app.folder_sel > target {
        key(app, KeyCode::Up);
    }
    while app.folder_sel < target {
        key(app, KeyCode::Down);
    }
    assert_eq!(app.folder_sel, target);
}

macro_rules! snap {
    ($name:expr, $app:expr) => {
        insta::assert_snapshot!($name, screen($app));
    };
}

#[test]
fn set_up_banner() {
    let env = Env::new();
    let mut app = env.app(None);
    assert!(app.needs_setup);
    let s = screen(&mut app);
    assert!(s.contains("This repo has no spec.md or .plans/ folder"));
    assert!(s.contains("https://openrouter.ai/keys"), "the no-key help is missing");
    snap!("set_up_banner", &mut app);
    ch(&mut app, 'S');
    assert!(!app.needs_setup);
    for p in ["spec.md", ".plans/features/AGENTS.md", ".plans/bugs/CLAUDE.md", ".plans/tasks/.planner.toml"] {
        assert!(env.root.join(p).is_file(), "{p} missing after Set Up");
    }
    snap!("set_up_done", &mut app);
}

#[test]
fn new_items_ignore_an_unrelated_folder() {
    let env = Env::new();
    env.set_up();
    let mut app = env.app(Some(mock(vec![])));
    for (letter, t, title, name) in [('f', ItemType::Feature, "Checkout with Apple Pay", "new_feature"), ('b', ItemType::Bug, "Login fails on empty password", "new_bug"), ('t', ItemType::Task, "Upgrade dependencies", "new_task")] {
        select_folder(&mut app, "src");
        ch(&mut app, 'n');
        ch(&mut app, letter);
        assert!(matches!(app.modal, Some(Modal::Input(_))));
        app.type_str(title);
        key(&mut app, KeyCode::Enter);
        let doc = app.doc.as_ref().expect("the new item is open");
        let dir = planner_core::planning::type_dir(t);
        assert!(doc.md_path.starts_with(&format!(".plans/{dir}/")), "{} is not in .plans/{dir}", doc.md_path);
        assert_eq!(doc.summary.as_ref().unwrap().item_type, Some(t));
        snap!(name, &mut app);
    }
    assert!(!env.root.join("src").read_dir().unwrap().any(|e| e.unwrap().file_name() != "main.rs"), "something was created in src/");
}

#[test]
fn approve_and_revoke() {
    let env = Env::new();
    let repo = env.set_up();
    let item = repo.create_item_for(ItemType::Feature, "Saved carts".into(), None).unwrap().item;
    let mut app = env.app(Some(mock(vec![])));
    assert_eq!(app.doc.as_ref().unwrap().md_path, item.md_path);
    ch(&mut app, 'a');
    let text = env.read(&item.md_path);
    assert!(text.contains("approved: yes") && text.contains("approved-on: 2026-11-27"), "{text}");
    snap!("approved", &mut app);
    ch(&mut app, 'a');
    let text = env.read(&item.md_path);
    assert!(text.contains("approved: no") && !text.contains("approved-on"), "{text}");
    assert!(screen(&mut app).contains("not approved"));
}

#[test]
fn hide_done_items() {
    let env = Env::new();
    let repo = env.set_up();
    let f = repo.create_item_for(ItemType::Feature, "Gift cards".into(), None).unwrap().item;
    let b = repo.create_item_for(ItemType::Bug, "Totals are rounded twice".into(), None).unwrap().item;
    repo.create_item_for(ItemType::Task, "Set up CI".into(), None).unwrap();
    repo.set_status(f.md_path, "done".into()).unwrap();
    repo.set_status(b.md_path, "fixed".into()).unwrap();
    let mut app = env.app(Some(mock(vec![])));
    assert_eq!(app.items.len(), 3);
    ch(&mut app, 'h');
    assert_eq!(app.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), vec!["Set up CI"]);
    snap!("filter_open", &mut app);
    ch(&mut app, 'h');
    let mut titles: Vec<&str> = app.items.iter().map(|i| i.title.as_str()).collect();
    titles.sort();
    assert_eq!(titles, vec!["Gift cards", "Totals are rounded twice"]);
    snap!("filter_done", &mut app);
    // Remembered for the repo.
    drop(app);
    let app = env.app(Some(mock(vec![])));
    assert_eq!(app.filter, planner_core::ItemFilter::Done);
}

#[test]
fn source_split_preview() {
    let env = Env::new();
    let repo = env.set_up();
    let item = repo.create_item_for(ItemType::Feature, "Order flow".into(), None).unwrap().item;
    let mut text = env.read(&item.md_path);
    text = text.replace("## Design notes\n", "## Design notes\n\n```mermaid\ngraph TD\n  Cart --> Checkout\n  Checkout --> Paid\n```\n\nSee **BUG-0001** for the old flow.\n");
    std::fs::write(env.root.join(&item.md_path), &text).unwrap();
    let mut app = env.app(Some(mock(vec![])));
    ch(&mut app, '3');
    assert_eq!(app.mode, ViewMode::Source);
    // Scroll the editor to the diagram.
    for _ in 0..40 {
        key(&mut app, KeyCode::Down);
    }
    let s = screen(&mut app);
    assert!(s.contains(" diagram "), "no diagram badge in Source:\n{s}");
    snap!("mode_source", &mut app);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.mode, ViewMode::Split);
    let s = screen(&mut app);
    assert!(s.matches(" diagram ").count() >= 2, "no diagram badge in both halves of Split:\n{s}");
    snap!("mode_split", &mut app);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.mode, ViewMode::Preview);
    for _ in 0..12 {
        key(&mut app, KeyCode::Down);
    }
    let s = screen(&mut app);
    assert!(s.contains(" diagram "), "no diagram badge in Preview:\n{s}");
    snap!("mode_preview", &mut app);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.mode, ViewMode::Source);
}

#[test]
fn attach_a_file() {
    let env = Env::new();
    let repo = env.set_up();
    let item = repo.create_item_for(ItemType::Bug, "Checkout button hidden".into(), None).unwrap().item;
    let png = env.root.parent().unwrap().join("screenshot.png");
    std::fs::write(&png, planner_core::testdata::png()).unwrap();
    let mut app = env.app(Some(mock(vec![])));
    ch(&mut app, 'i');
    assert!(matches!(app.modal, Some(Modal::Input(_))));
    app.type_str(&png.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    let dir = Path::new(&item.md_path).parent().unwrap();
    assert!(env.root.join(dir).join("images/screenshot.png").is_file());
    let text = env.read(&item.md_path);
    assert!(text.contains("file: images/screenshot.png"), "{text}");
    assert!(text.contains("![](images/screenshot.png)"), "{text}");
    snap!("attached", &mut app);
}

#[test]
fn mock_ai_run_with_review() {
    let env = Env::new();
    let repo = env.set_up();
    let item = repo.create_item_for(ItemType::Feature, "Express checkout".into(), None).unwrap().item;
    let original = env.read(&item.md_path);
    let proposed = original
        .replace("<!-- One or two sentences: what this feature does and who it is for. -->", "Returning shoppers pay in one step with a saved card.")
        .replace("<!-- Agents append one dated entry per work session, newest last. -->", "<!-- Agents append one dated entry per work session, newest last. -->\n\n- 2026-11-27: Drafted with the assistant.");
    let script = vec![
        MockResponse {
            text: "Let me ask one question first. ".into(),
            tool_calls: vec![MockToolCall { name: "ask_user".into(), arguments: json!({"questions": [{"question": "Who uses express checkout?", "options": ["Returning shoppers", "Guests", "Both"]}]}) }],
            cost: 0.0012,
            status: None,
        },
        MockResponse {
            text: "I filled in the summary and the log. ".into(),
            tool_calls: vec![MockToolCall { name: "write_file".into(), arguments: json!({"path": item.md_path, "content": proposed}) }],
            cost: 0.0021,
            status: None,
        },
        MockResponse { text: "Review the two changes.".into(), cost: 0.0004, ..Default::default() },
    ];
    let mut app = env.app(Some(mock(script)));
    ch(&mut app, 'c');
    app.settle(Duration::from_secs(20));
    assert!(matches!(app.modal, Some(Modal::Questions(_))), "no question card");
    snap!("ai_question", &mut app);
    key(&mut app, KeyCode::Enter);
    app.settle(Duration::from_secs(20));
    app.tick();
    assert!(matches!(app.modal, Some(Modal::Review(_))), "no review");
    assert_eq!(env.read(&item.md_path), original, "the file changed before the review");
    snap!("ai_review", &mut app);
    ch(&mut app, 'y');
    ch(&mut app, 'n');
    assert!(app.modal.is_none(), "the review is still open");
    let after = env.read(&item.md_path);
    assert!(after.contains("Returning shoppers pay in one step"), "the accepted hunk is missing");
    assert!(!after.contains("Drafted with the assistant"), "the rejected hunk was written");
    snap!("ai_applied", &mut app);
    // The answer went back to the model.
    let requests = app.ai.as_ref().unwrap().recorded_requests();
    assert!(requests[1].contains("Returning shoppers"));
}

/// Windows consoles report AltGr as Ctrl+Alt: `@`, `{` and `ł` on German or Polish layouts must still be typed, in
/// the editor and in the message box, while a real Ctrl+Alt+letter types nothing.
#[test]
fn altgr_characters_are_typed() {
    let env = Env::new();
    env.set_up();
    let mut app = env.app(Some(mock(vec![MockResponse { text: "Noted.".into(), ..Default::default() }])));
    let altgr = |app: &mut App, c: char| app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL | KeyModifiers::ALT));
    // The editor (Source mode).
    ch(&mut app, '3');
    let md = app.doc.as_ref().expect("a document is open").md_path.clone();
    for c in ['@', '{', '}', '\\', '|', 'ł', '€'] {
        altgr(&mut app, c);
    }
    altgr(&mut app, 'q');
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let text = env.read(&md);
    assert!(text.contains("@{}\\|ł€"), "AltGr characters were dropped in the editor:\n{text}");
    assert!(!text.contains("@{}\\|ł€q"), "Ctrl+Alt+q typed a q");
    // The message box.
    key(&mut app, KeyCode::Esc);
    ch(&mut app, '4');
    app.type_str("mail me");
    altgr(&mut app, '@');
    app.type_str("example.com ");
    altgr(&mut app, '[');
    altgr(&mut app, ']');
    key(&mut app, KeyCode::Enter);
    app.settle(Duration::from_secs(20));
    let requests = app.ai.as_ref().unwrap().recorded_requests();
    assert!(requests[0].contains("mail me@example.com []"), "AltGr characters were dropped in the message box: {}", requests[0]);
}

/// Windows delivers a character typed as an Alt code (and a pasted character that isn't on the keyboard layout, such
/// as – or “) as a key release with no press. Those are typed; the releases of ordinary keys are not.
#[test]
fn alt_code_characters_are_typed() {
    use crossterm::event::KeyEventKind::{Press, Release};
    let env = Env::new();
    env.set_up();
    let mut app = env.app(None);
    let ev = |app: &mut App, c: char, m: KeyModifiers, kind| app.handle_key(KeyEvent::new_with_kind(KeyCode::Char(c), m, kind));
    // Windows reports a release after every press.
    ev(&mut app, '3', KeyModifiers::NONE, Press);
    ev(&mut app, '3', KeyModifiers::NONE, Release);
    let md = app.doc.as_ref().expect("a document is open").md_path.clone();
    // "a" pressed and released, then "–" and "€" as Alt codes (release only).
    ev(&mut app, 'a', KeyModifiers::NONE, Press);
    ev(&mut app, 'a', KeyModifiers::NONE, Release);
    ev(&mut app, '–', KeyModifiers::NONE, Release);
    ev(&mut app, '€', KeyModifiers::NONE, Release);
    // Shift+2 on a French layout is "2"; with Shift let go first, its release reports "é": not typed.
    ev(&mut app, '2', KeyModifiers::SHIFT, Press);
    ev(&mut app, 'é', KeyModifiers::NONE, Release);
    // Rollover: b down, c down, b up, c up types "bc" once.
    ev(&mut app, 'b', KeyModifiers::NONE, Press);
    ev(&mut app, 'c', KeyModifiers::NONE, Press);
    ev(&mut app, 'b', KeyModifiers::NONE, Release);
    ev(&mut app, 'c', KeyModifiers::NONE, Release);
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let text = env.read(&md);
    assert!(text.contains("a–€2bc"), "expected a–€2bc in:\n{text}");
    assert!(!text.contains('é'), "a release was typed:\n{text}");
}

#[test]
fn web_toggle() {
    let env = Env::new();
    env.set_up();
    let mut app = env.app(Some(mock(vec![MockResponse { text: "Hello.".into(), ..Default::default() }])));
    assert!(app.web_access());
    assert!(screen(&mut app).contains("Web: on"));
    ch(&mut app, 'w');
    assert!(!app.web_access());
    assert!(!planner_core::settings::load_ai_settings().web_access, "web access off wasn't saved");
    snap!("web_off", &mut app);
    ch(&mut app, '4');
    app.type_str("Is the spec complete?");
    key(&mut app, KeyCode::Enter);
    app.settle(Duration::from_secs(20));
    let requests = app.ai.as_ref().unwrap().recorded_requests();
    assert_eq!(requests.len(), 1);
    assert!(!requests[0].contains("\"plugins\""), "web off, but the request has the web plugin");
    snap!("web_off_after_chat", &mut app);
    ch(&mut app, 'x');
    key(&mut app, KeyCode::Esc);
    ch(&mut app, 'w');
    assert!(app.web_access());
    assert!(screen(&mut app).contains("Web: on"));
}

#[test]
fn help_and_settings_screens() {
    let env = Env::new();
    env.set_up();
    let mut app = env.app(None);
    ch(&mut app, '?');
    let s = screen(&mut app);
    assert!(s.contains("P L A N N E R"), "no banner in help");
    key(&mut app, KeyCode::Esc);
    ch(&mut app, ',');
    assert!(matches!(app.modal, Some(Modal::Settings(_))));
    snap!("settings", &mut app);
    // Key entry shows only the last 4 characters.
    key(&mut app, KeyCode::Enter);
    app.type_str("sk-or-v1-secret1234");
    let s = screen(&mut app);
    assert!(s.contains("1234") && !s.contains("secret"), "the key is shown:\n{s}");
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(app.modal.is_none());
}
