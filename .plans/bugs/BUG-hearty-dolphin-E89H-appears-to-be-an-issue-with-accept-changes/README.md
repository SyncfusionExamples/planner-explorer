---
id: BUG-hearty-dolphin-E89H
type: bug
title: Appears to be an issue with accept changes
status: in-progress
fix: in-progress
verified: no
approved: yes
approved-on: 2026-11-29
priority: medium
created: 2026-11-29
updated: 2026-11-29
attachments: []
---

# Appears to be an issue with accept changes

## Summary

The accept changes dialog has issues
Please test individual accept and the other choices and fix issues seen

### What the dialog is

After an assistant run, the review dialog (spec §6.7) shows each changed file as a diff:

- every hunk has **Accept** and **Reject** buttons;
- **Accept All** and **Reject All** set every hunk at once;
- **Write Accepted Changes** (Windows: **Apply**) writes only the accepted hunks;
- **Discard** drops the whole proposal.

Code:

- Mac: `mac/Sources/PlannerExplorer/Assistant/ReviewSheet.swift`, and `AssistantModel.apply` / `discardReview` in `Assistant/AssistantModel.swift`.
- Windows: `windows/src/review.rs`, which reports back through `UiEvent::ReviewDone` to `assistant::review_done`.
- Core:
  - `staging::hunks` and `staging::apply_hunks` in `core/src/ai/staging.rs`;
  - `Assistant::apply_review` and `apply` in `core/src/ai/mod.rs`.

The report doesn't say which symptom was seen. Reading the code turned up the defects below; each is a likely cause of "issues with accept". The steps to reproduce cover every choice in the dialog, so the person fixing this can confirm which ones fail.

## Steps to reproduce

Use the mock provider (`PLANNER_EXPLORER_AI_MOCK` pointing at a JSON script, as `mockScript` in the UI tests does). Its script proposes an edit to a seeded item (FEAT-0001) with **at least three separate hunks**, kept apart by more than 6 unchanged lines so they don't merge:

- hunk A changes `status:` in the front matter;
- hunk B checks a requirement box;
- hunk C adds a new requirement line near the end.

Start each case from a clean copy of the item.

1. **Accept one hunk.** Click Reject All, then Accept on hunk C only. Click Write Accepted Changes.
2. **Reject one hunk.** Leave everything accepted, click Reject on hunk A, then write.
3. **Accept All.** Click Reject All, then Accept All, then write.
4. **Reject All.** Click Reject All, then write.
5. **Toggle back and forth.** Click Accept, Reject, Accept on hunk B, then write.
6. **Discard with the keyboard.** Open the review and press Esc (Mac) or close the window (Windows).
7. **Conflict.** While the run is going, change FEAT-0001 on disk with another editor. When the review opens, click Accept on its hunks, then write.
8. **Unsaved edits in the open item.** Type into FEAT-0001 in the editor without saving. Run the assistant, accept all, then write. Then save the editor (⌘S / Ctrl+S, or wait for autosave).
9. **Partial accept of a status change.** On an approved item, the proposal checks the last open box (hunk B) and sets `status: done` / `implementation: done` (hunk A). Accept hunk A and reject hunk B, then write.
10. **New item.** The mock proposes a new item in `.plans/features/`. Reject it, write, and check nothing was created. Then run it again, accept, write, and check the item exists and opens.
11. **Second review while one is open (Mac).** Run Check Folder on a folder with two approved items, so that the review is replaced while the sheet is showing. Count the accepted changes shown, then write.

## Expected result

- **1–5:** the file on disk has exactly the accepted hunks, and the counter ("N of M changes accepted") matches. Rejecting everything leaves the file byte-for-byte unchanged, and the status bar says "No changes written."
- **6:** nothing is lost without asking. Discard needs a confirmation on both platforms, as Windows already does.
- **7:** hunks of a file that changed on disk can't be accepted. The dialog says the file changed and offers Run Again. After writing, the assistant panel says which files weren't written.
- **8:** the accepted change isn't silently overwritten. Either the editor picks it up, or the user is asked what to do before anything is written.
- **9:** a partial accept that would break the item rules (status out of step with the boxes and `implementation:`, or a change to `approved`) isn't written. The dialog says why.
- **10:** a rejected new item is never created; an accepted one is created and opened.
- **11:** every hunk of the new review starts in its default state (accepted, or rejected for conflicts), and the counter is correct.

## Actual result

Not yet reproduced in the app; this item needs a person (or a UI test run) to confirm which steps fail. Reading the code shows these defects, by step:

- **Step 6 (Mac).** Discard is the sheet's `.cancelAction`, so Esc discards the whole proposal with no confirmation (`ReviewSheet.swift`, line 52). Windows asks first (`review.rs`, lines 490 and 512).
- **Step 7.**
  - The two platforms disagree. The Mac starts hunks of a changed-on-disk file as rejected (`ReviewSheet.swift`, line 66). Windows starts them as accepted (`review.rs`, line 158) and shows "Conflict" in the list.
  - Both still let you click Accept on those hunks. The core then refuses to write the file (`mod.rs`, line 432). On Windows it isn't clear that the user is told.
- **Step 8 (Mac).** `reloadOpenDocument` skips a document with unsaved edits (`Workspace.swift`, line 574). The editor keeps the old text, and the next save or autosave overwrites the change that was just accepted, with no warning.
  - `changed_on_disk` compares only with the file on disk, so unsaved editor text never counts as a conflict.
- **Step 9.**
  - The edit rules (`staging::check_change`) are checked against the whole proposal when the model proposes it. They are never checked against the partially accepted text built by `apply_hunks` (`mod.rs`, lines 436–457).
  - Accepting only the status hunk can write `status: done` with an open box. That breaks the "status and fields must agree" rule in AGENTS.md.
- **Step 11 (Mac).**
  - `decisions` is filled only in `.onAppear` (`ReviewSheet.swift`, lines 62–68).
  - If `model.review` changes while the sheet is showing, the sheet keeps the old map. Hunks of the new review that aren't in it count as rejected and aren't written. The counter is also wrong.
- **Steps 3–4 (Windows, large reviews).** Accept All / Reject All call `set_decision` once per row (`review.rs`, lines 482–487). Each call:
  - rebuilds the whole list;
  - runs a script in the web view;
  - re-selects a row, which scrolls the diff through `show()`.

  On a review with many hunks this is slow, and the diff jumps around.

## Fix steps

- [ ] Confirm each step above on macOS and Windows. Record which fail in the Implementation log, and add any symptom not listed here as a new fix step.
- [x] **Mac Discard:**
  - Esc and Discard show "Discard all proposed changes? Nothing will be written." with Discard / Cancel, matching Windows.
  - Cancel keeps the sheet open with its decisions.
- [ ] **Conflicts, both platforms:**
  - hunks of a `changed_on_disk` file start rejected, and their Accept buttons are disabled (Mac `disabled`; Windows: the web view's buttons disabled, and `ID_ACCEPT` ignored for those rows);
  - Accept All skips them;
  - the file's banner keeps the Run Again button.
- [x] Conflicts on the Mac: hunks start rejected, `accept:<n>` is disabled, Accept All skips them, Run Again stays.
- [ ] Conflicts on Windows: same rules in `review.rs` (initial state, `set_decision` ignores Accept, disabled web buttons, Accept All skips them). Written, not yet built or run on Windows.
- [ ] **Windows conflict message:** `assistant::review_done` reports `ApplyResult::conflicts` in the transcript with the same text as the Mac: "Not written because they changed on disk during the run: <paths>. Run the request again to start from the new text."
- [ ] **Unsaved edits (Mac and Windows):**
  - before a run starts, if the target item is open with unsaved edits, save it first, as the quick actions already do; this applies to chat runs too;
  - in `reloadOpenDocument`, if a written file is open and dirty, don't skip it silently; ask "The assistant changed <file>, which has unsaved edits. Reload (lose your edits) / Keep my edits (the assistant's change stays on disk until you save)", defaulting to Keep;
  - Windows: do the same in its reload path.
- [ ] **Core rule check on partial accepts:**
  - in `apply` (`core/src/ai/mod.rs`), run `staging::check_change(original, &text)` on the text built from the accepted hunks before writing;
  - if it fails, don't write that file; add it to a new `ApplyResult::refused: Vec<(String, String)>` (path, reason) and keep going with the other files;
  - both apps show each refused file and its reason in the transcript;
  - the uniffi record and both UIs are updated for the new field.
- [x] Core: `apply` runs `staging::check_accepted` (edit rules plus status/fields/boxes agreement) on the accepted text and reports `ApplyResult::refused` (`RefusedFile { path, reason }`); the Mac lists each refused file in the transcript.
- [ ] **Mac stale decisions:** rebuild `decisions` whenever the review changes. Either give the sheet `.id(review)` so SwiftUI recreates it, or reset the map in `.onChange(of: review)`. Hunks missing from the map are never treated as rejected by accident.
- [ ] **Windows Accept All / Reject All:**
  - set every flag in one `with` call, then call `fill_list()` once;
  - run one script, `setAll(true|false)`, in the web view;
  - keep the current selection and scroll position.

## Verification

- [ ] `./build.sh test` passes on macOS, and the Windows UI Automation tests pass.
- [x] Core unit test (`staging.rs`): three hunks; every subset of `{0,1,2}` passed to `apply_hunks` gives exactly those changes. The empty set gives the original byte-for-byte; the full set gives the proposal.
- [x] Core unit test (`mod.rs`, mock provider), step 9: accepting only the status hunk gives `refused` with that path and no write. Accepting both hunks writes the file.
- [x] Core unit test: a `changed_on_disk` file with accepted hunks ends up in `conflicts` and is not written. A rejected new item isn't created.
- [x] XCUITest, mock with three hunks:
  - Reject All, then `accept:2`, then `applyReview`: only hunk C is in the file;
  - Reject All, then `applyReview`: the file is unchanged;
  - `reviewCount` reads "1 of 3 changes accepted" before writing.
- [x] XCUITest: Esc on the review shows the confirmation. Cancel keeps the sheet, and Discard closes it with nothing written.
- [ ] XCUITest: with a dirty FEAT-0001, accept all and write. The reload question appears, and choosing Keep leaves the assistant's change on disk. — not written yet: autosave saves a dirty editor after 1 s, so in a UI test the edit reaches disk and becomes a conflict before the review opens; the test needs a way to pause autosave.
- [x] XCUITest: the hunks of a file changed on disk show `accept:<n>` disabled.
- [ ] UI Automation test (Windows):
  - AcceptHunk / RejectHunk on single rows, AcceptAll, RejectAll and ApplyReview give the same file contents as the Mac tests;
  - closing the window shows the confirmation;
  - on a 50-hunk mock review, AcceptAll finishes in under 1 second.
- [ ] Manual check on both platforms of steps 1–11 above; each matches the expected result.

## Design notes

- **Status stays `open`.** The bug hasn't been reproduced in the running app yet; only the code was read. Move it to `confirmed` once a step above fails for real. It also needs approval in the Planner before anyone works on the fix.
- **Spec.** spec §6.7 says "Only accepted hunks are written, atomically. If the file changed on disk since the run started, the review says so and offers to re-run." The fix keeps that and adds two things to it:
  - partial accepts are checked against the edit rules;
  - conflicting hunks can't be accepted.

  Update §6.7 to say so when this is fixed. I haven't edited spec.md.
- **Why check the rules again on apply.** `check_change` guards the model's proposal, but the user builds a new text by mixing hunks. Running the same check on the final text is cheap, and it closes the gap without limiting which hunks may be combined.
- **Related.** FEAT-fair-clover-UR5X hides the editor strip while `doc.inReview`. If the dirty-document fix changes when `inReview` is set, check that the strip still hides.

## Implementation log

### 2026-11-29
- Implemented: Mac Discard confirmation (Esc and Discard ask; Cancel keeps the decisions). Conflicts on the Mac (start rejected, Accept disabled, Accept All skips them). Core rule check on partial accepts (`staging::check_accepted`, `consistency_problem`, `ApplyResult::refused`). Core unit tests for hunk subsets, step 9 and a rejected new item. XCUITests: accept one hunk with the counter, Reject All writes nothing, toggling, Esc confirmation, conflict hunks disabled.
- Also written but not checked off: Mac decisions are rebuilt when the review changes (`onChange(of: review)`, and missing hunks count as their default); Mac reload question for a written file with unsaved edits (`reloadOpenDocument(_:askIfDirty:)`; `reloadIfChangedOnDisk` now keeps the old disk date for dirty documents so the next save still asks); Windows conflict rules, one-pass Accept All / Reject All (`set_all`, `setAll`), transcript messages for conflicts and refused files. Windows code couldn't be compiled on the Mac (ring needs the Windows SDK), so it is unbuilt and untested.
- Windows unsaved edits: `review_done` already saves every dirty document before applying, so unsaved edits turn into a reported conflict, not a silent overwrite. No reload question was added there.
- Not done: confirming each step on Windows, the Windows UI Automation tests, the dirty-document XCUITest, manual checks. `./build.sh test` fails on 4 UI tests that also fail on `main` without this change (testChooseAModelStaysSelectedAndPicksWithTheKeyboard, testHideDone, testSourceSplitPreviewRendersMermaid, testSpecAttachmentsTab); every review test passes.
- Spec: §6.7 should now say that partial accepts are checked against the item rules and conflicting hunks can't be accepted. spec.md was not edited (needs the user's go-ahead).
- Files: core/src/ai/staging.rs, core/src/ai/mod.rs, core/src/items.rs, core/tests/assistant.rs, mac/Sources/PlannerExplorer/Assistant/ReviewSheet.swift, Assistant/AssistantModel.swift, Model/Workspace.swift, Model/Document.swift, mac/Tests/PlannerExplorerUITests/PlannerExplorerUITests.swift, windows/src/review.rs, windows/src/assistant.rs
- Commit/PR: branch fix-accept-changes (not committed)
