// SPDX-License-Identifier: Apache-2.0
//! The interactive app's state machine. It holds no terminal: key events go in through [`App::handle_key`],
//! assistant events through [`App::tick`], and [`crate::ui::draw`] renders it into any ratatui backend. Things only
//! a real terminal can do (run `$EDITOR`, open a browser, quit) come out as [`Effect`]s, so tests drive the whole
//! app with a `TestBackend`.

use crate::editor::Editor;
use crate::markdown::{self, PreviewLine};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use planner_core::ai::provider::{AiErrorInfo, KeyInfo, Provider};
use planner_core::ai::staging::{FileDecision, Review};
use planner_core::ai::tools::AskQuestion;
use planner_core::ai::{ChannelListener, OpenRouterModel};
use planner_core::settings::{self, KeySource, KeyStatus};
use planner_core::{Assistant, AssistantEvent, FolderNode, ItemFilter, ItemSummary, ItemType, ModelHeader, PlannerRepo, SpecFile};
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Folders,
    Items,
    Editor,
    Assistant,
}

impl Pane {
    const ORDER: [Pane; 4] = [Pane::Folders, Pane::Items, Pane::Editor, Pane::Assistant];
    fn index(self) -> usize {
        Pane::ORDER.iter().position(|p| *p == self).unwrap()
    }
    pub fn next(self) -> Pane {
        Pane::ORDER[(self.index() + 1) % 4]
    }
    pub fn prev(self) -> Pane {
        Pane::ORDER[(self.index() + 3) % 4]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Source,
    Split,
    Preview,
}

impl ViewMode {
    pub fn next(self) -> ViewMode {
        match self {
            ViewMode::Source => ViewMode::Split,
            ViewMode::Split => ViewMode::Preview,
            ViewMode::Preview => ViewMode::Source,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Source => "Source",
            ViewMode::Split => "Split",
            ViewMode::Preview => "Preview",
        }
    }
}

/// A row of the folders pane.
#[derive(Debug, Clone)]
pub enum FolderEntry {
    AllItems,
    Spec(SpecFile),
    Folder(FolderNode),
}

/// What the app asks its host (the terminal runner) to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Quit,
    /// Suspend the TUI, run `$VISUAL` / `$EDITOR` on this file, then call [`App::reload_doc`].
    ExternalEdit(PathBuf),
    /// Open a file (the preview page, an image) with the system's default application.
    Open(PathBuf),
}

/// The open document: an item's README.md or a spec.md.
pub struct Doc {
    pub md_path: String,
    pub editor: Editor,
    pub saved: String,
    pub is_spec: bool,
    pub summary: Option<ItemSummary>,
    pub attachments: usize,
    preview: Option<(String, u16, Vec<PreviewLine>)>,
}

impl Doc {
    pub fn dirty(&self) -> bool {
        self.editor.text() != self.saved
    }

    /// The preview lines for the current text at `width` (cached).
    pub fn preview(&mut self, width: u16) -> &[PreviewLine] {
        let text = self.editor.plain_text();
        let fresh = matches!(&self.preview, Some((t, w, _)) if *t == text && *w == width);
        if !fresh {
            let lines = markdown::render(&text, width);
            self.preview = Some((text, width, lines));
        }
        &self.preview.as_ref().unwrap().2
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Purpose {
    NewItem(ItemType, Option<String>),
    Attach,
    Find,
    ReplaceFind,
    ReplaceWith(String),
    ApiKey,
    Weight { input: bool },
    ExpandInstruction,
}

/// A one-line text prompt.
#[derive(Debug, Clone)]
pub struct Input {
    pub purpose: Purpose,
    pub title: String,
    pub label: String,
    pub value: String,
    pub secret: bool,
}

impl Input {
    pub fn new(purpose: Purpose, title: impl Into<String>, label: impl Into<String>) -> Input {
        Input { purpose, title: title.into(), label: label.into(), value: String::new(), secret: false }
    }

    /// What the field shows: secrets show only their last four characters.
    pub fn display(&self) -> String {
        if !self.secret {
            return self.value.clone();
        }
        let n = self.value.chars().count();
        let tail: String = self.value.chars().skip(n.saturating_sub(4)).collect();
        format!("{}{}", "•".repeat(n.saturating_sub(4)), tail)
    }

    /// Edits the value; returns false for keys it doesn't handle.
    fn edit(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => self.value.push(c),
            KeyCode::Char('u') => self.value.clear(),
            KeyCode::Backspace => {
                self.value.pop();
            }
            _ => return false,
        }
        true
    }
}

/// `ask_user` questions from the assistant, answered one at a time.
#[derive(Debug, Clone)]
pub struct Questions {
    pub request_id: u64,
    pub questions: Vec<AskQuestion>,
    pub index: usize,
    /// The highlighted option; `options.len()` is "Other".
    pub choice: usize,
    pub other: String,
    pub answers: Vec<String>,
}

/// The review of proposed changes, with a decision per hunk (None: undecided, rejected when applied).
#[derive(Debug, Clone)]
pub struct ReviewView {
    pub review: Review,
    pub file: usize,
    pub hunk: usize,
    pub decisions: Vec<Vec<Option<bool>>>,
}

impl ReviewView {
    pub fn new(review: Review) -> ReviewView {
        let decisions = review.files.iter().map(|f| vec![None; f.hunks.len().max(1)]).collect();
        ReviewView { review, file: 0, hunk: 0, decisions }
    }

    fn all_decided(&self) -> bool {
        self.decisions.iter().all(|f| f.iter().all(Option::is_some))
    }

    fn advance(&mut self) {
        // The next undecided hunk, else stay.
        let total: Vec<(usize, usize)> = self.decisions.iter().enumerate().flat_map(|(f, d)| (0..d.len()).map(move |h| (f, h))).collect();
        let pos = total.iter().position(|&(f, h)| f == self.file && h == self.hunk).unwrap_or(0);
        for &(f, h) in total.iter().skip(pos + 1).chain(total.iter().take(pos)) {
            if self.decisions[f][h].is_none() {
                self.file = f;
                self.hunk = h;
                return;
            }
        }
    }

    fn step(&mut self, forward: bool) {
        let total: Vec<(usize, usize)> = self.decisions.iter().enumerate().flat_map(|(f, d)| (0..d.len()).map(move |h| (f, h))).collect();
        let pos = total.iter().position(|&(f, h)| f == self.file && h == self.hunk).unwrap_or(0);
        let next = if forward { (pos + 1).min(total.len() - 1) } else { pos.saturating_sub(1) };
        (self.file, self.hunk) = total[next];
    }

    pub fn file_decisions(&self) -> Vec<FileDecision> {
        self.review
            .files
            .iter()
            .zip(&self.decisions)
            .map(|(f, d)| {
                let accepted = if f.hunks.is_empty() {
                    if d[0] == Some(true) { vec![0] } else { vec![] }
                } else {
                    f.hunks.iter().zip(d).filter(|(_, d)| **d == Some(true)).map(|(h, _)| h.index).collect()
                };
                FileDecision { path: f.path.clone(), accepted_hunks: accepted }
            })
            .collect()
    }
}

/// The searchable model list in Settings.
#[derive(Debug, Clone, Default)]
pub struct ModelPicker {
    pub all: Vec<OpenRouterModel>,
    pub query: String,
    pub sel: usize,
    pub loading: bool,
    pub error: Option<String>,
}

impl ModelPicker {
    /// "auto" first, then the models matching the query.
    pub fn visible(&self) -> Vec<(String, String)> {
        let q = self.query.to_ascii_lowercase();
        let mut v = vec![("auto".to_string(), "Auto: the cheaper of the newest Claude Sonnet and GPT Sol".to_string())];
        for m in &self.all {
            if q.is_empty() || m.id.to_ascii_lowercase().contains(&q) || m.name.to_ascii_lowercase().contains(&q) {
                let price = if m.prompt_price > 0.0 || m.completion_price > 0.0 {
                    format!("${:.2} in · ${:.2} out / M", m.prompt_price * 1e6, m.completion_price * 1e6)
                } else {
                    String::from("free or unknown price")
                };
                v.push((m.id.clone(), format!("{} · {price}", m.name)));
            }
        }
        v
    }
}

pub const SETTINGS_ROWS: usize = 8;

/// The settings screen (`,`).
pub struct SettingsView {
    pub row: usize,
    pub input: Option<Input>,
    pub message: String,
    pub models: Option<ModelPicker>,
    test_rx: Option<mpsc::Receiver<Result<KeyInfo, AiErrorInfo>>>,
    models_rx: Option<mpsc::Receiver<Result<Vec<OpenRouterModel>, AiErrorInfo>>>,
}

pub enum Modal {
    /// After `n`: waiting for `f`, `b` or `t`.
    NewType(Option<String>),
    Input(Input),
    Help,
    AutoRule,
    Questions(Questions),
    Review(ReviewView),
    Settings(SettingsView),
}

/// Options for [`App::new`].
#[derive(Default)]
pub struct AppOptions {
    /// The image protocol picker, when the terminal supports Kitty, iTerm2 or Sixel graphics.
    pub picker: Option<Picker>,
    /// An explicit AI provider (tests); otherwise the environment decides (OpenRouter, or the mock script).
    pub provider: Option<Provider>,
    /// Watch the repo for outside changes.
    pub watch: bool,
}

pub struct App {
    pub repo: Arc<PlannerRepo>,
    pub root: String,
    pub name: String,
    pub folders: Vec<FolderEntry>,
    pub folder_sel: usize,
    pub items: Vec<ItemSummary>,
    pub item_sel: usize,
    pub marked: BTreeSet<String>,
    pub filter: ItemFilter,
    pub pane: Pane,
    pub mode: ViewMode,
    pub doc: Option<Doc>,
    pub preview_scroll: usize,
    pub split: f64,
    pub ai: Option<Arc<Assistant>>,
    ai_rx: Option<UnboundedReceiver<AssistantEvent>>,
    pub ai_unavailable: Option<String>,
    pub ai_running: bool,
    pub ai_input: String,
    pub ai_scroll: usize,
    pub header: Option<ModelHeader>,
    pub cost: f64,
    pub key: KeyStatus,
    pub mock: bool,
    pub modal: Option<Modal>,
    pending_questions: Option<Questions>,
    pending_review: Option<Review>,
    pub status: String,
    pub needs_setup: bool,
    pub legacy: bool,
    pub effects: Vec<Effect>,
    pub picker: Option<Picker>,
    pub images: HashMap<PathBuf, Option<StatefulProtocol>>,
    watch_rx: Option<mpsc::Receiver<Vec<String>>>,
    _watcher: Option<Arc<planner_core::watch::RepoWatcher>>,
    /// Character keys that are down, with when each was last pressed or repeated (Windows reports releases).
    held: Vec<(char, Instant)>,
}

/// Windows consoles report AltGr as Ctrl+Alt, so on many layouts `@ { } [ ] \ | € ł ś` arrive as `Ctrl+Alt+<char>`
/// and every Ctrl filter dropped them. A real Ctrl+Alt+letter or digit arrives as that plain ASCII key (crossterm maps
/// the control code back), so Ctrl+Alt with any other character is text: the modifiers are removed. The app has no
/// Ctrl+Alt or Alt shortcuts that this could hide.
pub fn altgr_as_text(key: KeyEvent) -> KeyEvent {
    let ctrl_alt = KeyModifiers::CONTROL | KeyModifiers::ALT;
    match key.code {
        KeyCode::Char(c) if key.modifiers.contains(ctrl_alt) && !c.is_ascii_alphanumeric() && !c.is_control() => {
            KeyEvent { modifiers: key.modifiers - ctrl_alt, ..key }
        }
        _ => key,
    }
}

fn ctrl(key: &KeyEvent, c: char) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(c)
}

impl App {
    pub fn new(root: &str, options: AppOptions) -> Result<App, String> {
        let repo = PlannerRepo::open(root.to_string()).map_err(|e| e.to_string())?;
        let root = repo.root();
        let name = Path::new(&root).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| root.clone());
        let mock = options.provider.as_ref().is_some_and(Provider::is_mock) || std::env::var("PLANNER_EXPLORER_AI_MOCK").is_ok_and(|v| !v.is_empty());
        let (ai, ai_rx, ai_unavailable) = match options.provider {
            Some(p) => {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                match Assistant::with_provider(&root, p, Arc::new(ChannelListener(tx))) {
                    Ok(a) => (Some(a), Some(rx), None),
                    Err(e) => (None, None, Some(e.to_string())),
                }
            }
            None => match Assistant::with_channel(&root) {
                Ok((a, rx)) => (Some(a), Some(rx), None),
                Err(e) => (None, None, Some(e.to_string())),
            },
        };
        let prefs = settings::load_repo_prefs(root.clone());
        let (watch_rx, watcher) = if options.watch {
            let (tx, rx) = mpsc::channel();
            match planner_core::watch::RepoWatcher::start_with(Path::new(&root), move |paths| {
                let _ = tx.send(paths);
            }) {
                Ok(w) => (Some(rx), Some(w)),
                Err(_) => (None, None),
            }
        } else {
            (None, None)
        };
        let mut app = App {
            repo,
            name,
            folders: Vec::new(),
            folder_sel: 0,
            items: Vec::new(),
            item_sel: 0,
            marked: BTreeSet::new(),
            filter: settings::repo_filter(root.clone()),
            pane: Pane::Items,
            mode: ViewMode::Source,
            doc: None,
            preview_scroll: 0,
            split: if prefs.split_fraction > 0.1 && prefs.split_fraction < 0.9 { prefs.split_fraction } else { 0.5 },
            ai,
            ai_rx,
            ai_unavailable,
            ai_running: false,
            ai_input: String::new(),
            ai_scroll: 0,
            header: None,
            cost: 0.0,
            key: settings::api_key_status(),
            mock,
            modal: None,
            pending_questions: None,
            pending_review: None,
            status: String::new(),
            needs_setup: false,
            legacy: false,
            effects: Vec::new(),
            held: Vec::new(),
            picker: options.picker,
            images: HashMap::new(),
            watch_rx,
            _watcher: watcher,
            root,
        };
        app.rescan();
        app.refresh_items();
        app.load_selected();
        if app.doc.is_none() {
            if let Some(i) = app.folders.iter().position(|f| matches!(f, FolderEntry::Spec(_))) {
                app.folder_sel = i;
                app.refresh_items();
                app.load_selected();
            }
        }
        app.status = "Tab/Shift+Tab: panes · n: new · a: approve · h: filter · ?: help · q: quit".into();
        Ok(app)
    }

    // ----- data -----

    /// Re-reads the folder tree and the banners.
    pub fn rescan(&mut self) {
        let keep = self.folders.get(self.folder_sel).map(entry_key);
        let scan = self.repo.scan();
        let mut v = vec![FolderEntry::AllItems];
        v.extend(scan.specs.into_iter().map(FolderEntry::Spec));
        v.extend(scan.folders.into_iter().map(FolderEntry::Folder));
        self.folders = v;
        self.folder_sel = keep.and_then(|k| self.folders.iter().position(|f| entry_key(f) == k)).unwrap_or(0);
        self.needs_setup = self.repo.needs_setup();
        self.legacy = self.repo.uses_legacy_plans();
    }

    /// Re-reads the items of the selected folder, keeping the selected item when it is still listed.
    pub fn refresh_items(&mut self) {
        let keep = self.items.get(self.item_sel).map(|i| i.md_path.clone()).or_else(|| self.doc.as_ref().map(|d| d.md_path.clone()));
        self.items = match self.folders.get(self.folder_sel) {
            Some(FolderEntry::AllItems) => self.repo.all_items(self.filter),
            Some(FolderEntry::Folder(f)) if f.is_planner => self.repo.items(f.rel_path.clone(), self.filter).unwrap_or_default(),
            _ => Vec::new(),
        };
        self.item_sel = keep.and_then(|k| self.items.iter().position(|i| i.md_path == k)).unwrap_or(0).min(self.items.len().saturating_sub(1));
        let paths: BTreeSet<String> = self.items.iter().map(|i| i.md_path.clone()).collect();
        self.marked.retain(|m| paths.contains(m));
    }

    /// Opens the selected item, or the selected spec.
    pub fn load_selected(&mut self) {
        let target = match self.folders.get(self.folder_sel) {
            Some(FolderEntry::Spec(s)) => Some(s.md_path.clone()),
            _ => self.items.get(self.item_sel).map(|i| i.md_path.clone()),
        };
        match target {
            Some(p) if self.doc.as_ref().map(|d| &d.md_path) != Some(&p) => self.open_doc(&p),
            Some(_) => {}
            None => {
                self.save_doc_quiet();
                self.doc = None;
                if let Some(a) = &self.ai {
                    a.set_context(None);
                }
            }
        }
    }

    pub fn open_doc(&mut self, md_path: &str) {
        self.save_doc_quiet();
        match self.repo.read_text(md_path.to_string()) {
            Ok(text) => {
                let is_spec = self.repo.is_spec_file(md_path.to_string());
                let summary = if is_spec { None } else { self.repo.item(md_path.to_string()).ok() };
                let attachments = self.repo.reconcile_attachments(md_path.to_string()).map(|l| l.len()).unwrap_or(0);
                // Reconciling may have rewritten the front matter.
                let text = self.repo.read_text(md_path.to_string()).unwrap_or(text);
                self.doc = Some(Doc { md_path: md_path.to_string(), editor: Editor::new(&text), saved: text, is_spec, summary, attachments, preview: None });
                self.preview_scroll = 0;
                if let Some(a) = &self.ai {
                    a.set_context(Some(md_path.to_string()));
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    /// Reloads the open document from disk (after `$EDITOR`, an approval or an accepted review).
    pub fn reload_doc(&mut self) {
        if let Some(d) = &self.doc {
            let p = d.md_path.clone();
            let (r, c) = d.editor.ta.cursor();
            self.doc = None;
            self.open_doc(&p);
            if let Some(d) = self.doc.as_mut() {
                d.editor.ta.move_cursor(tui_textarea::CursorMove::Jump(r as u16, c as u16));
            }
        }
    }

    pub fn save_doc(&mut self) -> bool {
        let Some(d) = self.doc.as_mut() else { return false };
        if !d.dirty() {
            return true;
        }
        let text = d.editor.text();
        match self.repo.write_text(d.md_path.clone(), text.clone()) {
            Ok(()) => {
                d.saved = text;
                d.summary = if d.is_spec { None } else { self.repo.item(d.md_path.clone()).ok() };
                self.status = format!("Saved {}", d.md_path);
                let keep = self.item_sel;
                self.refresh_items();
                self.item_sel = keep.min(self.items.len().saturating_sub(1));
                true
            }
            Err(e) => {
                self.status = format!("Couldn't save: {e}");
                false
            }
        }
    }

    fn save_doc_quiet(&mut self) {
        if self.doc.as_ref().is_some_and(Doc::dirty) {
            let status = self.status.clone();
            self.save_doc();
            if !self.status.starts_with("Couldn't") {
                self.status = status;
            }
        }
    }

    /// The sidebar selection for rule 4.1: the open item when the item list or editor has focus, else the folder.
    pub fn selection(&self) -> Option<String> {
        if matches!(self.pane, Pane::Items | Pane::Editor) {
            if let Some(d) = &self.doc {
                return Some(d.md_path.clone());
            }
        }
        match self.folders.get(self.folder_sel) {
            Some(FolderEntry::Spec(s)) => Some(s.md_path.clone()),
            Some(FolderEntry::Folder(f)) => Some(f.rel_path.clone()),
            _ => None,
        }
    }

    fn current_item(&self) -> Option<ItemSummary> {
        if let Some(d) = &self.doc {
            if d.is_spec {
                return None;
            }
            return self.items.iter().find(|i| i.md_path == d.md_path).cloned().or_else(|| d.summary.clone());
        }
        None
    }

    /// Selects `md_path` in the folders and item lists (used after creating an item).
    pub fn reveal(&mut self, item: &ItemSummary) {
        self.rescan();
        if let Some(i) = self.folders.iter().position(|f| matches!(f, FolderEntry::Folder(n) if n.rel_path == item.folder)) {
            self.folder_sel = i;
        }
        self.items.clear();
        self.refresh_items();
        if let Some(i) = self.items.iter().position(|x| x.md_path == item.md_path) {
            self.item_sel = i;
        }
        self.open_doc(&item.md_path);
    }

    // ----- assistant -----

    /// Drains assistant events, settings results and file changes. Call it from the UI loop.
    pub fn tick(&mut self) {
        let mut events = Vec::new();
        if let Some(rx) = self.ai_rx.as_mut() {
            while let Ok(e) = rx.try_recv() {
                events.push(e);
            }
        }
        for e in events {
            self.on_event(e);
        }
        if self.modal.is_none() {
            if let Some(q) = self.pending_questions.take() {
                self.modal = Some(Modal::Questions(q));
            } else if let Some(r) = self.pending_review.take() {
                self.modal = Some(Modal::Review(ReviewView::new(r)));
            }
        }
        if let Some(Modal::Settings(s)) = self.modal.as_mut() {
            if let Some(Ok(r)) = s.test_rx.as_ref().map(|rx| rx.try_recv()) {
                s.test_rx = None;
                s.message = match r {
                    Ok(k) => {
                        let left = k.limit_remaining.map(|l| format!("${l:.2} left")).unwrap_or_else(|| "no credit limit".into());
                        format!("Key works: “{}”, {left}, ${:.2} used.", if k.label.is_empty() { "unnamed" } else { &k.label }, k.usage)
                    }
                    Err(e) => format!("Test failed: {}", e.message),
                };
            }
            if let Some(Ok(r)) = s.models_rx.as_ref().map(|rx| rx.try_recv()) {
                s.models_rx = None;
                if let Some(m) = s.models.as_mut() {
                    m.loading = false;
                    match r {
                        Ok(list) => m.all = list,
                        Err(e) => m.error = Some(e.message),
                    }
                }
            }
        }
        let mut changed = false;
        if let Some(rx) = &self.watch_rx {
            while rx.try_recv().is_ok() {
                changed = true;
            }
        }
        if changed {
            self.rescan();
            self.refresh_items();
            if let Some(d) = &self.doc {
                if !d.dirty() && self.repo.read_text(d.md_path.clone()).is_ok_and(|t| t != d.saved) {
                    self.reload_doc();
                }
            }
        }
    }

    fn on_event(&mut self, e: AssistantEvent) {
        self.ai_scroll = 0;
        match e {
            AssistantEvent::Started { .. } => self.ai_running = true,
            AssistantEvent::ModelSelected { header } => self.header = Some(header),
            AssistantEvent::ModelCleared { .. } => self.header = None,
            AssistantEvent::Questions { request_id, questions } => {
                self.pending_questions = Some(Questions { request_id, questions, index: 0, choice: 0, other: String::new(), answers: Vec::new() });
            }
            AssistantEvent::Cost { total_usd } => self.cost = total_usd,
            AssistantEvent::ReviewReady { review } => self.pending_review = Some(review),
            AssistantEvent::Error { error } => {
                self.status = if error.retryable { format!("{} (Ctrl+R in the assistant pane retries)", error.message) } else { error.message };
            }
            AssistantEvent::Finished { stopped } => {
                self.ai_running = false;
                if stopped {
                    self.status = "Stopped the assistant.".into();
                }
            }
            AssistantEvent::Notice { .. } | AssistantEvent::TextDelta { .. } | AssistantEvent::ToolActivity { .. } => {}
        }
    }

    /// Waits until the assistant finishes or asks something (tests and scripted runs).
    pub fn settle(&mut self, timeout: Duration) {
        let start = Instant::now();
        while start.elapsed() < timeout {
            self.tick();
            let waiting = matches!(self.modal, Some(Modal::Questions(_)));
            if !self.ai_running || waiting {
                self.tick();
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn has_key(&self) -> bool {
        self.mock || self.key.present
    }

    pub fn web_access(&self) -> bool {
        self.ai.as_ref().map(|a| a.web_access()).unwrap_or_else(|| settings::load_ai_settings().web_access)
    }

    /// The model part of the assistant header.
    pub fn model_label(&self) -> String {
        if let Some(h) = &self.header {
            return h.label.clone();
        }
        let s = settings::load_ai_settings();
        if s.is_auto() {
            "Auto (picked when a conversation starts)".into()
        } else {
            s.model.trim().to_string()
        }
    }

    fn start_ai(&mut self, what: &str) {
        let Some(ai) = self.ai.clone() else {
            self.status = format!("The assistant isn't available: {}", self.ai_unavailable.clone().unwrap_or_default());
            return;
        };
        if self.ai_running {
            self.status = "The assistant is still working. Ctrl+C stops it.".into();
            return;
        }
        if !self.has_key() {
            self.status = "Add an OpenRouter API key first: press , for Settings.".into();
            self.pane = Pane::Assistant;
            return;
        }
        self.save_doc_quiet();
        ai.set_context(self.doc.as_ref().map(|d| d.md_path.clone()));
        self.ai_running = true;
        match what {
            "complete" => {
                if self.doc.is_none() {
                    self.ai_running = false;
                    self.status = "Select an item or a spec to complete with AI.".into();
                    return;
                }
                ai.complete_with_ai();
                self.status = "Complete with AI…".into();
            }
            "expand" => {
                if self.doc.is_none() {
                    self.ai_running = false;
                    self.status = "Select an item or a spec to expand.".into();
                    return;
                }
                ai.expand_spec();
                self.status = "Expand Spec…".into();
            }
            "progress" => {
                ai.check_progress();
                self.status = "Check Progress…".into();
            }
            "folder" => match self.folders.get(self.folder_sel) {
                Some(FolderEntry::Folder(f)) if f.is_planner => {
                    ai.check_folder(f.rel_path.clone());
                    self.status = format!("Check Folder {}…", f.rel_path);
                }
                _ => {
                    self.ai_running = false;
                    self.status = "Select a planner folder to check.".into();
                }
            },
            "retry" => ai.retry(),
            _ => {
                let text = std::mem::take(&mut self.ai_input);
                if text.trim().is_empty() {
                    self.ai_running = false;
                    return;
                }
                ai.send(text);
            }
        }
    }

    fn toggle_web(&mut self) {
        let on = !self.web_access();
        match &self.ai {
            Some(a) => a.set_web_access(on),
            None => {
                let mut s = settings::load_ai_settings();
                s.web_access = on;
                let _ = settings::save_ai_settings(s);
            }
        }
        self.status = format!("Web access {}", if on { "on: requests include OpenRouter's web search" } else { "off" });
    }

    // ----- actions -----

    fn toggle_approve(&mut self) {
        let targets: Vec<ItemSummary> = if !self.marked.is_empty() {
            self.items.iter().filter(|i| self.marked.contains(&i.md_path)).cloned().collect()
        } else if self.pane == Pane::Items && !self.items.is_empty() {
            vec![self.items[self.item_sel].clone()]
        } else {
            self.current_item().into_iter().collect()
        };
        if targets.is_empty() {
            self.status = "Select an item to approve. Specs aren't approved.".into();
            return;
        }
        self.save_doc_quiet();
        let revoke = targets.iter().all(|i| i.approved == Some(true));
        let paths: Vec<String> = targets.iter().map(|i| i.md_path.clone()).collect();
        let r = if revoke { self.repo.revoke(paths) } else { self.repo.approve(paths) };
        match r {
            Ok(done) => {
                let ids: Vec<String> = done.iter().map(|i| i.id.clone().unwrap_or(i.title.clone())).collect();
                self.status = if revoke { format!("Revoked approval: {}", ids.join(", ")) } else { format!("Approved for implementation: {}", ids.join(", ")) };
                self.marked.clear();
            }
            Err(e) => self.status = e.to_string(),
        }
        self.refresh_items();
        self.reload_doc();
    }

    fn verify(&mut self) {
        let Some(item) = self.current_item().or_else(|| self.items.get(self.item_sel).cloned()) else {
            self.status = "Select a bug to verify.".into();
            return;
        };
        if item.item_type != Some(ItemType::Bug) {
            self.status = "Verify is for bugs: it marks a fixed bug as verified. Features and tasks are done when their checklists are.".into();
            return;
        }
        self.save_doc_quiet();
        let status = if item.status.as_deref() == Some("verified") { "fixed" } else { "verified" };
        match self.repo.set_status(item.md_path.clone(), status.into()) {
            Ok(i) => self.status = format!("{} is now {status}", i.id.unwrap_or(i.title)),
            Err(e) => self.status = e.to_string(),
        }
        self.refresh_items();
        self.reload_doc();
    }

    fn cycle_filter(&mut self) {
        self.filter = self.filter.next();
        let _ = settings::set_repo_filter(self.root.clone(), self.filter);
        self.refresh_items();
        self.load_selected();
        self.status = format!(
            "Showing {} items",
            match self.filter {
                ItemFilter::All => "all",
                ItemFilter::Open => "open",
                ItemFilter::Done => "done",
            }
        );
    }

    fn create_item(&mut self, t: ItemType, title: &str, selection: Option<String>) {
        self.save_doc_quiet();
        match self.repo.create_item_for(t, title.to_string(), selection) {
            Ok(r) => {
                let id = r.item.id.clone().unwrap_or_default();
                self.reveal(&r.item);
                self.pane = Pane::Items;
                self.status = format!("Created {id} in {}", r.item.folder);
                if let Some(n) = r.notice {
                    self.status = format!("{n} {}", self.status);
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn attach(&mut self, path: &str) {
        let Some(md) = self.doc.as_ref().map(|d| d.md_path.clone()) else {
            self.status = "Open an item or a spec first.".into();
            return;
        };
        let path = expand_home(path.trim());
        if !Path::new(&path).is_file() {
            self.status = format!("{path} isn't a file.");
            return;
        }
        self.save_doc_quiet();
        match self.repo.add_attachment(md, path) {
            Ok(added) => {
                self.reload_doc();
                if let Some(d) = self.doc.as_mut() {
                    d.editor.insert_line_below(&added.markdown);
                }
                self.save_doc_quiet();
                if let Some(d) = self.doc.as_mut() {
                    d.attachments = self.repo.list_attachments(d.md_path.clone()).map(|l| l.len()).unwrap_or(d.attachments);
                }
                self.status = format!("Attached {} ({}, {} bytes) and linked it", added.link, added.info.kind.as_str(), added.info.size);
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn open_external(&mut self) {
        let Some(d) = self.doc.as_ref() else {
            self.status = "Open an item or a spec first.".into();
            return;
        };
        let abs = PathBuf::from(self.repo.absolute(d.md_path.clone()).unwrap_or_default());
        let dir = abs.parent().map(Path::to_path_buf).unwrap_or_default();
        if self.mode != ViewMode::Preview {
            if let Some(img) = markdown::image_on_line(&d.editor.cursor_line()) {
                let p = dir.join(&img);
                if p.is_file() {
                    self.status = format!("Opening {img}");
                    self.effects.push(Effect::Open(p));
                    return;
                }
            }
        }
        let title = d.summary.as_ref().and_then(|s| s.id.clone()).unwrap_or_else(|| d.md_path.clone());
        match crate::browser::write_preview(&d.editor.plain_text(), &title, &dir) {
            Ok(page) => {
                self.status = "Opened the preview in your browser".into();
                self.effects.push(Effect::Open(page));
            }
            Err(e) => self.status = format!("Couldn't write the preview: {e}"),
        }
    }

    fn set_up(&mut self) {
        match self.repo.set_up() {
            Ok(r) => {
                let mut made = Vec::new();
                if r.spec.is_some() {
                    made.push("spec.md".to_string());
                }
                if !r.folders.is_empty() {
                    made.push(".plans/ with features/, bugs/ and tasks/".to_string());
                }
                self.status = if made.is_empty() { "Already set up.".into() } else { format!("Set Up created {}", made.join(" and ")) };
                self.rescan();
                self.refresh_items();
                self.load_selected();
                if self.doc.is_none() {
                    if let Some(i) = self.folders.iter().position(|f| matches!(f, FolderEntry::Spec(_))) {
                        self.folder_sel = i;
                        self.refresh_items();
                        self.load_selected();
                    }
                }
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn move_plans(&mut self) {
        self.save_doc_quiet();
        match self.repo.migrate_plans_folder(None) {
            Ok(f) => {
                self.status = format!("Moved plans/ to {}. Commit the rename.", f.rel_path);
                self.doc = None;
                self.rescan();
                self.refresh_items();
                self.load_selected();
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn open_settings(&mut self) {
        self.key = settings::api_key_status();
        self.modal = Some(Modal::Settings(SettingsView { row: 0, input: None, message: String::new(), models: None, test_rx: None, models_rx: None }));
    }

    fn quit(&mut self) {
        self.save_doc_quiet();
        if let Some(a) = &self.ai {
            a.stop();
        }
        self.effects.push(Effect::Quit);
    }

    // ----- keys -----

    pub fn handle_key(&mut self, key: KeyEvent) {
        if !self.track_held(&key) {
            return;
        }
        let key = altgr_as_text(KeyEvent { kind: KeyEventKind::Press, ..key });
        if let Some(m) = self.modal.take() {
            self.modal = self.modal_key(m, key);
            if self.modal.is_none() {
                self.tick();
            }
            return;
        }
        if ctrl(&key, 'c') {
            if self.ai_running {
                if let Some(a) = &self.ai {
                    a.stop();
                }
                self.status = "Stopping the assistant…".into();
            } else {
                self.quit();
            }
            return;
        }
        if ctrl(&key, 's') {
            self.save_doc();
            return;
        }
        match self.pane {
            Pane::Editor if self.mode != ViewMode::Preview && self.doc.is_some() => self.editor_key(key),
            Pane::Assistant => self.assistant_key(key),
            _ => self.command_key(key),
        }
    }

    /// Whether `key` is input: presses and repeats are; releases are not, except a character typed as an Alt code.
    /// Windows delivers such a character as a release with no press, and Windows Terminal and the console type pasted
    /// characters that aren't on the keyboard layout (– € “ ” …) that way, so dropping every release lost them. A
    /// release is an Alt code when no character key is down. Held keys repeat while down, so one not pressed or
    /// repeated for a while has been released where we couldn't see it (in `$EDITOR`, say) and is forgotten.
    fn track_held(&mut self, key: &KeyEvent) -> bool {
        let now = Instant::now();
        self.held.retain(|(_, t)| now.duration_since(*t) < Duration::from_millis(1500));
        let KeyCode::Char(c) = key.code else { return key.kind != KeyEventKind::Release };
        if key.kind != KeyEventKind::Release {
            match self.held.iter_mut().find(|(h, _)| *h == c) {
                Some(h) => h.1 = now,
                None => self.held.push((c, now)),
            }
            return true;
        }
        // The release of a key that is down. Its character can differ from the press (Shift let go first), so with
        // no exact match any key that is down accounts for it.
        match self.held.iter().position(|(h, _)| *h == c) {
            Some(i) => {
                self.held.remove(i);
                false
            }
            None if !self.held.is_empty() => {
                self.held.remove(0);
                false
            }
            None => true,
        }
    }

    /// Types text, one key per character (tests).
    pub fn type_str(&mut self, s: &str) {
        for c in s.chars() {
            self.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
    }

    fn editor_key(&mut self, key: KeyEvent) {
        let Some(d) = self.doc.as_mut() else { return };
        match key.code {
            KeyCode::Esc => self.pane = Pane::Items,
            KeyCode::Tab => self.mode = self.mode.next(),
            KeyCode::BackTab => self.pane = Pane::Items,
            KeyCode::Enter if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => d.editor.newline(),
            KeyCode::Char('t') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !d.editor.toggle_task() {
                    self.status = "No checkbox on this line.".into();
                }
            }
            KeyCode::Char('z') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                d.editor.ta.undo();
            }
            KeyCode::Char('y') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                d.editor.ta.redo();
            }
            KeyCode::Char('f') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.modal = Some(Modal::Input(Input::new(Purpose::Find, "Find", "Find (regex):")));
            }
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !d.editor.ta.search_forward(false) {
                    self.status = "No match.".into();
                }
            }
            KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.modal = Some(Modal::Input(Input::new(Purpose::ReplaceFind, "Replace", "Find (text):")));
            }
            _ => {
                d.editor.ta.input(key);
            }
        }
    }

    fn assistant_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Tab => self.pane = self.pane.next(),
            KeyCode::BackTab => self.pane = self.pane.prev(),
            KeyCode::Esc => self.pane = Pane::Items,
            KeyCode::Enter => self.start_ai("chat"),
            KeyCode::PageUp => self.ai_scroll += 5,
            KeyCode::PageDown => self.ai_scroll = self.ai_scroll.saturating_sub(5),
            KeyCode::Up => self.ai_scroll += 1,
            KeyCode::Down => self.ai_scroll = self.ai_scroll.saturating_sub(1),
            KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => self.start_ai("retry"),
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(a) = &self.ai {
                    a.new_conversation();
                    self.header = None;
                    self.cost = 0.0;
                    self.ai_running = false;
                    self.status = "Started a new conversation.".into();
                }
            }
            KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => self.toggle_web(),
            KeyCode::Char('?') if self.ai_input.is_empty() => self.modal = Some(Modal::AutoRule),
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => self.ai_input.push(c),
            KeyCode::Backspace => {
                self.ai_input.pop();
            }
            _ => {}
        }
    }

    fn list_len(&self) -> usize {
        match self.pane {
            Pane::Folders => self.folders.len(),
            Pane::Items => self.items.len(),
            _ => 0,
        }
    }

    fn move_selection(&mut self, delta: isize) {
        match self.pane {
            Pane::Folders => {
                let n = self.list_len() as isize;
                if n == 0 {
                    return;
                }
                let new = (self.folder_sel as isize + delta).clamp(0, n - 1) as usize;
                if new != self.folder_sel {
                    self.folder_sel = new;
                    self.items.clear();
                    self.item_sel = 0;
                    self.refresh_items();
                    self.load_selected();
                }
            }
            Pane::Items => {
                let n = self.list_len() as isize;
                if n == 0 {
                    return;
                }
                let new = (self.item_sel as isize + delta).clamp(0, n - 1) as usize;
                if new != self.item_sel {
                    self.item_sel = new;
                    self.load_selected();
                }
            }
            Pane::Editor => {
                self.preview_scroll = (self.preview_scroll as isize + delta).max(0) as usize;
            }
            Pane::Assistant => {}
        }
    }

    fn command_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return;
        }
        match key.code {
            KeyCode::Tab => {
                if self.pane == Pane::Editor {
                    self.mode = self.mode.next();
                } else {
                    self.pane = self.pane.next();
                }
            }
            KeyCode::BackTab => self.pane = self.pane.prev(),
            KeyCode::Esc => self.marked.clear(),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::Home => self.move_selection(-100_000),
            KeyCode::End => self.move_selection(100_000),
            KeyCode::Enter => match self.pane {
                Pane::Folders => {
                    if matches!(self.folders.get(self.folder_sel), Some(FolderEntry::Spec(_))) {
                        self.pane = Pane::Editor;
                    } else {
                        self.pane = Pane::Items;
                    }
                }
                Pane::Items if self.doc.is_some() => self.pane = Pane::Editor,
                _ => {}
            },
            KeyCode::Char(' ') if self.pane == Pane::Items => {
                if let Some(i) = self.items.get(self.item_sel) {
                    if !self.marked.remove(&i.md_path) {
                        self.marked.insert(i.md_path.clone());
                    }
                    self.move_selection(1);
                }
            }
            KeyCode::Char('1') => self.pane = Pane::Folders,
            KeyCode::Char('2') => self.pane = Pane::Items,
            KeyCode::Char('3') => self.pane = Pane::Editor,
            KeyCode::Char('4') => self.pane = Pane::Assistant,
            KeyCode::Char('n') => {
                self.modal = Some(Modal::NewType(self.selection()));
                self.status = "New: f feature · b bug · t task · Esc cancel".into();
            }
            KeyCode::Char('a') => self.toggle_approve(),
            KeyCode::Char('v') => self.verify(),
            KeyCode::Char('h') => self.cycle_filter(),
            KeyCode::Char('e') => {
                if let Some(d) = &self.doc {
                    let p = d.md_path.clone();
                    self.save_doc_quiet();
                    if let Ok(abs) = self.repo.absolute(p) {
                        self.effects.push(Effect::ExternalEdit(PathBuf::from(abs)));
                    }
                } else {
                    self.status = "Open an item or a spec first.".into();
                }
            }
            KeyCode::Char('c') => self.start_ai("complete"),
            KeyCode::Char('x') => self.start_ai("expand"),
            KeyCode::Char('p') => self.start_ai("progress"),
            KeyCode::Char('P') => self.start_ai("folder"),
            KeyCode::Char('w') => self.toggle_web(),
            KeyCode::Char('o') => self.open_external(),
            KeyCode::Char('i') => {
                if self.doc.is_some() {
                    self.modal = Some(Modal::Input(Input::new(Purpose::Attach, "Attach a file", "Path of the file to attach:")));
                } else {
                    self.status = "Open an item or a spec first.".into();
                }
            }
            KeyCode::Char('R') => match self.ai.as_ref().and_then(|a| a.current_review()) {
                Some(r) => self.modal = Some(Modal::Review(ReviewView::new(r))),
                None => self.status = "No changes are waiting for review.".into(),
            },
            KeyCode::Char('r') => {
                self.rescan();
                self.refresh_items();
                self.status = "Refreshed.".into();
            }
            KeyCode::Char(',') => self.open_settings(),
            KeyCode::Char('?') => self.modal = Some(Modal::Help),
            KeyCode::Char('q') => self.quit(),
            KeyCode::Char('S') if self.needs_setup => self.set_up(),
            KeyCode::Char('M') if self.legacy => self.move_plans(),
            KeyCode::Char('<') => self.set_split(self.split - 0.05),
            KeyCode::Char('>') => self.set_split(self.split + 0.05),
            _ => {}
        }
    }

    fn set_split(&mut self, f: f64) {
        self.split = f.clamp(0.2, 0.8);
        let mut p = settings::load_repo_prefs(self.root.clone());
        p.split_fraction = self.split;
        let _ = settings::save_repo_prefs(self.root.clone(), p);
    }

    fn modal_key(&mut self, m: Modal, key: KeyEvent) -> Option<Modal> {
        match m {
            Modal::NewType(sel) => {
                let t = match key.code {
                    KeyCode::Char('f') => ItemType::Feature,
                    KeyCode::Char('b') => ItemType::Bug,
                    KeyCode::Char('t') => ItemType::Task,
                    _ => {
                        self.status = String::new();
                        return None;
                    }
                };
                self.status = String::new();
                let label = format!("Title of the new {}:", t.as_str());
                Some(Modal::Input(Input::new(Purpose::NewItem(t, sel), format!("New {}", t.as_str()), label)))
            }
            Modal::Input(mut input) => match key.code {
                KeyCode::Esc => None,
                KeyCode::Enter => self.submit_input(input),
                _ => {
                    input.edit(&key);
                    Some(Modal::Input(input))
                }
            },
            Modal::Help | Modal::AutoRule => match key.code {
                KeyCode::Char('?') if matches!(m, Modal::Help) => Some(Modal::AutoRule),
                _ => None,
            },
            Modal::Questions(q) => self.questions_key(q, key),
            Modal::Review(r) => self.review_key(r, key),
            Modal::Settings(s) => self.settings_key(s, key),
        }
    }

    fn submit_input(&mut self, input: Input) -> Option<Modal> {
        let value = input.value.clone();
        match input.purpose.clone() {
            Purpose::NewItem(t, sel) => {
                if value.trim().is_empty() {
                    return Some(Modal::Input(input));
                }
                self.create_item(t, value.trim(), sel);
                None
            }
            Purpose::Attach => {
                if !value.trim().is_empty() {
                    self.attach(&value);
                }
                None
            }
            Purpose::Find => {
                if let Some(d) = self.doc.as_mut() {
                    match d.editor.ta.set_search_pattern(&value) {
                        Ok(()) => {
                            if !value.is_empty() && !d.editor.ta.search_forward(true) {
                                self.status = "No match.".into();
                            } else if !value.is_empty() {
                                self.status = "Ctrl+G finds the next match.".into();
                            }
                        }
                        Err(e) => self.status = format!("Not a valid pattern: {e}"),
                    }
                }
                None
            }
            Purpose::ReplaceFind => {
                if value.is_empty() {
                    return None;
                }
                Some(Modal::Input(Input::new(Purpose::ReplaceWith(value.clone()), "Replace", format!("Replace “{value}” with:"))))
            }
            Purpose::ReplaceWith(find) => {
                if let Some(d) = self.doc.as_mut() {
                    let n = d.editor.replace_all(&find, &value);
                    self.status = format!("Replaced {n} occurrence{}", if n == 1 { "" } else { "s" });
                }
                None
            }
            Purpose::ApiKey | Purpose::Weight { .. } | Purpose::ExpandInstruction => None,
        }
    }

    fn questions_key(&mut self, mut q: Questions, key: KeyEvent) -> Option<Modal> {
        let cur = q.questions.get(q.index).cloned()?;
        let other = cur.options.len();
        match key.code {
            KeyCode::Esc => {
                if let Some(a) = &self.ai {
                    a.stop();
                }
                self.status = "Stopped the assistant.".into();
                return None;
            }
            KeyCode::Up => q.choice = q.choice.saturating_sub(1),
            KeyCode::Down => q.choice = (q.choice + 1).min(other),
            KeyCode::Char(c) if q.choice < other && c.is_ascii_digit() => {
                let n = c.to_digit(10).unwrap() as usize;
                if n >= 1 && n <= other + 1 {
                    q.choice = n - 1;
                }
            }
            KeyCode::Enter => {
                let answer = if q.choice < other { cur.options[q.choice].clone() } else { q.other.trim().to_string() };
                if answer.is_empty() {
                    return Some(Modal::Questions(q));
                }
                q.answers.push(answer);
                q.index += 1;
                q.choice = 0;
                q.other.clear();
                if q.index >= q.questions.len() {
                    if let Some(a) = &self.ai {
                        a.answer(q.request_id, q.answers.clone());
                    }
                    self.ai_running = true;
                    return None;
                }
            }
            KeyCode::Backspace if q.choice == other => {
                q.other.pop();
            }
            KeyCode::Char(c) if q.choice == other => q.other.push(c),
            _ => {}
        }
        Some(Modal::Questions(q))
    }

    fn review_key(&mut self, mut r: ReviewView, key: KeyEvent) -> Option<Modal> {
        match key.code {
            KeyCode::Char('y') => {
                r.decisions[r.file][r.hunk] = Some(true);
                r.advance();
            }
            KeyCode::Char('n') => {
                r.decisions[r.file][r.hunk] = Some(false);
                r.advance();
            }
            KeyCode::Char('Y') => r.decisions.iter_mut().for_each(|f| f.iter_mut().for_each(|d| *d = Some(true))),
            KeyCode::Char('N') => r.decisions.iter_mut().for_each(|f| f.iter_mut().for_each(|d| *d = Some(false))),
            KeyCode::Up | KeyCode::Char('k') => r.step(false),
            KeyCode::Down | KeyCode::Char('j') => r.step(true),
            KeyCode::Enter => {
                self.apply_review(&r);
                return None;
            }
            KeyCode::Esc => {
                self.status = "The review is still waiting: press R to open it again.".into();
                return None;
            }
            _ => {}
        }
        if r.all_decided() {
            self.apply_review(&r);
            return None;
        }
        Some(Modal::Review(r))
    }

    fn apply_review(&mut self, r: &ReviewView) {
        let Some(ai) = self.ai.clone() else { return };
        self.save_doc_quiet();
        match ai.apply_review(r.file_decisions()) {
            Ok(res) => {
                let mut parts = Vec::new();
                if !res.written.is_empty() {
                    parts.push(format!("Wrote {}", res.written.join(", ")));
                }
                if !res.skipped.is_empty() {
                    parts.push(format!("rejected {}", res.skipped.join(", ")));
                }
                if !res.conflicts.is_empty() {
                    parts.push(format!("not written because it changed on disk: {} (re-run the assistant)", res.conflicts.join(", ")));
                }
                self.status = if parts.is_empty() { "Nothing to write.".into() } else { parts.join("; ") };
                let created = res.created_items.first().cloned();
                self.rescan();
                self.refresh_items();
                self.reload_doc();
                if let Some(c) = created {
                    if let Ok(item) = self.repo.item(c) {
                        if self.doc.is_none() {
                            self.reveal(&item);
                        }
                    }
                }
            }
            Err(e) => self.status = format!("Couldn't apply the review: {e}"),
        }
    }

    fn settings_key(&mut self, mut s: SettingsView, key: KeyEvent) -> Option<Modal> {
        // The model picker.
        if let Some(mut mp) = s.models.take() {
            match key.code {
                KeyCode::Esc => {}
                KeyCode::Up => {
                    mp.sel = mp.sel.saturating_sub(1);
                    s.models = Some(mp);
                }
                KeyCode::Down => {
                    mp.sel = (mp.sel + 1).min(mp.visible().len().saturating_sub(1));
                    s.models = Some(mp);
                }
                KeyCode::Enter => {
                    if let Some((id, _)) = mp.visible().get(mp.sel) {
                        let mut st = settings::load_ai_settings();
                        st.model = id.clone();
                        match settings::save_ai_settings(st) {
                            Ok(()) => {
                                // The open conversation switches from its next message (spec 6.3).
                                if let Some(ai) = &self.ai {
                                    ai.model_setting_changed();
                                }
                                s.message = format!("Model set to {id}. The open conversation switches from its next message.");
                            }
                            Err(e) => s.message = e.to_string(),
                        }
                    }
                }
                KeyCode::Backspace => {
                    mp.query.pop();
                    mp.sel = 0;
                    s.models = Some(mp);
                }
                KeyCode::Char(c) => {
                    mp.query.push(c);
                    mp.sel = 0;
                    s.models = Some(mp);
                }
                _ => s.models = Some(mp),
            }
            return Some(Modal::Settings(s));
        }
        // A field being edited.
        if let Some(mut input) = s.input.take() {
            match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => match input.purpose {
                    Purpose::ApiKey => match settings::save_api_key(input.value.clone()) {
                        Ok(()) => {
                            self.key = settings::api_key_status();
                            s.message = format!("Saved the key ending in {}. {}.", self.key.last4, self.key.description);
                        }
                        Err(e) => s.message = e.to_string(),
                    },
                    Purpose::Weight { input: is_input } => match input.value.trim().parse::<f64>() {
                        Ok(v) if v >= 0.0 => {
                            let mut st = settings::load_ai_settings();
                            if is_input {
                                st.blend_input_weight = v;
                            } else {
                                st.blend_output_weight = v;
                            }
                            if st.blend_input_weight + st.blend_output_weight <= 0.0 {
                                s.message = "The weights can't both be 0.".into();
                            } else {
                                let _ = settings::save_ai_settings(st);
                                s.message = "Saved. The weights apply to the next model choice.".into();
                            }
                        }
                        _ => s.message = "Enter a number, for example 3.".into(),
                    },
                    Purpose::ExpandInstruction => {
                        let mut st = settings::load_ai_settings();
                        st.expand_instruction = input.value.trim().to_string();
                        if st.expand_instruction.is_empty() {
                            st.expand_instruction = settings::DEFAULT_EXPAND_INSTRUCTION.into();
                        }
                        s.message = match settings::save_ai_settings(st) {
                            Ok(()) if input.value.trim().is_empty() => "Reset the Expand Spec instruction to the default.".into(),
                            Ok(()) => "Saved. Expand Spec (x) sends it; the file name and the editing rules are added automatically.".into(),
                            Err(e) => e.to_string(),
                        };
                    }
                    _ => {}
                },
                _ => {
                    input.edit(&key);
                    s.input = Some(input);
                }
            }
            return Some(Modal::Settings(s));
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char(',') => return None,
            KeyCode::Up | KeyCode::Char('k') => s.row = s.row.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => s.row = (s.row + 1).min(SETTINGS_ROWS - 1),
            KeyCode::BackTab => s.row = s.row.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char(' ') => match s.row {
                0 => {
                    let mut i = Input::new(Purpose::ApiKey, "OpenRouter API key", "Paste the key (only its last 4 characters are shown):");
                    i.secret = true;
                    s.input = Some(i);
                }
                1 => {
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(planner_core::ai::test_key_blocking(None));
                    });
                    s.test_rx = Some(rx);
                    s.message = "Testing the key…".into();
                }
                2 => {
                    let (tx, rx) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(planner_core::ai::model_list_blocking());
                    });
                    s.models_rx = Some(rx);
                    s.models = Some(ModelPicker { loading: true, ..Default::default() });
                }
                3 => {
                    self.toggle_web();
                    s.message = self.status.clone();
                }
                4 | 5 => {
                    let st = settings::load_ai_settings();
                    let input = s.row == 4;
                    let mut i = Input::new(Purpose::Weight { input }, "Blend weight", if input { "Prompt (input) price weight:" } else { "Completion (output) price weight:" });
                    i.value = format!("{}", if input { st.blend_input_weight } else { st.blend_output_weight });
                    s.input = Some(i);
                }
                6 => {
                    let mut i = Input::new(Purpose::ExpandInstruction, "Expand Spec instruction", "Sent by Expand Spec (x). The file name and the editing rules are added automatically. Empty resets to the default:");
                    i.value = settings::load_ai_settings().expand_instruction_or_default();
                    s.input = Some(i);
                }
                7 => match settings::delete_api_key() {
                    Ok(()) => {
                        self.key = settings::api_key_status();
                        s.message = if self.key.present { format!("Removed the stored key. {}.", self.key.description) } else { "Removed the stored key.".into() };
                    }
                    Err(e) => s.message = e.to_string(),
                },
                _ => {}
            },
            _ => {}
        }
        Some(Modal::Settings(s))
    }
}

fn entry_key(e: &FolderEntry) -> String {
    match e {
        FolderEntry::AllItems => "*".into(),
        FolderEntry::Spec(s) => format!("spec:{}", s.md_path),
        FolderEntry::Folder(f) => format!("dir:{}", f.rel_path),
    }
}

fn expand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return Path::new(&h).join(rest).to_string_lossy().to_string();
        }
    }
    p.trim_matches(|c| c == '"' || c == '\'').to_string()
}

/// Where the key came from, for the assistant pane.
pub fn key_note(k: &KeyStatus) -> Option<String> {
    match k.source {
        KeySource::Environment => Some(format!("Using the key ending in {} from the OPENROUTER_API_KEY environment variable (no secret store is in use).", k.last4)),
        _ => None,
    }
}
