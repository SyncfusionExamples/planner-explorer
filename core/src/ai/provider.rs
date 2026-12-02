// SPDX-License-Identifier: Apache-2.0
//! Talking to OpenRouter (or the scripted mock that stands in for it in tests).
//!
//! - `POST /api/v1/chat/completions` with streaming (SSE), tool calling, `usage: { include: true }`.
//! - `GET /api/v1/models` for the model list and prices.
//! - `GET /api/v1/key` for the Settings "Test" button.
//!
//! The base URL comes from `PLANNER_EXPLORER_OPENROUTER_URL` (default `https://openrouter.ai/api/v1`).
//! `PLANNER_EXPLORER_AI_MOCK=<script.json>` replaces the network with a scripted provider (see [`MockScript`]).

use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const REFERER: &str = "https://github.com/syncfusion/planner-explorer";
pub const APP_TITLE: &str = "Planner Explorer";

/// What went wrong talking to the AI provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum AiErrorKind {
    /// HTTP 401.
    KeyRejected,
    /// HTTP 402.
    OutOfCredit,
    /// HTTP 429 after three retries.
    RateLimited,
    /// Could not reach the server.
    Network,
    /// No API key is set.
    NoKey,
    /// The item needs approval first (Check Progress).
    NotApproved,
    /// Anything else (bad response, server error).
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct AiErrorInfo {
    pub kind: AiErrorKind,
    pub message: String,
    /// True when a Retry button makes sense.
    pub retryable: bool,
    /// A link the UI can offer (OpenRouter credits, keys page), or empty.
    pub link: String,
}

impl AiErrorInfo {
    pub fn new(kind: AiErrorKind, message: impl Into<String>) -> Self {
        let link = match kind {
            AiErrorKind::OutOfCredit => "https://openrouter.ai/settings/credits",
            AiErrorKind::NoKey | AiErrorKind::KeyRejected => "https://openrouter.ai/keys",
            _ => "",
        };
        let retryable = matches!(kind, AiErrorKind::Network | AiErrorKind::RateLimited | AiErrorKind::Other);
        AiErrorInfo { kind, message: message.into(), retryable, link: link.into() }
    }

    pub fn from_status(status: u16, body: &str) -> Self {
        let detail = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(str::to_string))
            .unwrap_or_else(|| body.chars().take(300).collect());
        match status {
            401 => AiErrorInfo::new(AiErrorKind::KeyRejected, "Key rejected. Check the OpenRouter API key in Settings."),
            402 => AiErrorInfo::new(AiErrorKind::OutOfCredit, "Out of credit. Add credits on OpenRouter to continue."),
            429 => AiErrorInfo::new(AiErrorKind::RateLimited, format!("OpenRouter is rate limiting requests. {detail}")),
            _ => AiErrorInfo::new(AiErrorKind::Other, format!("OpenRouter returned HTTP {status}. {detail}")),
        }
    }
}

impl std::fmt::Display for AiErrorInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// What the OpenRouter key endpoint says about a key.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KeyInfo {
    pub label: String,
    /// Remaining credit in USD, when the key has a limit.
    pub limit_remaining: Option<f64>,
    pub usage: f64,
    pub is_free_tier: bool,
}

/// A tool call the model asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// One completed model response.
#[derive(Debug, Clone, Default)]
pub struct ChatResponse {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub cost: f64,
    pub finish_reason: String,
}

pub fn base_url() -> String {
    std::env::var("PLANNER_EXPLORER_OPENROUTER_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| DEFAULT_BASE_URL.to_string()).trim_end_matches('/').to_string()
}

/// The scripted provider's file (`PLANNER_EXPLORER_AI_MOCK`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MockScript {
    /// The JSON of `GET /models` to return (`{ "data": [...] }`).
    #[serde(default)]
    pub models: Option<Value>,
    #[serde(default)]
    pub key: Option<MockKey>,
    /// The responses, one per chat request, in order.
    #[serde(default)]
    pub responses: Vec<MockResponse>,
    /// Delay between streamed chunks, for UI tests of Stop.
    #[serde(default)]
    pub chunk_delay_ms: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MockKey {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub limit_remaining: Option<f64>,
    #[serde(default)]
    pub usage: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MockResponse {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<MockToolCall>,
    #[serde(default)]
    pub cost: f64,
    /// Return this HTTP status instead of a response (to test error handling).
    #[serde(default)]
    pub status: Option<u16>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MockToolCall {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

/// The scripted provider's state: the script, how far it got, and every request body it received.
#[derive(Debug, Default)]
pub struct MockState {
    pub script: MockScript,
    pub next: usize,
    pub requests: Vec<String>,
    /// How many times the model list was fetched.
    pub models_calls: usize,
}

#[derive(Clone)]
pub enum Provider {
    OpenRouter { client: reqwest::Client, base: String },
    Mock(Arc<Mutex<MockState>>),
}

/// Builds an HTTP client that verifies TLS with the OS certificate store.
pub fn http_client() -> Result<reqwest::Client, AiErrorInfo> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    use rustls_platform_verifier::ConfigVerifierExt;
    let config = rustls::ClientConfig::with_platform_verifier().map_err(|e| AiErrorInfo::new(AiErrorKind::Other, format!("Couldn't load the system certificates: {e}")))?;
    reqwest::Client::builder()
        .use_preconfigured_tls(config)
        .connect_timeout(Duration::from_secs(20))
        .user_agent(concat!("PlannerExplorer/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AiErrorInfo::new(AiErrorKind::Other, format!("Couldn't set up HTTPS: {e}")))
}

impl Provider {
    /// The mock when `PLANNER_EXPLORER_AI_MOCK` is set, else OpenRouter.
    pub fn from_env() -> Result<Provider, AiErrorInfo> {
        if let Ok(path) = std::env::var("PLANNER_EXPLORER_AI_MOCK") {
            if !path.is_empty() {
                return Provider::mock_from_file(&path);
            }
        }
        Ok(Provider::OpenRouter { client: http_client()?, base: base_url() })
    }

    pub fn mock_from_file(path: &str) -> Result<Provider, AiErrorInfo> {
        let text = std::fs::read_to_string(path).map_err(|e| AiErrorInfo::new(AiErrorKind::Other, format!("Couldn't read the mock script {path}: {e}")))?;
        let script: MockScript = serde_json::from_str(&text).map_err(|e| AiErrorInfo::new(AiErrorKind::Other, format!("The mock script {path} isn't valid: {e}")))?;
        Ok(Provider::mock(script))
    }

    pub fn mock(script: MockScript) -> Provider {
        Provider::Mock(Arc::new(Mutex::new(MockState { script, ..Default::default() })))
    }

    pub fn is_mock(&self) -> bool {
        matches!(self, Provider::Mock(_))
    }

    /// How many times the mock's model list was fetched (0 for OpenRouter).
    pub fn models_fetches(&self) -> usize {
        match self {
            Provider::Mock(s) => s.lock().unwrap().models_calls,
            _ => 0,
        }
    }

    /// Request bodies the mock received (empty for OpenRouter).
    pub fn recorded_requests(&self) -> Vec<String> {
        match self {
            Provider::Mock(s) => s.lock().unwrap().requests.clone(),
            _ => Vec::new(),
        }
    }

    pub async fn models(&self) -> Result<Value, AiErrorInfo> {
        match self {
            Provider::Mock(s) => {
                let mut s = s.lock().unwrap();
                s.models_calls += 1;
                s.script.models.clone().ok_or_else(|| AiErrorInfo::new(AiErrorKind::Network, "The mock script has no model list."))
            }
            Provider::OpenRouter { client, base } => {
                let r = client.get(format!("{base}/models")).send().await.map_err(net_err)?;
                let status = r.status().as_u16();
                let body = r.text().await.map_err(net_err)?;
                if status != 200 {
                    return Err(AiErrorInfo::from_status(status, &body));
                }
                serde_json::from_str(&body).map_err(|e| AiErrorInfo::new(AiErrorKind::Other, format!("The model list isn't valid JSON: {e}")))
            }
        }
    }

    pub async fn key_info(&self, key: &str) -> Result<KeyInfo, AiErrorInfo> {
        match self {
            Provider::Mock(s) => {
                let s = s.lock().unwrap();
                let k = s.script.key.clone().unwrap_or(MockKey { label: "mock key".into(), limit_remaining: Some(10.0), usage: 0.0 });
                Ok(KeyInfo { label: k.label, limit_remaining: k.limit_remaining, usage: k.usage, is_free_tier: false })
            }
            Provider::OpenRouter { client, base } => {
                let r = client.get(format!("{base}/key")).bearer_auth(key).send().await.map_err(net_err)?;
                let status = r.status().as_u16();
                let body = r.text().await.map_err(net_err)?;
                if status != 200 {
                    return Err(AiErrorInfo::from_status(status, &body));
                }
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let d = v.get("data").cloned().unwrap_or(Value::Null);
                Ok(KeyInfo {
                    label: d.get("label").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    limit_remaining: d.get("limit_remaining").and_then(|x| x.as_f64()),
                    usage: d.get("usage").and_then(|x| x.as_f64()).unwrap_or(0.0),
                    is_free_tier: d.get("is_free_tier").and_then(|x| x.as_bool()).unwrap_or(false),
                })
            }
        }
    }

    /// Sends one chat request and streams text through `on_text`. 429s are retried after 1, 4 and 16 seconds.
    pub async fn chat(&self, key: &str, body: &Value, cancel: &tokio::sync::watch::Receiver<bool>, on_text: &mut (dyn FnMut(&str) + Send)) -> Result<ChatResponse, AiErrorInfo> {
        match self {
            Provider::Mock(state) => mock_chat(state, body, cancel, on_text).await,
            Provider::OpenRouter { client, base } => {
                let delays = [1u64, 4, 16];
                let mut attempt = 0;
                loop {
                    match openrouter_chat(client, base, key, body, cancel, on_text).await {
                        Err(e) if e.kind == AiErrorKind::RateLimited && attempt < delays.len() => {
                            tokio::time::sleep(Duration::from_secs(delays[attempt])).await;
                            attempt += 1;
                        }
                        other => return other,
                    }
                }
            }
        }
    }
}

fn net_err(e: reqwest::Error) -> AiErrorInfo {
    AiErrorInfo::new(AiErrorKind::Network, format!("Couldn't reach OpenRouter: {e}"))
}

async fn mock_chat(state: &Arc<Mutex<MockState>>, body: &Value, cancel: &tokio::sync::watch::Receiver<bool>, on_text: &mut (dyn FnMut(&str) + Send)) -> Result<ChatResponse, AiErrorInfo> {
    let body_text = serde_json::to_string(body).unwrap_or_default();
    if let Ok(log) = std::env::var("PLANNER_EXPLORER_AI_MOCK_LOG") {
        if !log.is_empty() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                let _ = writeln!(f, "{body_text}");
            }
        }
    }
    let (resp, delay) = {
        let mut s = state.lock().unwrap();
        s.requests.push(body_text);
        let r = s.script.responses.get(s.next).cloned();
        s.next += 1;
        (r, s.script.chunk_delay_ms)
    };
    let Some(resp) = resp else {
        let text = "(The mock script has no more responses.)";
        on_text(text);
        return Ok(ChatResponse { text: text.into(), finish_reason: "stop".into(), ..Default::default() });
    };
    if let Some(status) = resp.status {
        return Err(AiErrorInfo::from_status(status, "{\"error\":{\"message\":\"mock error\"}}"));
    }
    // Stream the text a few words at a time.
    let mut sent = String::new();
    for chunk in resp.text.split_inclusive(' ') {
        if *cancel.borrow() {
            break;
        }
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        on_text(chunk);
        sent.push_str(chunk);
    }
    let tool_calls = resp
        .tool_calls
        .iter()
        .enumerate()
        .map(|(i, t)| ToolCall { id: format!("call_{i}_{}", t.name), name: t.name.clone(), arguments: serde_json::to_string(&t.arguments).unwrap_or_else(|_| "{}".into()) })
        .collect::<Vec<_>>();
    Ok(ChatResponse { text: sent, finish_reason: if tool_calls.is_empty() { "stop".into() } else { "tool_calls".into() }, tool_calls, cost: resp.cost })
}

async fn openrouter_chat(client: &reqwest::Client, base: &str, key: &str, body: &Value, cancel: &tokio::sync::watch::Receiver<bool>, on_text: &mut (dyn FnMut(&str) + Send)) -> Result<ChatResponse, AiErrorInfo> {
    let mut r = client
        .post(format!("{base}/chat/completions"))
        .bearer_auth(key)
        .header("HTTP-Referer", REFERER)
        .header("X-Title", APP_TITLE)
        .json(body)
        .send()
        .await
        .map_err(net_err)?;
    let status = r.status().as_u16();
    if status != 200 {
        let text = r.text().await.unwrap_or_default();
        return Err(AiErrorInfo::from_status(status, &text));
    }
    let mut parser = SseAccumulator::default();
    let mut cancel = cancel.clone();
    loop {
        let chunk = tokio::select! {
            c = r.chunk() => c.map_err(net_err)?,
            _ = cancel.changed() => None,
        };
        let Some(bytes) = chunk else { break };
        parser.push(&String::from_utf8_lossy(&bytes), on_text)?;
        if parser.done || *cancel.borrow() {
            break;
        }
    }
    Ok(parser.finish())
}

/// Accumulates an OpenAI-style SSE stream into a [`ChatResponse`].
#[derive(Default)]
pub struct SseAccumulator {
    buf: String,
    text: String,
    calls: Vec<(String, String, String)>,
    cost: f64,
    finish: String,
    pub done: bool,
}

impl SseAccumulator {
    pub fn push(&mut self, data: &str, on_text: &mut (dyn FnMut(&str) + Send)) -> Result<(), AiErrorInfo> {
        self.buf.push_str(data);
        while let Some(nl) = self.buf.find('\n') {
            let line = self.buf[..nl].trim_end_matches('\r').to_string();
            self.buf.drain(..=nl);
            let Some(payload) = line.strip_prefix("data:") else { continue };
            let payload = payload.trim();
            if payload == "[DONE]" {
                self.done = true;
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(payload) else { continue };
            if let Some(err) = v.get("error") {
                let msg = err.get("message").and_then(|m| m.as_str()).unwrap_or("The model stopped with an error.");
                let code = err.get("code").and_then(|c| c.as_u64()).unwrap_or(0) as u16;
                return Err(if code > 0 { AiErrorInfo::from_status(code, &json!({"error": {"message": msg}}).to_string()) } else { AiErrorInfo::new(AiErrorKind::Other, msg) });
            }
            if let Some(c) = v.pointer("/usage/cost").and_then(|c| c.as_f64()) {
                self.cost = c;
            }
            let Some(choice) = v.pointer("/choices/0") else { continue };
            if let Some(f) = choice.get("finish_reason").and_then(|f| f.as_str()) {
                self.finish = f.to_string();
            }
            let Some(delta) = choice.get("delta") else { continue };
            if let Some(t) = delta.get("content").and_then(|c| c.as_str()) {
                if !t.is_empty() {
                    self.text.push_str(t);
                    on_text(t);
                }
            }
            if let Some(calls) = delta.get("tool_calls").and_then(|c| c.as_array()) {
                for c in calls {
                    let idx = c.get("index").and_then(|i| i.as_u64()).unwrap_or(self.calls.len() as u64) as usize;
                    while self.calls.len() <= idx {
                        self.calls.push(Default::default());
                    }
                    let slot = &mut self.calls[idx];
                    if let Some(id) = c.get("id").and_then(|i| i.as_str()) {
                        slot.0 = id.to_string();
                    }
                    if let Some(n) = c.pointer("/function/name").and_then(|i| i.as_str()) {
                        slot.1.push_str(n);
                    }
                    if let Some(a) = c.pointer("/function/arguments").and_then(|i| i.as_str()) {
                        slot.2.push_str(a);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn finish(self) -> ChatResponse {
        ChatResponse {
            text: self.text,
            tool_calls: self
                .calls
                .into_iter()
                .enumerate()
                .filter(|(_, c)| !c.1.is_empty())
                .map(|(i, (id, name, args))| ToolCall { id: if id.is_empty() { format!("call_{i}") } else { id }, name, arguments: if args.trim().is_empty() { "{}".into() } else { args } })
                .collect(),
            cost: self.cost,
            finish_reason: self.finish,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_accumulates_text_tools_and_cost() {
        let mut acc = SseAccumulator::default();
        let mut seen = String::new();
        let stream = concat!(
            ": OPENROUTER PROCESSING\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"pa\"}}]}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"th\\\":\\\"a\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n",
            "data: {\"choices\":[],\"usage\":{\"cost\":0.0123}}\n",
            "data: [DONE]\n"
        );
        // Feed in awkward pieces.
        for piece in stream.as_bytes().chunks(7) {
            acc.push(std::str::from_utf8(piece).unwrap(), &mut |t| seen.push_str(t)).unwrap();
        }
        assert!(acc.done);
        let r = acc.finish();
        assert_eq!(seen, "Hello");
        assert_eq!(r.text, "Hello");
        assert_eq!(r.tool_calls.len(), 1);
        assert_eq!(r.tool_calls[0].name, "read_file");
        assert_eq!(r.tool_calls[0].arguments, "{\"path\":\"a\"}");
        assert!((r.cost - 0.0123).abs() < 1e-9);
        assert_eq!(r.finish_reason, "tool_calls");
    }

    #[test]
    fn status_errors() {
        assert_eq!(AiErrorInfo::from_status(401, "").kind, AiErrorKind::KeyRejected);
        assert_eq!(AiErrorInfo::from_status(402, "").kind, AiErrorKind::OutOfCredit);
        assert!(!AiErrorInfo::from_status(402, "").retryable);
        assert_eq!(AiErrorInfo::from_status(429, "").kind, AiErrorKind::RateLimited);
        let mut acc = SseAccumulator::default();
        let e = acc.push("data: {\"error\":{\"code\":402,\"message\":\"no credit\"}}\n", &mut |_| {}).unwrap_err();
        assert_eq!(e.kind, AiErrorKind::OutOfCredit);
    }
}
