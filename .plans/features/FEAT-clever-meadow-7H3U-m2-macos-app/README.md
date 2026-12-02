---
id: FEAT-clever-meadow-7H3U
type: feature
title: "M2: macOS app"
status: partial
implementation: partial
approved: yes
approved-on: 2026-11-27
priority: medium
created: 2026-11-27
updated: 2026-11-27
attachments: []
---

# M2: macOS

## Summary

The macOS app (SwiftUI/AppKit) built on the core, with the new assistant panel, Settings › AI, the spec Attachments tab and the paste rules. This item tracks milestone M2 of section 16 of `spec.md`; the spec sections it names are the requirements.

## Requirements

- [x] App builds with `./build.sh mac --debug` and `--release`. Claude/Codex code removed.
- [x] Assistant panel, Settings › AI, spec Attachments tab and paste rules (7.1, 7.2) work.
- [ ] `--selftest` passes. XCUITest suite passes.

## Acceptance criteria

- [ ] Every requirement above is checked, with the checks it names passing.

## Design notes

See `spec.md` (sections 3–15) for the detailed behaviour.

## Out of scope

Anything the spec lists for a later milestone.

## Implementation log

<!-- Agents append one dated entry per work session, newest last. -->

### 2026-11-27 — session 1

- Ported the Planner app to `mac/` (XcodeGen `mac/project.yml`, targets PlannerExplorer, MarkdownCore, PlannerExplorerTests, PlannerExplorerUITests); the preview is `shared/preview/`. Claude Code and Codex code removed (runners, locator, chat panel, review manager, settings panes, self-test hooks).
- New: `Assistant/` (AssistantModel on the core `Assistant` via a UniFFI callback, AssistantPanelView with model header and tooltip, web toggle, cost, question cards, paperclip, Stop/Retry, error links; ReviewSheet with per-hunk Accept/Reject and Accept/Reject All), Settings › AI, the Spec/Item | Attachments tab with every action in 7.2, pasted image data → `pasted-<date>.png` (specs → `spec-assets/images/`), pasted Finder files → attachments with links, rule 4.1 for New Feature/Bug/Task, per-repo done filter, core file watcher, About › Acknowledgements.
- `./build.sh mac --debug` and `--release` build (release zipped, ad-hoc signed). `--selftest` passes 10/10 (debug and release). Unit tests (3) and `swift test` (42) pass.
- Not checked: the XCUITest suite (9 scenarios) builds but could not run unattended — macOS asks for a password to enable UI Automation mode ("Timed out while enabling automation mode"). Run once with the prompt answered, or `sudo automationmodetool enable-automationmode-without-authentication`, then `./build.sh test`.
