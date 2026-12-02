// SPDX-License-Identifier: Apache-2.0
//! Model selection: the "auto" rule (spec 6.3) and the `prices.json` cache.
//!
//! Candidates come from OpenRouter's `GET /api/v1/models`:
//! - Claude: the newest `anthropic/claude-sonnet-<version>`;
//! - OpenAI: the newest `openai/gpt-<version>-sol` (the GPT Sol line).
//!
//! The cheaper one by blended price `(wi × prompt + wo × completion) / (wi + wo)` wins; Claude wins a tie. The
//! choice is cached in `prices.json` with a timestamp and reused for 24 hours, so prices are fetched at most once a
//! day, however many windows or restarts happen. A cache written under an older rule ([`AUTO_RULE`]) is stale.
//!
//! `models.json` holds the whole list with the time it was fetched, for picked models and the Settings picker.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;

pub const CACHE_SECONDS: i64 = 24 * 60 * 60;

/// The version of the auto rule. `prices.json` files written under another version are stale, so a rule change
/// takes effect at once instead of when the cache expires. 1 (implicit, no `rule` field): Opus vs GPT Astra.
/// 2: Sonnet vs GPT Sol.
pub const AUTO_RULE: u32 = 2;

/// One model from OpenRouter's list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    /// Unix seconds.
    pub created: i64,
    /// USD per prompt token.
    pub prompt_price: f64,
    /// USD per completion token.
    pub completion_price: f64,
    pub context_length: u64,
    pub image_input: bool,
    pub file_input: bool,
}

impl ModelInfo {
    pub fn blended(&self, wi: f64, wo: f64) -> f64 {
        blended_price(self.prompt_price, self.completion_price, wi, wo)
    }
}

pub fn blended_price(prompt: f64, completion: f64, wi: f64, wo: f64) -> f64 {
    let total = wi + wo;
    if total <= 0.0 {
        return (prompt + completion) / 2.0;
    }
    (wi * prompt + wo * completion) / total
}

fn num(v: &serde_json::Value) -> f64 {
    match v {
        serde_json::Value::String(s) => s.parse().unwrap_or(0.0),
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// Parses the JSON of `GET /api/v1/models` (`{ "data": [ … ] }`).
pub fn parse_models(json: &serde_json::Value) -> Vec<ModelInfo> {
    let Some(arr) = json.get("data").and_then(|d| d.as_array()) else { return Vec::new() };
    arr.iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.to_string();
            let modalities: Vec<String> = m
                .pointer("/architecture/input_modalities")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            Some(ModelInfo {
                name: m.get("name").and_then(|v| v.as_str()).unwrap_or(&id).to_string(),
                created: m.get("created").and_then(|v| v.as_i64()).unwrap_or(0),
                prompt_price: m.pointer("/pricing/prompt").map(num).unwrap_or(0.0),
                completion_price: m.pointer("/pricing/completion").map(num).unwrap_or(0.0),
                context_length: m.get("context_length").and_then(|v| v.as_u64()).unwrap_or(0),
                image_input: modalities.iter().any(|x| x == "image"),
                file_input: modalities.iter().any(|x| x == "file"),
                id,
            })
        })
        .collect()
}

fn claude_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^anthropic/claude-sonnet-[0-9.\-]+$").unwrap())
}

fn openai_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^openai/gpt-[0-9.\-]+-sol$").unwrap())
}

/// Ids with suffixes such as `:beta`, `:free`, `:online` or `-preview` are never candidates.
fn has_ignored_suffix(id: &str) -> bool {
    id.contains(':') || id.ends_with("-preview")
}

fn newest<'a>(models: &'a [ModelInfo], re: &Regex) -> Option<&'a ModelInfo> {
    models.iter().filter(|m| re.is_match(&m.id) && !has_ignored_suffix(&m.id)).max_by_key(|m| m.created)
}

/// The two auto candidates (Claude, OpenAI), either of which may be missing.
pub fn candidates(models: &[ModelInfo]) -> (Option<ModelInfo>, Option<ModelInfo>) {
    (newest(models, claude_re()).cloned(), newest(models, openai_re()).cloned())
}

/// The auto choice: the cheaper candidate by blended price, Claude on a tie.
pub fn choose_auto(models: &[ModelInfo], wi: f64, wo: f64) -> Option<ModelInfo> {
    match candidates(models) {
        (Some(c), Some(o)) => {
            if o.blended(wi, wo) < c.blended(wi, wo) {
                Some(o)
            } else {
                Some(c)
            }
        }
        (Some(c), None) => Some(c),
        (None, Some(o)) => Some(o),
        (None, None) => None,
    }
}

/// `prices.json`: the cached auto choice and the time it was computed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceCache {
    /// Unix seconds of the fetch. This timestamp is also the once-a-day lock.
    pub fetched_at: i64,
    pub choice: Option<ModelInfo>,
    /// The candidates considered, for the explanation tooltip.
    #[serde(default)]
    pub candidates: Vec<ModelInfo>,
    #[serde(default)]
    pub blend_input_weight: f64,
    #[serde(default)]
    pub blend_output_weight: f64,
    /// The [`AUTO_RULE`] the choice was made under (0 for files written before the field existed).
    #[serde(default)]
    pub rule: u32,
}

impl PriceCache {
    /// Was this cache written under the current auto rule?
    pub fn current_rule(&self) -> bool {
        self.rule == AUTO_RULE
    }

    /// Fresh: written under the current rule less than 24 hours before `now`.
    pub fn is_fresh(&self, now: i64) -> bool {
        self.current_rule() && is_fresh(self.fetched_at, now)
    }
}

pub fn read_cache(path: &Path) -> Option<PriceCache> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn write_cache(path: &Path, cache: &PriceCache) -> crate::model::Result<()> {
    crate::util::write_atomic(path, &serde_json::to_string_pretty(cache).unwrap_or_default())
}

/// `models.json`: OpenRouter's whole model list and when it was fetched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelListCache {
    /// Unix seconds of the fetch (None for the old bare-array format, which counts as stale).
    pub fetched_at: Option<i64>,
    pub list: Vec<ModelInfo>,
}

impl ModelListCache {
    pub fn is_fresh(&self, now: i64) -> bool {
        self.fetched_at.is_some_and(|t| is_fresh(t, now))
    }

    pub fn find(&self, id: &str) -> Option<&ModelInfo> {
        self.list.iter().find(|m| m.id == id)
    }
}

#[derive(Deserialize)]
struct ModelListFile {
    fetched_at: i64,
    list: Vec<ModelInfo>,
}

/// Reads `models.json`: the `{fetched_at, list}` wrapper, or the bare array older versions wrote.
pub fn read_model_list(path: &Path) -> Option<ModelListCache> {
    let text = std::fs::read_to_string(path).ok()?;
    if let Ok(f) = serde_json::from_str::<ModelListFile>(&text) {
        return Some(ModelListCache { fetched_at: Some(f.fetched_at), list: f.list });
    }
    serde_json::from_str::<Vec<ModelInfo>>(&text).ok().map(|list| ModelListCache { fetched_at: None, list })
}

pub fn write_model_list(path: &Path, list: &[ModelInfo], now: i64) -> crate::model::Result<()> {
    let v = serde_json::json!({ "fetched_at": now, "list": list });
    crate::util::write_atomic(path, &serde_json::to_string(&v).unwrap_or_default())
}

/// Is a cache written at `fetched_at` still fresh at `now`?
pub fn is_fresh(fetched_at: i64, now: i64) -> bool {
    now >= fetched_at && now - fetched_at < CACHE_SECONDS
}

/// The current time in Unix seconds. `PLANNER_EXPLORER_NOW` overrides it for tests.
pub fn now() -> i64 {
    if let Ok(v) = std::env::var("PLANNER_EXPLORER_NOW") {
        if let Ok(n) = v.parse() {
            return n;
        }
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// `2026-11-27` for a Unix time.
pub fn date_of(unix: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(unix)
        .map(|d| format!("{:04}-{:02}-{:02}", d.year(), d.month() as u8, d.day()))
        .unwrap_or_else(|_| "an unknown date".into())
}

/// The text of the tooltip (or `?` in the TUI) that explains the auto rule.
pub fn auto_explanation(wi: f64, wo: f64) -> String {
    format!(
        "Auto picks between the newest Claude Sonnet model and the newest OpenAI GPT Sol model on OpenRouter. \
         It uses the one with the lower blended price per token, ({wi} × prompt price + {wo} × completion price) / {}, \
         and Claude when they cost the same. The choice is checked when a conversation starts, at most once every 24 hours. \
         Pick a model in Settings › AI to use a larger one, such as Claude Opus.",
        wi + wo
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, created: i64, p: f64, c: f64) -> ModelInfo {
        ModelInfo { id: id.into(), name: id.into(), created, prompt_price: p, completion_price: c, context_length: 0, image_input: true, file_input: false }
    }

    #[test]
    fn picks_newest_candidates_and_cheaper_blend() {
        let models = vec![
            m("anthropic/claude-sonnet-4.5", 100, 0.000003, 0.000015),
            m("anthropic/claude-sonnet-5.5", 300, 0.000003, 0.000015),
            m("anthropic/claude-sonnet-5.5:beta", 400, 0.0, 0.0),
            m("anthropic/claude-sonnet-6-preview", 500, 0.0, 0.0),
            // Flagship and other-line models are never Auto candidates.
            m("anthropic/claude-opus-5.5", 600, 0.0000001, 0.0000001),
            m("openai/gpt-6.1-astra", 600, 0.0000001, 0.0000001),
            m("openai/gpt-6.1-sol-mini", 600, 0.0000001, 0.0000001),
            m("openai/gpt-6.1-solar", 600, 0.0000001, 0.0000001),
            m("openai/gpt-6-sol", 200, 0.000001, 0.000008),
            m("openai/gpt-6.1-sol", 350, 0.000002, 0.000012),
            m("openai/gpt-6.1-sol:online", 360, 0.0, 0.0),
            m("openai/gpt-6.1", 370, 0.0, 0.0),
        ];
        let (c, o) = candidates(&models);
        assert_eq!(c.unwrap().id, "anthropic/claude-sonnet-5.5");
        assert_eq!(o.unwrap().id, "openai/gpt-6.1-sol");
        // Claude: (3×3 + 15)/4 = 6 per M; OpenAI: (3×2 + 12)/4 = 4.5 per M → OpenAI.
        assert_eq!(choose_auto(&models, 3.0, 1.0).unwrap().id, "openai/gpt-6.1-sol");
        // Equal weights: Claude 9, OpenAI 7 → OpenAI.
        assert_eq!(choose_auto(&models, 1.0, 1.0).unwrap().id, "openai/gpt-6.1-sol");
        // Without Sol, Claude Sonnet.
        let no_sol: Vec<ModelInfo> = models.iter().filter(|m| !m.id.ends_with("-sol")).cloned().collect();
        assert_eq!(choose_auto(&no_sol, 3.0, 1.0).unwrap().id, "anthropic/claude-sonnet-5.5");
        // Neither line: no choice, even though Opus and Astra are listed.
        let neither: Vec<ModelInfo> = models.iter().filter(|m| !m.id.ends_with("-sol") && !m.id.contains("sonnet")).cloned().collect();
        assert!(choose_auto(&neither, 3.0, 1.0).is_none());
    }

    #[test]
    fn tie_goes_to_claude_and_single_candidate_wins() {
        let tie = vec![m("anthropic/claude-sonnet-5", 1, 0.00001, 0.00001), m("openai/gpt-6-sol", 1, 0.00001, 0.00001)];
        assert_eq!(choose_auto(&tie, 3.0, 1.0).unwrap().id, "anthropic/claude-sonnet-5");
        let one = vec![m("openai/gpt-6-sol", 1, 0.1, 0.1)];
        assert_eq!(choose_auto(&one, 3.0, 1.0).unwrap().id, "openai/gpt-6-sol");
        assert!(choose_auto(&[m("x/y", 1, 0.0, 0.0)], 3.0, 1.0).is_none());
    }

    #[test]
    fn caches_from_an_older_rule_are_stale() {
        let old: PriceCache = serde_json::from_str(r#"{"fetched_at": 1000, "choice": null}"#).unwrap();
        assert_eq!(old.rule, 0);
        assert!(!old.is_fresh(1001));
        let new = PriceCache { rule: AUTO_RULE, ..old.clone() };
        assert!(new.is_fresh(1001));
        assert!(!new.is_fresh(1000 + CACHE_SECONDS));
    }

    #[test]
    fn model_list_cache_reads_both_formats() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("models.json");
        std::fs::write(&p, serde_json::to_string(&vec![m("a/b", 1, 0.0, 0.0)]).unwrap()).unwrap();
        let old = read_model_list(&p).unwrap();
        assert_eq!(old.fetched_at, None);
        assert!(!old.is_fresh(5));
        assert!(old.find("a/b").is_some());
        write_model_list(&p, &[m("c/d", 1, 0.0, 0.0)], 100).unwrap();
        let new = read_model_list(&p).unwrap();
        assert!(new.is_fresh(101));
        assert!(new.find("c/d").is_some() && new.find("a/b").is_none());
    }

    #[test]
    fn parses_openrouter_json() {
        let j: serde_json::Value = serde_json::from_str(
            r#"{"data":[{"id":"anthropic/claude-opus-5.5","name":"Claude Opus 5.5","created":5,"context_length":200000,
            "pricing":{"prompt":"0.000005","completion":"0.000025"},"architecture":{"input_modalities":["text","image","file"]}}]}"#,
        )
        .unwrap();
        let v = parse_models(&j);
        assert_eq!(v.len(), 1);
        assert!(v[0].image_input && v[0].file_input);
        assert!((v[0].prompt_price - 0.000005).abs() < 1e-12);
    }

    #[test]
    fn freshness() {
        assert!(is_fresh(1000, 1000 + CACHE_SECONDS - 1));
        assert!(!is_fresh(1000, 1000 + CACHE_SECONDS));
        assert!(!is_fresh(1000, 999));
        assert_eq!(date_of(0), "1970-01-01");
    }
}
