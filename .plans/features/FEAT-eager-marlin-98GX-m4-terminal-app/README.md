---
id: FEAT-eager-marlin-98GX
type: feature
title: "M4: Terminal app"
status: done
implementation: done
approved: yes
approved-on: 2026-11-27
priority: medium
created: 2026-11-27
updated: 2026-11-27
attachments: []
---

# M4: TUI

## Summary

The terminal app (Rust, ratatui) with interactive mode and scripting subcommands, for macOS, Windows and Linux. This item tracks milestone M4 of section 16 of `spec.md`; the spec sections it names are the requirements.

## Requirements

- [x] Builds for every target in 10.1. Interactive mode and subcommands work.
- [x] `selftest` passes. TestBackend/insta tests pass.

## Acceptance criteria

- [x] Every requirement above is checked, with the checks it names passing.

## Design notes

See `spec.md` (sections 3–15) for the detailed behaviour.

## Out of scope

Anything the spec lists for a later milestone.

## Implementation log

<!-- Agents append one dated entry per work session, newest last. -->

- 2026-11-27: Built the terminal app (`tui/`): interactive mode (folders / items / editor-preview / assistant panes, all 10.1 keys, tui-textarea editor with core highlighting, Source/Split/Preview with the diagram badge, ratatui-image pictures or `[image: …]`, review with per-hunk y/n/Y/N, ask_user cards, settings screen, Set Up and Move to .plans banners, open preview in the browser from the embedded `shared/preview/`) and the clap subcommands (list, new, approve, revoke, attach, setup, config, selftest, --licenses) with exit codes 0/1/2. Checks: `cargo test -p planner-explorer-cli` (TestBackend + insta snapshots for every 10.3 scenario, plus a CLI process test), `cargo test -p planner-core`, `./build.sh tui` for aarch64-apple-darwin, x86_64/aarch64-pc-windows-msvc and x86_64/aarch64-unknown-linux-gnu, `planner-explorer selftest` (10/10 PASS) and `cargo deny check licenses bans sources`.
