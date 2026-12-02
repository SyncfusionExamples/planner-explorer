// SPDX-License-Identifier: Apache-2.0
//! The AI assistant engine (spec section 6): an OpenRouter conversation with tools, staged edits and a review.
//!
//! Front ends create one [`Assistant`] per window with a listener. Every call returns at once; the work runs on
//! the assistant's own tokio runtime and reports through [`AssistantEvent`]s: streamed text, tool activity,
//! clarifying questions (answered with [`Assistant::answer`]), cost, errors and, when a run ends, the
//! [`Review`] of proposed changes (applied with [`Assistant::apply_review`]).
//!
//! Swift receives events through the UniFFI callback interface [`AssistantListener`]; the Windows app and the TUI
//! use [`Assistant::with_channel`], which delivers them on a `tokio::sync::mpsc` receiver polled from the UI loop.

pub mod models;
pub mod prompt;
pub mod provider;
pub mod staging;
pub mod tools;

use crate::model::*;
use crate::planning::{self, ItemFilter};
use crate::settings;
use crate::util;
use crate::PlannerRepo;
use models::ModelInfo;
use provider::{AiErrorInfo, AiErrorKind, KeyInfo, Provider};
use serde_json::{json, Value};
use staging::{ApplyResult, FileDecision, Review, Staging};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{oneshot, watch};
use tools::{AskQuestion, ToolContext, ToolOutcome};

pub use models::ModelInfo as OpenRouterModel;

/// A run is capped at this many tool calls.
pub const MAX_TOOL_CALLS: usize = 40;

/// What the assistant panel header shows about the model.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ModelHeader {
    pub auto_mode: bool,
    pub model_id: String,
    pub model_name: String,
    /// USD per million tokens, blended (None when unknown).
    pub blended_per_million: Option<f64>,
    /// `Auto · anthropic/claude-sonnet-5.5 · $6.00 / M tokens (blended)`
    pub label: String,
    /// The tooltip (or `?` in the TUI) explaining the auto rule.
    pub explanation: String,
    pub image_input: bool,
    pub file_input: bool,
    /// "Using cached model choice from <date>" when the price fetch failed and a stale choice is used.
    pub cached_notice: Option<String>,
}

/// One line of the conversation, for front ends that redraw from scratch.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct TranscriptEntry {
    /// `user`, `assistant`, `tool`, `notice` or `error`.
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum AssistantEvent {
    /// A run began (`chat`, `complete`, `expand`, `check-progress`, `check-folder`, `retry`).
    Started { action: String },
    ModelSelected { header: ModelHeader },
    /// The model setting changed before any model was chosen: the header shows `label` ("Auto · chosen when you
    /// send" or the picked id) until the first send chooses the model.
    ModelCleared { auto_mode: bool, label: String },
    Notice { text: String },
    TextDelta { text: String },
    /// A compact line such as "Read src/main.rs".
    ToolActivity { summary: String },
    /// `ask_user`: show the questions and call `answer(request_id, …)`.
    Questions { request_id: u64, questions: Vec<AskQuestion> },
    /// The conversation's running cost in USD.
    Cost { total_usd: f64 },
    /// The run proposed changes; show them for review.
    ReviewReady { review: Review },
    Error { error: AiErrorInfo },
    /// The run ended (`stopped` when the user stopped it).
    Finished { stopped: bool },
}

#[cfg_attr(feature = "ffi", uniffi::export(with_foreign))]
pub trait AssistantListener: Send + Sync {
    fn on_event(&self, event: AssistantEvent);
}

/// A listener that forwards events to a tokio channel (Windows app, TUI, tests).
pub struct ChannelListener(pub tokio::sync::mpsc::UnboundedSender<AssistantEvent>);

impl AssistantListener for ChannelListener {
    fn on_event(&self, event: AssistantEvent) {
        let _ = self.0.send(event);
    }
}

#[derive(Default)]
struct State {
    messages: Vec<Value>,
    system: Option<String>,
    model: Option<(ModelInfo, ModelHeader)>,
    context_md: Option<String>,
    /// The file whose text was last put into the conversation.
    context_sent: Option<String>,
    staging: Staging,
    cost: f64,
    running: bool,
    answers: HashMap<u64, oneshot::Sender<Vec<String>>>,
    transcript: Vec<TranscriptEntry>,
    /// The model setting (`auto` or an id) that `model` was chosen under, or that the panel shows while no model
    /// is chosen yet.
    model_setting: Option<String>,
    /// The model setting changed during a run; switch when it ends.
    pending_model_change: bool,
}

/// `auto`, or the picked model id.
fn setting_key(s: &settings::AiSettings) -> String {
    if s.is_auto() {
        "auto".into()
    } else {
        s.model.trim().to_string()
    }
}

/// What the header shows while no model is chosen yet.
pub fn unchosen_label(s: &settings::AiSettings) -> String {
    if s.is_auto() {
        "Auto · chosen when you send".into()
    } else {
        s.model.trim().to_string()
    }
}

struct Inner {
    root: PathBuf,
    repo: Arc<PlannerRepo>,
    provider: Provider,
    listener: Arc<dyn AssistantListener>,
    state: Mutex<State>,
    cancel: watch::Sender<bool>,
    next_id: AtomicU64,
    web: Mutex<bool>,
    /// Held while the model is being switched, so a send waits for the switch to finish.
    switch_lock: tokio::sync::Mutex<()>,
}

impl Inner {
    fn emit(&self, e: AssistantEvent) {
        if let Ok(mut s) = self.state.lock() {
            match &e {
                AssistantEvent::Notice { text } => s.transcript.push(TranscriptEntry { role: "notice".into(), text: text.clone() }),
                AssistantEvent::ToolActivity { summary } => s.transcript.push(TranscriptEntry { role: "tool".into(), text: summary.clone() }),
                AssistantEvent::Error { error } => s.transcript.push(TranscriptEntry { role: "error".into(), text: error.message.clone() }),
                AssistantEvent::TextDelta { text } => match s.transcript.last_mut() {
                    Some(last) if last.role == "assistant" => last.text.push_str(text),
                    _ => s.transcript.push(TranscriptEntry { role: "assistant".into(), text: text.clone() }),
                },
                _ => {}
            }
        }
        self.listener.on_event(e);
    }

    fn cancelled(&self) -> bool {
        *self.cancel.borrow()
    }
}

#[derive(Debug, Clone)]
enum RunKind {
    Chat { text: String },
    Complete,
    Expand,
    CheckProgress,
    CheckFolder { folder: String },
    Retry,
}

impl RunKind {
    fn action(&self) -> &'static str {
        match self {
            RunKind::Chat { .. } => "chat",
            RunKind::Complete => "complete",
            RunKind::Expand => "expand",
            RunKind::CheckProgress => "check-progress",
            RunKind::CheckFolder { .. } => "check-folder",
            RunKind::Retry => "retry",
        }
    }
}

#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct Assistant {
    inner: Arc<Inner>,
    runtime: tokio::runtime::Runtime,
}

impl Assistant {
    /// For Rust front ends: an assistant whose events arrive on the returned receiver.
    pub fn with_channel(repo_root: &str) -> Result<(Arc<Assistant>, tokio::sync::mpsc::UnboundedReceiver<AssistantEvent>)> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let a = Assistant::new(repo_root.to_string(), Arc::new(ChannelListener(tx)))?;
        Ok((a, rx))
    }

    /// An assistant with an explicit provider (tests).
    pub fn with_provider(repo_root: &str, provider: Provider, listener: Arc<dyn AssistantListener>) -> Result<Arc<Assistant>> {
        let repo = PlannerRepo::open(repo_root.to_string())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("planner-assistant")
            .enable_all()
            .build()
            .map_err(|e| PlannerError::invalid(format!("Couldn't start the assistant: {e}")))?;
        let (cancel, _) = watch::channel(false);
        let ai = settings::load_ai_settings();
        let web = ai.web_access;
        Ok(Arc::new(Assistant {
            inner: Arc::new(Inner {
                root: PathBuf::from(repo.root()),
                repo,
                provider,
                listener,
                state: Mutex::new(State { model_setting: Some(setting_key(&ai)), ..State::default() }),
                cancel,
                next_id: AtomicU64::new(1),
                web: Mutex::new(web),
                switch_lock: tokio::sync::Mutex::new(()),
            }),
            runtime,
        }))
    }

    fn start(&self, kind: RunKind) {
        {
            let mut s = self.inner.state.lock().unwrap();
            if s.running {
                drop(s);
                self.inner.emit(AssistantEvent::Notice { text: "The assistant is still working. Stop it first, or wait for it to finish.".into() });
                return;
            }
            s.running = true;
        }
        let _ = self.inner.cancel.send(false);
        let inner = self.inner.clone();
        self.runtime.spawn(async move {
            run(inner.clone(), kind).await;
        });
    }

    /// The provider in use (tests read the mock's recorded requests from it).
    pub fn provider(&self) -> &Provider {
        &self.inner.provider
    }

    /// Blocks until the current run ends (tests and self-tests).
    pub fn wait_idle(&self, timeout: std::time::Duration) -> bool {
        let start = std::time::Instant::now();
        while start.elapsed() < timeout {
            if !self.is_running() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl Assistant {
    /// An assistant for the repo at `repo_root`, reporting to `listener`.
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    pub fn new(repo_root: String, listener: Arc<dyn AssistantListener>) -> Result<Arc<Self>> {
        let provider = Provider::from_env().map_err(|e| PlannerError::invalid(e.message))?;
        Assistant::with_provider(&repo_root, provider, listener)
    }

    /// The item or spec the conversation is about (repo-relative Markdown path), or None.
    pub fn set_context(&self, md_path: Option<String>) {
        self.inner.state.lock().unwrap().context_md = md_path.filter(|p| !p.is_empty());
    }

    pub fn context(&self) -> Option<String> {
        self.inner.state.lock().unwrap().context_md.clone()
    }

    /// Ends the conversation. The next message starts a new one, which picks its model again.
    pub fn new_conversation(&self) {
        self.stop();
        let mut s = self.inner.state.lock().unwrap();
        let context = s.context_md.clone();
        *s = State { context_md: context, model_setting: Some(setting_key(&settings::load_ai_settings())), ..State::default() };
    }

    /// Sends a free-form message (the user's own instruction). Files reach the assistant only as item
    /// attachments, which it reads with `read_attachment`.
    pub fn send(&self, text: String) {
        self.start(RunKind::Chat { text });
    }

    /// Complete with AI for the current item or spec.
    pub fn complete_with_ai(&self) {
        self.start(RunKind::Complete);
    }

    /// Expand Spec for the current item or spec: the expand instruction from Settings plus the fixed rules.
    pub fn expand_spec(&self) {
        self.start(RunKind::Expand);
    }

    /// Call after the AI settings were saved. Re-reads web access and, when the model setting changed, switches
    /// the open conversation's model (spec 6.3): at once when idle, after the reply when a run is in progress, and
    /// on the first send when no model was chosen yet. Returns at once; the outcome arrives as events
    /// (`ModelCleared`, or `ModelSelected` plus a "Switched to <id>." notice, or `Error`).
    pub fn model_setting_changed(&self) {
        let inner = self.inner.clone();
        self.runtime.spawn(async move {
            model_setting_changed(&inner).await;
        });
    }

    /// Check Progress for the current item (approved items only).
    pub fn check_progress(&self) {
        self.start(RunKind::CheckProgress);
    }

    /// Check Progress for every open, approved item of a planner folder, with one review at the end.
    pub fn check_folder(&self, folder: String) {
        self.start(RunKind::CheckFolder { folder });
    }

    /// Retries after an error, without losing the conversation.
    pub fn retry(&self) {
        self.start(RunKind::Retry);
    }

    /// Answers the questions of a `Questions` event (one answer per question).
    pub fn answer(&self, request_id: u64, answers: Vec<String>) {
        if let Some(tx) = self.inner.state.lock().unwrap().answers.remove(&request_id) {
            let _ = tx.send(answers);
        }
    }

    /// Stops the current run. Changes proposed so far are still offered for review.
    pub fn stop(&self) {
        let _ = self.inner.cancel.send(true);
        self.inner.state.lock().unwrap().answers.clear();
    }

    pub fn is_running(&self) -> bool {
        self.inner.state.lock().unwrap().running
    }

    pub fn total_cost(&self) -> f64 {
        self.inner.state.lock().unwrap().cost
    }

    pub fn model_header(&self) -> Option<ModelHeader> {
        self.inner.state.lock().unwrap().model.as_ref().map(|m| m.1.clone())
    }

    pub fn transcript(&self) -> Vec<TranscriptEntry> {
        self.inner.state.lock().unwrap().transcript.clone()
    }

    pub fn web_access(&self) -> bool {
        *self.inner.web.lock().unwrap()
    }

    /// Turns web access on or off (saved in the settings).
    pub fn set_web_access(&self, on: bool) {
        *self.inner.web.lock().unwrap() = on;
        let mut s = settings::load_ai_settings();
        s.web_access = on;
        let _ = settings::save_ai_settings(s);
    }

    /// The pending review, if the last run proposed changes.
    pub fn current_review(&self) -> Option<Review> {
        let s = self.inner.state.lock().unwrap();
        let r = s.staging.review(&self.inner.root);
        (!r.files.is_empty()).then_some(r)
    }

    /// Writes the accepted hunks. Files that changed on disk since the run started are not written (see
    /// `ApplyResult::conflicts`), nor files whose accepted hunks together break the item rules (see
    /// `ApplyResult::refused`). Clears the review.
    pub fn apply_review(&self, decisions: Vec<FileDecision>) -> Result<ApplyResult> {
        let staged = std::mem::take(&mut self.inner.state.lock().unwrap().staging);
        apply(&self.inner.repo, &self.inner.root, &staged, &decisions)
    }

    pub fn accept_all(&self) -> Result<ApplyResult> {
        let decisions = self.current_review().map(|r| all_decisions(&r)).unwrap_or_default();
        self.apply_review(decisions)
    }

    /// Drops the proposed changes.
    pub fn discard_review(&self) {
        self.inner.state.lock().unwrap().staging = Staging::default();
    }

    /// Request bodies sent to the mock provider (tests).
    pub fn recorded_requests(&self) -> Vec<String> {
        self.inner.provider.recorded_requests()
    }
}

/// Decisions that accept every hunk of a review.
pub fn all_decisions(r: &Review) -> Vec<FileDecision> {
    r.files.iter().map(|f| FileDecision { path: f.path.clone(), accepted_hunks: f.hunks.iter().map(|h| h.index).collect() }).collect()
}

fn apply(repo: &PlannerRepo, root: &Path, staged: &Staging, decisions: &[FileDecision]) -> Result<ApplyResult> {
    let review = staged.review(root);
    let mut result = ApplyResult::default();
    for f in &review.files {
        let accepted: Vec<u32> = decisions.iter().find(|d| d.path == f.path).map(|d| d.accepted_hunks.clone()).unwrap_or_default();
        let Some(st) = staged.files.get(&f.path) else { continue };
        if accepted.is_empty() {
            result.skipped.push(f.path.clone());
            continue;
        }
        if f.changed_on_disk {
            result.conflicts.push(f.path.clone());
            continue;
        }
        let text = match &st.original {
            Some(o) => staging::apply_hunks(o, &st.current, &accepted),
            None => st.current.clone(),
        };
        if st.original.as_deref() == Some(text.as_str()) {
            result.skipped.push(f.path.clone());
            continue;
        }
        if let Err(reason) = staging::check_accepted(st.original.as_deref(), &text) {
            result.refused.push(staging::RefusedFile { path: f.path.clone(), reason });
            continue;
        }
        if let Some((folder, t)) = &st.new_item {
            if !root.join(folder).is_dir() {
                let target = planning::target_for_new(root, Some(&f.path), *t);
                if target.needs_setup {
                    repo.initialize(None)?;
                }
                if !root.join(folder).is_dir() {
                    let parent = Path::new(folder).parent().map(|p| util::rel(Path::new(""), p)).unwrap_or_default();
                    repo.create_folder(Some(parent), planning::type_dir(*t).to_string(), Some(FolderKind::for_type(*t)))?;
                }
            }
            result.created_items.push(f.path.clone());
        }
        util::write_atomic(&root.join(&f.path), &text)?;
        result.written.push(f.path.clone());
    }
    Ok(result)
}

// ---------------------------------------------------------------------------------------------------------------
// Model selection

/// What [`select`] found.
struct Selection {
    info: ModelInfo,
    header: ModelHeader,
    /// A picked model that isn't in the model list, so its price and capabilities are unknown, with the reason.
    unknown: Option<String>,
}

/// Fetches OpenRouter's model list and saves both caches: `models.json` (the list, with the fetch time) and
/// `prices.json` (the auto choice under the current rule).
async fn fetch_list(provider: &Provider, cache_dir: &Path, wi: f64, wo: f64, now: i64) -> std::result::Result<Vec<ModelInfo>, AiErrorInfo> {
    let json = provider.models().await?;
    let list = models::parse_models(&json);
    let (c, o) = models::candidates(&list);
    let choice = models::choose_auto(&list, wi, wo);
    let cache = models::PriceCache { fetched_at: now, choice, candidates: c.into_iter().chain(o).collect(), blend_input_weight: wi, blend_output_weight: wo, rule: models::AUTO_RULE };
    let _ = models::write_cache(&cache_dir.join("prices.json"), &cache);
    let _ = models::write_model_list(&cache_dir.join("models.json"), &list, now);
    Ok(list)
}

/// Picks the model for a conversation (spec 6.3). `cache_dir` holds `prices.json` and `models.json`.
pub async fn select_model(provider: &Provider, s: &settings::AiSettings, cache_dir: &Path, now: i64) -> std::result::Result<(ModelInfo, ModelHeader), AiErrorInfo> {
    select(provider, s, cache_dir, now).await.map(|sel| (sel.info, sel.header))
}

async fn select(provider: &Provider, s: &settings::AiSettings, cache_dir: &Path, now: i64) -> std::result::Result<Selection, AiErrorInfo> {
    let (wi, wo) = (s.blend_input_weight, s.blend_output_weight);
    let cache = models::read_cache(&cache_dir.join("prices.json"));
    let list_cache = models::read_model_list(&cache_dir.join("models.json"));
    let picked = (!s.is_auto()).then(|| s.model.trim().to_string());

    // Auto: the list is fetched at most once every 24 hours (or when the rule changed). A picked model: when the
    // list is missing, more than 24 hours old, or doesn't contain the id.
    let need_list = match &picked {
        None => !cache.as_ref().is_some_and(|c| c.is_fresh(now) && c.choice.is_some()),
        Some(id) => !list_cache.as_ref().is_some_and(|l| l.is_fresh(now) && l.find(id).is_some()),
    };
    let (mut fetched, mut fetch_err) = (None, None);
    if need_list {
        match fetch_list(provider, cache_dir, wi, wo, now).await {
            Ok(list) => fetched = Some(list),
            Err(e) => fetch_err = Some(e),
        }
    }

    let mut notice = None;
    let mut unknown = None;
    let info = match picked {
        None => {
            let choice = match (&fetched, fetch_err) {
                (Some(list), _) => models::choose_auto(list, wi, wo),
                (None, None) => cache.and_then(|c| c.choice),
                // A stale choice is used only if it was made under the current rule: an older rule's choice is a
                // model Auto no longer means.
                (None, Some(e)) => match cache.filter(|c| c.current_rule() && c.choice.is_some()) {
                    Some(c) => {
                        notice = Some(format!("Using cached model choice from {}", models::date_of(c.fetched_at)));
                        c.choice
                    }
                    None => return Err(e),
                },
            };
            choice.ok_or_else(|| AiErrorInfo::new(AiErrorKind::Other, "OpenRouter lists no Claude Sonnet or GPT Sol model, so Auto can't pick one. Choose a model in Settings."))?
        }
        Some(id) => {
            let found = match &fetched {
                Some(list) => list.iter().find(|m| m.id == id).cloned(),
                None => None,
            }
            .or_else(|| list_cache.as_ref().and_then(|l| l.find(&id).cloned()));
            match found {
                Some(m) => m,
                None => {
                    let reason = match &fetch_err {
                        Some(e) => e.message.clone(),
                        None => "OpenRouter's model list doesn't include it.".to_string(),
                    };
                    notice = Some(format!("Couldn't load details for {id}; prices and attachment support are unknown."));
                    unknown = Some(reason);
                    ModelInfo { name: id.clone(), id, created: 0, prompt_price: 0.0, completion_price: 0.0, context_length: 0, image_input: false, file_input: false }
                }
            }
        }
    };
    let header = header_for(&info, s, notice);
    Ok(Selection { info, header, unknown })
}

fn header_for(info: &ModelInfo, s: &settings::AiSettings, notice: Option<String>) -> ModelHeader {
    let (wi, wo) = (s.blend_input_weight, s.blend_output_weight);
    let blended = (info.prompt_price > 0.0 || info.completion_price > 0.0).then(|| info.blended(wi, wo) * 1_000_000.0);
    let price = blended.map(|b| format!(" · ${b:.2} / M tokens (blended)")).unwrap_or_default();
    let label = if s.is_auto() { format!("Auto · {}{price}", info.id) } else { format!("{}{price}", info.id) };
    ModelHeader {
        auto_mode: s.is_auto(),
        model_id: info.id.clone(),
        model_name: info.name.clone(),
        blended_per_million: blended,
        label,
        explanation: models::auto_explanation(wi, wo),
        image_input: info.image_input,
        file_input: info.file_input,
        cached_notice: notice,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Switching models in a conversation

async fn model_setting_changed(inner: &Arc<Inner>) {
    let _guard = inner.switch_lock.lock().await;
    let s = settings::load_ai_settings();
    *inner.web.lock().unwrap() = s.web_access;
    let key = setting_key(&s);
    let target = if s.is_auto() { "Auto".to_string() } else { key.clone() };
    enum Next {
        Nothing,
        Cleared,
        Later,
        Now,
    }
    let next = {
        let mut st = inner.state.lock().unwrap();
        if st.model_setting.as_deref() == Some(key.as_str()) {
            Next::Nothing
        } else if st.model.is_none() {
            st.model_setting = Some(key.clone());
            Next::Cleared
        } else if st.running {
            st.pending_model_change = true;
            Next::Later
        } else {
            Next::Now
        }
    };
    match next {
        Next::Nothing => {}
        Next::Cleared => inner.emit(AssistantEvent::ModelCleared { auto_mode: s.is_auto(), label: unchosen_label(&s) }),
        Next::Later => inner.emit(AssistantEvent::Notice { text: format!("Switching to {target} after this reply.") }),
        Next::Now => switch_now(inner).await,
    }
}

/// Rough size of the conversation in tokens (characters ÷ 4).
fn estimated_tokens(st: &State) -> u64 {
    let chars = st.system.as_ref().map_or(0, |s| s.len()) + st.messages.iter().map(|m| m.to_string().len()).sum::<usize>();
    (chars / 4) as u64
}

/// Switches the conversation to the model the settings name now. The caller holds `switch_lock`.
async fn switch_now(inner: &Arc<Inner>) {
    let s = settings::load_ai_settings();
    let key = setting_key(&s);
    let current = {
        let st = inner.state.lock().unwrap();
        if st.model_setting.as_deref() == Some(key.as_str()) {
            return;
        }
        st.model.as_ref().map(|m| m.0.id.clone())
    };
    let Some(current) = current else {
        inner.state.lock().unwrap().model_setting = Some(key);
        inner.emit(AssistantEvent::ModelCleared { auto_mode: s.is_auto(), label: unchosen_label(&s) });
        return;
    };
    let target = if s.is_auto() { "Auto".to_string() } else { key.clone() };
    let sel = match select(&inner.provider, &s, &settings::config_dir(), models::now()).await {
        Ok(sel) => sel,
        Err(e) => {
            inner.emit(AssistantEvent::Error { error: AiErrorInfo::new(e.kind, format!("Couldn't switch to {target}: {} The conversation stays on {current}.", e.message)) });
            return;
        }
    };
    if let Some(reason) = sel.unknown {
        inner.emit(AssistantEvent::Error { error: AiErrorInfo::new(AiErrorKind::Other, format!("Couldn't switch to {target}: {reason} The conversation stays on {current}.")) });
        return;
    }
    let new_id = sel.info.id.clone();
    let context = sel.info.context_length;
    let tokens = {
        let mut st = inner.state.lock().unwrap();
        st.model = Some((sel.info, sel.header.clone()));
        st.model_setting = Some(key);
        estimated_tokens(&st)
    };
    if let Some(n) = &sel.header.cached_notice {
        inner.emit(AssistantEvent::Notice { text: n.clone() });
    }
    inner.emit(AssistantEvent::ModelSelected { header: sel.header });
    if new_id != current {
        let text = if context > 0 && tokens > context {
            format!("Switched to {new_id}. This conversation (~{tokens} tokens) is longer than its context window ({context}); start a New Chat if requests fail.")
        } else {
            format!("Switched to {new_id}.")
        };
        inner.emit(AssistantEvent::Notice { text });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Runs

async fn run(inner: Arc<Inner>, kind: RunKind) {
    inner.emit(AssistantEvent::Started { action: kind.action().into() });
    let outcome = run_inner(&inner, &kind).await;
    let stopped = inner.cancelled();
    if let Err(e) = outcome {
        inner.emit(AssistantEvent::Error { error: e });
    }
    let review = {
        let s = inner.state.lock().unwrap();
        s.staging.review(&inner.root)
    };
    if !review.files.is_empty() {
        inner.emit(AssistantEvent::ReviewReady { review });
    }
    // A model change made during the run is applied now, before the next send. `running` is cleared in the same
    // lock that finds no pending change, so a change can't slip in between.
    loop {
        let pending = {
            let mut s = inner.state.lock().unwrap();
            if s.pending_model_change {
                s.pending_model_change = false;
                true
            } else {
                s.running = false;
                false
            }
        };
        if !pending {
            break;
        }
        let _guard = inner.switch_lock.lock().await;
        switch_now(&inner).await;
    }
    inner.emit(AssistantEvent::Finished { stopped });
}

fn user_text(inner: &Inner, text: &str) {
    inner.state.lock().unwrap().transcript.push(TranscriptEntry { role: "user".into(), text: text.into() });
}

/// Puts a user message into the conversation, with the current file's text the first time it is mentioned.
fn push_user(inner: &Inner, md: Option<&str>, text: String, mut parts: Vec<Value>) {
    let mut s = inner.state.lock().unwrap();
    let mut content = String::new();
    if let Some(md) = md {
        if s.context_sent.as_deref() != Some(md) {
            content.push_str(&prompt::context_block(&inner.root, md));
            content.push_str("\n\n");
            s.context_sent = Some(md.to_string());
        }
    }
    content.push_str(&text);
    let msg = if parts.is_empty() {
        json!({"role": "user", "content": content})
    } else {
        let mut all = vec![json!({"type": "text", "text": content})];
        all.append(&mut parts);
        json!({"role": "user", "content": all})
    };
    s.messages.push(msg);
}

async fn run_inner(inner: &Arc<Inner>, kind: &RunKind) -> std::result::Result<(), AiErrorInfo> {
    let md = inner.state.lock().unwrap().context_md.clone();
    let is_spec = md.as_deref().is_some_and(|m| planning::is_spec_path(&inner.root, &inner.root.join(m)));

    // Check Progress refuses unapproved items before anything else happens.
    if matches!(kind, RunKind::CheckProgress) {
        let Some(md) = md.as_deref().filter(|_| !is_spec) else {
            return Err(AiErrorInfo::new(AiErrorKind::Other, "Select an item to check its progress."));
        };
        let item = inner.repo.item(md.to_string()).map_err(|e| AiErrorInfo::new(AiErrorKind::Other, e.to_string()))?;
        if item.approved != Some(true) {
            return Err(AiErrorInfo::new(AiErrorKind::NotApproved, format!(
                "{} isn't approved for implementation, so its progress can't be checked. Approve it first (Item › Approve for Implementation).",
                item.id.unwrap_or(item.title)
            )));
        }
    }
    if matches!(kind, RunKind::Complete) && md.is_none() {
        return Err(AiErrorInfo::new(AiErrorKind::Other, "Select an item or a spec to complete with AI."));
    }
    if matches!(kind, RunKind::Expand) && md.is_none() {
        return Err(AiErrorInfo::new(AiErrorKind::Other, "Select an item or a spec to expand."));
    }

    // The key.
    let key = if inner.provider.is_mock() {
        "mock".to_string()
    } else {
        match settings::api_key() {
            Some((k, _)) => k,
            None => return Err(AiErrorInfo::new(AiErrorKind::NoKey, prompt::NO_KEY_HELP)),
        }
    };

    // The model is chosen on the first send and again when the model setting changes (`switch_now`). A switch in
    // progress finishes first.
    let has_model = {
        let _guard = inner.switch_lock.lock().await;
        inner.state.lock().unwrap().model.is_some()
    };
    if !has_model {
        let s = settings::load_ai_settings();
        let (info, header) = select_model(&inner.provider, &s, &settings::config_dir(), models::now()).await?;
        if let Some(n) = &header.cached_notice {
            inner.emit(AssistantEvent::Notice { text: n.clone() });
        }
        inner.emit(AssistantEvent::ModelSelected { header: header.clone() });
        let mut st = inner.state.lock().unwrap();
        st.model = Some((info, header));
        st.model_setting = Some(setting_key(&s));
        st.system = Some(prompt::system_prompt(&inner.root, md.as_deref(), &util::today()));
    }

    match kind {
        RunKind::Chat { text } => {
            user_text(inner, text);
            push_user(inner, md.as_deref(), text.clone(), Vec::new());
            tool_loop(inner, &key, md.clone()).await
        }
        RunKind::Complete => {
            let md = md.unwrap();
            let p = prompt::complete_prompt(&md, is_spec);
            user_text(inner, "Complete with AI");
            push_user(inner, Some(&md), p, Vec::new());
            tool_loop(inner, &key, Some(md)).await
        }
        RunKind::Expand => {
            let md = md.unwrap();
            let instruction = settings::load_ai_settings().expand_instruction_or_default();
            user_text(inner, &instruction);
            push_user(inner, Some(&md), prompt::expand_prompt(&md, &instruction), Vec::new());
            tool_loop(inner, &key, Some(md)).await
        }
        RunKind::CheckProgress => {
            let md = md.unwrap();
            user_text(inner, "Check Progress");
            push_user(inner, Some(&md), prompt::check_progress_prompt(&md), Vec::new());
            tool_loop(inner, &key, Some(md)).await
        }
        RunKind::CheckFolder { folder } => {
            user_text(inner, &format!("Check Folder {folder}"));
            let items: Vec<ItemSummary> = inner
                .repo
                .items(folder.clone(), ItemFilter::Open)
                .map_err(|e| AiErrorInfo::new(AiErrorKind::Other, e.to_string()))?
                .into_iter()
                .filter(|i| i.approved == Some(true))
                .collect();
            if items.is_empty() {
                inner.emit(AssistantEvent::Notice { text: format!("{folder} has no open, approved items to check.") });
                return Ok(());
            }
            for (n, item) in items.iter().enumerate() {
                if inner.cancelled() {
                    break;
                }
                inner.emit(AssistantEvent::Notice { text: format!("Checking {} ({} of {})", item.id.clone().unwrap_or(item.title.clone()), n + 1, items.len()) });
                push_user(inner, Some(&item.md_path), prompt::check_progress_prompt(&item.md_path), Vec::new());
                tool_loop(inner, &key, Some(item.md_path.clone())).await?;
            }
            Ok(())
        }
        RunKind::Retry => {
            let last_role = inner.state.lock().unwrap().messages.last().and_then(|m| m.get("role").and_then(|r| r.as_str()).map(str::to_string));
            match last_role.as_deref() {
                Some("user") | Some("tool") => tool_loop(inner, &key, md.clone()).await,
                _ => {
                    inner.emit(AssistantEvent::Notice { text: "There is nothing to retry.".into() });
                    Ok(())
                }
            }
        }
    }
}

fn caps(inner: &Inner) -> (bool, bool) {
    inner.state.lock().unwrap().model.as_ref().map(|m| (m.0.image_input, m.0.file_input)).unwrap_or((false, false))
}

/// A message as sent to `model`: attachment parts the model can't take are replaced with a short note, and the
/// private `_name` key is removed. The stored history keeps the originals, so a capable model gets them again.
pub fn adapt_message(msg: &Value, model: &ModelInfo) -> Value {
    let Some(parts) = msg.get("content").and_then(|c| c.as_array()) else { return msg.clone() };
    let adapted: Vec<Value> = parts
        .iter()
        .map(|p| {
            let kind = p.get("type").and_then(|t| t.as_str()).unwrap_or("");
            let name = p.get("_name").and_then(|n| n.as_str()).or_else(|| p.pointer("/file/filename").and_then(|n| n.as_str()));
            match kind {
                "image_url" if !model.image_input => json!({"type": "text", "text": format!("[image {} not sent: {} doesn't accept images]", name.unwrap_or("attachment"), model.id)}),
                "file" if !model.file_input => json!({"type": "text", "text": format!("[file {} not sent: {} doesn't accept files]", name.unwrap_or("attachment"), model.id)}),
                _ => {
                    let mut p = p.clone();
                    if let Some(o) = p.as_object_mut() {
                        o.remove("_name");
                    }
                    p
                }
            }
        })
        .collect();
    let mut out = msg.clone();
    out["content"] = Value::Array(adapted);
    out
}

fn request_body(inner: &Inner) -> Value {
    let s = inner.state.lock().unwrap();
    let model = s.model.as_ref().map(|m| m.0.id.clone()).unwrap_or_default();
    let mut messages = vec![json!({"role": "system", "content": s.system.clone().unwrap_or_default()})];
    match s.model.as_ref() {
        Some((info, _)) => messages.extend(s.messages.iter().map(|m| adapt_message(m, info))),
        None => messages.extend(s.messages.iter().cloned()),
    }
    let mut body = json!({
        "model": model,
        "messages": messages,
        "tools": tools::definitions(),
        "stream": true,
        "usage": {"include": true},
    });
    if *inner.web.lock().unwrap() {
        body["plugins"] = json!([{"id": "web"}]);
    }
    body
}

async fn tool_loop(inner: &Arc<Inner>, key: &str, md: Option<String>) -> std::result::Result<(), AiErrorInfo> {
    let mut calls = 0usize;
    let mut cancel_rx = inner.cancel.subscribe();
    loop {
        if inner.cancelled() {
            return Ok(());
        }
        let body = request_body(inner);
        let listener = inner.clone();
        let mut on_text = move |t: &str| listener.emit(AssistantEvent::TextDelta { text: t.to_string() });
        let resp = inner.provider.chat(key, &body, &cancel_rx, &mut on_text).await.map_err(context_hint)?;
        let total = {
            let mut s = inner.state.lock().unwrap();
            s.cost += resp.cost;
            let mut msg = json!({"role": "assistant", "content": if resp.text.is_empty() { Value::Null } else { Value::String(resp.text.clone()) }});
            if !resp.tool_calls.is_empty() {
                msg["tool_calls"] = Value::Array(resp.tool_calls.iter().map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.arguments}})).collect());
            }
            s.messages.push(msg);
            // Separate this response's text from the next one in the transcript.
            s.transcript.push(TranscriptEntry { role: "break".into(), text: String::new() });
            s.cost
        };
        inner.emit(AssistantEvent::Cost { total_usd: total });
        if resp.tool_calls.is_empty() || inner.cancelled() {
            // A stopped run leaves tool calls unanswered; answer them so the conversation stays valid.
            if inner.cancelled() {
                let mut s = inner.state.lock().unwrap();
                for c in &resp.tool_calls {
                    s.messages.push(json!({"role": "tool", "tool_call_id": c.id, "content": "Stopped by the user."}));
                }
            }
            return Ok(());
        }
        let mut extra: Vec<Value> = Vec::new();
        for call in &resp.tool_calls {
            if calls >= MAX_TOOL_CALLS || inner.cancelled() {
                let msg = if inner.cancelled() { "Stopped by the user.".to_string() } else { format!("Not run: this run reached its limit of {MAX_TOOL_CALLS} tool calls.") };
                inner.state.lock().unwrap().messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": msg}));
                continue;
            }
            calls += 1;
            let args: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
            inner.emit(AssistantEvent::ToolActivity { summary: tools::summary(&call.name, &args) });
            let outcome = if args.is_null() && call.arguments.trim() != "null" {
                ToolOutcome::Output { text: "Error: the arguments aren't valid JSON.".into(), extra_parts: Vec::new() }
            } else {
                let (image_input, file_input) = caps(inner);
                let mut s = inner.state.lock().unwrap();
                let s = &mut *s;
                let mut ctx = ToolContext { repo: &inner.repo, root: &inner.root, context_md: md.clone(), staging: &mut s.staging, image_input, file_input };
                tools::execute(&mut ctx, &call.name, &args)
            };
            let result = match outcome {
                ToolOutcome::Output { text, mut extra_parts } => {
                    extra.append(&mut extra_parts);
                    text
                }
                ToolOutcome::Ask(questions) => {
                    let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
                    let (tx, rx) = oneshot::channel();
                    inner.state.lock().unwrap().answers.insert(id, tx);
                    inner.emit(AssistantEvent::Questions { request_id: id, questions: questions.clone() });
                    let answers = tokio::select! {
                        a = rx => a.ok(),
                        _ = wait_cancel(&mut cancel_rx) => None,
                    };
                    match answers {
                        Some(a) => {
                            let pairs: Vec<Value> = questions.iter().zip(a.iter().chain(std::iter::repeat(&String::new()))).map(|(q, a)| json!({"question": q.question, "answer": a})).collect();
                            {
                                let mut s = inner.state.lock().unwrap();
                                let summary = questions.iter().zip(a.iter()).map(|(q, a)| format!("{} → {a}", q.question)).collect::<Vec<_>>().join("\n");
                                s.transcript.push(TranscriptEntry { role: "user".into(), text: summary });
                            }
                            serde_json::to_string(&pairs).unwrap_or_default()
                        }
                        None => "The user stopped the run without answering.".into(),
                    }
                }
            };
            inner.state.lock().unwrap().messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": result}));
        }
        if !extra.is_empty() {
            let mut parts = vec![json!({"type": "text", "text": "Content of the attachments read above:"})];
            parts.append(&mut extra);
            inner.state.lock().unwrap().messages.push(json!({"role": "user", "content": parts}));
        }
        if calls >= MAX_TOOL_CALLS {
            inner.emit(AssistantEvent::Notice { text: format!("Stopped after {MAX_TOOL_CALLS} tool calls, the limit for one run.") });
            return Ok(());
        }
    }
}

/// Adds the New Chat hint to an error about the context length.
fn context_hint(mut e: AiErrorInfo) -> AiErrorInfo {
    let m = e.message.to_ascii_lowercase();
    if m.contains("context length") || m.contains("context window") || m.contains("maximum context") || m.contains("too many tokens") {
        e.message.push_str(" This conversation is longer than the model's context window; start a New Chat if requests keep failing.");
    }
    e
}

async fn wait_cancel(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Settings helpers that need the network

fn small_runtime() -> std::result::Result<tokio::runtime::Runtime, AiErrorInfo> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| AiErrorInfo::new(AiErrorKind::Other, e.to_string()))
}

/// Calls `GET /api/v1/key` with `key` (or the stored key) and returns its label and remaining credit.
pub async fn test_key(key: Option<String>) -> std::result::Result<KeyInfo, AiErrorInfo> {
    let provider = Provider::from_env()?;
    let key = match key.filter(|k| !k.trim().is_empty()) {
        Some(k) => k.trim().to_string(),
        None if provider.is_mock() => "mock".into(),
        None => settings::api_key().map(|k| k.0).ok_or_else(|| AiErrorInfo::new(AiErrorKind::NoKey, prompt::NO_KEY_HELP))?,
    };
    provider.key_info(&key).await
}

/// OpenRouter's model list (for the model picker in Settings). Uses the cached list when it is less than a day old.
pub async fn model_list() -> std::result::Result<Vec<ModelInfo>, AiErrorInfo> {
    let provider = Provider::from_env()?;
    model_list_with(&provider, &settings::config_dir(), &settings::load_ai_settings(), models::now()).await
}

/// [`model_list`] with an explicit provider, cache folder and clock (tests). The fetch time is saved with the list,
/// so a model picked from it is found without fetching again.
pub async fn model_list_with(provider: &Provider, cache_dir: &Path, s: &settings::AiSettings, now: i64) -> std::result::Result<Vec<ModelInfo>, AiErrorInfo> {
    if let Some(c) = models::read_model_list(&cache_dir.join("models.json")).filter(|c| c.is_fresh(now)) {
        return Ok(c.list);
    }
    fetch_list(provider, cache_dir, s.blend_input_weight, s.blend_output_weight, now).await
}

/// Blocking form of [`test_key`] for Rust front ends.
pub fn test_key_blocking(key: Option<String>) -> std::result::Result<KeyInfo, AiErrorInfo> {
    small_runtime()?.block_on(test_key(key))
}

/// Blocking form of [`model_list`] for Rust front ends.
pub fn model_list_blocking() -> std::result::Result<Vec<ModelInfo>, AiErrorInfo> {
    small_runtime()?.block_on(model_list())
}

/// For Swift: tests a key; the error is a readable message.
#[cfg_attr(feature = "ffi", uniffi::export(async_runtime = "tokio"))]
pub async fn test_api_key(key: Option<String>) -> Result<KeyInfo> {
    test_key(key).await.map_err(|e| PlannerError::invalid(e.message))
}

/// For Swift: OpenRouter's model list.
#[cfg_attr(feature = "ffi", uniffi::export(async_runtime = "tokio"))]
pub async fn fetch_model_list() -> Result<Vec<ModelInfo>> {
    model_list().await.map_err(|e| PlannerError::invalid(e.message))
}

/// The Expand Spec instruction used when Settings has none.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn default_expand_instruction() -> String {
    settings::DEFAULT_EXPAND_INSTRUCTION.to_string()
}

/// The text explaining the auto rule, with the current weights.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn auto_model_explanation() -> String {
    let s = settings::load_ai_settings();
    models::auto_explanation(s.blend_input_weight, s.blend_output_weight)
}
