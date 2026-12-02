// SPDX-License-Identifier: Apache-2.0
//! Reports outside changes to a repo (an editor, git, a coding agent), debounced to 300 ms.

use crate::model::{PlannerError, Result};
use notify::{RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEBOUNCE: Duration = Duration::from_millis(300);

#[cfg_attr(feature = "ffi", uniffi::export(with_foreign))]
pub trait RepoChangeListener: Send + Sync {
    /// Paths (relative to the repo root) that changed in the last 300 ms.
    fn changed(&self, paths: Vec<String>);
}

/// Watches a repo until dropped (or `stop` is called).
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct RepoWatcher {
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

fn ignored(rel: &str) -> bool {
    rel.starts_with(".git/") || rel == ".git" || rel.split('/').any(|p| p == "target" || p == "node_modules" || p == "DerivedData") || rel.ends_with(".planner-tmp")
}

impl RepoWatcher {
    /// Starts watching; `on_change` runs on a background thread with the debounced, repo-relative paths.
    pub fn start_with(root: &Path, on_change: impl Fn(Vec<String>) + Send + 'static) -> Result<Arc<RepoWatcher>> {
        let root: PathBuf = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = notify::recommended_watcher(tx).map_err(|e| PlannerError::invalid(format!("Couldn't watch the repo: {e}")))?;
        watcher.watch(&root, RecursiveMode::Recursive).map_err(|e| PlannerError::invalid(format!("Couldn't watch the repo: {e}")))?;
        let base = root.clone();
        std::thread::Builder::new()
            .name("planner-watch".into())
            .spawn(move || {
                let mut pending: Vec<String> = Vec::new();
                let mut deadline: Option<Instant> = None;
                loop {
                    let timeout = deadline.map(|d| d.saturating_duration_since(Instant::now())).unwrap_or(Duration::from_secs(3600));
                    match rx.recv_timeout(timeout) {
                        Ok(Ok(ev)) => {
                            for p in ev.paths {
                                let p = p.canonicalize().unwrap_or(p);
                                let rel = crate::util::rel(&base, &p);
                                if !ignored(&rel) && !pending.contains(&rel) {
                                    pending.push(rel);
                                }
                            }
                            if !pending.is_empty() {
                                deadline = Some(Instant::now() + DEBOUNCE);
                            }
                        }
                        Ok(Err(_)) => {}
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if !pending.is_empty() {
                                on_change(std::mem::take(&mut pending));
                            }
                            deadline = None;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| PlannerError::invalid(e.to_string()))?;
        Ok(Arc::new(RepoWatcher { watcher: Mutex::new(Some(watcher)) }))
    }
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl RepoWatcher {
    #[cfg_attr(feature = "ffi", uniffi::constructor)]
    pub fn start(root: String, listener: Arc<dyn RepoChangeListener>) -> Result<Arc<RepoWatcher>> {
        RepoWatcher::start_with(Path::new(&root), move |paths| listener.changed(paths))
    }

    pub fn stop(&self) {
        self.watcher.lock().unwrap().take();
    }
}
