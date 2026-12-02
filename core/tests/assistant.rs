// SPDX-License-Identifier: Apache-2.0
//! The assistant engine against the scripted mock provider.

use planner_core::ai::provider::{AiErrorKind, MockResponse, MockScript, MockToolCall, Provider};
use planner_core::ai::models::{self, PriceCache, AUTO_RULE};
use planner_core::ai::{self, AssistantEvent, ChannelListener};
use planner_core::*;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

fn models() -> serde_json::Value {
    json!({"data": [
        {"id": "anthropic/claude-sonnet-5.5", "name": "Sonnet", "created": 1, "context_length": 200000, "pricing": {"prompt": "0.000003", "completion": "0.000015"}, "architecture": {"input_modalities": ["text", "image"]}},
        // Not Auto candidates; picked explicitly in the switching tests.
        {"id": "anthropic/claude-opus-5.5", "name": "Opus", "created": 2, "pricing": {"prompt": "0.000005", "completion": "0.000025"}, "architecture": {"input_modalities": ["text", "image"]}},
        {"id": "openai/gpt-text", "name": "Text only", "created": 3, "context_length": 50, "pricing": {"prompt": "0.000001", "completion": "0.000002"}, "architecture": {"input_modalities": ["text"]}}
    ]})
}

/// Tests share the process environment (`PLANNER_EXPLORER_CONFIG_DIR`), so they run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Env {
    _tmp: tempfile::TempDir,
    repo: Arc<PlannerRepo>,
    root: String,
    config: std::path::PathBuf,
    _serial: std::sync::MutexGuard<'static, ()>,
}

fn env() -> Env {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join(".git")).unwrap();
    std::env::set_var("PLANNER_EXPLORER_KEYRING", "off");
    std::env::set_var("PLANNER_EXPLORER_CONFIG_DIR", tmp.path().join(".config-test"));
    let repo = PlannerRepo::open(tmp.path().to_string_lossy().to_string()).unwrap();
    repo.set_up().unwrap();
    Env { root: repo.root(), repo, config: tmp.path().join(".config-test"), _tmp: tmp, _serial: serial }
}

fn set_model(model: &str) {
    let mut s = settings::load_ai_settings();
    s.model = model.into();
    settings::save_ai_settings(s).unwrap();
}

fn assistant(e: &Env, responses: Vec<MockResponse>) -> (Arc<ai::Assistant>, UnboundedReceiver<AssistantEvent>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let a = ai::Assistant::with_provider(&e.root, Provider::mock(MockScript { models: Some(models()), responses, ..Default::default() }), Arc::new(ChannelListener(tx))).unwrap();
    (a, rx)
}

fn events_until_finished(rx: &mut UnboundedReceiver<AssistantEvent>, mut on: impl FnMut(&AssistantEvent)) -> Vec<AssistantEvent> {
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    while start.elapsed() < Duration::from_secs(10) {
        if let Ok(ev) = rx.try_recv() {
            on(&ev);
            let done = matches!(ev, AssistantEvent::Finished { .. });
            out.push(ev);
            if done {
                return out;
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    panic!("no Finished event: {out:?}");
}

fn call(name: &str, args: serde_json::Value) -> MockToolCall {
    MockToolCall { name: name.into(), arguments: args }
}

#[test]
fn ask_user_waits_for_answers() {
    let e = env();
    let item = e.repo.create_item_for(ItemType::Feature, "Login".into(), None).unwrap().item;
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![call("ask_user", json!({"questions": [{"question": "Which login?", "options": ["Email", "SSO"]}]}))], ..Default::default() },
        MockResponse { text: "Thanks.".into(), ..Default::default() },
    ]);
    a.set_context(Some(item.md_path));
    a.complete_with_ai();
    let a2 = a.clone();
    let evs = events_until_finished(&mut rx, |ev| {
        if let AssistantEvent::Questions { request_id, questions } = ev {
            assert_eq!(questions[0].options, vec!["Email", "SSO"]);
            a2.answer(*request_id, vec!["SSO".into()]);
        }
    });
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::ModelSelected { header } if header.label.starts_with("Auto · anthropic/claude-sonnet-5.5 · $6.00"))));
    let reqs = a.recorded_requests();
    assert!(reqs[1].contains("SSO"), "answer not sent back");
    assert!(reqs[0].contains("Complete with AI"));
    assert!(a.transcript().iter().any(|t| t.role == "assistant" && t.text.contains("Thanks")));
}

#[test]
fn check_progress_refuses_unapproved_items() {
    let e = env();
    let item = e.repo.create_item_for(ItemType::Bug, "Crash".into(), None).unwrap().item;
    let (a, mut rx) = assistant(&e, vec![]);
    a.set_context(Some(item.md_path.clone()));
    a.check_progress();
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Error { error } if error.kind == AiErrorKind::NotApproved && error.message.contains("approve"))));
    assert!(a.recorded_requests().is_empty(), "no request may be sent");
    // Approved: it runs, and may check boxes.
    e.repo.approve(vec![item.md_path.clone()]).unwrap();
    let text = e.repo.read_text(item.md_path.clone()).unwrap();
    let checked = text.replacen("- [ ] Root cause identified", "- [x] Root cause identified", 1);
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![call("write_file", json!({"path": item.md_path, "content": checked}))], ..Default::default() },
        MockResponse { text: "Done.".into(), ..Default::default() },
    ]);
    a.set_context(Some(item.md_path.clone()));
    a.check_progress();
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::ReviewReady { .. })));
    let r = a.accept_all().unwrap();
    assert_eq!(r.written.len(), 1);
    assert!(e.repo.read_text(item.md_path).unwrap().contains("- [x] Root cause identified"));
}

#[test]
fn unapproved_box_checks_are_rejected_and_rules_reach_the_model() {
    let e = env();
    let item = e.repo.create_item_for(ItemType::Task, "Upgrade".into(), None).unwrap().item;
    let text = e.repo.read_text(item.md_path.clone()).unwrap();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![
            call("write_file", json!({"path": item.md_path, "content": text.replacen("- [ ] \n", "- [x] step one\n", 1)})),
            call("write_file", json!({"path": ".plans/tasks/AGENTS.md", "content": "x"})),
            call("read_file", json!({"path": "../../etc/passwd"})),
            call("write_file", json!({"path": "src/main.rs", "content": "x"})),
        ], ..Default::default() },
        MockResponse { text: "ok".into(), ..Default::default() },
    ]);
    a.set_context(Some(item.md_path));
    a.send("go".into());
    events_until_finished(&mut rx, |_| {});
    let req = &a.recorded_requests()[1];
    assert!(req.contains("no checklist box may be checked"));
    assert!(req.contains("maintained by the app"));
    assert!(req.contains("outside the repo"));
    assert!(a.current_review().is_none());
    assert!(a.recorded_requests()[0].contains("Never change `approved`"));
}

#[test]
fn tool_calls_are_capped_at_40() {
    let e = env();
    let many: Vec<MockToolCall> = (0..45).map(|_| call("list_dir", json!({"path": ""}))).collect();
    let (a, mut rx) = assistant(&e, vec![MockResponse { tool_calls: many, ..Default::default() }, MockResponse { text: "never".into(), ..Default::default() }]);
    a.send("list".into());
    let evs = events_until_finished(&mut rx, |_| {});
    let tools = evs.iter().filter(|e| matches!(e, AssistantEvent::ToolActivity { .. })).count();
    assert_eq!(tools, 40);
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Notice { text } if text.contains("40"))));
    assert_eq!(a.recorded_requests().len(), 1);
}

#[test]
fn errors_keep_the_conversation_and_retry_works() {
    let e = env();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { status: Some(402), ..Default::default() },
        MockResponse { text: "Back again.".into(), cost: 0.25, ..Default::default() },
    ]);
    a.send("hello".into());
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Error { error } if error.kind == AiErrorKind::OutOfCredit && !error.link.is_empty())));
    a.retry();
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Cost { total_usd } if (*total_usd - 0.25).abs() < 1e-9)));
    let reqs = a.recorded_requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[1].contains("hello"), "the conversation was lost");
}

#[test]
fn new_items_are_proposed_and_created_on_accept() {
    let e = env();
    std::fs::write(e.repo.absolute("spec.md".into()).unwrap(), "# App\n").unwrap();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![call("new_item", json!({"type": "feature", "title": "Sign in", "body": "## Summary\n\nUsers sign in.\n\n- [ ] Email login"}))], ..Default::default() },
        MockResponse { text: "Proposed one feature.".into(), ..Default::default() },
    ]);
    a.set_context(Some("spec.md".into()));
    a.send("suggest features".into());
    events_until_finished(&mut rx, |_| {});
    let review = a.current_review().unwrap();
    assert_eq!(review.files.len(), 1);
    assert!(review.files[0].is_new);
    assert!(review.files[0].path.starts_with(".plans/features/FEAT-"));
    assert!(e.repo.all_items(ItemFilter::All).is_empty(), "created before accept");
    let r = a.accept_all().unwrap();
    assert_eq!(r.created_items.len(), 1);
    let items = e.repo.all_items(ItemFilter::All);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Sign in");
    assert_eq!(items[0].approved, Some(false));
}

#[test]
fn changed_on_disk_is_reported_not_overwritten() {
    let e = env();
    let item = e.repo.create_item_for(ItemType::Feature, "X".into(), None).unwrap().item;
    let text = e.repo.read_text(item.md_path.clone()).unwrap();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![call("edit_file", json!({"path": item.md_path, "old": "## Design notes", "new": "## Design notes\n\nUse OAuth."}))], ..Default::default() },
        MockResponse { text: "ok".into(), ..Default::default() },
    ]);
    a.set_context(Some(item.md_path.clone()));
    a.send("go".into());
    events_until_finished(&mut rx, |_| {});
    e.repo.write_text(item.md_path.clone(), format!("{text}\nEdited elsewhere.\n")).unwrap();
    let review = a.current_review().unwrap();
    assert!(review.files[0].changed_on_disk);
    let r = a.accept_all().unwrap();
    assert_eq!(r.conflicts, vec![item.md_path.clone()]);
    assert!(e.repo.read_text(item.md_path).unwrap().contains("Edited elsewhere."));
}

/// An approved feature with one open box, its status and box hunks kept apart so they don't merge.
const APPROVED: &str = "---\nid: FEAT-0001\ntype: feature\ntitle: X\nstatus: partial\nimplementation: partial\napproved: yes\napproved-on: 2026-11-01\npriority: medium\ncreated: 2026-11-01\nupdated: 2026-11-01\nattachments: []\n---\n\n# X\n\n## Summary\n\nOne.\n\nTwo.\n\nThree.\n\n## Requirements\n\n- [x] a\n- [ ] b\n";

fn partial_accept_run(e: &Env) -> (Arc<ai::Assistant>, String) {
    let rel = ".plans/features/FEAT-0001-x/README.md".to_string();
    e.repo.write_text(rel.clone(), APPROVED.into()).unwrap();
    let proposed = APPROVED.replace("status: partial\nimplementation: partial", "status: done\nimplementation: done").replace("- [ ] b", "- [x] b");
    let (a, mut rx) = assistant(e, vec![
        MockResponse { tool_calls: vec![call("write_file", json!({"path": rel, "content": proposed}))], ..Default::default() },
        MockResponse { text: "Done.".into(), ..Default::default() },
    ]);
    a.set_context(Some(rel.clone()));
    a.check_progress();
    events_until_finished(&mut rx, |_| {});
    (a, rel)
}

#[test]
fn a_partial_accept_that_breaks_the_rules_is_refused() {
    let e = env();
    let (a, rel) = partial_accept_run(&e);
    let review = a.current_review().unwrap();
    let f = &review.files[0];
    assert_eq!(f.hunks.len(), 2, "{:?}", f.hunks);
    let status_hunk = f.hunks.iter().find(|h| h.lines.iter().any(|l| l.tag == "+" && l.text == "status: done")).unwrap().index;
    let r = a.apply_review(vec![ai::staging::FileDecision { path: rel.clone(), accepted_hunks: vec![status_hunk] }]).unwrap();
    assert!(r.written.is_empty());
    assert_eq!(r.refused.len(), 1);
    assert_eq!(r.refused[0].path, rel);
    assert!(r.refused[0].reason.contains("every box checked"), "{}", r.refused[0].reason);
    assert_eq!(e.repo.read_text(rel.clone()).unwrap(), APPROVED);
    // Both hunks: written.
    let (a, rel) = partial_accept_run(&e);
    let r = a.accept_all().unwrap();
    assert_eq!(r.written, vec![rel.clone()]);
    assert!(r.refused.is_empty());
    assert!(e.repo.read_text(rel).unwrap().contains("status: done"));
}

#[test]
fn a_rejected_new_item_is_not_created() {
    let e = env();
    std::fs::write(e.repo.absolute("spec.md".into()).unwrap(), "# App\n").unwrap();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![call("new_item", json!({"type": "feature", "title": "Sign in", "body": "- [ ] Email login"}))], ..Default::default() },
        MockResponse { text: "ok".into(), ..Default::default() },
    ]);
    a.set_context(Some("spec.md".into()));
    a.send("suggest".into());
    events_until_finished(&mut rx, |_| {});
    let path = a.current_review().unwrap().files[0].path.clone();
    let r = a.apply_review(vec![ai::staging::FileDecision { path: path.clone(), accepted_hunks: vec![] }]).unwrap();
    assert_eq!(r.skipped, vec![path]);
    assert!(r.created_items.is_empty() && r.written.is_empty());
    assert!(e.repo.all_items(ItemFilter::All).is_empty());
}

#[test]
fn read_attachment_gives_text_and_images() {
    let e = env();
    let item = e.repo.create_item_for(ItemType::Bug, "Doc bug".into(), None).unwrap().item;
    e.repo.add_attachment_bytes(item.md_path.clone(), "spec.docx".into(), testdata::docx("Attached requirement text")).unwrap();
    e.repo.add_attachment_bytes(item.md_path.clone(), "shot.png".into(), testdata::png()).unwrap();
    e.repo.add_attachment_bytes(item.md_path.clone(), "old.xls".into(), vec![0xd0, 0xcf]).unwrap();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![
            call("read_attachment", json!({"path": "attachments/spec.docx"})),
            call("read_attachment", json!({"path": "images/shot.png"})),
            call("read_attachment", json!({"path": "attachments/old.xls"})),
        ], ..Default::default() },
        MockResponse { text: "ok".into(), ..Default::default() },
    ]);
    a.set_context(Some(item.md_path));
    a.send("read them".into());
    events_until_finished(&mut rx, |_| {});
    let req = &a.recorded_requests()[1];
    assert!(req.contains("Attached requirement text"));
    assert!(req.contains("data:image/png;base64,"), "image part missing (the model takes images)");
    assert!(req.contains("not supported"));
}

fn assistant_with(e: &Env, script: MockScript) -> (Arc<ai::Assistant>, UnboundedReceiver<AssistantEvent>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let a = ai::Assistant::with_provider(&e.root, Provider::mock(script), Arc::new(ChannelListener(tx))).unwrap();
    (a, rx)
}

fn ok(text: &str) -> MockResponse {
    MockResponse { text: text.into(), ..Default::default() }
}

/// Collects events until one matches `want` (or panics after 10 s).
fn events_until(rx: &mut UnboundedReceiver<AssistantEvent>, want: impl Fn(&AssistantEvent) -> bool) -> Vec<AssistantEvent> {
    let start = std::time::Instant::now();
    let mut out = Vec::new();
    while start.elapsed() < Duration::from_secs(10) {
        if let Ok(ev) = rx.try_recv() {
            let done = want(&ev);
            out.push(ev);
            if done {
                return out;
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    panic!("expected event never came: {out:?}");
}

fn drain(rx: &mut UnboundedReceiver<AssistantEvent>, wait: Duration) -> Vec<AssistantEvent> {
    std::thread::sleep(wait);
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        out.push(ev);
    }
    out
}

fn model_of(req: &str) -> String {
    serde_json::from_str::<serde_json::Value>(req).unwrap()["model"].as_str().unwrap_or_default().to_string()
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

fn info(id: &str) -> models::ModelInfo {
    models::ModelInfo { id: id.into(), name: id.into(), created: 1, prompt_price: 0.000003, completion_price: 0.000015, context_length: 0, image_input: true, file_input: false }
}

// FEAT-trusty-robin-K62K: a fresh prices.json written under the old rule (Opus, no `rule` field) is replaced.
#[test]
fn old_rule_cache_is_refetched_once() {
    let e = env();
    std::fs::create_dir_all(&e.config).unwrap();
    std::fs::write(e.config.join("prices.json"), serde_json::to_string(&json!({"fetched_at": models::now() - 60, "choice": info("anthropic/claude-opus-5.5")})).unwrap()).unwrap();
    let (a, mut rx) = assistant(&e, vec![ok("hi")]);
    a.send("hello".into());
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::ModelSelected { header } if header.model_id == "anthropic/claude-sonnet-5.5")), "{evs:?}");
    assert_eq!(a.provider().models_fetches(), 1);
    let cache = models::read_cache(&e.config.join("prices.json")).unwrap();
    assert_eq!(cache.rule, AUTO_RULE);
    assert!(std::fs::read_to_string(e.config.join("prices.json")).unwrap().contains("\"rule\": 2"));
    // The old-rule choice isn't used even when the refetch fails.
    std::fs::write(e.config.join("prices.json"), serde_json::to_string(&json!({"fetched_at": models::now() - 60, "choice": info("anthropic/claude-opus-5.5")})).unwrap()).unwrap();
    let (a, mut rx) = assistant_with(&e, MockScript { models: None, responses: vec![ok("never")], ..Default::default() });
    a.send("hello".into());
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Error { .. })));
    assert!(!evs.iter().any(|e| matches!(e, AssistantEvent::ModelSelected { .. })));
}

// BUG-kind-narwhal-3X5U D6: a picked model missing from a stale models.json is fetched once and gets real details.
#[test]
fn picked_model_refreshes_a_stale_list() {
    let e = env();
    let dir = e.config.clone();
    std::fs::create_dir_all(&dir).unwrap();
    let now = 1_800_000_000;
    models::write_model_list(&dir.join("models.json"), &[info("anthropic/claude-sonnet-5.5")], now - 2 * models::CACHE_SECONDS).unwrap();
    let provider = Provider::mock(MockScript { models: Some(models()), ..Default::default() });
    let s = settings::AiSettings { model: "openai/gpt-text".into(), ..Default::default() };
    let (m, header) = rt().block_on(ai::select_model(&provider, &s, &dir, now)).unwrap();
    assert_eq!(provider.models_fetches(), 1);
    assert!((m.prompt_price - 0.000001).abs() < 1e-12);
    assert!(!m.image_input);
    assert!(header.blended_per_million.is_some());
    // Fresh now and containing the id: no second fetch.
    let _ = rt().block_on(ai::select_model(&provider, &s, &dir, now + 60)).unwrap();
    assert_eq!(provider.models_fetches(), 1);
}

#[test]
fn picked_model_in_a_fresh_list_needs_no_fetch() {
    let e = env();
    let dir = e.config.clone();
    std::fs::create_dir_all(&dir).unwrap();
    let now = 1_800_000_000;
    models::write_model_list(&dir.join("models.json"), &[info("openai/gpt-text")], now - 60).unwrap();
    let provider = Provider::mock(MockScript { models: Some(models()), ..Default::default() });
    let s = settings::AiSettings { model: "openai/gpt-text".into(), ..Default::default() };
    let (m, _) = rt().block_on(ai::select_model(&provider, &s, &dir, now)).unwrap();
    assert_eq!(m.id, "openai/gpt-text");
    assert_eq!(provider.models_fetches(), 0);
}

#[test]
fn model_list_then_pick_fetches_once() {
    let e = env();
    let dir = e.config.clone();
    let now = 1_800_000_000;
    let provider = Provider::mock(MockScript { models: Some(models()), ..Default::default() });
    let s = settings::AiSettings::default();
    let list = rt().block_on(ai::model_list_with(&provider, &dir, &s, now)).unwrap();
    assert_eq!(list.len(), 3);
    let picked = settings::AiSettings { model: "anthropic/claude-opus-5.5".into(), ..Default::default() };
    let (m, _) = rt().block_on(ai::select_model(&provider, &picked, &dir, now + 5)).unwrap();
    assert!((m.prompt_price - 0.000005).abs() < 1e-12);
    assert_eq!(provider.models_fetches(), 1);
    // A failing fetch for an id nobody lists falls back to the placeholder, with the notice.
    let failing = Provider::mock(MockScript { models: None, ..Default::default() });
    let unknown = settings::AiSettings { model: "x/unknown".into(), ..Default::default() };
    let (m, header) = rt().block_on(ai::select_model(&failing, &unknown, &dir, now + 5)).unwrap();
    assert_eq!(m.prompt_price, 0.0);
    assert!(header.cached_notice.unwrap().contains("Couldn't load details for x/unknown"));
}

// D4: switching models.
#[test]
fn setting_change_before_any_send_clears_the_model() {
    let e = env();
    let (a, mut rx) = assistant(&e, vec![]);
    set_model("openai/gpt-text");
    a.model_setting_changed();
    let evs = events_until(&mut rx, |e| matches!(e, AssistantEvent::ModelCleared { .. }));
    assert!(matches!(evs.last(), Some(AssistantEvent::ModelCleared { auto_mode: false, label }) if label == "openai/gpt-text"));
    assert_eq!(a.provider().models_fetches(), 0);
}

#[test]
fn unchanged_setting_does_nothing() {
    let e = env();
    let (a, mut rx) = assistant(&e, vec![ok("hi")]);
    a.send("hello".into());
    events_until_finished(&mut rx, |_| {});
    let fetches = a.provider().models_fetches();
    a.model_setting_changed();
    assert!(drain(&mut rx, Duration::from_millis(200)).is_empty());
    assert_eq!(a.provider().models_fetches(), fetches);
}

#[test]
fn switching_keeps_the_conversation() {
    let e = env();
    let (a, mut rx) = assistant(&e, vec![MockResponse { text: "first".into(), cost: 0.5, ..Default::default() }, MockResponse { text: "second".into(), cost: 0.25, ..Default::default() }]);
    a.send("remember the word kiwi".into());
    events_until_finished(&mut rx, |_| {});
    set_model("anthropic/claude-opus-5.5");
    a.model_setting_changed();
    let evs = events_until(&mut rx, |e| matches!(e, AssistantEvent::Notice { .. }));
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::ModelSelected { header } if header.model_id == "anthropic/claude-opus-5.5" && !header.auto_mode)));
    assert!(matches!(evs.last(), Some(AssistantEvent::Notice { text }) if text == "Switched to anthropic/claude-opus-5.5."));
    assert_eq!(a.model_header().unwrap().model_id, "anthropic/claude-opus-5.5");
    a.send("which word?".into());
    let evs = events_until_finished(&mut rx, |_| {});
    let reqs = a.recorded_requests();
    assert_eq!(model_of(&reqs[0]), "anthropic/claude-sonnet-5.5");
    assert_eq!(model_of(&reqs[1]), "anthropic/claude-opus-5.5");
    assert!(reqs[1].contains("remember the word kiwi") && reqs[1].contains("first"), "history lost");
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Cost { total_usd } if (*total_usd - 0.75).abs() < 1e-9)), "cost reset");
    assert!(a.transcript().iter().any(|t| t.role == "notice" && t.text.starts_with("Switched to")));
    // Back to Auto: it picks Sonnet again.
    set_model("auto");
    a.model_setting_changed();
    let evs = events_until(&mut rx, |e| matches!(e, AssistantEvent::Notice { .. }));
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::ModelSelected { header } if header.auto_mode && header.model_id == "anthropic/claude-sonnet-5.5")));
}

#[test]
fn switching_to_auto_with_the_same_model_adds_no_notice() {
    let e = env();
    set_model("anthropic/claude-sonnet-5.5");
    let (a, mut rx) = assistant(&e, vec![ok("hi")]);
    a.send("hello".into());
    events_until_finished(&mut rx, |_| {});
    set_model("auto");
    a.model_setting_changed();
    let evs = events_until(&mut rx, |e| matches!(e, AssistantEvent::ModelSelected { .. }));
    assert!(matches!(evs.last(), Some(AssistantEvent::ModelSelected { header }) if header.label.starts_with("Auto · anthropic/claude-sonnet-5.5")));
    assert!(!drain(&mut rx, Duration::from_millis(200)).iter().any(|e| matches!(e, AssistantEvent::Notice { .. })));
}

#[test]
fn switching_during_a_run_waits_for_the_reply() {
    let e = env();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![call("ask_user", json!({"questions": [{"question": "Which?", "options": ["A", "B"]}]}))], ..Default::default() },
        ok("done"),
        ok("next"),
    ]);
    a.send("start".into());
    let evs = events_until(&mut rx, |e| matches!(e, AssistantEvent::Questions { .. }));
    let Some(AssistantEvent::Questions { request_id, .. }) = evs.last() else { unreachable!() };
    set_model("anthropic/claude-opus-5.5");
    a.model_setting_changed();
    events_until(&mut rx, |e| matches!(e, AssistantEvent::Notice { text } if text == "Switching to anthropic/claude-opus-5.5 after this reply."));
    a.answer(*request_id, vec!["A".into()]);
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Notice { text } if text == "Switched to anthropic/claude-opus-5.5.")), "{evs:?}");
    a.send("more".into());
    events_until_finished(&mut rx, |_| {});
    let reqs = a.recorded_requests();
    assert_eq!(reqs.iter().map(|r| model_of(r)).collect::<Vec<_>>(), vec!["anthropic/claude-sonnet-5.5", "anthropic/claude-sonnet-5.5", "anthropic/claude-opus-5.5"]);
}

#[test]
fn history_is_adapted_to_the_new_models_capabilities() {
    let e = env();
    let item = e.repo.create_item_for(ItemType::Bug, "Shot".into(), None).unwrap().item;
    e.repo.add_attachment_bytes(item.md_path.clone(), "shot.png".into(), testdata::png()).unwrap();
    let (a, mut rx) = assistant(&e, vec![
        MockResponse { tool_calls: vec![call("read_attachment", json!({"path": "images/shot.png"}))], ..Default::default() },
        ok("seen"),
        ok("text only"),
        ok("back"),
    ]);
    a.set_context(Some(item.md_path));
    a.send("look".into());
    events_until_finished(&mut rx, |_| {});
    assert!(a.recorded_requests()[1].contains("data:image/png;base64,"));
    assert!(!a.recorded_requests()[1].contains("_name"), "private key sent");
    set_model("openai/gpt-text");
    a.model_setting_changed();
    let evs = events_until(&mut rx, |e| matches!(e, AssistantEvent::Notice { .. }));
    // The text-only model's context window (50) is smaller than the conversation.
    assert!(matches!(evs.last(), Some(AssistantEvent::Notice { text }) if text.contains("longer than its context window (50)")), "{evs:?}");
    a.send("again".into());
    events_until_finished(&mut rx, |_| {});
    let req = &a.recorded_requests()[2];
    assert!(!req.contains("data:image/png"), "image sent to a text-only model");
    assert!(req.contains("[image shot.png not sent: openai/gpt-text doesn't accept images]"));
    set_model("auto");
    a.model_setting_changed();
    events_until(&mut rx, |e| matches!(e, AssistantEvent::Notice { .. }));
    a.send("and now".into());
    events_until_finished(&mut rx, |_| {});
    assert!(a.recorded_requests()[3].contains("data:image/png;base64,"), "the stored history lost the image");
}

#[test]
fn a_failed_switch_keeps_the_old_model() {
    let e = env();
    std::fs::create_dir_all(&e.config).unwrap();
    let cache = PriceCache { fetched_at: models::now(), choice: Some(info("anthropic/claude-sonnet-5.5")), candidates: vec![], blend_input_weight: 3.0, blend_output_weight: 1.0, rule: AUTO_RULE };
    models::write_cache(&e.config.join("prices.json"), &cache).unwrap();
    let (a, mut rx) = assistant_with(&e, MockScript { models: None, responses: vec![ok("one"), ok("two")], ..Default::default() });
    a.send("hello".into());
    events_until_finished(&mut rx, |_| {});
    set_model("x/unknown");
    a.model_setting_changed();
    let evs = events_until(&mut rx, |e| matches!(e, AssistantEvent::Error { .. }));
    assert!(matches!(evs.last(), Some(AssistantEvent::Error { error }) if error.message.starts_with("Couldn't switch to x/unknown")));
    a.send("still there?".into());
    events_until_finished(&mut rx, |_| {});
    assert_eq!(model_of(&a.recorded_requests()[1]), "anthropic/claude-sonnet-5.5");
}

// FEAT-fair-clover-UR5X: Expand Spec sends the instruction plus the fixed suffix, with the context block.
#[test]
fn expand_sends_the_instruction_and_rules() {
    let e = env();
    let item = e.repo.create_item_for(ItemType::Feature, "Export".into(), None).unwrap().item;
    let mut s = settings::load_ai_settings();
    s.expand_instruction = "List every edge case.".into();
    settings::save_ai_settings(s).unwrap();
    let (a, mut rx) = assistant(&e, vec![ok("ok")]);
    a.set_context(Some(item.md_path.clone()));
    a.expand_spec();
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Started { action } if action == "expand")));
    let req: serde_json::Value = serde_json::from_str(&a.recorded_requests()[0]).unwrap();
    let user = req["messages"][1]["content"].as_str().unwrap();
    assert!(user.contains(&format!("The current item is `{}`", item.md_path)), "no context block");
    assert!(user.contains("List every edge case.\n\nThe file is `"));
    assert!(user.ends_with("Don't check any boxes and don't change approval."));
    assert_eq!(a.transcript().iter().find(|t| t.role == "user").unwrap().text, "List every edge case.");
    // Without an item there is nothing to expand.
    let (a, mut rx) = assistant(&e, vec![]);
    a.expand_spec();
    let evs = events_until_finished(&mut rx, |_| {});
    assert!(evs.iter().any(|e| matches!(e, AssistantEvent::Error { error } if error.message.contains("to expand"))));
}

// D4: Retry after a switch uses the new model.
#[test]
fn retry_after_a_switch_uses_the_new_model() {
    let e = env();
    let (a, mut rx) = assistant(&e, vec![MockResponse { status: Some(500), ..Default::default() }, ok("recovered")]);
    a.send("hello".into());
    events_until_finished(&mut rx, |_| {});
    set_model("anthropic/claude-opus-5.5");
    a.model_setting_changed();
    events_until(&mut rx, |e| matches!(e, AssistantEvent::Notice { text } if text.starts_with("Switched to")));
    a.retry();
    events_until_finished(&mut rx, |_| {});
    let reqs = a.recorded_requests();
    assert_eq!(model_of(&reqs[0]), "anthropic/claude-sonnet-5.5");
    assert_eq!(model_of(&reqs[1]), "anthropic/claude-opus-5.5");
    assert!(reqs[1].contains("hello"));
}
