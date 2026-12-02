---
id: FEAT-fair-clover-UR5X
type: feature
title: Attachment and actions redesign
status: partial
implementation: partial
approved: yes
approved-on: 2026-11-28
priority: medium
created: 2026-11-28
updated: 2026-11-30
attachments:
  - file: images/image-20261128-130651.png
    kind: image
    size: 110969
    added: 2026-11-28
    description: ""
  - file: images/image-20261128-131016.png
    kind: image
    size: 8299
    added: 2026-11-28
    description: ""
---

# Attachment and actions redesign

## Summary

* Remove the file attachment button from the instruction window.
* Instead add clear buttons at the bottom of the markdown editor as a strip.

![image-20261128-130651](images/image-20261128-130651.png)

* Buttons
    * Attach image
    * Attach zip file
    * Attach Office Formats
    * Attach PDF
    * Attach Log (including text, markdown etc)
* Files should be copied under an assets folder under each bug, feature or task so that it is available to the AI agent when implementing plans.
* Have a separator and a clear action button that allows for expansion of the spec.
    * Expand this Spec. Ask any questions in an interactive manner to clarify.
    * This instruction should be editable under settings.
* Make it clear that the instruction window is for custom instructions.
* Move these items above "Filter items"

![image-20261128-131016](images/image-20261128-131016.png)

* use cmd plus enter to send command if not already so.

### Today

- **Assistant composer** (`Composer` in `mac/Sources/PlannerExplorer/Assistant/AssistantPanelView.swift`; the composer in `windows/src/assistant.rs`):
  - a paperclip and dropping files on the composer attach files to *the conversation only*, as spec §8 says; they are never copied into the repo;
  - the placeholder is "Ask the assistant…";
  - Return sends, and on the Mac ⌘Return also sends.
- **Quick actions** (Complete with AI, Check Progress, Check Folder): `QuickActionBar` sits between the transcript and the composer, and its labels are cut off at the panel's minimum width (second screenshot).
- **Item attachments** already exist:
  - `Workspace.addAttachments` copies files into the item's `images/` or `attachments/` folder and lists them in the front matter;
  - for a spec, files go in `spec-assets/` (spec §7.2);
  - the assistant can read them with the `read_attachment` tool, including files inside zip archives.
  
  Today you reach this through the Attachments tab, by dropping files on the header or editor, or with Edit › Add Attachment…. There are no type-specific buttons.
- **Editor status bar** (`StatusBarView` in `Views/ContentAreaView.swift`): word count, character count, reading time, and line and column (first screenshot).

## Requirements

### 1. Attachment strip under the editor

- [ ] Add `EditorActionStrip` (Mac: `mac/Sources/PlannerExplorer/Views/EditorActionStrip.swift`; Windows: a new child panel in `windows/src/docs.rs`).
  - It is placed directly **above** the status bar, under the editor/preview area, across the full content width, 30 pt/DIP high, with a top divider.
  - It is shown whenever an item or a spec is open, in Source, Split and Preview modes.
  - It is hidden for a pending new file and while the review sheet is showing (`doc.inReview`).
- [ ] The left part of the strip has five buttons, each with an icon and text, in this order:

  | Button | Mac SF Symbol | File types offered (by extension, using `attachments::kind_for`) |
  | --- | --- | --- |
  | **Attach Image** | `photo` | `image`: png, jpg, jpeg, gif, webp, heic, heif, svg, bmp, tif, tiff, ico |
  | **Attach Zip** | `doc.zipper` | `archive`: zip, gz, tgz, tar, tar.gz, 7z, rar, bz2, xz, zst |
  | **Attach Office** | `doc.richtext` | `word`, `excel`, `powerpoint`: doc(x), dot(x), rtf, odt, pages, xls(x/m), xlt(x), csv, tsv, ods, numbers, ppt(x), pps(x), pot(x), odp, key |
  | **Attach PDF** | `doc.text.image` | `pdf` |
  | **Attach Log** | `doc.plaintext` | `log`, `text`, `markdown`: log, out, err, trace, crash, ips, dmp, stacktrace, jsonl, har, txt, text, json, xml, yaml, yml, toml, ini, cfg, conf, html, htm, md, markdown, mdown |

  On Windows the icons come from the icon set in FEAT-smart-lotus-Z5FD (`Attach` with a type label, or the nearest Segoe Fluent glyph), and text labels are always shown.
- [ ] Each button opens a file picker that allows several files and only offers that button's types:
  - Mac: an `NSOpenPanel` sheet with `allowedContentTypes` built from the extensions;
  - Windows: `IFileOpenDialog` with one filter entry for the button's types and one "All files" entry.
  
  The picker message says where the files go, for example "Copied to attachments/ in FEAT-fair-clover-UR5X so the assistant and coding agents can read them."
- [ ] Picked files are copied with the existing `Workspace.addAttachments(urls, to: doc, insertLinks: …)` (Windows: the same core `add_attachment` call).
  - Images (Attach Image) go to `<item folder>/images/`; for a spec, to `spec-assets/images/` (spec §7.2). This is the same place pasting or dropping an image already uses.
  - All other files go to `<item folder>/attachments/`; for a spec, to `spec-assets/attachments/`.
  - The front-matter `attachments:` list (or `spec-assets/attachments.yaml`) is updated, with `kind: image` for images.
  - Name clashes get `-2`, `-3`, ….
  - Nothing new is needed in the core: the folder layout is the one the Planner already uses.
- [ ] After copying, a Markdown link to each file is inserted:
  - images as an inline image, `![name](images/name)`, exactly as a pasted image is today (spec §7.1); other files as a link, `[name](attachments/name)`;
  - at the caret, if the editor had focus in Source or Split mode;
  - otherwise at the end of the document: images as their own paragraph, other files under an `## Attachments` heading, which is created if it is missing.
  
  This way the item's text refers to its files, and an agent reading only `README.md` finds them.
- [ ] A single-file item (an old `.md` file that isn't in its own folder) gets the existing "convert to item folder" offer first (`offerConversion`). If you decline, nothing is copied.
- [ ] A picked folder, or a file over 50 MB, is refused with a clear message. Folders: "Zip it first, then use Attach Zip." Large files: "<name> is 120 MB; files over 50 MB aren't attached. Keep large files outside the repo and link to them." Other files in the same pick are still attached.
- [ ] When done, the status bar's message area shows "Attached N file(s) to attachments/." or, for Attach Image, "Attached N image(s) to images/." (it uses the existing `flash`).
- [ ] Each button has an accessibility identifier (`attachImage`, `attachZip`, `attachOffice`, `attachPDF`, `attachLog`; Windows automation ids `AttachImage`, `AttachZip`, `AttachOffice`, `AttachPdf`, `AttachLog`) and a tooltip naming the accepted types and the target folder.

### 2. Expand Spec action

- [ ] The right part of the strip has a vertical separator, then an **Expand Spec** button (`text.badge.plus` / Windows `Chat` icon), drawn as the strip's prominent button (Mac: `.borderedProminent`, small control size).
- [ ] Clicking it opens the assistant panel if hidden and runs a new quick action, `QuickAction.expand`, on the open item or spec. It saves the open document first, as the other quick actions do.
- [ ] The request sent is the **expand instruction** from Settings, plus a fixed suffix added by the core:
  - the instruction defaults to: "Expand this spec. Ask any questions in an interactive manner to clarify.";
  - the suffix names the file and the rules: "The file is `<path>`. Read it, the nearest spec.md and the relevant code first. Ask your questions with ask_user. Propose changes with edit_file. Don't check any boxes and don't change approval."
  
  The suffix is not editable, so a custom instruction can't switch off the edit rules. Add `expand_prompt(md, instruction)` to `core/src/ai/prompt.rs` and a `RunKind::Expand` that uses it.
- [ ] The button is disabled while a run is in progress, when there is no API key (the tooltip then says "Add an OpenRouter key in Settings › AI"), and for a pending new file.
- [ ] Shortcut: Mac ⌥⌘E, Windows Ctrl+Alt+E. Also listed in the Item menu as "Expand Spec".

### 3. Editable instruction in Settings

- [x] Add `expand_instruction: String` to `AiSettings` in `core/src/settings.rs`.
  - `#[serde(default)]` falls back to the default text above, so existing `config.toml` files load unchanged.
  - An empty or whitespace-only value also means the default.
  - The value is stored in `config.toml`, never in the repo.
- [ ] Settings › AI gets an **Expand Spec instruction** section:
  - a multi-line text editor about 5 lines high (Mac `TextEditor`; Windows multi-line `EDIT` on the AI property page);
  - a note: "Sent when you click Expand Spec. The file name and the editing rules are added automatically.";
  - a **Reset to Default** button.
  
  On the Mac, changes are saved as you type (debounced 500 ms). On Windows they are saved on Apply/OK.
- [x] TUI: `planner-explorer config set-expand-instruction "<text>"` and a field on the settings screen. The TUI gets an `x` key for Expand.

### 4. Assistant composer: custom instructions only

- [ ] Remove the paperclip button from the composer on Mac and Windows (`attachToConversation` / `IDC_ASSIST_CLIP`), and the composer's file drop target (Mac `.onDrop` on `Composer`; Windows `IDropTarget` on the composer, if registered).
  - Remove the attached-files chips, the "Attached for this conversation only" note and `AssistantModel.attachedFiles`.
  - Drops and pastes on the editor and the item header keep attaching files to the item, as now.
- [x] Core: remove the `files` parameter from `RunKind::Chat` and the conversation-only attachment code in `run_inner`. Files reach the assistant only as item attachments, through `read_attachment`. Keep `tools::attachment_outcome`, because `read_attachment` uses it.
- [ ] A small caption above the message box says **Custom instructions** (Mac `.caption`, secondary colour; Windows static label). The placeholder becomes: "Type your own instruction for the assistant, or use Expand Spec below the editor…".
- [ ] The send-button tooltip and the Windows tooltip say: "Send (⌘Return)" / "Send (Ctrl+Enter)". Return also sends, and Shift/Option+Return inserts a newline, as FEAT-sunny-swan-RE5T specifies.
- [ ] ⌘Return (Mac) and Ctrl+Enter (Windows) send. On the Mac this already works (`.keyboardShortcut(.return, modifiers: .command)`). On Windows, `input_subclass` handles Ctrl+Enter if it doesn't already.

### 5. Quick actions move above "Filter items"

- [ ] Remove `QuickActionBar` from `AssistantPanelView` (and its Divider). In `ItemListView` (`Views/SidebarView.swift`), put it as the first row, **above** the "Filter items" row, with a Divider under it.
- [ ] In the item list column the bar shows Complete with AI, Check Progress and Check Folder as icon + text buttons in one row.
  - When the column is narrower than the three labels need, it shows icons only, with the full title as tooltip and accessibility label.
  - Labels are never cut off with "…", which fixes the second screenshot.
- [ ] The buttons keep their behaviour, availability rules (`QuickAction.isAvailable`), shortcuts and accessibility ids (`quick:complete`, `quick:checkProgress`, `quick:checkFolder`). Clicking one still opens the assistant panel to show the run.
- [ ] Windows: move the three quick-action buttons (`IDC_ASSIST_COMPLETE`, `IDC_ASSIST_PROGRESS`, `IDC_ASSIST_FOLDER`) from the assistant panel to the top of the item list panel, above its filter box, with the same icon-only fallback.
- [ ] `QuickAction.expand` (section 2) is **not** shown in this bar. It lives only in the editor strip and the Item menu.

## Acceptance criteria

- [ ] `./build.sh test` passes.
- [x] Core unit test: `expand_prompt` with the default instruction, a custom instruction and an empty instruction (which falls back to the default). The fixed suffix with the file path is present in all three.
- [x] Core unit test: `config.toml` without `expand_instruction` loads the default; saving and loading keeps a custom value; other keys in the file are kept.
- [x] Core unit test (mock provider): `RunKind::Expand` sends the instruction plus suffix as the user message, with the item's context block.
- [x] XCUITest:
  - open an item, click `attachPDF`, pick a fixture PDF (`TestHooks` stubs the panel);
  - the file is in `<item>/attachments/`, the front matter lists it with `kind: pdf`, a link is inserted, and the Attachments tab shows it.
- [x] XCUITest: open an item, click `attachImage`, pick a fixture PNG → the file is in `<item>/images/`, the front matter lists it with `kind: image`, an inline `![…](images/…)` is inserted, and the preview shows the image.
- [x] XCUITest: the same for `attachZip` on the repo's `spec.md` → the file lands in `spec-assets/attachments/` and in `spec-assets/attachments.yaml`.
- [x] XCUITest: the composer has no `attachToConversation` button and shows the "Custom instructions" caption. `quick:complete` is found above the "Filter items" field, not in the assistant panel.
- [x] XCUITest (mock): set a custom expand instruction in Settings, click Expand Spec → the first user message in the transcript starts with the custom text.
- [x] XCUITest: typing in the composer and pressing ⌘Return sends (mock).
- [ ] UI Automation tests (Windows): the same checks for AttachImage, AttachPdf, AttachZip on the spec, the missing AttachFiles, the quick actions above the filter box, Expand with a custom instruction, and Ctrl+Enter.
- [ ] Manual check on macOS and Windows, light and dark, at the panel's and the item list's minimum widths: the strip doesn't crowd the status bar, no quick-action label is cut off, and a coding agent (Claude Code or Codex) working on the repo can open the attached files from the item's links.

## Design notes

- **Where files go.** The request asked for "an assets folder under each bug, feature or task". The repo already has one: every item keeps files in its own folder's `attachments/` (and `images/`), and a spec keeps them in `spec-assets/`. That is the Planner's on-disk format version 1, which spec §4 says must stay the same, and AGENTS.md already tells agents to look there. This item reuses it rather than adding an `assets/` folder, which would break compatibility with the Planner app. If a separate `assets/` name is really wanted, it has to be a format change in the Planner first.
- **Conversation-only attachments go away** (section 4). Anything worth showing the assistant is now committed with the item, so a coding agent implementing the item later sees the same files. This reverses part of spec §8 ("composer with paperclip (files are sent for this conversation only, not added to the repo)") and the matching Windows bullet in §9. Update those, and §6.1's quick-action list (add Expand Spec, and say the quick actions sit above the item list), when this is implemented.
- **Expand Spec vs. Complete with AI.** They overlap. Complete with AI keeps its built-in prompt and also suggests first features for a spec; Expand Spec is the user-editable version, aimed at the item or spec being edited. If that turns out confusing after use, Complete with AI can be folded into Expand Spec later.
- **Image button.** Attach Image was added on 2026-11-28 at your request. Pasting or dropping an image still works (spec §7.1); the button is the same thing for people who'd rather pick a file. It uses the same `images/` folder and inline link, so the two routes give the same result.
- **Overlaps with other items.**
  - FEAT-smart-lotus-Z5FD: the Windows composer's button row loses its attach button, leaving only Send/Stop.
  - FEAT-sunny-swan-RE5T: the composer splitter now sits directly above the composer, because the quick-action bar is gone.
  - Whichever item is implemented second should adjust for the first.

## Implementation log

### 2026-11-28
- Implemented: core `expand_instruction` (default, empty means default), `expand_prompt` and `RunKind::Expand` (`Assistant::expand_spec`); conversation-only attachments removed from the core (`send(text)`); TUI `x`, settings field and `config set-expand-instruction`. Mac: `EditorActionStrip` with the five attach buttons and Expand Spec (⌥⌘E, Item menu), Settings instruction with Reset, paperclip and drop removed, "Custom instructions" caption, quick actions above "Filter items" with an icon-only fallback. Mac XCUITests for Attach PDF, Attach Image, Attach Zip on spec.md, the composer, Expand with a custom instruction, and ⌘Return all pass. A bug found in testing is fixed: a link inserted with the caret at the top of the file landed above the front matter; now it is appended at the end.
- Windows (written, type-checks, not run): action strip with `IFileOpenDialog` filters, Expand Spec (Ctrl+Alt+E, Item menu), Settings instruction, composer clip removed, caption, Ctrl+Enter, quick actions above the filter, UI Automation tests. Ctrl+Alt+E is AltGr+E on some European layouts.
- Not done: boxes that cover both apps stay unchecked until Windows is verified. The real `NSOpenPanel`, Attach Office, Attach Log, the refusal paths and the single-file conversion prompt are implemented but untested. Manual checks not done. Windows code is written and type-checks for x86_64-pc-windows-msvc (app, unit tests, UI tests, release build), but it has not been built or run on Windows, so no Windows-only box is checked.
- Files: core/src/settings.rs, core/src/ai/prompt.rs, core/src/ai/mod.rs, tui/src/{app,cli,ui}.rs, mac/Sources/PlannerExplorer/Views/EditorActionStrip.swift (new), mac/Sources/PlannerExplorer/{Assistant,Settings,Views,Model,App}/*, windows/src/{docs,assistant,settings,items,menus}.rs, spec.md §6.1, §6.2, §8–10
- Commit/PR: not committed yet

### 2026-11-30
- Implemented: two Windows fixes found by running the UI tests on the desktop. Ctrl+Enter in the message box didn't send while no document was open: it went through the accelerator table as Toggle Checkbox, which is disabled then, and `TranslateAccelerator` swallowed it. The message loop now passes Return in the message box straight to its subclass, which sends. `expand_spec_sends_the_custom_instruction` found the "Expand Spec instruction" label instead of the edit (same name); the test now finds the edit by AutomationId. All 23 Windows UI tests pass, including the attach, Expand Spec, Ctrl+Enter and quick-action tests.
- Not done: no boxes checked in this change; the Windows-only boxes can be reviewed against the passing UI tests. Manual checks not done.
- Files: windows/src/app.rs, windows/src/assistant.rs (comment), windows/tests/ui.rs
- Commit/PR: not committed yet
