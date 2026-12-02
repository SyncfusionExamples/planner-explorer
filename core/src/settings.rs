// SPDX-License-Identifier: Apache-2.0
//! App settings (`config.toml` in the OS config folder), per-repo preferences, and the OpenRouter API key.
//!
//! The key is kept in the OS secret store through the `keyring` crate (macOS Keychain, Windows Credential
//! Manager, Linux Secret Service). Where no secret store is available, `OPENROUTER_API_KEY` from the
//! environment is used. The key is never written to the repo, config files or logs.
//!
//! `PLANNER_EXPLORER_CONFIG_DIR` overrides the config folder (self-tests and UI tests use a temporary one), and
//! `PLANNER_EXPLORER_KEYRING=off` turns the secret store off (the environment variable is then the only source).

use crate::model::{PlannerError, Result};
use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const KEYRING_SERVICE: &str = "Planner Explorer";
pub const KEYRING_USER: &str = "openrouter-api-key";
pub const ENV_KEY: &str = "OPENROUTER_API_KEY";

/// The AI settings in `config.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[serde(default)]
pub struct AiSettings {
    /// `auto` or an OpenRouter model id.
    pub model: String,
    pub web_access: bool,
    pub blend_input_weight: f64,
    pub blend_output_weight: f64,
    /// The request Expand Spec sends (the core adds the file name and the editing rules). Empty means the default.
    pub expand_instruction: String,
}

/// The Expand Spec instruction when Settings has none.
pub const DEFAULT_EXPAND_INSTRUCTION: &str = "Expand this spec. Ask any questions in an interactive manner to clarify.";

impl Default for AiSettings {
    fn default() -> Self {
        AiSettings { model: "auto".into(), web_access: true, blend_input_weight: 3.0, blend_output_weight: 1.0, expand_instruction: DEFAULT_EXPAND_INSTRUCTION.into() }
    }
}

impl AiSettings {
    pub fn is_auto(&self) -> bool {
        self.model.trim().is_empty() || self.model.trim().eq_ignore_ascii_case("auto")
    }

    /// The Expand Spec instruction, or the default when it is empty or only whitespace.
    pub fn expand_instruction_or_default(&self) -> String {
        let t = self.expand_instruction.trim();
        if t.is_empty() {
            DEFAULT_EXPAND_INSTRUCTION.to_string()
        } else {
            t.to_string()
        }
    }
}

/// The OS config folder of Planner Explorer.
pub fn config_dir() -> PathBuf {
    if let Ok(d) = std::env::var("PLANNER_EXPLORER_CONFIG_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    os_config_dir().map(|d| d.join(APP_DIR)).unwrap_or_else(|| std::env::temp_dir().join("planner-explorer"))
}

/// The folder name inside the OS config folder.
#[cfg(target_os = "macos")]
const APP_DIR: &str = "com.syncfusion.PlannerExplorer";
#[cfg(windows)]
const APP_DIR: &str = "Syncfusion\\PlannerExplorer\\config";
#[cfg(all(unix, not(target_os = "macos")))]
const APP_DIR: &str = "planner-explorer";

/// The OS config folder: `~/Library/Application Support` (macOS), `%APPDATA%` (Windows),
/// `$XDG_CONFIG_HOME` or `~/.config` (Linux). The same places the `directories` crate uses; it is not a dependency
/// because it pulls in an MPL-2.0 crate.
fn os_config_dir() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Application Support"))
    }
    #[cfg(windows)]
    {
        let _ = home;
        std::env::var_os("APPDATA").filter(|h| !h.is_empty()).map(PathBuf::from)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_CONFIG_HOME").filter(|h| !h.is_empty()).map(PathBuf::from).or_else(|| home().map(|h| h.join(".config")))
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Loads `config.toml`; missing or unreadable files give the defaults.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn load_ai_settings() -> AiSettings {
    load_ai_settings_at(&config_path())
}

fn load_ai_settings_at(path: &std::path::Path) -> AiSettings {
    std::fs::read_to_string(path).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
}

/// Saves `config.toml` (other keys in the file are kept).
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn save_ai_settings(settings: AiSettings) -> Result<()> {
    save_ai_settings_at(&config_path(), &settings)
}

fn save_ai_settings_at(path: &std::path::Path, settings: &AiSettings) -> Result<()> {
    let mut table: toml::Table = std::fs::read_to_string(path).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
    let new = toml::Table::try_from(settings).map_err(|e| PlannerError::invalid(e.to_string()))?;
    for (k, v) in new {
        table.insert(k, v);
    }
    let text = toml::to_string(&table).map_err(|e| PlannerError::invalid(e.to_string()))?;
    util::write_atomic(path, &text)
}

// ---------------------------------------------------------------------------------------------------------------
// Per-repo preferences

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct RepoPrefsFile {
    #[serde(default)]
    repos: BTreeMap<String, RepoPrefs>,
}

/// Preferences remembered per repo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
#[serde(default)]
pub struct RepoPrefs {
    /// `all`, `open` or `done`.
    pub filter: String,
    /// The split view divider position, 0–1 (0 means the default).
    pub split_fraction: f64,
}

fn prefs_path() -> PathBuf {
    config_dir().join("repos.toml")
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn load_repo_prefs(root: String) -> RepoPrefs {
    let f: RepoPrefsFile = std::fs::read_to_string(prefs_path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
    f.repos.get(&root).cloned().unwrap_or_default()
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn save_repo_prefs(root: String, prefs: RepoPrefs) -> Result<()> {
    let mut f: RepoPrefsFile = std::fs::read_to_string(prefs_path()).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default();
    f.repos.insert(root, prefs);
    let text = toml::to_string(&f).map_err(|e| PlannerError::invalid(e.to_string()))?;
    util::write_atomic(&prefs_path(), &text)
}

/// The remembered done filter of a repo (All when none).
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn repo_filter(root: String) -> crate::planning::ItemFilter {
    crate::planning::ItemFilter::parse(&load_repo_prefs(root).filter).unwrap_or(crate::planning::ItemFilter::All)
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn set_repo_filter(root: String, filter: crate::planning::ItemFilter) -> Result<()> {
    let mut p = load_repo_prefs(root.clone());
    p.filter = filter.as_str().to_string();
    save_repo_prefs(root, p)
}

// ---------------------------------------------------------------------------------------------------------------
// API key

/// Where the API key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum KeySource {
    /// The OS secret store (Keychain, Credential Manager, Secret Service).
    SecretStore,
    /// The `OPENROUTER_API_KEY` environment variable.
    Environment,
    None,
}

/// What the UI may show about the key: never the key itself, only its last four characters.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KeyStatus {
    pub present: bool,
    pub last4: String,
    pub source: KeySource,
    /// A sentence such as "Stored in the macOS Keychain" or "Read from OPENROUTER_API_KEY".
    pub description: String,
}

fn keyring_enabled() -> bool {
    !matches!(std::env::var("PLANNER_EXPLORER_KEYRING").as_deref(), Ok("off") | Ok("0") | Ok("false"))
}

fn entry() -> Option<keyring::Entry> {
    if !keyring_enabled() {
        return None;
    }
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).ok()
}

fn store_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "the macOS Keychain"
    } else if cfg!(windows) {
        "Windows Credential Manager"
    } else {
        "the Secret Service keyring"
    }
}

/// The API key and where it came from.
pub fn api_key() -> Option<(String, KeySource)> {
    if let Some(e) = entry() {
        if let Ok(k) = e.get_password() {
            if !k.trim().is_empty() {
                return Some((k, KeySource::SecretStore));
            }
        }
    }
    std::env::var(ENV_KEY).ok().filter(|k| !k.trim().is_empty()).map(|k| (k, KeySource::Environment))
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn api_key_status() -> KeyStatus {
    match api_key() {
        Some((k, source)) => {
            let last4: String = k.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
            let description = match source {
                KeySource::SecretStore => format!("Stored in {}", store_name()),
                KeySource::Environment => format!("Read from the {ENV_KEY} environment variable"),
                KeySource::None => String::new(),
            };
            KeyStatus { present: true, last4, source, description }
        }
        None => KeyStatus { present: false, last4: String::new(), source: KeySource::None, description: "No key".into() },
    }
}

/// Saves the key in the OS secret store.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn save_api_key(key: String) -> Result<()> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err(PlannerError::invalid("Paste an OpenRouter API key first."));
    }
    let e = entry().ok_or_else(|| {
        PlannerError::invalid(format!("No secret store is available. Set the {ENV_KEY} environment variable instead."))
    })?;
    e.set_password(&key).map_err(|err| {
        PlannerError::invalid(format!("Couldn't save the key in {}: {err}. Set {ENV_KEY} instead.", store_name()))
    })
}

#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn delete_api_key() -> Result<()> {
    if let Some(e) = entry() {
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(err) => return Err(PlannerError::invalid(format!("Couldn't remove the key: {err}"))),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        // Tests in this module only touch the temp folder through the explicit path helpers.
        let path = tmp.path().join("config.toml");
        let s = AiSettings::default();
        assert!(s.is_auto());
        assert!(s.web_access);
        assert_eq!((s.blend_input_weight, s.blend_output_weight), (3.0, 1.0));
        let text = toml::to_string(&s).unwrap();
        std::fs::write(&path, &text).unwrap();
        let back: AiSettings = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back, s);
        let partial: AiSettings = toml::from_str("web_access = false").unwrap();
        assert!(!partial.web_access);
        assert_eq!(partial.model, "auto");
    }

    #[test]
    fn expand_instruction_defaults_and_roundtrips() {
        // A config.toml from before the field existed loads the default.
        let old: AiSettings = toml::from_str("model = \"openai/gpt-6.1-sol\"\nweb_access = false\n").unwrap();
        assert_eq!(old.expand_instruction, DEFAULT_EXPAND_INSTRUCTION);
        assert_eq!(old.model, "openai/gpt-6.1-sol");
        // Empty or whitespace means the default.
        let blank = AiSettings { expand_instruction: "  \n ".into(), ..AiSettings::default() };
        assert_eq!(blank.expand_instruction_or_default(), DEFAULT_EXPAND_INSTRUCTION);
        // A custom value survives save and load, and other keys in the file are kept.
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "custom_key = \"kept\"\n").unwrap();
        save_ai_settings_at(&path, &AiSettings { expand_instruction: "Tighten this up.".into(), ..AiSettings::default() }).unwrap();
        let back = load_ai_settings_at(&path);
        assert_eq!(back.expand_instruction_or_default(), "Tighten this up.");
        assert!(std::fs::read_to_string(&path).unwrap().contains("custom_key = \"kept\""));
    }
}
