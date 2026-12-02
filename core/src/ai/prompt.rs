// SPDX-License-Identifier: Apache-2.0
//! The system prompt that ships with the core, and the prompts behind the quick actions.

use crate::planning;
use crate::spec;
use std::path::Path;

pub const BASE: &str = r#"You are the assistant in Planner Explorer, an app for writing a product spec (`spec.md`) and planner items (feature specs, bug reports and tasks stored as Markdown in `.plans/`).

Your job: make the spec and the items ready for machine execution. A coding agent will later implement each approved item by following its text and checklists exactly, so every item must be unambiguous, complete and testable: concrete behaviour, edge cases, acceptance criteria as checklist boxes, and nothing left to guess.

How you work:
- Read before you write. Use list_dir, read_file and search to learn the code and the existing items. Read attachments with read_attachment.
- When something important can't be found out by reading, ask the user with ask_user (1–4 questions, each with 2–4 short options). Ask before writing, not after.
- Propose changes with edit_file (preferred for small changes) or write_file, and new items with new_item. Nothing is written until the user accepts your proposals in a review, hunk by hunk. Keep proposals focused; don't rewrite text that is already good.
- Finish with a short summary of what you proposed and why.

Rules the app enforces (proposals that break them are rejected):
- You may only change items (Markdown files in planner folders) and spec.md files. Never AGENTS.md, CLAUDE.md, .planner.toml or attachments. You can't run commands or change code.
- Never change `approved` or `approved-on`. Only people approve items.
- On an item with `approved: no`, never check a checklist box, and never move `status` past `planned` (features), `confirmed` (bugs) or `todo` (tasks).
- Keep the front matter keys, their order and the id exactly as they are. Set `updated:` to today's date when you change an item.
- Paths are relative to the repo root.

Planner conventions (the full rules are in the AGENTS.md below):
- Spec: `spec.md` at the repo root (or in a component folder) describes the product; it has no front matter and no id.
- Items: each item is a folder `<ID>-<slug>/` with `README.md`, `images/` and `attachments/`. Ids look like `FEAT-brave-otter-7K2M`, `BUG-…`, `TASK-…`.
- Feature statuses: proposed, planned, in-progress, partial, done, dropped. Bug statuses: open, confirmed, in-progress, fixed, verified, wont-fix, duplicate. Task statuses: todo, in-progress, done, dropped.
- Approved items are implemented by coding agents, which check boxes only when fully implemented and append to `## Implementation log`."#;

/// The AGENTS.md that governs `md` (its planner folder's), else the repo's `.plans/AGENTS.md`.
fn agents_for(root: &Path, md: Option<&str>) -> Option<(String, String)> {
    let mut dirs = Vec::new();
    if let Some(md) = md {
        let mut p = Path::new(md).parent();
        while let Some(d) = p {
            if d.as_os_str().is_empty() {
                break;
            }
            dirs.push(d.to_path_buf());
            p = d.parent();
        }
    }
    for d in dirs {
        let f = root.join(&d).join("AGENTS.md");
        if root.join(&d).join(".planner.toml").is_file() && f.is_file() {
            return std::fs::read_to_string(&f).ok().map(|t| (crate::util::rel(root, &f), t));
        }
    }
    let target = planning::target_for_new(root, md, crate::model::ItemType::Feature);
    for cand in [format!("{}/features/AGENTS.md", target.plans_folder), format!("{}/AGENTS.md", target.plans_folder)] {
        if let Ok(t) = std::fs::read_to_string(root.join(&cand)) {
            return Some((cand, t));
        }
    }
    None
}

/// The nearest spec.md above `md` (or the repo's).
fn nearest_spec(root: &Path, md: Option<&str>) -> Option<(String, String)> {
    let mut p = md.map(|m| root.join(m)).and_then(|m| m.parent().map(Path::to_path_buf));
    while let Some(d) = p {
        if !d.starts_with(root) {
            break;
        }
        if let Some(f) = spec::find(&d) {
            if planning::is_spec_path(root, &f) {
                return std::fs::read_to_string(&f).ok().map(|t| (crate::util::rel(root, &f), t));
            }
        }
        if d == root {
            break;
        }
        p = d.parent().map(Path::to_path_buf);
    }
    spec::find(root).and_then(|f| std::fs::read_to_string(&f).ok().map(|t| (crate::util::rel(root, &f), t)))
}

fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n[… truncated; read the file for the rest]", &s[..end])
}

/// The full system prompt for a conversation about `md`.
pub fn system_prompt(root: &Path, md: Option<&str>, today: &str) -> String {
    let mut s = String::from(BASE);
    s.push_str(&format!("\n\nToday's date is {today}."));
    if let Some((path, text)) = agents_for(root, md) {
        s.push_str(&format!("\n\n# {path}\n\n{}", clip(&text, 40_000)));
    }
    if let Some((path, text)) = nearest_spec(root, md) {
        if Some(path.as_str()) != md {
            s.push_str(&format!("\n\n# {path} (the spec)\n\n{}", clip(&text, 60_000)));
        }
    }
    s
}

/// The context block added to the first message about a file.
pub fn context_block(root: &Path, md: &str) -> String {
    let text = std::fs::read_to_string(root.join(md)).unwrap_or_default();
    let kind = if planning::is_spec_path(root, &root.join(md)) { "spec" } else { "item" };
    format!("The current {kind} is `{md}`. Its text:\n\n````markdown\n{}\n````", clip(&text, 60_000))
}

pub fn complete_prompt(md: &str, is_spec: bool) -> String {
    if is_spec {
        format!(
            "Complete with AI: make `{md}` complete and unambiguous. First read the repo to learn what exists, then ask me clarifying questions with ask_user about anything you can't find out. Then propose the filled-in spec (Purpose, Users, Requirements, Architecture, Milestones), and suggest a first set of features with new_item, one per coherent piece of work, each with testable checklists. They are created only if I accept them."
        )
    } else {
        format!(
            "Complete with AI: make `{md}` ready for machine execution. First read the spec and the relevant code, then ask me clarifying questions with ask_user about anything you can't find out. Then propose the filled-in item: every section concrete, edge cases covered, and acceptance criteria as checklist boxes. Don't check any boxes and don't change approval."
        )
    }
}

/// Expand Spec: the user's instruction from Settings (the default when empty), then a fixed suffix that names the
/// file and the editing rules. The suffix can't be edited, so a custom instruction can't switch the rules off.
pub fn expand_prompt(md: &str, instruction: &str) -> String {
    let instruction = match instruction.trim() {
        "" => crate::settings::DEFAULT_EXPAND_INSTRUCTION,
        t => t,
    };
    format!(
        "{instruction}\n\nThe file is `{md}`. Read it, the nearest spec.md and the relevant code first. Ask your questions with ask_user. Propose changes with edit_file. Don't check any boxes and don't change approval."
    )
}

pub fn check_progress_prompt(md: &str) -> String {
    format!(
        "Check Progress for `{md}`: compare each checklist box with the code. Check only the boxes that are fully implemented (read the code to confirm; don't guess). Then update `status`, `updated` and the `## Implementation log` exactly as AGENTS.md says. Propose the changes with edit_file and finish with a short summary of what is done and what is missing."
    )
}

pub const NO_KEY_HELP: &str = "The assistant needs an OpenRouter API key. Create one at https://openrouter.ai/keys and paste it in Settings › AI. Everything except the AI works without a key.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DEFAULT_EXPAND_INSTRUCTION;

    #[test]
    fn expand_prompt_keeps_the_fixed_suffix() {
        let suffix = "The file is `.plans/features/FEAT-a/README.md`. Read it, the nearest spec.md and the relevant code first. Ask your questions with ask_user. Propose changes with edit_file. Don't check any boxes and don't change approval.";
        let md = ".plans/features/FEAT-a/README.md";
        let default = expand_prompt(md, DEFAULT_EXPAND_INSTRUCTION);
        assert!(default.starts_with(DEFAULT_EXPAND_INSTRUCTION) && default.ends_with(suffix));
        let custom = expand_prompt(md, "List the edge cases.");
        assert!(custom.starts_with("List the edge cases.") && custom.ends_with(suffix));
        let empty = expand_prompt(md, "   ");
        assert!(empty.starts_with(DEFAULT_EXPAND_INSTRUCTION) && empty.ends_with(suffix));
    }
}
