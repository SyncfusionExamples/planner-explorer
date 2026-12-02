// SPDX-License-Identifier: Apache-2.0
//! The self-test scenario of spec 10.2, shared by every front end's `--selftest`. It runs against the core with
//! the mock AI provider, so it needs no key and no network.

use crate::ai::models;
use crate::ai::provider::{MockResponse, MockScript, MockToolCall, Provider};
use crate::ai::{self, AssistantEvent, ChannelListener};
use crate::model::*;
use crate::planning::ItemFilter;
use crate::{settings, testdata, PlannerRepo};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SelftestStep {
    pub number: u32,
    pub name: String,
    pub passed: bool,
    /// Why it failed (empty when it passed).
    pub reason: String,
}

impl SelftestStep {
    /// `PASS 1 Set Up …` or `FAIL 1 Set Up … <reason>`.
    pub fn line(&self) -> String {
        if self.passed {
            format!("PASS {} {}", self.number, self.name)
        } else {
            format!("FAIL {} {}: {}", self.number, self.name, self.reason)
        }
    }
}

type StepResult = std::result::Result<(), String>;

fn check(cond: bool, msg: impl Into<String>) -> StepResult {
    if cond {
        Ok(())
    } else {
        Err(msg.into())
    }
}

fn e<T, E: std::fmt::Display>(r: std::result::Result<T, E>) -> std::result::Result<T, String> {
    r.map_err(|x| x.to_string())
}

struct Ctx {
    root: PathBuf,
    repo: Arc<PlannerRepo>,
    feature: Option<ItemSummary>,
    bug: Option<ItemSummary>,
    task: Option<ItemSummary>,
    scratch: PathBuf,
}

/// Runs the scenario. `repo` is an existing folder to use (it should be empty or a throwaway copy); without it
/// a temporary repo is created. Each finished step is passed to `on_step` as it completes.
pub fn run(repo: Option<&Path>, on_step: &mut dyn FnMut(&SelftestStep)) -> Vec<SelftestStep> {
    let mut steps = Vec::new();
    let tmp = std::env::temp_dir().join(format!("planner-explorer-selftest-{}", crate::util::random_u64()));
    let root = match repo {
        Some(r) => r.to_path_buf(),
        None => tmp.join("repo"),
    };
    let config = tmp.join("config");
    let scratch = tmp.join("scratch");
    for d in [&root, &config, &scratch] {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::create_dir_all(root.join(".git"));
    let _ = std::fs::create_dir_all(root.join("src"));
    let _ = std::fs::write(root.join("src/main.rs"), "fn main() {}\n");
    // A private config folder and no secret store: the self-test never touches the user's settings or key.
    std::env::set_var("PLANNER_EXPLORER_CONFIG_DIR", &config);
    std::env::set_var("PLANNER_EXPLORER_KEYRING", "off");

    let repo_obj = match PlannerRepo::open(root.to_string_lossy().to_string()) {
        Ok(r) => r,
        Err(err) => {
            let s = SelftestStep { number: 1, name: "Open the repo".into(), passed: false, reason: err.to_string() };
            on_step(&s);
            return vec![s];
        }
    };
    let mut ctx = Ctx { root: root.clone(), repo: repo_obj, feature: None, bug: None, task: None, scratch };
    let all: Vec<(&str, fn(&mut Ctx) -> StepResult)> = vec![
        ("Set Up creates spec.md and .plans/{features,bugs,tasks}", step1),
        ("New items land in .plans/<type> with src/ selected", step2),
        ("Ids are unique and match the id format", step3),
        ("Approve and Revoke", step4),
        ("The done filter hides a done feature and a fixed bug", step5),
        ("Attachments of an item and of spec.md, and reconciling", step6),
        ("Pasting image bytes creates images/pasted-*.png", step7),
        ("Mock AI run: staged diff, partial accept, approval protection", step8),
        ("Auto model choice and the 24-hour price cache", step9),
        ("Web toggle off removes the web plugin", step10),
    ];
    for (i, (name, f)) in all.into_iter().enumerate() {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut ctx))).unwrap_or_else(|_| Err("panicked".into()));
        let s = SelftestStep { number: i as u32 + 1, name: name.into(), passed: r.is_ok(), reason: r.err().unwrap_or_default() };
        on_step(&s);
        steps.push(s);
    }
    if repo.is_none() {
        let _ = std::fs::remove_dir_all(&tmp);
    } else {
        let _ = std::fs::remove_dir_all(tmp.join("config"));
        let _ = std::fs::remove_dir_all(tmp.join("scratch"));
    }
    steps
}

/// Runs the scenario and prints `PASS`/`FAIL` lines to stdout. Returns true when every step passed.
pub fn run_and_print(repo: Option<&Path>) -> bool {
    use std::io::Write;
    let steps = run(repo, &mut |s| {
        println!("{}", s.line());
        let _ = std::io::stdout().flush();
    });
    let ok = steps.iter().all(|s| s.passed);
    println!("{}", if ok { "Self-test passed." } else { "Self-test FAILED." });
    ok
}

/// For Swift: runs the scenario and returns the steps.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn run_selftest(repo: Option<String>) -> Vec<SelftestStep> {
    run(repo.as_deref().map(Path::new), &mut |_| {})
}

fn step1(c: &mut Ctx) -> StepResult {
    e(c.repo.set_up())?;
    check(c.root.join("spec.md").is_file(), "spec.md missing")?;
    let spec = e(std::fs::read_to_string(c.root.join("spec.md")))?;
    for h in ["## Purpose", "## Users", "## Requirements", "## Architecture", "## Milestones"] {
        check(spec.contains(h), format!("spec.md has no {h} heading"))?;
    }
    for t in ["features", "bugs", "tasks"] {
        for f in ["AGENTS.md", "CLAUDE.md", ".planner.toml"] {
            check(c.root.join(".plans").join(t).join(f).is_file(), format!(".plans/{t}/{f} missing"))?;
        }
    }
    let agents = e(std::fs::read_to_string(c.root.join(".plans/features/AGENTS.md")))?;
    check(agents.contains("<!-- planner:begin v6"), "AGENTS.md lacks the planner:begin v6 block")?;
    Ok(())
}

fn step2(c: &mut Ctx) -> StepResult {
    for (t, folder) in [(ItemType::Feature, ".plans/features"), (ItemType::Bug, ".plans/bugs"), (ItemType::Task, ".plans/tasks")] {
        let r = e(c.repo.create_item_for(t, format!("Self-test {}", t.as_str()), Some("src".into())))?;
        check(r.item.folder == folder, format!("the {} went to {} instead of {folder}", t.as_str(), r.item.folder))?;
        match t {
            ItemType::Feature => c.feature = Some(r.item),
            ItemType::Bug => c.bug = Some(r.item),
            ItemType::Task => c.task = Some(r.item),
        }
    }
    Ok(())
}

fn step3(c: &mut Ctx) -> StepResult {
    let ids: Vec<String> = [&c.feature, &c.bug, &c.task].iter().filter_map(|i| i.as_ref().and_then(|i| i.id.clone())).collect();
    check(ids.len() == 3, "an item has no id")?;
    let re = regex::Regex::new(r"^(FEAT|BUG|TASK)-[a-z]{2,12}-[a-z]{2,12}-[A-Z0-9]{4}$").unwrap();
    for id in &ids {
        check(re.is_match(id), format!("{id} doesn't match the id format"))?;
        let code = id.rsplit('-').next().unwrap_or("");
        check(code.chars().any(|c| c.is_ascii_digit()), format!("{id}: the code has no digit"))?;
    }
    let mut u = ids.clone();
    u.sort();
    u.dedup();
    check(u.len() == ids.len(), "duplicate ids")?;
    check(c.repo.duplicate_ids().is_empty(), "the repo reports duplicate ids")
}

fn step4(c: &mut Ctx) -> StepResult {
    let f = c.feature.clone().ok_or("no feature")?;
    let id = f.id.clone().unwrap();
    let a = e(c.repo.approve(vec![id.clone()]))?;
    check(a[0].approved == Some(true), "approved isn't yes")?;
    check(a[0].approved_on.as_deref() == Some(crate::util::today().as_str()), "approved-on isn't today")?;
    let r = e(c.repo.revoke(vec![id]))?;
    check(r[0].approved == Some(false), "approved isn't no after revoke")?;
    check(r[0].approved_on.is_none(), "approved-on is still there after revoke")?;
    let text = e(c.repo.read_text(f.md_path))?;
    check(!text.contains("approved-on"), "approved-on is still in the file")
}

fn step5(c: &mut Ctx) -> StepResult {
    let f = c.feature.clone().ok_or("no feature")?;
    let b = c.bug.clone().ok_or("no bug")?;
    e(c.repo.set_status(f.md_path.clone(), "done".into()))?;
    e(c.repo.set_status(b.md_path.clone(), "fixed".into()))?;
    let open = c.repo.all_items(ItemFilter::Open);
    check(!open.iter().any(|i| i.md_path == f.md_path), "the done feature is still listed under Open")?;
    check(!open.iter().any(|i| i.md_path == b.md_path), "the fixed bug is still listed under Open")?;
    let done = c.repo.all_items(ItemFilter::Done);
    check(done.iter().any(|i| i.md_path == f.md_path) && done.iter().any(|i| i.md_path == b.md_path), "Done doesn't list them")?;
    check(c.repo.all_items(ItemFilter::All).len() >= 3, "All lost items")?;
    // Put them back so later steps work on open items.
    e(c.repo.set_status(f.md_path, "proposed".into()))?;
    e(c.repo.set_status(b.md_path, "open".into()))?;
    Ok(())
}

fn step6(c: &mut Ctx) -> StepResult {
    let files = [("report.pdf", testdata::pdf("Self-test PDF")), ("screen.png", testdata::png()), ("notes.docx", testdata::docx("Self-test document")), ("logs.zip", testdata::zip(&[("a.txt", "hello")]))];
    for (name, bytes) in &files {
        e(std::fs::write(c.scratch.join(name), bytes))?;
    }
    let task = c.task.clone().ok_or("no task")?;
    for owner in [task.md_path.clone(), "spec.md".to_string()] {
        for (name, _) in &files {
            let added = e(c.repo.add_attachment(owner.clone(), c.scratch.join(name).to_string_lossy().to_string()))?;
            let expect = if name.ends_with(".png") { format!("images/{name}") } else { format!("attachments/{name}") };
            check(added.info.file == expect, format!("{name} was stored as {} for {owner}", added.info.file))?;
            check(Path::new(&added.absolute_path).is_file(), format!("{name} isn't on disk"))?;
        }
        let list = e(c.repo.list_attachments(owner.clone()))?;
        check(list.len() == 4, format!("{owner} lists {} attachments, expected 4", list.len()))?;
        // Reconcile after a manual delete.
        let gone = e(c.repo.attachment_path(owner.clone(), "attachments/logs.zip".into()))?;
        e(std::fs::remove_file(gone))?;
        let list = e(c.repo.reconcile_attachments(owner.clone()))?;
        check(list.len() == 3 && !list.iter().any(|a| a.file.ends_with("logs.zip")), format!("{owner}: reconciling didn't drop the deleted file"))?;
    }
    check(c.root.join("spec-assets/attachments.yaml").is_file(), "spec-assets/attachments.yaml missing")?;
    check(c.root.join("spec-assets/images/screen.png").is_file(), "spec-assets/images/screen.png missing")?;
    Ok(())
}

fn step7(c: &mut Ctx) -> StepResult {
    let task = c.task.clone().ok_or("no task")?;
    let a = e(c.repo.paste_image(task.md_path.clone(), testdata::png()))?;
    let name = Path::new(&a.info.file).file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    check(a.info.file.starts_with("images/pasted-") && name.ends_with(".png"), format!("pasted image saved as {}", a.info.file))?;
    check(a.markdown.starts_with("![](images/pasted-"), "the inserted Markdown isn't an inline image")?;
    let re = regex::Regex::new(r"^pasted-\d{8}-\d{6}(-\d+)?\.png$").unwrap();
    check(re.is_match(&name), format!("{name} doesn't follow pasted-<yyyyMMdd-HHmmss>.png"))
}

/// The proposed text: two changes far apart, so the diff has two hunks.
fn two_changes(text: &str) -> String {
    let first = text.replacen("<!-- One or two sentences: what this feature does and who it is for. -->", "Self-test summary written by the mock AI.", 1);
    first.replacen("<!-- Agents append one dated entry per work session, newest last. -->", "<!-- Agents append one dated entry per work session, newest last. -->\n\nSelf-test log line.", 1)
}

fn wait_finished(rx: &mut tokio::sync::mpsc::UnboundedReceiver<AssistantEvent>) -> std::result::Result<Vec<AssistantEvent>, String> {
    let start = std::time::Instant::now();
    let mut events = Vec::new();
    while start.elapsed() < Duration::from_secs(20) {
        match rx.try_recv() {
            Ok(ev) => {
                let done = matches!(ev, AssistantEvent::Finished { .. });
                events.push(ev);
                if done {
                    return Ok(events);
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    Err("the mock run didn't finish within 20 s".into())
}

fn fixture_models() -> serde_json::Value {
    json!({"data": [
        {"id": "anthropic/claude-sonnet-5.5", "name": "Claude Sonnet 5.5", "created": 300, "pricing": {"prompt": "0.000003", "completion": "0.000015"}, "architecture": {"input_modalities": ["text", "image", "file"]}},
        {"id": "anthropic/claude-sonnet-5", "name": "Claude Sonnet 5", "created": 200, "pricing": {"prompt": "0.000001", "completion": "0.000001"}},
        {"id": "openai/gpt-6.1-sol", "name": "GPT 6.1 Sol", "created": 310, "pricing": {"prompt": "0.000002", "completion": "0.000012"}, "architecture": {"input_modalities": ["text", "image"]}},
        {"id": "openai/gpt-6.1-sol:online", "name": "GPT 6.1 Sol online", "created": 320, "pricing": {"prompt": "0", "completion": "0"}},
        {"id": "anthropic/claude-opus-5.5", "name": "Claude Opus 5.5", "created": 330, "pricing": {"prompt": "0.0000001", "completion": "0.0000001"}},
        {"id": "openai/gpt-6.1-astra", "name": "GPT 6.1 Astra", "created": 340, "pricing": {"prompt": "0.0000001", "completion": "0.0000001"}}
    ]})
}

fn step8(c: &mut Ctx) -> StepResult {
    let f = c.feature.clone().ok_or("no feature")?;
    let original = e(c.repo.read_text(f.md_path.clone()))?;
    let proposed = two_changes(&original);
    check(proposed != original, "the template changed; the self-test can't build its edit")?;
    let script = MockScript {
        models: Some(fixture_models()),
        responses: vec![
            MockResponse {
                text: "Let me look at the item. ".into(),
                tool_calls: vec![
                    MockToolCall { name: "read_file".into(), arguments: json!({"path": f.md_path}) },
                    MockToolCall { name: "write_file".into(), arguments: json!({"path": f.md_path, "content": proposed}) },
                    MockToolCall { name: "edit_file".into(), arguments: json!({"path": f.md_path, "old": "approved: no", "new": "approved: yes"}) },
                ],
                cost: 0.001,
                status: None,
            },
            MockResponse { text: "I proposed a summary and a log line.".into(), cost: 0.0005, ..Default::default() },
        ],
        ..Default::default()
    };
    let provider = Provider::mock(script);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let a = e(ai::Assistant::with_provider(&c.root.to_string_lossy(), provider, Arc::new(ChannelListener(tx))))?;
    a.set_web_access(true);
    a.set_context(Some(f.md_path.clone()));
    a.send("Please improve this item.".into());
    let events = wait_finished(&mut rx)?;
    if let Some(AssistantEvent::Error { error }) = events.iter().find(|e| matches!(e, AssistantEvent::Error { .. })) {
        return Err(format!("the run failed: {}", error.message));
    }
    let review = a.current_review().ok_or("no review after the run")?;
    check(review.files.len() == 1, format!("{} files in the review, expected 1", review.files.len()))?;
    let file = &review.files[0];
    check(file.path == f.md_path, format!("the review is for {}", file.path))?;
    check(file.hunks.len() == 2, format!("{} hunks, expected 2", file.hunks.len()))?;
    check(file.hunks[0].lines.iter().any(|l| l.tag == "+" && l.text.contains("Self-test summary")), "hunk 1 doesn't add the summary")?;
    // The approval change was rejected and the model was told.
    let requests = a.recorded_requests();
    check(requests.len() == 2, format!("{} requests, expected 2", requests.len()))?;
    check(requests[1].contains("Rejected") && requests[1].contains("approved"), "the approval change wasn't rejected")?;
    check(e(c.repo.read_text(f.md_path.clone()))? == original, "the file changed before the review")?;
    // Accept only the first hunk.
    let result = e(a.apply_review(vec![ai::staging::FileDecision { path: f.md_path.clone(), accepted_hunks: vec![0] }]))?;
    check(result.written == vec![f.md_path.clone()], "the file wasn't written")?;
    let after = e(c.repo.read_text(f.md_path.clone()))?;
    check(after.contains("Self-test summary"), "the accepted hunk isn't in the file")?;
    check(!after.contains("Self-test log line"), "the rejected hunk was written")?;
    check(after.contains("approved: no"), "approved changed")?;
    // The first request carried the web plugin (web access is on by default).
    check(requests[0].contains("\"plugins\":[{\"id\":\"web\"}]"), "web access on, but the request has no web plugin")?;
    Ok(())
}

fn step9(c: &mut Ctx) -> StepResult {
    let cache = c.scratch.join("prices");
    let _ = std::fs::create_dir_all(&cache);
    let provider = Provider::mock(MockScript { models: Some(fixture_models()), ..Default::default() });
    let s = settings::AiSettings::default();
    let rt = e(tokio::runtime::Builder::new_current_thread().enable_all().build())?;
    let t0 = 1_800_000_000;
    let (info, header) = rt.block_on(ai::select_model(&provider, &s, &cache, t0)).map_err(|x| x.message)?;
    // Claude Sonnet 5.5: (3×3 + 15)/4 = $6.00/M; GPT 6.1 Sol: (3×2 + 12)/4 = $4.50/M → OpenAI. Sonnet 5 is older;
    // :online is ignored; Opus and Astra are cheaper here but are never Auto candidates.
    check(info.id == "openai/gpt-6.1-sol", format!("auto picked {}", info.id))?;
    check(header.label.starts_with("Auto · openai/gpt-6.1-sol · $4.50 / M tokens"), format!("header label: {}", header.label))?;
    check(provider.models_fetches() == 1, "the model list wasn't fetched once")?;
    let (again, _) = rt.block_on(ai::select_model(&provider, &s, &cache, t0 + 23 * 3600)).map_err(|x| x.message)?;
    check(again.id == info.id, "the cached choice changed")?;
    check(provider.models_fetches() == 1, "prices were fetched again within 24 hours")?;
    let _ = rt.block_on(ai::select_model(&provider, &s, &cache, t0 + 25 * 3600)).map_err(|x| x.message)?;
    check(provider.models_fetches() == 2, "prices weren't refreshed after 24 hours")?;
    check(models::read_cache(&cache.join("prices.json")).is_some(), "prices.json wasn't written")
}

fn step10(c: &mut Ctx) -> StepResult {
    let script = MockScript { models: Some(fixture_models()), responses: vec![MockResponse { text: "ok".into(), ..Default::default() }, MockResponse { text: "ok".into(), ..Default::default() }], ..Default::default() };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let a = e(ai::Assistant::with_provider(&c.root.to_string_lossy(), Provider::mock(script), Arc::new(ChannelListener(tx))))?;
    a.set_web_access(true);
    a.send("hello".into());
    wait_finished(&mut rx)?;
    a.set_web_access(false);
    check(!settings::load_ai_settings().web_access, "the web setting wasn't saved")?;
    a.send("hello again".into());
    wait_finished(&mut rx)?;
    let reqs = a.recorded_requests();
    check(reqs.len() == 2, format!("{} requests", reqs.len()))?;
    check(reqs[0].contains("\"id\":\"web\""), "the first request (web on) has no web plugin")?;
    check(!reqs[1].contains("\"plugins\""), "the request with web off still has plugins")?;
    a.set_web_access(true);
    Ok(())
}
