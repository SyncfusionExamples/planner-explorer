---
id: FEAT-royal-cougar-M8RU
type: feature
title: add attach button for markdown
status: partial
implementation: partial
approved: yes
approved-on: 2026-11-29
priority: medium
created: 2026-11-29
updated: 2026-11-29
attachments: []
---

# add attach button for markdown

## Summary

* Add a attach button for "Markdown"
* Should also accept html and text
* This can be shown in the tooltip

### Today

The editor action strip (FEAT-fair-clover-UR5X) has five attach buttons: Attach Image, Attach Zip, Attach Office, Attach PDF and Attach Log.

- Markdown, HTML and plain-text files can only be picked with **Attach Log**. Its picker offers 25 extensions, from `.log` and `.ips` to `.md` and `.html`.
- Its tooltip says "logs, text, Markdown, JSON, YAML and other text files" on the Mac. On Windows it lists the first 8 extensions and then "…", so `.md` and `.html` aren't shown at all.
- Code:
  - Mac: `AttachKind` in `mac/Sources/PlannerExplorer/Views/EditorActionStrip.swift`.
  - Windows: the `STRIP` table in `windows/src/docs.rs` (around line 772), with ids in `windows/src/ids.rs`.

### Change

- Add an **Attach Markdown** button for Markdown, HTML and plain-text files (notes, specs, exported pages, READMEs). Its tooltip names all the accepted types.
- Narrow **Attach Log** to logs and structured text, so each button means one thing.

## Requirements

### 1. The Attach Markdown button

- [ ] Add a sixth attach button, **Attach Markdown**, between Attach PDF and Attach Log. The order becomes: Image, Zip, Office, PDF, Markdown, Log.
- [ ] It offers exactly these extensions (case-insensitive): `md`, `markdown`, `mdown`, `html`, `htm`, `txt`, `text`.
  - The picker allows several files.
  - Mac: `allowedContentTypes` is built from the extensions, plus `UTType.plainText` and `UTType.html`.
  - Windows: `IFileOpenDialog` with one "Markdown, HTML and text" filter entry and one "All files" entry, as the other buttons do.
- [ ] Picked files go to the item's `attachments/` folder, or the spec's `spec-assets/attachments/`, exactly like the other non-image buttons.
  - They are linked as `[name](attachments/name)` at the caret, or under `## Attachments` at the end of the document.
  - The status bar says "Attached N file(s) to attachments/."
  - The folder and 50 MB rules from FEAT-fair-clover-UR5X apply unchanged.
  - Use the existing `attachFromStrip` / `attachPicked` on the Mac and `on_strip` on Windows. No new copy code is needed.
- [ ] The front-matter `kind` comes from `attachments::kind_for`, unchanged: `markdown` for `.md`/`.markdown`/`.mdown`, `text` for `.html`/`.htm`/`.txt`/`.text`. The core doesn't change.
- [ ] Icon and ids:
  - Mac: SF Symbol `doc.text`, accessibility id `attachMarkdown`.
  - Windows:
    - a new `Icon::Markdown` in `windows/src/icons.rs` with the Segoe Fluent glyph `\u{F000}` (KnowledgeArticle), added to `ALL` so the glyph-coverage test checks it;
    - automation id `AttachMarkdown`;
    - accessible name "Attach Markdown".

### 2. Tooltip lists the accepted types

- [ ] The tooltip names every accepted type, then the target folder:
  - Mac (`typesLabel`): "Attach Markdown: Markdown (.md, .markdown, .mdown), HTML (.html, .htm) and plain text (.txt, .text). Copied to attachments/ in <ID> so the assistant and coding agents can read them." For a spec, the folder part reads `spec-assets/attachments/`, as for the other buttons.
  - Windows: "Attach Markdown: md, markdown, mdown, html, htm, txt, text. Copied to the item's attachments/ (a spec's spec-assets/attachments/) and linked from the text." All 7 extensions fit under the existing 8-extension limit, so there is no "…".
- [x] The Mac picker's message stays as it is now: "Copied to attachments/ in <ID> so the assistant and coding agents can read them."

### 3. Attach Log narrowed

- [ ] Remove `md`, `markdown`, `mdown`, `html` and `htm` from Attach Log on both platforms.
- [ ] Attach Log keeps `log`, `out`, `err`, `trace`, `crash`, `ips`, `dmp`, `stacktrace`, `jsonl`, `har`, `txt`, `text`, `json`, `xml`, `yaml`, `yml`, `toml`, `ini`, `cfg`, `conf`.
  - `txt`/`text` stay on both buttons, because plain-text logs are often saved as `.txt`.
- [x] Mac `typesLabel` for Attach Log becomes "logs, crash reports, JSON, YAML, XML and other text files".

### 4. Windows plumbing and narrow widths

- [ ] `windows/src/ids.rs`: add `IDC_STRIP_MARKDOWN = 3005` and renumber:
  - `IDC_STRIP_LOG = 3006`
  - `IDC_STRIP_EXPAND = 3007`
  - `IDC_STRIP_SEP = 3008`
  - `IDC_STRIP_DIVIDER = 3009`

  The click range `IDC_STRIP_IMAGE..=IDC_STRIP_EXPAND` in `windows/src/app.rs` then still covers every strip button. `IDC_ITEMS_TOOLTIP` (3010) is unchanged.
- [ ] `STRIP` becomes `[StripButton; 6]` and `Strip::buttons` becomes `[HWND; 6]`. Update the module doc comment at the top of `docs.rs`, which lists the buttons.
- [ ] Six labelled buttons plus Expand Spec don't fit at the editor's minimum width. On Windows, when they wouldn't fit, `layout_strip` shows the attach buttons as icons only. Their names stay in the accessible name and the tooltip. Mac already falls back to icons through `ViewThatFits`.
- [ ] Expand Spec never overlaps an attach button and is never pushed past the strip's right edge.

## Acceptance criteria

- [ ] `./build.sh test` passes on macOS, and the Windows UI Automation tests pass.
- [x] XCUITest:
  - Open FEAT-0001 and click `attachMarkdown`, picking fixtures `sample.md` and `sample.html`. Add both to `mac/Tests/UITestFixtures/`; `PLANNER_EXPLORER_UITEST_PICK` takes both paths, separated by a newline.
  - Both files are in `FEAT-0001-login/attachments/`.
  - The front matter lists `sample.md` with `kind: markdown` and `sample.html` with `kind: text`.
  - `README.md` contains `[sample.md](attachments/sample.md)` and `[sample.html](attachments/sample.html)`.
- [ ] XCUITest: the help text of `attachMarkdown` contains `.md`, `.html` and `.txt`. — not possible in XCUITest on macOS (help text isn't exposed); checked by the Mac unit test `testAttachKindExtensions` instead.
- [x] XCUITest: at the minimum window width, all six attach buttons and `expandSpec` exist and are hittable.
- [ ] UI Automation test (`windows/tests/ui.rs`):
  - invoking `AttachMarkdown` with the same two fixtures gives the same files, front matter and links;
  - the button's tooltip contains `md`, `html` and `txt`.
- [ ] Unit test (Mac `AttachKind`, and the Windows `STRIP` table):
  - the Markdown extensions are exactly the seven listed;
  - Log no longer contains `md` or `html`;
  - every extension on every button maps through `kind_for` to a kind other than `other`.
- [ ] Manual check on macOS and Windows, light and dark, at the editor's minimum width:
  - the strip shows six attach buttons, falling back to icons when narrow;
  - the tooltip lists the types;
  - the Markdown picker hides `.log` and `.pdf` files.

## Design notes

- **Builds on FEAT-fair-clover-UR5X.** That item's strip is already in the code, so this is a change on top of it. FEAT-fair-clover-UR5X itself isn't edited; its "Attach Log" row and its test for Attach Log's types stay as history. Whoever implements this item should check that no existing test asserts Attach Log accepts `.md` or `.html`.
- **Kinds aren't changed.** `kind_for` records HTML and `.txt` as `text`, not `markdown`. The button groups files by what people attach together, while `kind` says what the file is. That keeps the on-disk format the same, as spec §4 requires.
- **`.txt` on both buttons.** Notes and logs both use `.txt`. Offering it on both pickers costs nothing, and either way it ends up in `attachments/` with `kind: text`.
- **Spec change.** The editor-strip bullet in spec.md (line 263) lists the strip's buttons as "Attach Image, Attach Zip, Attach Office, Attach PDF and Attach Log". When this is built, Attach Markdown needs adding there. I haven't edited spec.md.
- **Approval.** This item is `proposed` and not approved; it needs approval in the Planner before it is implemented.

## Implementation log

### 2026-11-29
- Implemented on the Mac and tested: `AttachKind.markdown` (Attach Markdown between PDF and Log, `doc.text`, `attachMarkdown`, the seven extensions plus `UTType.plainText`/`.html`), Attach Log narrowed, the new tooltip and Log `typesLabel`, the tooltip moved into `AttachKind.help(target:)`. Unit test `testAttachKindExtensions` (types, Log narrowed, every extension's `attachmentKind` isn't `other`, exact tooltip text). XCUITests `testAttachMarkdownFromTheStrip` (fixtures `sample.md` and `sample.html`, both copied, kinds `markdown`/`text`, both links) and `testAllAttachButtonsFitAtTheMinimumWidth` pass.
- Implemented on Windows (written, type-checks and cross-builds for x86_64-pc-windows-msvc, not run): `IDC_STRIP_MARKDOWN = 3005` with Log/Expand/Sep/Divider renumbered to 3006–3009, `Icon::Markdown` (U+F000) in `ALL`, `STRIP: [StripButton; 6]`, `Strip::buttons: [HWND; 6]`, module doc. `layout_strip` shows the attach buttons as icons only when the labels don't fit beside Expand Spec. Below that, Expand Spec goes icon-only too, and any attach button that still doesn't fit is hidden, so Expand Spec never overlaps a button or leaves the strip (the Windows editor can be 200 DIP wide). The tooltip is also set as the buttons' accessible Help (`util::set_accessible_help`), so UIA can read it. Unit test `strip_table_types`; UI Automation test `attach_markdown_from_the_strip` with a new `pick_many_in_dialog` helper.
- Deviations: XCUITest can't read help text on macOS (no AXHelp attribute, and no hover tooltip under automation), so the tooltip box is covered by the unit test's exact-text check instead and stays unchecked. The Mac window's real minimum width is about 921 pt (the panes' own minimums), not the 640 pt `minSize`. The min-width test sizes the window with the new UI-test-only `PLANNER_EXPLORER_UITEST_WINDOW` variable, with the assistant panel open.
- spec.md line 263 now lists Attach Markdown, as this item's Design notes asked.
- Not done: boxes that cover both apps stay unchecked until the Windows code has been built and run on Windows (unit test, UI Automation tests, glyph coverage for U+F000). Manual checks not done. `./build.sh test` fails only on four Mac UI tests that already failed before this change (see FEAT-brisk-mink-4YU9's log).
- Files: mac/Sources/PlannerExplorer/Views/EditorActionStrip.swift, mac/Sources/PlannerExplorer/App/{main,WorkspaceWindowController}.swift, mac/Tests/{PlannerExplorerTests,PlannerExplorerUITests}/*.swift, mac/Tests/UITestFixtures/{sample.md,sample.html,README.md}, windows/src/{docs,ids,icons,util}.rs, windows/tests/ui.rs, spec.md
- Commit/PR: not committed yet
