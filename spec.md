# Planner Explorer

## 1. Purpose

Planner Explorer is an open-source version of the Planner app. It will be published on GitHub alongside an article about using specifications when developing with AI. It keeps the Planner's core idea: a repo-level `spec.md`, plus feature specs, bug reports and tasks stored as Markdown in `.plans/`, each made ready for machine execution with help from an AI assistant. The AI integration is new: the assistant talks to OpenRouter with the user's own key and does not use Claude Code or Codex.

Deliverables:

- A Rust core shared by every front end.
- A macOS app (SwiftUI/AppKit).
- A Windows app (Rust, [windows-rs](https://github.com/microsoft/windows-rs), Win32 + WebView2).
- A terminal app (Rust, [ratatui](https://ratatui.rs)) for macOS (Apple Silicon), Windows (x64, Arm64) and Linux.
- One build script, a README, self-tests, automated UI tests, an Apache-2.0 license and a third-party license list.

### Goals

- Show, in a small and readable code base, how a spec plus approved, checklist-driven items lets an AI work predictably.
- Open the same repos as the Planner. The on-disk format (folders, front matter, ids, `AGENTS.md`) is identical, so a repo can move between the two apps.
- Look and behave the same on all three front ends, as far as each platform allows.

### Non-goals

- No Claude Code, Codex or any other local agent CLI. No shell commands run by the AI.
- No git operations (commit, push, branch). Users use git as usual.
- No code signing, notarization or installers. Builds are unsigned (macOS builds are ad-hoc signed).
- No cloud sync, accounts or telemetry.

## 2. Source and starting point

- Start from the Planner code at `/Users/danieljebaraj/Documents/git/Planner`. Copy what is needed; do not reference it as a submodule or path dependency.
  - Copy `core/` (folder detection, classification, front matter, ids, items, attachments, instructions, spec handling) into `core/` and keep its tests.
  - Copy `App/Sources/Planner`, `App/Sources/MarkdownCore`, `App/Resources/Preview` and `App/Tests` into `mac/`.
  - Copy `docs/CONVENTIONS.md` into `docs/CONVENTIONS.md` and update app names.
- Remove everything specific to Claude Code and Codex: `AssistantProvider.swift`, `CodexProtocol.swift`, `StreamEvents.swift`, their tests, the Claude/Codex settings panes, the provider picker and the `PLANNER_SELFTEST_CODEX*` hooks.
- Rename user-visible strings from "Planner" to "Planner Explorer". Keep the term "planner folder".
- Change the license metadata of every copied file to Apache-2.0 (see section 12).

## 3. Repository layout

| Path | Contents |
| --- | --- |
| `core/` | Rust crate `planner-core`: everything that decides what is on disk, plus the AI assistant engine (section 6). UniFFI exports for Swift. |
| `mac/` | macOS app: Xcode project generated from `mac/project.yml` (XcodeGen), Swift sources, preview resources, unit tests and UI tests. |
| `windows/` | Rust crate `planner-explorer-win`: the Windows app. Depends on `core` directly (no FFI). |
| `tui/` | Rust crate `planner-explorer-cli`: the terminal app, binary `planner-explorer`. Depends on `core` directly. |
| `shared/preview/` | The preview page and its libraries (markdown-it, KaTeX, Mermaid, highlight.js), used by the Mac and Windows apps and by the TUI's "open preview in browser". One copy only. |
| `assets/icon/` | Icon source (SVG) and generated PNG/ICNS/ICO files. |
| `docs/` | `CONVENTIONS.md` and screenshots for the README. |
| `build.sh` | The single build script (section 11). |
| `Cargo.toml` | Cargo workspace with members `core`, `windows` (built only on Windows hosts) and `tui`. |
| `README.md`, `LICENSE`, `NOTICE`, `THIRD_PARTY_LICENSES.md`, `.gitignore`, `deny.toml`, `about.toml` | See sections 12 and 13. |

## 4. The planner model (unchanged from the Planner)

The format follows `docs/CONVENTIONS.md`. In summary:

- **Spec.** `spec.md` at the repo root, or in a component folder (for example `backend/spec.md`), describes the product or the component. It has no front matter and no id.
- **Planner folders.** `.plans/` holds `features/`, `bugs/` and `tasks/`. Each planner folder has `AGENTS.md`, `CLAUDE.md` (containing `@AGENTS.md`) and `.planner.toml`. The core generates these files with the same `<!-- planner:begin v6 -->` block the Planner writes, so other coding agents that implement items read the same rules. Folders are detected by the same name conventions and markers as the Planner.
- **Items.** Each item is a folder `<ID>-<slug>/` containing `README.md`, plus `images/` and `attachments/`. The front matter keys, statuses, `implementation` / `fix` + `verified` / `done` fields, checklists and the `## Implementation log` work exactly as in the Planner.
- **IDs.** `FEAT-`, `BUG-` or `TASK-`, then two random words and a four-character code with at least one digit, unique across all planner folders in the repo. Numbered legacy ids stay valid.
- **Set Up.** In a repo with no `spec.md` or no `.plans/`, a banner offers Set Up, which creates `spec.md` (from a template with the headings Purpose, Users, Requirements, Architecture, Milestones) and `.plans/` with `features/`, `bugs/` and `tasks/`.

### 4.1 Where new items go

New Feature, New Bug and New Task **always** create the item in the matching type folder of the `.plans/` the item belongs to, whatever is selected in the sidebar:

1. If the selection (folder, item or spec) is inside a component folder that has its own `.plans/`, use `<component>/.plans/<features|bugs|tasks>/`.
2. Otherwise use `<repo>/.plans/<features|bugs|tasks>/`.
3. If that type folder is missing, create it (with `AGENTS.md`, `CLAUDE.md` and `.planner.toml`) without asking. If `.plans/` itself is missing, run Set Up first and say so in a one-line notice.

Selecting an unrelated folder (`src/`, `docs/`, a bugs folder when creating a feature) never changes the target. This replaces the Planner's selection-based rule. Edge cases:

- A repo that still uses `plans/` instead of `.plans/` gets the "Move to .plans" banner. Until the user moves it, items go into `plans/<type>/`.
- A legacy single-type folder elsewhere in the repo (for example `docs/bugs/`) is still listed and editable, but it is never a target for new items.

### 4.2 Approval

- Items have `approved: yes | no`. Approve for Implementation sets `approved: yes` and `approved-on: <today>`. Revoke Approval sets `approved: no` and removes `approved-on`.
- Available from the toolbar, the Item menu (⌥⌘A on Mac, Ctrl+Alt+A on Windows, `a` in the TUI), the item context menu, and for multi-selection in the item list.
- The AI assistant can never change `approved` or `approved-on` (enforced in the core, section 6.5).

### 4.3 Hiding finished items

- A filter offers **All**, **Open** and **Done**. Done means feature `done`/`dropped`, bug `fixed`/`verified`/`wont-fix`/`duplicate`, task `done`/`dropped`.
- Mac: the filter menu next to the item filter and View › Hide Done Items (⌥⌘D). Windows: a filter drop-down above the item list and View › Hide Done Items (Ctrl+Alt+D). TUI: `h` cycles All → Open → Done.
- The choice is remembered per repo.

## 5. Rust core (`core/`)

### 5.1 Responsibilities

- Everything from the Planner core: scanning and classifying folders, items, ids, front matter edits that keep comments and key order, attachments and reconciliation, `AGENTS.md` generation and upgrade, specs, and moving items and folders.
- The new-item target rule (4.1) as a single function, `target_folder_for_new(repo, selection, item_type) -> PathBuf`, so every front end behaves the same.
- Done filtering (4.3): `is_done(item) -> bool` and `list_items(folder, filter)`.
- Attachment text extraction for the AI (6.6).
- The AI assistant engine (section 6): the OpenRouter client, model selection, tools, staged edits and review.
- Settings and the secure key store (6.2).
- File watching: the `notify` crate reports outside changes, debounced to 300 ms.

### 5.2 API shape

- One `Repo` object (`open(path)`, `scan()`, `items(folder, filter)`, `create_item(type, title, selection)`, `approve(ids)`, `set_status`, `add_attachment(item_or_spec, path)`, `add_attachment_bytes(item_or_spec, name, bytes)`, `remove_attachment`, `spec_files()`, `set_up()`, …) and one `Assistant` object (section 6).
- Long operations (AI requests, scans of big repos) are async inside the core (tokio). Results reach the UI through a callback or event channel:
  - Swift: UniFFI callback interface, with `async` functions exported as Swift `async`.
  - Windows and TUI: a `tokio::sync::mpsc` receiver polled from the UI loop.
- Functions ending in `_in_text` transform editor text in memory. All other functions read and write files atomically (write to a temp file, then rename).
- Errors are a single `CoreError` enum with user-readable messages.

### 5.3 Dependencies

- Allowed: `serde`, `serde_yaml` (or the maintained fork `serde_yml` if the license check passes), `toml`, `time`, `thiserror`, `uniffi`, `tokio`, `reqwest` with `rustls` and `rustls-platform-verifier` (no `webpki-roots`), `notify`, `keyring`, `directories`, `ignore`, `regex`, `similar` (diffs), `zip`, `quick-xml`, `pdf-extract` or `lopdf` (subject to the license check), `pulldown-cmark`.
- Every dependency must pass `cargo deny check licenses` (section 12).

## 6. AI assistant (OpenRouter)

### 6.1 What it does

The assistant helps write and refine `spec.md` and items so they are unambiguous, complete and testable, which is the same job Claude does in the Planner. It works in a side panel on Mac and Windows, and in a pane in the TUI. Quick actions:

- **Complete with AI** (Mac ⌥⌘I, Windows Ctrl+Alt+I, TUI `c`): asks clarifying questions first, then fills in the item or spec. For a spec, it also suggests a first set of features, which are created only when the user accepts them.
- **Check Progress**: compares an approved item's checklists with the code and checks only the boxes that are fully implemented. It updates `status`, `updated` and the Implementation log as `AGENTS.md` says. On an unapproved item it refuses and explains that the item needs approval.
- **Check Folder**: runs Check Progress for every open, approved item in a folder, one at a time, with a single combined review at the end.
- Complete with AI, Check Progress and Check Folder sit in a bar above the item list's "Filter items" field (icon-only with tooltips when the column is narrow); a run opens the assistant panel.
- **Expand Spec** (Mac ⌥⌘E, Windows Ctrl+Alt+E, TUI `x`; a button in the strip under the editor and Item › Expand Spec): sends the user-editable expand instruction from Settings (default "Expand this spec. Ask any questions in an interactive manner to clarify.") plus a fixed suffix the core adds, which names the file and the editing rules (ask with `ask_user`, propose with `edit_file`, no box checks, no approval changes).
- Free-form chat about the current item or spec: the composer is for the user's own custom instructions. Files reach the assistant only as item attachments (section 6.6), never as conversation-only uploads.

### 6.2 API key and settings

- The user enters their OpenRouter API key in Settings (Mac: Settings › AI; Windows: File › Settings › AI; TUI: `planner-explorer config set-key`, or the settings screen `,`). A **Test** button calls `GET https://openrouter.ai/api/v1/key` and shows the key's label and remaining credit, or the error.
- The key is stored with the `keyring` crate: macOS Keychain, Windows Credential Manager, Linux Secret Service. If no secret service is available (for example on a headless Linux box), the TUI reads `OPENROUTER_API_KEY` from the environment and says where the key came from. The key is never written to the repo, config files or logs, and never shown again after entry (only its last 4 characters).
- With no key, the assistant panel shows a short explanation, a link to `https://openrouter.ai/keys` and the field to paste the key. Everything except the AI works without a key.
- Settings live in the OS config directory (`directories` crate) as `config.toml`: `model = "auto" | "<openrouter model id>"`, `web_access = true | false`, `blend_input_weight = 3`, `blend_output_weight = 1`, `expand_instruction = "<text>"` (empty means the default). Price data is cached in `prices.json` next to it.

### 6.3 Model selection ("auto")

- The default model is `auto`. Users can instead pick any model from OpenRouter's model list in Settings (a searchable list fetched from `GET /api/v1/models`, showing name, id and prices).
- **Candidates.** From `GET /api/v1/models`:
  - Claude: the model whose id matches `^anthropic/claude-sonnet-[0-9.\-]+$` and has the newest `created` timestamp.
  - OpenAI: the model whose id matches `^openai/gpt-[0-9.\-]+-sol$` (the GPT Sol line) and has the newest `created` timestamp.
  - Larger models such as Claude Opus or GPT Astra are used only when picked in Settings.
  - `prices.json` records the version of this rule (`rule`); a cache from another version is stale and isn't used as a fallback, so a rule change takes effect at once.
  - Ids with suffixes such as `:beta`, `:free`, `:online` or `-preview` are ignored.
- **Price.** Blended price per token = (3 × `pricing.prompt` + 1 × `pricing.completion`) / 4. The weights come from `config.toml`. Pick the cheaper candidate; on a tie, pick Claude. If only one candidate exists, use it.
- **When it is checked.** Selection happens when a conversation starts and again whenever the model setting changes. If `prices.json` is less than 24 hours old, its stored choice is reused without a network call. Otherwise the model list is fetched, the choice is recomputed and saved with a timestamp. For `auto`, prices are never fetched more than once in 24 hours, even across app restarts or several open windows (the timestamp in `prices.json` is the lock).
- **A picked model.** Its price and capabilities (image and PDF input, context length) come from the cached model list (`models.json`, saved with the time it was fetched). The list is fetched again when it is missing, more than 24 hours old, or doesn't contain the picked id. If that fetch fails, the cached entry is used, or a placeholder with unknown price and no attachment support, with the notice "Couldn't load details for <id>; prices and attachment support are unknown."
- **Switching models in a conversation.** Changing the model in Settings switches the open conversation from its next message.
  - The transcript, history, running cost and staged changes are kept.
  - The header updates at once, and the transcript shows "Switched to <id>."
  - A reply in progress finishes on the old model, and the switch happens when it ends.
  - If nothing has been sent yet, the model is simply chosen on the first send.
  - If the new model can't be loaded, the conversation stays on the old one and shows the error.
  - Earlier attachments the new model can't take (images, PDFs) are replaced in the request by a short note, for example `[image shot.png not sent: <id> doesn't accept images]`. The stored history keeps the originals.
  - If the history is longer than the new model's context window, the switch still happens, with a warning suggesting New Chat.
  - Switching to `auto` runs the auto rule, and no "Switched" notice is shown if it picks the model already in use.
- **Failures.** If the fetch fails and a stale `prices.json` exists, use its choice and show "Using cached model choice from <date>". If there is no cache, show the error with a Retry button.
- The panel header shows the active model, for example `Auto · anthropic/claude-sonnet-5.5 · $X.XX / M tokens (blended)`. A tooltip, or `?` in the TUI, explains the rule.

### 6.4 Web access

- Web access is **on by default**. When it is on, requests include OpenRouter's web search plugin (`"plugins": [{ "id": "web" }]`).
- A toggle in the assistant panel header (a globe icon on Mac, a "Web on" / "Web off" button on Windows, `w` in the TUI) and in Settings turns it off. The setting persists. The current state is always visible in the panel header.

### 6.5 Tools and edit rules

The core runs the tool loop through OpenRouter's OpenAI-compatible tool calling. Tools:

| Tool | Behaviour |
| --- | --- |
| `list_dir(path)` | Lists a directory inside the repo. Respects `.gitignore` (`ignore` crate). |
| `read_file(path, offset?, limit?)` | Reads a text file inside the repo, up to 2,000 lines per call. |
| `search(pattern, path?, glob?)` | Regex search inside the repo, at most 200 matches. |
| `read_attachment(path)` | Reads an attachment of the current item or spec (see 6.6). |
| `write_file(path, content)` / `edit_file(path, old, new)` | Proposes a change. Allowed only for `.md` items inside planner folders and for `spec.md` files. Never allowed for `AGENTS.md`, `CLAUDE.md`, `.planner.toml` or attachments. |
| `new_item(type, title)` | Proposes a new item. The core assigns the id and the folder using rule 4.1. |
| `ask_user(questions)` | Shows 1–4 questions, each with 2–4 options plus "Other", and waits for the answers. Used for clarifying questions. |

Rules the core enforces, whatever the model says:

- Paths are canonicalised. Anything outside the repo root, or reached through a symlink that leaves the repo, is rejected.
- Proposed changes that alter `approved` or `approved-on` are rejected, with an explanation returned to the model.
- On items with `approved: no`, a proposed change that checks a box or moves `status` past `planned` (features), `confirmed` (bugs) or `todo` (tasks) is rejected.
- A run is capped at 40 tool calls. The user can stop a run at any time.

A system prompt that ships with the core states the same rules, the planner conventions and the job (make items ready for machine execution). It includes the text of the relevant `AGENTS.md` and the nearest `spec.md`.

### 6.6 Attachments the AI can read

- Images (png, jpg, gif, webp, heic converted to png, svg rasterised to png) are sent as image parts when the model supports image input. Otherwise the AI gets the file name and size only.
- PDF is sent as an OpenRouter file part. If that is not supported, extracted text is sent instead.
- Word (`.docx`), Excel (`.xlsx`) and PowerPoint (`.pptx`) are unzipped, and their text (paragraphs, cell values per sheet, slide text) is extracted in the core.
- Zip files: the AI first gets the file list, then can read text files inside up to 1 MB each.
- Markdown and text files are read as text, up to 1 MB.
- Legacy binary `.doc`, `.xls` and `.ppt` files: the AI is told the format is not supported.

### 6.7 Review before anything is written

- Proposed changes are staged in memory, never written while the run is going.
- When the run ends, the UI shows each changed file as a diff (`similar` crate) with per-hunk **Accept** / **Reject** and Accept All / Reject All. New items show their whole file.
- Only accepted hunks are written, atomically. If the file changed on disk since the run started, the review says so and offers to re-run.

### 6.8 Requests, cost and errors

- `POST https://openrouter.ai/api/v1/chat/completions` with streaming (SSE). Headers: `Authorization: Bearer <key>`, `HTTP-Referer: <GitHub repo URL>`, `X-Title: Planner Explorer`. `usage: { include: true }` is set so OpenRouter returns cost.
- The panel shows streamed text, tool calls as compact lines ("Read src/main.rs"), and the conversation's running cost in USD.
- HTTP 401: "Key rejected", with a link to Settings. 402: "Out of credit", with a link to OpenRouter credits. 429: back off and retry 3 times (1 s, 4 s, 16 s), then show the error. Network errors show Retry. Errors never lose the conversation.

### 6.9 Testability

- The OpenRouter base URL is configurable through the environment variable `PLANNER_EXPLORER_OPENROUTER_URL`.
- A built-in mock provider (`PLANNER_EXPLORER_AI_MOCK=<path to script.json>`) replays scripted responses and tool calls, so self-tests, UI tests and CI never need a key or the network.

## 7. Editor, preview and spec window

These apply to all three front ends unless a section says otherwise.

### 7.1 Editor and preview

- The editor is the Planner's Markdown editing experience: syntax highlighting, smart lists, task checkboxes, tables, find/replace, and highlighted item ids.
- **Source**, **Split** and **Preview** modes. Mac: a toolbar segmented control, ⌘/ for Preview, ⌃⌘/ for Split. Windows: toolbar buttons, Ctrl+/ and Ctrl+Shift+/. TUI: `Tab` cycles the modes. Split has a draggable divider, and its position is remembered. The preview re-renders as you type (debounced to 150 ms) and follows the editor's scroll position. Clicking a checkbox in the preview toggles it in the source.
- **Diagrams.**
  - Fenced ```` ```mermaid ```` blocks render as diagrams in Preview and Split (Mac and Windows: bundled Mermaid). The TUI shows the block source with a "diagram" badge, and `o` opens the rendered preview in the default browser.
  - `.svg` images and inline ```` ```svg ```` blocks render as images. SVG content is sanitised before rendering: scripts, event attributes and external references are removed.
- **Images.**
  - Linked images (`![alt](images/x.png)`) render in Preview and Split.
  - The Mac editor also renders them inline in the source, as the Planner does.
  - The TUI renders images with `ratatui-image` when the terminal supports Kitty, iTerm2 or Sixel graphics. Otherwise it shows `[image: images/x.png]`, and `o` opens the image in the system viewer.
- **Copy and paste of images.**
  - Pasting image data, such as a screenshot, saves it as `images/pasted-<yyyyMMdd-HHmmss>.png` in the item's folder (or next to `spec.md`, see 7.2), adds it to `attachments:` (items only) and inserts `![](images/…)` at the cursor.
  - Copying a rendered image in the preview puts the image on the clipboard.
  - The TUI cannot paste image data. It offers `planner-explorer attach <file>`, and an `i` key that asks for a path.

### 7.2 Spec window and the Attachments tab

The spec window is the editor for `spec.md` (root or component). It has two tabs: **Spec** (the editor/preview above) and **Attachments**. Items keep the Planner's attachments in the header, and they also get the same Attachments tab.

- **Storage for a spec.** Since `spec.md` has no front matter, spec attachments live in `spec-assets/images/` and `spec-assets/attachments/` next to that `spec.md`. They are listed in `spec-assets/attachments.yaml`, using the same entry format as item front matter (`file`, `kind`, `size`, `added`, `description`). Items keep their own folders and front matter, as in the Planner.
- **Accepted types**: images (png, jpg, jpeg, gif, webp, heic, svg), PDF, zip, Word (doc, docx, rtf, odt), Excel (xls, xlsx, csv, ods), PowerPoint (ppt, pptx, odp), Markdown (md, markdown) and text (txt, log, json, yaml, toml). Other types are accepted as kind `other` after a confirmation.
- **Adding.** In the Attachments tab:
  - drag and drop files onto the tab or the editor;
  - use an **Add…** button with a file picker (multi-select);
  - paste copied files from Finder or Explorer (⌘V / Ctrl+V).
  - The TUI uses `planner-explorer attach <path> [--to <item-id|spec-path>]` or the `i` key.
  - Images go to `images/`, everything else to `attachments/`. Name clashes get `-2`, `-3`, ….
- **Pasting into the spec window** (as the user asked):
  - Pasting **files** copied in Finder or Explorer adds them as attachments. If the editor has focus, it also inserts a link: `![](…)` for images, `[name](…)` for other files.
  - Pasting **image data** (screenshots, images copied from apps) saves a PNG in `images/`, adds it as an attachment and inserts it inline.
- **Managing.** A list with icon, name, kind, size, date added and description. Actions:
  - Open (default app);
  - Quick Look on Mac;
  - Reveal in Finder or Explorer;
  - Insert Link;
  - Edit Description;
  - Rename (also updates links in `spec.md` or `README.md`);
  - Remove (asks for confirmation and warns if the file is still linked).
- **Reconciling.** The list is reconciled with the folders on open and after every change, as in the Planner.

## 8. macOS app (`mac/`)

- SwiftUI + AppKit, based on the Planner app. Minimum macOS 26.0, Apple Silicon (arm64) only, Xcode 26+, XcodeGen. Bundle id `com.syncfusion.PlannerExplorer` (Debug builds: `com.syncfusion.PlannerExplorer.debug`, display name "Planner Explorer Debug").
- The core is linked as a static library and xcframework, with UniFFI-generated Swift bindings, as in the Planner (`scripts/build-core.sh` becomes part of `build.sh mac`).
- Keeps all Planner features except Claude/Codex: repo windows, Favorites/Recents, sidebar with folder kinds and icons, item list and header, tabs, PDF export, verify, move, duplicate ids, banners.
- The new assistant panel (⇧⌘L) is built on the core `Assistant`. It has the composer for custom instructions (Return or ⌘Return sends, Shift/Option+Return inserts a newline), the model header, the web toggle, `ask_user` question cards, streamed output and the review sheet. The composer's message box is resizable with a splitter above it; its height is remembered.
- Under the editor, above the status bar, an action strip has Attach Image, Attach Zip, Attach Office, Attach PDF, Attach Markdown (Markdown, HTML and plain text) and Attach Log (each copies picked files into the item's `images/` or `attachments/`, or the spec's `spec-assets/`, and links them) and the Expand Spec button.
- Settings › AI: API key field and Test, model (Auto or a picked model, switching the open conversation), web access, the Expand Spec instruction, and the blend weights (advanced).
- Self-test: `"Planner Explorer.app/Contents/MacOS/Planner Explorer" --selftest [--repo <path>]` (section 10.2).

## 9. Windows app (`windows/`)

- Rust with `windows` (windows-rs) and `webview2-com`. Windows 10 21H2+ and Windows 11, x64 and Arm64. The WebView2 Evergreen runtime is required: it ships with Windows 11. On Windows 10 the app checks for it at startup and links to the installer if it is missing.
- **Native appearance.**
  - Standard window frame and title bar (no custom chrome).
  - Common Controls v6 through the application manifest.
  - Per-Monitor V2 DPI awareness.
  - Segoe UI Variable font (Segoe UI on Windows 10).
  - Dark mode follows the system: `DwmSetWindowAttribute` with `DWMWA_USE_IMMERSIVE_DARK_MODE`, plus dark themes for the controls.
  - Mica backdrop on Windows 11 (`DWMWA_SYSTEMBACKDROP_TYPE`).
  - Standard menus and accelerators. Menu items show monochrome Segoe Fluent Icons glyphs (Segoe MDL2 Assets on Windows 10), drawn from the system icon font at the current DPI and in the theme's text colour. Checked items with an icon show it on an accent-tinted square.
  - Scroll bars appear only when content overflows, and are dark in dark mode.
  - High contrast mode uses the system colours, with no forced dark styling or Mica.
  - Without the icon font, the toolbar, menus and buttons fall back to text only.
- **Layout mirrors the Mac app**:
  - a toolbar (rebar with buttons that show an icon and a label: New ▾, Approve, Verify, Source/Split/Preview, Hide Done filter, Assistant). In dark mode the toolbar is drawn by the app so it matches the window;
  - left: a sidebar with tabs Folders / Favorites / Recents, a tree view with the same folder icons and colours as the Mac app;
  - middle: the item list (list view, report mode) with id, title, status and priority badges;
  - right: the item header, a tab control (open items), the editor and preview, and the collapsible assistant panel.
  - Splitters are draggable, and their positions are remembered.
- **Editor.** A RichEdit (Msftedit) control with Markdown highlighting driven by a `pulldown-cmark` tokenizer in Rust, smart list continuation, and checkbox toggling with Ctrl+Enter. Find/replace uses the standard Find dialog. Preview, Split, Mermaid, SVG and images render in WebView2 using `shared/preview/`.
- **Clipboard.** `CF_HDROP` (files) is added as attachments. `CF_DIB`/`CF_PNG` (image data) is saved as PNG (rule 7.1/7.2). Drag and drop uses `IDropTarget`.
- **Assistant panel.** It is built with native controls:
  - a read-only RichEdit for the transcript;
  - the composer: the edit box for custom instructions across the panel, with an icon button row under it (Send, replaced by Stop while a run is in progress; Return or Ctrl+Enter sends, Shift/Alt+Return inserts a newline). Its scroll bar appears only when the text overflows;
  - icons on the panel's buttons, and a text "Web on" / "Web off" toggle;
  - question cards as group boxes with radio buttons;
  - the review as a dialog with a diff view in WebView2 and per-hunk Accept/Reject buttons.
- The composer's message box is resizable with a splitter above it; its height is remembered.
- The editor has the same attachment and Expand Spec strip as the Mac app, above the status bar.
- Settings dialog (property sheet): AI (key, Test, model, web access, Expand Spec instruction) and General.
- Self-test: `planner-explorer-win.exe --selftest [--repo <path>]`. After the core steps it checks the Windows UI: the icon font is present, menu items with an icon command carry a bitmap, and every toolbar button has an image.

## 10. Terminal app (`tui/`) and tests

### 10.1 TUI

- Binary `planner-explorer`. Built for `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, and `aarch64-unknown-linux-gnu` when that target is installed. Uses `ratatui`, `crossterm`, `tui-textarea` and `ratatui-image`.
- **Interactive mode** (`planner-explorer [repo]`, default the current directory, resolved to the git root):
  - Panes: folders / items / editor-preview / assistant.
  - Keys: `Tab` / `Shift+Tab` move between panes; `n` New (then `f` / `b` / `t`); `a` approve; `v` verify; `h` done filter; `Tab` in the editor cycles Source/Split/Preview; `e` opens the item in `$VISUAL` or `$EDITOR` (falling back to `vi`, or `notepad` on Windows) and reloads it on exit; `c` Complete with AI; `x` Expand Spec; `p` Check Progress; `w` web toggle; `o` open preview or image externally; `i` attach file; `,` settings; `?` help; `q` quit.
  - The built-in editor is `tui-textarea` with Markdown highlighting. `Ctrl+S` saves.
  - Review: a diff view with `y` (accept hunk), `n` (reject hunk), `Y` / `N` (all).
- **Subcommands** (same options as the GUIs, for scripting):
  - `planner-explorer list [--type feature|bug|task] [--filter all|open|done] [--json]`
  - `planner-explorer new feature|bug|task "<title>"` prints the new id and path.
  - `planner-explorer approve <id>…` and `planner-explorer revoke <id>…`
  - `planner-explorer attach <path> [--to <item-id|spec-path>]`
  - `planner-explorer setup`
  - `planner-explorer config set-key | show | set model <id|auto> | set web on|off | set-expand-instruction "<text>"`
  - `planner-explorer selftest [--repo <path>]`
  - `--help` on the binary and on each subcommand (`clap`).
- Exit codes: 0 success, 1 user error (message on stderr), 2 internal error.

### 10.2 Self-test

Each front end has `--selftest` (and the TUI has `selftest`). It creates a temporary repo, unless `--repo` is given, runs the scenario below against the core, prints one line per step (`PASS`/`FAIL <reason>`) and exits 0 only if all steps pass. It runs with the mock AI provider and needs no key or network.

1. Set Up creates `spec.md` and `.plans/{features,bugs,tasks}` with `AGENTS.md`, `CLAUDE.md` and `.planner.toml`.
2. New Feature, New Bug and New Task, with `src/` selected, land in `.plans/features`, `.plans/bugs` and `.plans/tasks` (rule 4.1).
3. Ids are unique and match the id format.
4. Approve sets `approved: yes` and `approved-on`. Revoke clears them.
5. The done filter hides a `done` feature and a `fixed` bug.
6. Adding a PDF, a PNG, a docx and a zip to an item and to `spec.md` puts them in the right folders and lists them. Reconciling after a manual delete drops the entry.
7. Pasting image bytes creates `images/pasted-*.png`.
8. The mock AI run proposes an edit. The staged diff is correct, accepting one hunk writes only that hunk, and a proposed change to `approved` is rejected.
9. The auto model choice with a fixture model list picks the cheaper blended candidate, and does not refetch within 24 hours.
10. Web toggle off removes the web plugin from the request (checked on the recorded mock request).

`./build.sh selftest` runs the self-test of every front end that can run on the host.

### 10.3 Automated tests

- **Core:** unit tests and integration tests (`cargo test -p planner-core`), including the 4.1 target rule, the done filter, the auto model rule (fixture JSON, injected clock), tool path rules, approval protection, diff/accept and attachment extraction for each file type (fixtures in `core/tests/fixtures/`).
- **Mac UI tests:** an XCUITest target `PlannerExplorerUITests`. It launches the app with `--ui-test --repo <fixture copy>` and `PLANNER_EXPLORER_AI_MOCK`, then covers:
  - Set Up;
  - creating each item type with an unrelated folder selected;
  - Approve;
  - Hide Done;
  - Source/Split/Preview, with a Mermaid block rendering as an SVG element;
  - adding an attachment in the spec Attachments tab;
  - pasting an image;
  - a mock AI run with Accept/Reject of hunks;
  - the web toggle.
- **Windows UI tests:** Rust integration tests in `windows/tests/ui.rs` drive the app through UI Automation (`windows` crate, `Win32::UI::Accessibility`), with the same launch flags and the same scenarios. Every control has an `AutomationId` / accessible name.
- **TUI UI tests:** ratatui `TestBackend` with scripted key events. Screens are checked with `insta` snapshots, for the same scenarios (paste is replaced by `attach`).
- **CI:** `.github/workflows/ci.yml` runs `./build.sh test` and `./build.sh selftest` on `macos-latest` (core, mac, tui), `windows-latest` (core, windows, tui) and `ubuntu-latest` (core, tui), plus `cargo deny check`. Windows UI tests run on the Windows runner. CI does not publish releases.

## 11. Build script (`build.sh`)

- One Bash script at the repo root. It runs on macOS, on Linux, and on Windows under Git Bash (Git for Windows), calling the MSVC Rust toolchain. `./build.sh --help` prints the usage below, with a one-line description for each command and option and examples.

```
Usage: ./build.sh <command> [options]

Commands:
  core        Build the Rust core (and Swift bindings on macOS)
  mac         Build the macOS app            (macOS host only)
  windows     Build the Windows app          (Windows host only)
  tui         Build the terminal app for the host, or --target
  all         Build everything the host can build
  test        Run core, front-end unit tests and UI tests the host supports
  selftest    Run --selftest of every front end built for the host
  icons       Regenerate PNG/ICNS/ICO from assets/icon/icon.svg
  licenses    Regenerate THIRD_PARTY_LICENSES.md and run cargo deny
  clean       Remove build outputs and dist/

Options:
  --debug | --release   Build profile (default: --debug)
  --arch <x64|arm64>    Windows/Linux architecture (default: host)
  --target <triple>     Explicit Rust target for tui
  --open                Open/launch the result after building
  -h, --help            Show this help
```

- Outputs go to `dist/<platform>-<arch>-<debug|release>/`: `Planner Explorer.app` (zipped for release), `planner-explorer-win.exe` (plus `WebView2Loader.dll` if needed), `planner-explorer[.exe]`.
- The script checks for prerequisites (cargo, rustup targets, xcodegen and Xcode on macOS, rsvg-convert for icons). When one is missing, it prints the exact install command and exits with code 1.
- Asking for a platform the host cannot build (for example `mac` on Linux) prints a clear message and exits with code 1.

## 12. Licensing

- Project license: **Apache License 2.0**. `LICENSE` holds the full text. `NOTICE` gives the copyright line `Copyright 2026 Syncfusion, Inc.` and lists bundled third-party notices that require it. Every Cargo package has `license = "Apache-2.0"`, and every source file starts with an SPDX header `// SPDX-License-Identifier: Apache-2.0`.
- **No copyleft.** `deny.toml` allows only: MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, Unicode-DFS-2016, CC0-1.0, 0BSD, BSL-1.0, CDLA-Permissive-2.0 and Unlicense. GPL, LGPL, AGPL, MPL, EPL, CDDL and EUPL are denied, as weak copyleft is copyleft too. `cargo deny check licenses` runs in `./build.sh test` and in CI, and fails the build on any other license.
- Swift: no third-party Swift packages beyond Apple frameworks. Build tools (XcodeGen, MIT) are not shipped.
- JavaScript in `shared/preview/`: markdown-it (MIT), Mermaid (MIT), KaTeX (MIT), highlight.js (BSD-3-Clause), DOMPurify for SVG/HTML sanitising (used under its Apache-2.0 option). Each is pinned to a version, and its license file is kept next to it.
- `THIRD_PARTY_LICENSES.md` is generated by `cargo about generate` (template `about.hbs`, config `about.toml`) for Rust crates. A hand-maintained section lists the JavaScript libraries and fonts with version, license and URL. `./build.sh licenses` regenerates it. The apps show it under About › Acknowledgements (Mac), Help › Third-Party Licenses (Windows) and `planner-explorer --licenses` (TUI).

## 13. Repository hygiene

- `.gitignore` covers:
  - Rust: `target/`, `**/*.rs.bk`
  - Build output: `dist/`, `build/`, `core/build/`, `mac/build/`, `DerivedData/`
  - Xcode: `*.xcodeproj/` (generated by XcodeGen), `*.xcworkspace/xcuserdata/`, `xcuserdata/`, `*.xcuserstate`
  - SwiftPM: `.swiftpm/`, `.build/`
  - Generated bindings: `mac/Sources/Generated/`, `*.xcframework/`
  - OS files: `.DS_Store`, `Thumbs.db`, `desktop.ini`
  - Editors: `.vscode/` (except `extensions.json`), `.idea/`, `*.swp`, `*~`
  - Secrets and local config: `.env`, `.env.*`, `*.key`, `*.pem`
  - Test output: `insta` pending snapshots `*.snap.new`, `*.pending-snap`, coverage `*.profraw`, `lcov.info`
  - Logs: `*.log`, except `core/tests/fixtures/**`
- Not ignored: `Cargo.lock` (applications ship a lockfile), `.plans/`, `spec.md`, the generated icons in `assets/icon/`.

## 14. Icon

- An original icon, distinct from the Planner's clipboard-and-ladybug: a compass rose over a small checklist card (three rows, the top row ticked), so "explorer" plus "plan" read at small sizes.
- Palette: deep teal background squircle (`#0F5F63` to `#1C8C8C` gradient), a cream card (`#FFF6E5`), and a warm orange compass needle (`#F2994A`).
- The source is `assets/icon/icon.svg`. Simplified variants `icon-small.svg` (≤ 32 px, card removed) and `icon-tui.txt` (an ASCII banner for `--help` and the TUI splash) sit next to it.
- `./build.sh icons` renders the macOS `AppIcon.appiconset` (16–1024 px) and `.icns`, the Windows `.ico` (16, 20, 24, 32, 40, 48, 64, 256 px) embedded through the resource file, and a 512 px PNG for the README.

## 15. README

`README.md` explains, in order:

1. what Planner Explorer is and how it relates to the article;
2. screenshots of all three front ends;
3. **how the Planner works**: spec → items → approval → implementation by any coding agent → checked boxes and the Implementation log, with one worked example (a feature going from `proposed` to `done`), the folder layout, front matter, id format, statuses, and why approval and checklists keep the AI predictable;
4. the AI assistant: OpenRouter key setup, the auto model rule, web access, what the AI may and may not edit, and the review step;
5. building with `./build.sh` (prerequisites per OS);
6. self-test and tests;
7. project layout;
8. licensing.

It links to `docs/CONVENTIONS.md` for the full format.

## 16. Milestones

**Session plan.**

- **Session 1** implements all milestones, M1 to M5, in order, in a single implementation session. Do not stop after a milestone to wait for review. Finish each milestone with its checks passing, record it in the Implementation log of the matching items, then go straight on to the next. Stop early only if a check cannot be made to pass, and report exactly which check failed and why.
- **Session 2** is optional and comes after the user has tested the result. It covers final polish only: fixes and refinements from that testing, plus visual and wording touches to the README, the icon and the screenshots. It adds no new scope. Anything found in testing is first written up as a bug or task item in `.plans/`, then fixed.

### M1: Core

- [ ] Core copied from the Planner, renamed and relicensed, with all existing tests passing.
- [ ] New-item target rule (4.1), done filter (4.3) and spec attachments (7.2) implemented and tested.
- [ ] Assistant engine: OpenRouter client, auto model rule, web toggle, tools, edit rules, staged review and the mock provider, all tested without network.
- [ ] Attachment text extraction for every type in 6.6, tested with fixtures.
- [ ] `build.sh` (core, test, licenses, clean, `--help`), `deny.toml`, `.gitignore`, `LICENSE`, `NOTICE` in place. `cargo deny check` passes.

### M2: macOS

- [ ] App builds with `./build.sh mac --debug` and `--release`. Claude/Codex code removed.
- [ ] Assistant panel, Settings › AI, spec Attachments tab and paste rules (7.1, 7.2) work.
- [ ] `--selftest` passes. XCUITest suite passes.

### M3: Windows

- [ ] App builds for x64 and Arm64 with `./build.sh windows`. Native look as in section 9, with light and dark modes.
- [ ] Feature parity with M2 for every item in sections 4, 6 and 7.
- [ ] `--selftest` passes. UI Automation tests pass.

### M4: TUI

- [ ] Builds for every target in 10.1. Interactive mode and subcommands work.
- [ ] `selftest` passes. TestBackend/insta tests pass.

### M5: Release polish (session 1; refined in session 2 if needed)

- [ ] Icon generated for all platforms.
- [ ] README complete with screenshots. `THIRD_PARTY_LICENSES.md` generated and shown in every app.
- [ ] CI green on macOS, Windows and Linux.
