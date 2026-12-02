<p align="center"><img src="assets/icon/icon-512.png" width="128" alt="Planner Explorer icon"></p>

# Planner Explorer

Planner Explorer keeps a product spec and its work items in your git repo, and helps you write them with an AI
assistant until a coding agent can implement them without guessing. It is the open-source companion to the article
on using specifications when developing with AI, and a small, readable version of the Planner app.

There are three front ends on one Rust core:

- a macOS app (SwiftUI and AppKit),
- a Windows app (Rust, windows-rs, Win32 and WebView2),
- a terminal app (Rust, ratatui) for macOS, Windows and Linux.

The assistant talks to [OpenRouter](https://openrouter.ai) with your own API key. It doesn't use Claude Code, Codex
or any other local agent, it never runs shell commands, and it can't write anything you haven't accepted.

## Screenshots

| macOS | |
| --- | --- |
| ![An item in Split view with the assistant asking a clarifying question](docs/screenshots/mac-item.png) | ![The spec in Preview with a Mermaid diagram](docs/screenshots/mac-spec.png) |

| Terminal | Windows |
| --- | --- |
| ![The terminal app](docs/screenshots/tui.png) | ![An item in Split view on Windows with the assistant asking a clarifying question](docs/screenshots/windows.png) |

## How the Planner works

The idea is simple: a coding agent works predictably when it implements a written, approved, checklist-driven item,
and it works unpredictably when it implements a chat message.

1. **Spec.** `spec.md` at the top of the repo says what you are building: purpose, users, requirements, architecture
   and milestones. A component can have its own (`backend/spec.md`). A spec has no front matter and no id.
2. **Items.** Features, bugs and tasks live in `.plans/features/`, `.plans/bugs/` and `.plans/tasks/`. Each item is a
   folder `<ID>-<slug>/` with `README.md`, `images/` and `attachments/`.
3. **Approval.** A person sets `approved: yes`. Until then, no agent implements the item, and the assistant can't
   check its boxes or move it past `planned` / `confirmed` / `todo`.
4. **Implementation by any coding agent.** Every planner folder has an `AGENTS.md` (and a `CLAUDE.md` that imports
   it) with the rules: implement approved items only, check a box only when that requirement is fully done, keep
   `status` true, and append to the Implementation log.
5. **Progress you can read.** Checked boxes and the log show exactly what is done. Check Progress in the assistant
   compares the boxes with the code and proposes corrections.

### A worked example

You write `spec.md`, then press **New Feature** and type "Sign in with email". The app creates:

```
.plans/features/FEAT-brave-otter-7K2M-sign-in-with-email/README.md
```

```yaml
---
id: FEAT-brave-otter-7K2M
type: feature
title: Sign in with email
status: proposed          # proposed → planned → in-progress → partial → done (or dropped)
implementation: none      # none | partial | done
approved: no              # set by people only
priority: medium
created: 2026-11-27
updated: 2026-11-27
attachments: []
---
```

**Complete with AI** asks you a few questions ("Do passwords expire?", "What happens after five wrong
attempts?"), then proposes Summary, Requirements and Acceptance criteria as checklists. You accept the hunks you like
in the review. When the item is unambiguous you press **Approve for Implementation**, which sets `approved: yes` and
`approved-on: 2026-11-27`.

A coding agent (any of them) reads `AGENTS.md`, implements the item, checks the boxes it finished, sets
`status: partial` and writes a dated entry in `## Implementation log`. When every box is checked it sets
`status: done` and `implementation: done`. Hide Done Items then takes it out of the list.

### Format

- **Ids:** `FEAT-`, `BUG-` or `TASK-`, two random words and a four-character code with at least one digit
  (`BUG-brave-otter-7K2M`), unique across the repo. Numbered ids such as `FEAT-0012` from older repos stay valid.
- **Statuses:** features `proposed`, `planned`, `in-progress`, `partial`, `done`, `dropped`; bugs `open`, `confirmed`,
  `in-progress`, `fixed`, `verified`, `wont-fix`, `duplicate`; tasks `todo`, `in-progress`, `done`, `dropped`.
- **Where new items go:** always the matching type folder of the `.plans/` the selection belongs to (a component's own
  `.plans/`, else the repo's), whatever folder is selected. Missing folders are created; a repo without `.plans/` is
  set up first.
- **Spec attachments** live in `spec-assets/images/` and `spec-assets/attachments/` next to `spec.md`, listed in
  `spec-assets/attachments.yaml`. Item attachments are listed in the item's front matter.

The full format, shared with the Planner app, is in [docs/CONVENTIONS.md](docs/CONVENTIONS.md). A repo can move
between the two apps.

### Why approval and checklists keep the AI predictable

An approved item is a contract: the agent knows exactly what to build, and you can see exactly what it claims to have
built. Nothing unapproved gets implemented, nothing is "done" without a checked box, and the log tells the next agent
(or person) where things stand.

## The AI assistant

- **Key.** Create a key at [openrouter.ai/keys](https://openrouter.ai/keys) and paste it in Settings › AI (macOS),
  File › Settings › AI (Windows) or `planner-explorer config set-key` (terminal). The key is stored in the macOS
  Keychain, Windows Credential Manager or the Linux Secret Service; without a secret store the terminal app reads
  `OPENROUTER_API_KEY`. The key is never written to the repo, config files or logs. **Test** shows the key's label and
  remaining credit.
- **Auto model.** By default the assistant picks between the newest Claude Sonnet and the newest OpenAI GPT Sol model
  on OpenRouter, whichever has the lower blended price `(3 × prompt + 1 × completion) / 4` (Claude on a tie). The
  choice is made when a conversation starts and cached for 24 hours in `prices.json`. You can pick any OpenRouter
  model instead in Settings, including larger ones such as Claude Opus; changing the model switches the open
  conversation from its next message.
- **Web access** is on by default (OpenRouter's web plugin) and can be turned off with the globe button or `w`.
- **What it may edit:** items (Markdown files in planner folders) and `spec.md` files. Never `AGENTS.md`,
  `CLAUDE.md`, `.planner.toml`, attachments or code. It can't change `approved` or `approved-on`, and on unapproved
  items it can't check boxes or advance the status. The core enforces this, whatever the model says.
- **Review.** Proposed changes are staged in memory. When the run ends you see a diff per file and accept or reject
  each hunk. Only accepted hunks are written. If a file changed on disk during the run, the review says so.
- **Quick actions:** Complete with AI, Check Progress (approved items only), Check Folder, and free-form chat. The
  assistant reads attachments too: images, PDF, Word, Excel, PowerPoint, zip contents, Markdown and text.

## Building

One script builds everything: `./build.sh --help`.

```bash
./build.sh all --release
```

| Host | Needs | Builds |
| --- | --- | --- |
| macOS (Apple Silicon) | Rust (`rustup`), Xcode 26+, `brew install xcodegen` | core, macOS app, terminal app |
| Windows 10 21H2+ / 11 | Rust (MSVC toolchain), Git for Windows (Git Bash), WebView2 runtime | core, Windows app (x64, Arm64), terminal app |
| Linux | Rust | core, terminal app (x64, Arm64 with the target installed) |

`./build.sh icons` also needs `rsvg-convert` (librsvg), and `./build.sh licenses` needs
`cargo install --locked cargo-about --features cli` and `cargo install --locked cargo-deny`. When something is
missing, the script prints the command that installs it. Results go to `dist/<platform>-<arch>-<debug|release>/`.
Builds are unsigned (macOS builds are ad-hoc signed).

On Windows without Git Bash, `build.ps1` builds the Windows app and the terminal app in debug and release
(`Get-Help .\build.ps1 -Detailed` for options):

```powershell
.\build.ps1                                  # both apps, debug and release, host architecture
.\build.ps1 -Configuration Release -Arch arm64
.\build.ps1 -Configuration Debug -App Windows -SelfTest
```

If PowerShell refuses to run scripts, use `powershell -ExecutionPolicy Bypass -File .\build.ps1`. Tests, icons and
licences still go through `build.sh`.

## Self-test and tests

- `./build.sh selftest` runs every front end's `--selftest`: it creates a temporary repo and checks Set Up, where new
  items go, ids, approval, the done filter, attachments, pasted images, a scripted AI run with a partial accept and
  approval protection, the auto model rule and the web toggle. It needs no key and no network.
- `./build.sh test` runs the core tests, the Swift and terminal-app tests, the UI tests the host supports (XCUITest on
  macOS, UI Automation on Windows, ratatui snapshots everywhere) and `cargo deny`.
- macOS UI tests need UI Automation mode. Approve the password prompt the first time, or run
  `sudo automationmodetool enable-automationmode-without-authentication`.
- Windows UI tests need a terminal on the signed-in desktop (not an SSH or other service session). The Windows
  README screenshot is retaken with `cargo test -p planner-explorer-win --test ui -- --ignored --exact readme_screenshot`.
- Tests use a scripted AI: `PLANNER_EXPLORER_AI_MOCK=<script.json>`. `PLANNER_EXPLORER_OPENROUTER_URL` points the
  client at another server.

## Project layout

| Path | Contents |
| --- | --- |
| `core/` | Rust crate `planner-core`: folders, items, ids, front matter, attachments, the new-item rule, the done filter, attachment extraction, settings and key storage, and the assistant engine (`core/src/ai/`). UniFFI exports for Swift behind the `ffi` feature. |
| `mac/` | The macOS app: `project.yml` (XcodeGen), Swift sources, unit tests and UI tests. |
| `windows/` | The Windows app, `planner-explorer-win`. |
| `tui/` | The terminal app, `planner-explorer`. |
| `shared/preview/` | The Markdown preview page (markdown-it, Mermaid, KaTeX, highlight.js, DOMPurify) used by all three. |
| `assets/icon/` | The icon source and generated PNG, ICNS and ICO files. |
| `docs/` | `CONVENTIONS.md` and screenshots. |
| `.plans/` | This project's own milestones, as Planner items. |

## Licensing

Planner Explorer is licensed under the [Apache License 2.0](LICENSE); see [NOTICE](NOTICE). Dependencies are
permissively licensed and checked with `cargo deny` ([deny.toml](deny.toml)); the one exception is UniFFI (MPL-2.0),
used only by the macOS app to call the Rust core. [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) lists every
bundled library; the apps show it under About › Acknowledgements (macOS), Help › Third-Party Licenses (Windows) and
`planner-explorer --licenses`.
