// SPDX-License-Identifier: Apache-2.0
//! Agent instructions written into every planner folder, and the folder marker.
//!
//! - `.planner.toml` marks a folder as a planner folder and records its kind (`kind = "bugs"`).
//! - `AGENTS.md` tells coding agents exactly how to read, create and update items. The Planner owns the part
//!   between `<!-- planner:begin -->` and `<!-- planner:end -->` and rewrites it on upgrade; anything outside it
//!   is the team's own text and is kept.
//! - `CLAUDE.md` imports `AGENTS.md` (`@AGENTS.md`), so Claude Code loads the same rules.

use crate::model::*;
use crate::util;
use std::path::Path;

pub const MARKER_FILE: &str = ".planner.toml";
pub const AGENTS_FILE: &str = "AGENTS.md";
pub const CLAUDE_FILE: &str = "CLAUDE.md";
pub const INSTRUCTIONS_VERSION: u32 = 6;
const BEGIN: &str = "<!-- planner:begin";
const END: &str = "<!-- planner:end -->";

/// Reads `kind` from a folder's `.planner.toml`, if it has one.
pub fn marker_kind(dir: &Path) -> Option<Option<FolderKind>> {
    let text = std::fs::read_to_string(dir.join(MARKER_FILE)).ok()?;
    let kind = text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        if k.trim() != "kind" {
            return None;
        }
        FolderKind::parse(v.trim().trim_matches('"').trim_matches('\''))
    });
    Some(kind)
}

pub fn marker_text(kind: FolderKind) -> String {
    format!(
        "# This folder is managed by the Planner app. See AGENTS.md for the rules.\n\
         # kind: features | bugs | tasks | mixed\n\
         kind = \"{}\"\n\
         format = {INSTRUCTIONS_VERSION}\n",
        kind.as_str()
    )
}

/// True when AGENTS.md has no managed block, or one written for an older `INSTRUCTIONS_VERSION`.
pub fn is_outdated(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(AGENTS_FILE)) else { return true };
    let Some(i) = text.find(BEGIN) else { return true };
    let rest = text[i + BEGIN.len()..].trim_start();
    let version: u32 = rest.strip_prefix('v').map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).and_then(|d| d.parse().ok()).unwrap_or(0);
    version < INSTRUCTIONS_VERSION
}

pub fn has_instructions(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(AGENTS_FILE)).map(|t| t.contains(BEGIN)).unwrap_or(false)
}

fn types_line(kind: FolderKind) -> &'static str {
    match kind {
        FolderKind::Features => "This folder holds **feature specs** only (`type: feature`, ids `FEAT-…`). Bug reports and tasks belong in their own or a mixed planner folder.",
        FolderKind::Bugs => "This folder holds **bug reports** only (`type: bug`, ids `BUG-…`). Feature specs and tasks belong in their own or a mixed planner folder.",
        FolderKind::Tasks => "This folder holds **tasks** only (`type: task`, ids `TASK-…`): work that needs doing but is neither a feature nor a bug, such as upgrading a dependency or setting up CI. Features and bugs belong in their own or a mixed planner folder.",
        _ => "This folder can hold **feature specs** (`type: feature`, ids `FEAT-…`), **bug reports** (`type: bug`, ids `BUG-…`) and **tasks** (`type: task`, ids `TASK-…`: work that is neither a feature nor a bug).",
    }
}

/// The managed block of AGENTS.md.
pub fn managed_block(kind: FolderKind) -> String {
    let feature_statuses = FEATURE_STATUSES.join("`, `");
    let bug_statuses = BUG_STATUSES.join("`, `");
    let task_statuses = TASK_STATUSES.join("`, `");
    let priorities = PRIORITIES.join(" | ");
    let fix_values = FIX_VALUES.join(" | ");
    let implementation_values = IMPLEMENTATION_VALUES.join(" | ");
    format!(
        r##"{BEGIN} v{INSTRUCTIONS_VERSION} — written by the Planner app; edits inside this block are replaced on upgrade -->
# Planner folder: rules for agents

{types}

Follow these rules exactly. When a rule and an item's own text disagree, the rule wins; ask the user if you are unsure.

## 1. Layout

- Every item is its own folder named `<ID>-<slug>`, for example `BUG-brave-otter-7K2M-login-crash/`.
- The item's text is `README.md` in that folder. Never rename `README.md`.
- Images go in the item's `images/` folder; every other file (Word, Excel, PowerPoint, PDF, Markdown, zip, text, logs) goes in its `attachments/` folder.
- Link images from `README.md` with relative paths: `![Login screen](images/login.png)`. Link files the same way: `[crash log](attachments/crash.log)`.
- `AGENTS.md`, `CLAUDE.md`, `README.md` and `.planner.toml` at the top of this folder are not items. Do not edit `.planner.toml`.
- Older items may be single `.md` files directly in this folder. Treat them as items too; do not move them unless asked.

## 2. Front matter

Every item's `README.md` starts with YAML front matter. Keys, in this order:

```yaml
---
id: BUG-brave-otter-7K2M   # required, unique in the whole repo, never changed once assigned
type: bug               # required: feature | bug | task
title: Login crashes on an empty password   # required; the first "# " heading repeats it
status: open            # required, see section 4
fix: none               # bugs: {fix_values}
verified: no            # bugs: no | yes
approved: no            # no | yes — set by people only, see section 4
priority: medium        # {priorities}
created: 2026-11-16     # YYYY-MM-DD, set once
updated: 2026-11-16     # YYYY-MM-DD, set to today on every change you make
attachments: []         # list of files, see section 5
---
```

- Features have `implementation: {implementation_values}` instead of `fix` and `verified`.
- Tasks have `done: no | yes` instead of `fix` and `verified`.
- Keep keys you don't know about exactly as they are.
- Quote a value with double quotes when it contains `: `, starts with a special character, or looks like a number or `yes`/`no`.

## 3. IDs

- Format: the prefix `FEAT-`, `BUG-` or `TASK-`, two random lowercase words (an adjective, then an animal or other noun) and a four-character code, joined by `-`: `FEAT-sweet-salmon-46TF`, `BUG-brave-otter-7K2M`, `TASK-calm-heron-9XQ2`. Random names keep ids made on different branches from colliding.
- The code is four characters from `23456789ABCDEFGHJKMNPQRSTUVWXYZ` and has at least one digit.
- Older items have numbered ids (`FEAT-0007`, `BUG-0123`). They stay valid; never change them.
- To create an item, make up a new id this way and check that no item in **any** planner folder in the repo uses it (front matter `id:` values and item folder names). Do not number new items.
- Never reuse or change an existing id. If you find two items with the same id, tell the user; the Planner app gives the newer one a new id.
- Refer to other items by id (`see BUG-brave-otter-7K2M`), not by path.

## 4. Status and progress

Feature `status` values, in order: `{feature_statuses}`.
- `proposed`: written down, not agreed. `planned`: agreed, not started. `in-progress`: being worked on.
- `partial`: some requirements are implemented and merged, others are not. `done`: every requirement and acceptance criterion is checked. `dropped`: will not be done (say why in the log).

Bug `status` values, in order: `{bug_statuses}`.
- `open`: reported. `confirmed`: reproduced. `in-progress`: being fixed. `fixed`: the fix is implemented. `verified`: the steps to reproduce no longer fail. `wont-fix` / `duplicate`: closed without a fix (for `duplicate`, name the other id in the log).

Task `status` values, in order: `{task_statuses}`.
- `todo`: written down, not started. `in-progress`: being worked on. `done`: every step and "done when" box is checked. `dropped`: will not be done (say why in the log).

**Approval.** Only items with `approved: yes` may be implemented. `approved` is set by people (in the Planner app, which also writes `approved-on: <date>`); never set or change it yourself.
- For an item that isn't approved, you may write or refine its text when asked (requirements, acceptance criteria, design notes), but do not write code for it, do not check its boxes, and do not move its status past `planned` (features), `confirmed` (bugs) or `todo` (tasks). Say that it needs approval instead.
- If approval is withdrawn (`approved: no`) while work is under way, stop and tell the user.

Implementation and fixes are recorded on their own, so "done" is never hidden behind another status:
- Features: `implementation: none` (nothing built), `partial` (some requirements built), `done` (all built).
- Bugs: `fix: none`, `in-progress`, `fixed` or `wont-fix`; and `verified: yes` only once the steps to reproduce no longer fail. A verified bug still says `fix: fixed`.
- Tasks: `done: no` until every box is checked, then `done: yes`.
- Status and these fields must agree: feature `partial` ↔ `implementation: partial`, `done` ↔ `implementation: done`; bug `fixed` ↔ `fix: fixed`, `verified: no`; bug `verified` ↔ `fix: fixed`, `verified: yes`; bug `wont-fix` ↔ `fix: wont-fix`; task `done` ↔ `done: yes`, any other task status ↔ `done: no`.

Checklists are the source of truth for progress:
- Each requirement, acceptance criterion, fix step and task step is one `- [ ]` line.
- When you implement something, check its box (`- [x]`) **in the same change** as the code, and only when it is fully implemented and tested. Never check a box for partial work; split the line into smaller boxes instead.
- Never delete an unchecked box to make an item look finished. If a requirement is dropped, keep it, leave it unchecked and add ` — dropped: <reason>` to the line.
- After updating boxes, set `status`:
  - Feature: no boxes checked → leave the status as it was (or `in-progress` if you started work); some checked → `partial` and `implementation: partial`; all checked → `done` and `implementation: done`.
  - Bug: fix implemented → `fixed` and `fix: fixed`; verified with the steps to reproduce → `verified` and `verified: yes` (keep `fix: fixed`).
  - Task: some checked → `in-progress`; all checked → `done` and `done: yes`.
- Set `updated` to today's date.
- Append one entry to `## Implementation log` (create the section at the end if it is missing):

  ```markdown
  ### 2026-11-16
  - Implemented: <what, by checkbox text>
  - Not done: <what is left, or "nothing">
  - Files: <main files changed>
  - Commit/PR: <hash or link, if known>
  ```

## 5. Attachments

- Add a file by copying it into `images/` or `attachments/` and adding an entry to `attachments:` in the front matter:

  ```yaml
  attachments:
    - file: attachments/crash.log   # path relative to the item folder
      kind: log                     # image | word | excel | powerpoint | pdf | markdown | archive | text | log | other
      size: 18233                   # bytes
      added: 2026-11-16
      description: Crash log from the first launch
  ```

- Never delete or overwrite an attachment unless the user asks. Read attachments for context when they help.

## 6. Writing items

- Keep the template's headings. Fill in the sections; don't leave placeholder comments in finished text.
- Features need concrete, testable requirements and acceptance criteria, one per checkbox.
- Bugs need numbered steps to reproduce, the expected result and the actual result.
- Tasks need concrete steps and "done when" checks, one per checkbox.
- Write so another agent could implement the item without asking questions. Spell out file names, inputs, outputs and edge cases.

## 7. Specs

- A `spec.md` at the top of the repo, or in a component folder such as `backend/spec.md`, describes the product or that component as a whole: goals, users, requirements and architecture. It has no front matter and no id, and it is not an item.
- Read the nearest `spec.md` before writing or implementing an item. Items are the units of work; the spec is the big picture they fit into.
- When an item changes something the spec describes, say so in the item's Design notes. Edit `spec.md` itself only when the user asks.
{END}
"##,
        types = types_line(kind),
        fix_values = fix_values,
        implementation_values = implementation_values,
    )
}

/// The full AGENTS.md: the managed block, keeping any text the team added outside it.
pub fn agents_text(existing: Option<&str>, kind: FolderKind) -> String {
    let block = managed_block(kind);
    let Some(old) = existing else {
        return format!("{block}\n<!-- Add your team's own notes for agents below this line. The Planner never changes them. -->\n");
    };
    match (old.find(BEGIN), old.find(END)) {
        (Some(b), Some(e)) if e > b => {
            let after = &old[e + END.len()..];
            let after = after.strip_prefix('\n').unwrap_or(after);
            format!("{}{block}{after}", &old[..b])
        }
        _ => format!("{block}\n{old}"),
    }
}

pub const CLAUDE_TEXT: &str = "<!-- Written by the Planner app. Claude Code loads the planner rules from AGENTS.md. -->\n@AGENTS.md\n";

/// Writes or upgrades `.planner.toml`, `AGENTS.md` and `CLAUDE.md` in a planner folder.
pub fn write(dir: &Path, kind: FolderKind) -> Result<()> {
    util::write_atomic(&dir.join(MARKER_FILE), &marker_text(kind))?;
    let agents = dir.join(AGENTS_FILE);
    let old = std::fs::read_to_string(&agents).ok();
    let new = agents_text(old.as_deref(), kind);
    if old.as_deref() != Some(new.as_str()) {
        util::write_atomic(&agents, &new)?;
    }
    let claude = dir.join(CLAUDE_FILE);
    match std::fs::read_to_string(&claude) {
        Ok(t) if t.contains("@AGENTS.md") => {}
        Ok(t) => util::write_atomic(&claude, &format!("{CLAUDE_TEXT}\n{t}"))?,
        Err(_) => util::write_atomic(&claude, CLAUDE_TEXT)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_custom_text() {
        let first = agents_text(None, FolderKind::Bugs);
        let edited = format!("Intro by team\n{first}Team note: use Jira links.\n");
        let upgraded = agents_text(Some(&edited), FolderKind::Mixed);
        assert!(upgraded.starts_with("Intro by team\n<!-- planner:begin"));
        assert!(upgraded.contains("can hold **feature specs**"));
        assert!(upgraded.ends_with("Team note: use Jira links.\n"));
        assert_eq!(upgraded.matches(BEGIN).count(), 1);
    }

    #[test]
    fn marker_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), FolderKind::Features).unwrap();
        assert_eq!(marker_kind(tmp.path()), Some(Some(FolderKind::Features)));
        assert!(has_instructions(tmp.path()));
        assert!(std::fs::read_to_string(tmp.path().join(CLAUDE_FILE)).unwrap().contains("@AGENTS.md"));
    }
}
