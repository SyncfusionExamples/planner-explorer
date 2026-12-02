---
id: FEAT-frank-otter-BDX3
type: feature
title: "M3: Windows app"
status: in-progress
implementation: none
approved: yes
approved-on: 2026-11-27
priority: medium
created: 2026-11-27
updated: 2026-11-28
attachments: []
---

# M3: Windows

## Summary

The Windows app (Rust, windows-rs, Win32 + WebView2) with the same features and a native look in light and dark mode. This item tracks milestone M3 of section 16 of `spec.md`; the spec sections it names are the requirements.

## Requirements

- [ ] App builds for x64 and Arm64 with `./build.sh windows`. Native look as in section 9, with light and dark modes.
- [ ] Feature parity with M2 for every item in sections 4, 6 and 7.
- [ ] `--selftest` passes. UI Automation tests pass.

## Acceptance criteria

- [ ] Every requirement above is checked, with the checks it names passing.

## Design notes

See `spec.md` (sections 3–15) for the detailed behaviour.

## Out of scope

Anything the spec lists for a later milestone.

## Implementation log

<!-- Agents append one dated entry per work session, newest last. -->

### 2026-11-28 — session 1

- Windows app in `windows/` (crate `planner-explorer-win`, about 9,000 lines): rebar toolbar, Folders/Favorites/Recents tree, report-mode item list with the per-repo All/Open/Done filter, tabs, item header, RichEdit editor with core highlighting, list continuation, Ctrl+Enter checkboxes and Find/Replace, WebView2 preview/split (embedded `shared/preview`), Attachments tab with every 7.2 action, `CF_HDROP`/image paste and drop, Set Up and Move to .plans banners, assistant panel (model header, web toggle, cost, question cards, paperclip, Stop/Retry), review dialog with per-hunk Accept/Reject, Settings property sheet (AI, General), Help › Third-Party Licenses, `--selftest`, `--ui-test`, AutomationIds on every control. Manifest (Common Controls v6, PerMonitorV2) and icon are embedded by `build.rs`; the WebView2 loader and the C runtime are linked statically.
- Built on macOS with cargo-xwin: `PLANNER_EXPLORER_CROSS=1 ./build.sh windows --arch x64|arm64` (debug and release) with no warnings; `windows/tests/ui.rs` (10 UI Automation scenarios) compiles.
- Not verified (needs Windows): every runtime behaviour, including the look in light and dark mode, `--selftest` and the UI Automation tests. Boxes stay unchecked until they are run on Windows.
