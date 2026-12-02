---
id: FEAT-jovial-panther-TG39
type: feature
title: "M1: Core"
status: done
implementation: done
approved: yes
approved-on: 2026-11-27
priority: medium
created: 2026-11-27
updated: 2026-11-27
attachments: []
---

# M1: Core

## Summary

The shared Rust core: the Planner core copied, renamed and relicensed, plus the new-item rule, the done filter, spec attachments, attachment extraction and the OpenRouter assistant engine. This item tracks milestone M1 of section 16 of `spec.md`; the spec sections it names are the requirements.

## Requirements

- [x] Core copied from the Planner, renamed and relicensed, with all existing tests passing.
- [x] New-item target rule (4.1), done filter (4.3) and spec attachments (7.2) implemented and tested.
- [x] Assistant engine: OpenRouter client, auto model rule, web toggle, tools, edit rules, staged review and the mock provider, all tested without network.
- [x] Attachment text extraction for every type in 6.6, tested with fixtures.
- [x] `build.sh` (core, test, licenses, clean, `--help`), `deny.toml`, `.gitignore`, `LICENSE`, `NOTICE` in place. `cargo deny check` passes.

## Acceptance criteria

- [x] Every requirement above is checked, with the checks it names passing.

## Design notes

See `spec.md` (sections 3–15) for the detailed behaviour.

## Out of scope

Anything the spec lists for a later milestone.

## Implementation log

<!-- Agents append one dated entry per work session, newest last. -->

### 2026-11-27 — session 1

- Copied the Planner core into `core/` (crate `planner-core`), relicensed to Apache-2.0 with SPDX headers; the 19 copied integration tests and all unit tests pass.
- Added `planning.rs` (rule 4.1 `target_for_new`, All/Open/Done filter, spec attachments in `spec-assets/`), `repo_ext.rs` (item creation with the rule, approve/revoke by id, one attachment API for items and specs), `extract.rs` (png/jpg/gif/webp, svg→png, heic via `sips` on macOS, PDF file part or text, docx/xlsx/pptx text, zip listing and inner files, md/txt, legacy Office refused), `highlight.rs` (pulldown-cmark highlighting, list continuation, task toggling), `watch.rs` (notify, 300 ms debounce), `settings.rs` (config.toml, per-repo prefs, keyring key store with `OPENROUTER_API_KEY` fallback), `selftest.rs` (the 10-step scenario every front end runs) and `ai/` (OpenRouter client with SSE streaming and 429 back-off, auto model rule with the 24-hour `prices.json` lock, web plugin toggle, tools with path and approval rules, staged review with per-hunk accept, scripted mock provider).
- Tests: `cargo test -p planner-core` (45 unit + 34 integration tests incl. the full self-test) pass with and without `--features ffi`.
- `build.sh` (all commands and options), `deny.toml`, `about.toml`/`about.hbs`, `.gitignore`, `LICENSE`, `NOTICE` added; `cargo deny check licenses bans sources` passes.
- Deviation: UniFFI is MPL-2.0. It is now an optional `ffi` feature used only by the macOS build, with a commented exception in `deny.toml`; the TUI and Windows graphs contain no MPL code. `directories` was replaced by a small built-in config-folder lookup because it depends on the MPL-2.0 `option-ext`.
