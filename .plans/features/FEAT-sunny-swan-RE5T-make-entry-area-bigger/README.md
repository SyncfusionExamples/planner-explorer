---
id: FEAT-sunny-swan-RE5T
type: feature
title: Make entry area bigger
status: partial
implementation: partial
approved: yes
approved-on: 2026-11-28
priority: medium
created: 2026-11-28
updated: 2026-11-30
attachments:
  - file: images/image-20261128-125922.png
    kind: image
    size: 69000
    added: 2026-11-28
    description: ""
---

# Make entry area bigger

## Summary

Make entry area bigger.
Also, add a splitter to make it resizable.


![image-20261128-125922](images/image-20261128-125922.png)

This applies to the assistant composer (the box where you type a message to the assistant) in both the Mac app and the Windows app.

### Today

- **Mac** (`mac/Sources/PlannerExplorer/Assistant/AssistantPanelView.swift`, `Composer`): the message box is a `TextField(axis: .vertical)` with `.lineLimit(1...8)`. It starts one line high and only grows as you type. Return sends.
- **Windows** (`windows/src/assistant.rs`, `layout`): the message box is a fixed 72 px `EDIT`. FEAT-smart-lotus-Z5FD proposes letting it grow from 72 to 160 DIP. Neither app lets you resize it.

## Requirements

### Shared behaviour (both apps)

- [ ] The message box starts **120 pt / 120 DIP** high (about six lines of the body font). It no longer starts one line high and grows; it keeps the height you set.
- [ ] A horizontal **splitter** sits between the transcript and the bottom block (quick actions + composer). Dragging it up makes the message box taller; dragging it down makes it shorter.
- [ ] The height is limited:
  - minimum **56 pt/DIP** (about two lines);
  - maximum: whatever leaves the transcript at least **120 pt/DIP** high.
  
  If the panel or window shrinks below what the current height allows, the message box shrinks to fit for the moment. The saved height doesn't change, so the box returns to it when there is room again.
- [ ] **Double-clicking** the splitter resets the height to the 120 default.
- [ ] The height is saved when a drag ends and restored on the next launch. It is an app-wide setting, not per repo.
- [ ] When the text doesn't fit, the message box scrolls. Its vertical scroll bar appears only while the text overflows (on the Mac, with `autohidesScrollers`; on Windows, as in FEAT-smart-lotus-Z5FD).
- [ ] Keys in the message box:
  - **Return** sends, as now;
  - **Shift+Return** and **Option+Return** (Mac) / **Alt+Return** (Windows) insert a newline;
  - **⌘Return** / **Ctrl+Return** also sends.
  
  While a run is in progress, Return inserts nothing and sends nothing.
- [ ] The placeholder "Ask the assistant…" is shown in the top-left corner while the box is empty.
- [ ] Hovering over the splitter shows the up-down resize cursor. The hit area is at least 6 pt/DIP tall, and the visible line stays a 1 px divider.
- [ ] The splitter is accessible:
  - its label is "Resize message box";
  - its value is the current height;
  - Up/Down arrows change the height in 10 pt/DIP steps when it has focus (VoiceOver: increment/decrement actions; UIA: RangeValue pattern).

### Mac

- [x] Replace the `TextField` in `Composer` with a new `ComposerTextView`. It is an `NSViewRepresentable` wrapping `NSScrollView` + `NSTextView`, configured as follows:
  - plain text only (`isRichText = false`), the body font, no automatic quote or dash substitution;
  - transparent background, so it looks like today's plain field;
  - `autohidesScrollers = true`.
  - Key handling goes in `textView(_:doCommandBy:)`. `insertNewline:` sends unless Shift or Option is held. `insertNewlineIgnoringFieldEditor:` (Option+Return) always inserts a newline.
  
  The binding stays `$model.draft`. Keep the accessibility identifier `composer`, and keep focus on the box after sending.
- [ ] The paperclip and the send/stop button stay in the same row. They are aligned to the bottom edge of the message box, as now. — dropped: FEAT-fair-clover-UR5X removed the paperclip; the send/stop button stays bottom-aligned with the message box.
- [ ] Add `ComposerSplitter`, a 6 pt-tall view placed in `AssistantPanelView` instead of the `Divider()` above `QuickActionBar`. It draws a 1 px divider line in its middle, shows `NSCursor.resizeUpDown` on hover, and changes the height with a `DragGesture`. A double tap resets it. Its accessibility identifier is `composerSplitter`.
- [ ] Store the height with `@AppStorage("assistantComposerHeight")` as a `Double`, defaulting to 120. Apply the min/max limits with a `GeometryReader` on the panel.

### Windows

- [ ] Add a horizontal mode to the splitter class in `app.rs`:
  - it is created with a new `create_hsplitter(parent, id)`, or a flag in the window's extra bytes;
  - it tracks the mouse's **y** position instead of x;
  - it shows the `IDC_SIZENS` cursor and draws its 1 px line horizontally.
  
  The existing vertical splitters must not change.
- [ ] Add a new control id `IDC_SPLIT_COMPOSER`, created as a child of the assistant panel. Its automation id is `ComposerSplitter`.
- [ ] Add `composer_height: i32` (DIP) to `Prefs` in `prefs.rs`, with `#[serde(default = …)]` 120 so existing settings files still load.
- [ ] `App::on_splitter` handles `IDC_SPLIT_COMPOSER`. It works out the new height from the drag position, measured from the bottom of the panel minus the button row. It applies the limits, stores the value in DIP, and calls `assistant::layout`. Prefs are saved when the drag ends (`WM_LBUTTONUP`), not on every mouse move.
- [ ] A double click on the splitter (`WM_LBUTTONDBLCLK`; the class needs `CS_DBLCLKS`) resets the height to 120.
- [ ] `assistant::layout` gives `IDC_ASSIST_INPUT` a height of `px(composer_height)` within the limits, and places the splitter directly above the quick-action buttons. FEAT-smart-lotus-Z5FD's "grow from 72 to 160 DIP with content" rule is replaced by this (see Design notes). The button row under the message box from that item stays.
- [ ] `input_subclass` handles Return, Shift+Return, Alt+Return and Ctrl+Return as described under Shared behaviour.
- [ ] Changing DPI keeps the same DIP height, so the box is the same physical size after moving to a monitor with different scaling.

### Edge cases

- [ ] The assistant panel is hidden and shown again: the height is kept.
- [ ] No API key (the no-key view is shown): the splitter and composer are not shown, and the saved height is left alone.
- [ ] Question cards are visible (Windows lays them out above the composer): the transcript's minimum of 120 still applies after the cards. If space runs out, the message box shrinks for the moment, down to its 56 minimum.
- [ ] A very long pasted message (over 10,000 lines) scrolls inside the box without making the box taller or slowing typing.
- [ ] A saved height outside the limits (for example a settings file edited by hand) is clamped when loaded, and nothing crashes.

## Acceptance criteria

- [ ] `./build.sh test` passes.
- [ ] XCUITest (Mac):
  - on a fresh start, `composer` is 120 ± 2 pt high;
  - after dragging `composerSplitter` up by 80 pt, it is 200 ± 2 pt;
  - after relaunching the app, it is still 200 ± 2 pt;
  - after a double click on the splitter, it is 120 ± 2 pt.
- [x] XCUITest (Mac): typing "a", Shift+Return, "b" leaves the two-line draft "a\nb" unsent. Pressing Return then sends it in mock mode (`PLANNER_EXPLORER_AI_MOCK`).
- [ ] UI Automation test (Windows): the same four checks as the Mac drag test, against `AssistantInput` and `ComposerSplitter` (heights in DIP).
- [ ] UI Automation test (Windows): the same Shift+Return / Return check.
- [ ] UI Automation test (Windows): `ComposerSplitter` supports the RangeValue pattern. Setting it to 300 on a 700 DIP window gives the largest height that still leaves the transcript at least 120 DIP.
- [ ] Unit test (Windows, `prefs.rs`): a prefs JSON without `composer_height` loads as 120. A value of 5 is clamped to 56.
- [ ] Manual check on macOS, Windows 11 and Windows 10, light and dark: the splitter is easy to find and grab, the cursor changes over it, and no scroll bar shows in an empty message box. Screenshots go in `images/` with this item.

## Design notes

- **Return still sends.** Shift/Option/Alt+Return inserts a newline, as in most chat apps, so nothing changes for existing users. A bigger box makes multi-line messages more common, so the newline keys are now listed in the tooltip on the send button: "Send (Return). Shift+Return for a new line."
- **Why a custom splitter on the Mac.** `VSplitView` can't easily restore a saved position or enforce our minimum and maximum, so the Mac uses a small custom splitter view.
- **Height setting.** The height is stored in points/DIP, so it means the same physical size on every display. It is one app-wide setting because the composer's size is a matter of personal taste, not a property of the repo.
- **Effect on FEAT-smart-lotus-Z5FD.** This replaces that item's "the message box grows from 72 DIP to 160 DIP with its content" requirement. With a user-set height, growing with content would fight the splitter. The rest of that item (icons, the button row under the message box, scroll bars on demand) still applies. Update FEAT-smart-lotus-Z5FD to match before either item is implemented.
- **Effect on `spec.md`.** §8 (macOS app) and §9 (Windows app) describe the assistant panel. When this is implemented, add one line to each: "The composer's message box is resizable with a splitter above the quick actions; its height is remembered."
- **Not covered here.** The quick-action labels are cut off at the panel's 300 pt minimum width ("Complete wi…", "Check Prog…"). That needs its own item: icon-only buttons with tooltips below a width threshold, or a wider minimum.

## Implementation log

### 2026-11-28
- Implemented and tested on Mac: `ComposerTextView`, Shift+Return / Return / ⌘Return, 120 pt default, height kept after relaunch, double-click reset (XCUITest). `ComposerSplitter` (resize cursor, drag, double-click, Up/Down in 10 pt steps, VoiceOver label and value, `composerSplitter`) and `@AppStorage("assistantComposerHeight")` with the limits are implemented. XCUITest can't deliver mouse drags to the splitter, so the test changes the height with eight Up-arrow presses, and mouse dragging and the limits are not verified.
- Implemented on Windows (written, type-checks, not run): horizontal splitter mode, `IDC_SPLIT_COMPOSER` with a UIA RangeValue provider, `Prefs.composer_height` (default 120, clamped), save on drag end, double-click reset, key handling, DPI-stable height, prefs unit test and UI Automation tests.
- Not done: shared and edge-case boxes stay unchecked until both apps are verified; manual checks and screenshots. Windows code is written and type-checks for x86_64-pc-windows-msvc (app, unit tests, UI tests, release build), but it has not been built or run on Windows, so no Windows-only box is checked.
- Files: mac/Sources/PlannerExplorer/Assistant/ComposerTextView.swift (new), mac/Sources/PlannerExplorer/Assistant/AssistantPanelView.swift, windows/src/app.rs, windows/src/assistant.rs, windows/src/prefs.rs, windows/tests/ui.rs, spec.md §8–9
- Commit/PR: not committed yet

### 2026-11-30
- Implemented: `composer_splitter_drags_persists_and_resets` made reliable on Windows. The app code was right; the test's mouse helper moved the cursor with `SetCursorPos` and then pressed the button wherever the cursor was, and on this desktop something else moved the cursor back in between, so the press missed the splitter. Each `SendInput` mouse event now carries its own absolute position. Drag, the height after relaunch and the double-click reset all pass; `shift_return_adds_a_line_and_return_sends` passes after the Ctrl+Enter fix logged in FEAT-fair-clover-UR5X.
- Not done: no boxes checked in this change; the Windows-only boxes can be reviewed against the passing UI tests. Manual checks and screenshots not done.
- Files: windows/tests/ui.rs
- Commit/PR: not committed yet
