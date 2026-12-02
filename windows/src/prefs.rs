// SPDX-License-Identifier: Apache-2.0
//! Window preferences of the Windows app: favourite and recent repos, pane sizes, the view mode and the window
//! position. Stored as `windows-app.json` in the core's config folder (`PLANNER_EXPLORER_CONFIG_DIR` in tests).
//! The per-repo done filter and split position use the core's `RepoPrefs`, shared with the other front ends.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub favorites: Vec<String>,
    pub recents: Vec<String>,
    /// Pane widths in device-independent pixels.
    pub sidebar_width: i32,
    pub list_width: i32,
    pub assistant_width: i32,
    pub assistant_visible: bool,
    /// `source`, `split` or `preview`.
    pub view: String,
    /// Restored window rectangle (screen pixels) and state.
    pub window: Option<[i32; 4]>,
    pub maximized: bool,
    pub reopen_last_repo: bool,
    /// The height of the assistant's message box in DIP, set with its splitter (FEAT-sunny-swan-RE5T). App-wide.
    #[serde(default = "default_composer_height")]
    pub composer_height: i32,
}

/// The message box's default height (DIP), restored by double-clicking its splitter.
pub const COMPOSER_DEFAULT: i32 = 120;
/// The smallest message box (DIP), about two lines.
pub const COMPOSER_MIN: i32 = 56;

fn default_composer_height() -> i32 {
    COMPOSER_DEFAULT
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            favorites: Vec::new(),
            recents: Vec::new(),
            sidebar_width: 240,
            list_width: 360,
            assistant_width: 360,
            assistant_visible: false,
            view: "source".into(),
            window: None,
            maximized: false,
            reopen_last_repo: true,
            composer_height: COMPOSER_DEFAULT,
        }
    }
}

const MAX_RECENTS: usize = 12;

fn path() -> PathBuf {
    planner_core::settings::config_dir().join("windows-app.json")
}

impl Prefs {
    pub fn load() -> Prefs {
        std::fs::read_to_string(path()).ok().map(|t| Prefs::from_json(&t)).unwrap_or_default()
    }

    /// Parses `windows-app.json`. Missing keys get their defaults; a hand-edited composer height below the minimum
    /// is clamped (the maximum depends on the window and is applied by the layout).
    pub fn from_json(text: &str) -> Prefs {
        let mut p: Prefs = serde_json::from_str(text).unwrap_or_default();
        p.composer_height = p.composer_height.clamp(COMPOSER_MIN, 4000);
        p
    }

    pub fn save(&self) {
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = planner_core::util::write_atomic(&path(), &text);
        }
    }

    pub fn add_recent(&mut self, root: &str) {
        self.recents.retain(|r| !r.eq_ignore_ascii_case(root));
        self.recents.insert(0, root.to_string());
        self.recents.truncate(MAX_RECENTS);
    }

    pub fn is_favorite(&self, root: &str) -> bool {
        self.favorites.iter().any(|f| f.eq_ignore_ascii_case(root))
    }

    pub fn toggle_favorite(&mut self, root: &str) {
        if self.is_favorite(root) {
            self.favorites.retain(|f| !f.eq_ignore_ascii_case(root));
        } else {
            self.favorites.push(root.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composer_height_defaults_and_clamps() {
        assert_eq!(Prefs::from_json(r#"{"sidebar_width": 200}"#).composer_height, 120);
        assert_eq!(Prefs::from_json(r#"{"composer_height": 5}"#).composer_height, 56);
        assert_eq!(Prefs::from_json(r#"{"composer_height": 200}"#).composer_height, 200);
        assert_eq!(Prefs::from_json("not json").composer_height, 120);
        let back = Prefs::from_json(&serde_json::to_string(&Prefs { composer_height: 180, ..Prefs::default() }).unwrap());
        assert_eq!(back.composer_height, 180);
    }
}
