---
id: FEAT-brisk-mink-4YU9
type: feature
title: Expand Spec Label
status: partial
implementation: partial
approved: yes
approved-on: 2026-11-28
priority: medium
created: 2026-11-28
updated: 2026-11-29
attachments: []
---

# Expand Spec Label

## Summary

Change the "Expand Spec" icon on the Mac app to the assistant's sparkles logo (SF Symbol `sparkles`), so it is obvious at a glance that the button talks to the AI assistant. Today the button uses `text.badge.plus`, which looks like a plain "add text" action and is not tied to the assistant. The assistant panel (⇧⌘L), its toolbar button and Settings › AI already use `sparkles`.

Only the icon changes. The text "Expand Spec", the shortcut, the behaviour and the instruction sent are unchanged.

Scope: the **macOS app only**. The Windows app already uses its assistant icon (`Icon::Chat`) for Expand Spec, so it needs no change. The terminal app has no icons and needs no change.

## Requirements

- [x] In `mac/Sources/PlannerExplorer/Assistant/QuickActions.swift`, `QuickAction.expand.symbol` returns `"sparkles"` instead of `"text.badge.plus"`. The other quick actions keep their symbols: `wand.and.stars` (Complete with AI), `checklist.checked` (Check Progress), `folder.badge.gearshape` (Check Folder).
- [x] The **Expand Spec** button in the editor action strip (`mac/Sources/PlannerExplorer/Views/EditorActionStrip.swift`) shows the `sparkles` icon followed by the unchanged text "Expand Spec". It keeps its `.borderedProminent` style, small control size and accessibility identifier `expandSpec`.
- [x] The **Item › Expand Spec** menu item (`mac/Sources/PlannerExplorer/App/MainMenu.swift`) shows the same `sparkles` icon, taken from `QuickAction.expand.symbol` (no second hard-coded name). Its title, ⌥⌘E shortcut and tooltip are unchanged.
- [x] No other menu item gets a new icon in this change (Complete with AI in the Item menu stays as it is).
- [x] Every place that shows the Expand Spec icon reads it from `QuickAction.expand.symbol`, so there is one source of truth. Search `mac/Sources` for `text.badge.plus`; no occurrence is left.
- [x] Tooltip and help text (`QuickAction.expand.help`, and "Add an OpenRouter key in Settings › AI" when there is no key) keep their wording. They don't mention the old icon.
- [x] The button's accessibility label stays "Expand Spec", so VoiceOver and the UI test don't depend on the icon.
- [ ] The button looks right in disabled state (running, no key, pending new file) and in light and dark appearance. The symbol uses the button's normal foreground colour; no custom tint is added.
- [x] No change to `windows/`, `tui/` or `core/`.

## Acceptance criteria

- [ ] With an item open, the editor action strip shows a prominent "Expand Spec" button with the sparkles icon, in light and dark mode.
- [ ] The Item menu shows "Expand Spec" with the sparkles icon and the shortcut ⌥⌘E.
- [ ] Clicking the button, or pressing ⌥⌘E, still runs Expand Spec exactly as before (assistant panel opens, instruction from Settings › AI is sent).
- [ ] The button is still disabled while a run is in progress, with no API key, and for a pending new file, and its tooltip is unchanged.
- [x] `grep -r "text.badge.plus" mac/Sources` finds nothing.
- [x] The existing XCUITest `testExpandSpecSendsTheCustomInstruction` still passes (it taps the element with id `expandSpec`).
- [ ] The Mac unit tests and UI tests pass with `./build.sh test` on a Mac host.

## Design notes

- The icon is `sparkles` because it already stands for the assistant in the toolbar (`WorkspaceWindowController`, item `claude`), the panel header (`AssistantPanelView`) and Settings › AI. "Complete with AI" keeps `wand.and.stars`, which stays distinct from the assistant logo.
- This changes the Expand Spec icon given in FEAT-fair-clover-UR5X (section 2: `text.badge.plus` on Mac, `Chat` on Windows). That item's Mac icon is superseded by this one. Its Windows icon stays.
- `spec.md` doesn't name icons for these buttons, so it needs no edit.
- Not covered: a new custom assistant logo, renaming the button (for example "Expand with AI") and Windows or TUI changes. Write a separate item if you want any of these.

## Implementation log

### 2026-11-29
- Implemented: `QuickAction.expand.symbol` is `sparkles`; the strip button already reads it; the Item › Expand Spec menu item now sets `image` from `QuickAction.expand.symbol`. No `text.badge.plus` left in `mac/Sources`. `testExpandSpecSendsTheCustomInstruction` passes. A screenshot (dark mode, no key) shows the sparkles icon on the disabled Expand Spec button.
- Not done: the light-mode and disabled-state visual checks, seeing the icon in the Item menu, and ⌥⌘E by hand. `./build.sh test` fails on four Mac UI tests that already failed before this change (`testChooseAModelStaysSelectedAndPicksWithTheKeyboard`, `testHideDone`, `testSourceSplitPreviewRendersMermaid`, `testSpecAttachmentsTab`).
- Files: mac/Sources/PlannerExplorer/Assistant/QuickActions.swift, mac/Sources/PlannerExplorer/App/MainMenu.swift
- Commit/PR: not committed yet
