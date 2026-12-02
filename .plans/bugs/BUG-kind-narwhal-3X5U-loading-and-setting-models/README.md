---
id: BUG-kind-narwhal-3X5U
type: bug
title: Loading and setting models
status: in-progress
fix: in-progress
verified: no
approved: yes
approved-on: 2026-11-28
priority: medium
created: 2026-11-28
updated: 2026-11-30
attachments: []
---

# Loading and setting models

## Summary

Loading and setting models does not seem to work.

The report doesn't say which app or which step fails. Reading the code turned up six separate defects (D1–D6) that each fit "loading and setting models doesn't work". All six are listed below with their own steps to reproduce. They were found by reading the code and have not been reproduced on a machine yet, so the status stays `open` until someone confirms them.

Relevant code:
- Mac: `mac/Sources/PlannerExplorer/Settings/AISettingsView.swift` (Settings › AI › Model).
- Windows: `windows/src/settings.rs` (the AI page of the Settings property sheet) and `windows/src/assistant.rs` (`settings_changed`).
- Core: `core/src/ai/mod.rs` (`model_list`, `select_model`, `run_inner`).

## Steps to reproduce

Prerequisites: a valid OpenRouter key is saved, the network is up, and the model setting is `auto` (the default).

### D1 (Mac): "Choose a model" jumps back to Auto

1. Open Settings › AI.
2. In **Model**, click the **Choose a model** radio button.

**Expected:** "Choose a model" stays selected. A search field, a **Load List** button and a loading indicator appear at once, and the model list fills in when it arrives.

**Actual:** The radio button goes straight back to **Auto**. The setter calls `loadModels()` but never changes `settings.model`, so the getter still returns `"auto"`. Nothing shows while the list loads: the list section is hidden while `settings.model == "auto" && models.isEmpty`. When the list arrives it appears under a Model section that still says **Auto**.

### D2 (Mac): load errors are easy to miss and can't be retried

1. Turn off the network (or set `PLANNER_EXPLORER_AI_MOCK` to a script with no `models`).
2. Settings › AI › click **Choose a model**.

**Expected:** An error appears next to the model list, with a **Try Again** button.

**Actual:** The error goes into the shared `error` text at the very bottom of the form, below "Advanced: blend weights", often out of view. Because the list stays empty and the mode stays `auto` (D1), the **Load List** button is never shown, so the load can't be retried without closing and reopening Settings.

### D3 (Mac): picking a model from the list is unreliable

1. With the list loaded (after D1), click a model row.

**Expected:** The row is highlighted as the selection, **Selected:** shows its id, `config.toml` gets `model = "<id>"`, and the radio button switches to **Choose a model**. Arrow keys and Return can pick a row too.

**Actual:** Selection is a `.onTapGesture` on the row's `HStack` inside a `List`, not the list's own selection. Clicks on the row's padding or between rows don't register. Keyboard selection does nothing. The highlight is a 15 % accent background, which is hard to see in dark mode.

### D4 (Mac and Windows): the open conversation can't switch models

1. Open the assistant panel and send a message. The header shows, for example, "Auto · anthropic/claude-opus-…".
2. In Settings, pick a different model, for example `openai/gpt-…`, and close Settings (on Windows, click OK).
3. Send another message.

**Expected:** The conversation switches models. As soon as Settings closes, the header shows the new model, the transcript gets a notice "Switched to <model id>", and the next message (with the whole history so far) goes to the new model. Nothing is lost from the transcript, and the running cost keeps adding up.

**Actual:** The header keeps showing the old model, and the message goes to the old model. The model is cached in the engine's `state.model` for the whole conversation, as spec §6.3 currently says ("A conversation keeps its model until it ends"). Nothing in the UI says so.
- The Mac panel doesn't react to settings changes at all.
- On Windows, `assistant::settings_changed` re-applies web access but leaves the model untouched.

From the user's side this looks like "setting the model doesn't work". Decision (2026-11-28): conversations must allow switching models, so the current behaviour is the bug, not just the missing notice.

### D5 (Windows): the search box hides the other models

1. Set a specific model (for example `openai/gpt-x`) and click OK.
2. Open Settings › AI again.

**Expected:** The full list loads with the current model selected and scrolled into view. The search box is empty.

**Actual:** The search box is prefilled with the model id (`util::set_text(search, &st.ai.model)` in `WM_INITDIALOG`). The list is then filtered down to that one model, so the list looks broken until the search box is cleared. Also, the "Loading OpenRouter's model list…" placeholder is a real, selectable list row.

### D6 (core): a picked model can lose its price and capabilities

1. With a `models.json` in the config folder that is more than 24 hours old, pick a model that was added to OpenRouter after that file was written (or edit `config.toml` to set `model` to an id missing from `models.json`).
2. Start a new conversation and send a message with an image attached.

**Expected:** The model list is refreshed, and the header shows the model's blended price. Images are sent if the model takes image input.

**Actual:** `select_model` only fetches the list for a picked model when `models.json` is missing (`need_list = !models_cache.is_file() && !fresh`). A stale file is used as it is, so the model isn't found and falls back to a placeholder `ModelInfo` with zero prices and `image_input: false` / `file_input: false`. The header has no price, and attached images are refused as unsupported. Separately, `model_list()` (used by both Settings pages) rewrites `models.json` but never records when, so the next freshness check can't tell the list is new.

## Fix steps

- [x] **D1** `AISettingsView`: add `@State private var mode: Mode` (`.auto` / `.picked`), set from `settings.model` in `onAppear`. The radio button binds to `mode`.
  - Choosing **Choose a model** sets `mode = .picked`, shows the search field, list and Load List button at once, and starts `loadModels()` if `models` is empty. It does not change `config.toml` until a model is picked.
  - Choosing **Auto** sets `settings.model = "auto"` and saves.
  - If the user goes back to Auto without picking a model, nothing is saved.
- [x] **D1** While `loadingModels` is true, show a `ProgressView` with "Loading OpenRouter's model list…" in place of the list.
- [x] **D2** Show model-list errors in the Model section right under the list, with a **Try Again** button that calls `loadModels()`. Clear the error when the load starts. Key and save errors keep using the existing `error` text.
- [x] **D3** Replace the `onTapGesture` with `List(filteredModels, id: \.id, selection: $selectedID)`. When `selectedID` changes to a non-nil value, set `settings.model`, save, and set `mode = .picked`. Pre-select the current model when the list loads and scroll it into view (`ScrollViewReader`). Use the standard list selection highlight.
- [x] **D4** Core: add `Assistant::model_setting_changed()` (exported over FFI, async because it may fetch the model list). It reloads `AiSettings` and compares them with the conversation's current model. The setting has changed when the conversation is on `auto` but the setting is now a picked id, when the setting is now `auto` but the conversation is on a picked model, or when the picked id differs from `model_id`. If the setting hasn't changed, it does nothing.
- [x] **D4** Core, no model chosen yet (nothing sent): clear `state.model` and emit `AssistantEvent::ModelCleared`, so the panel shows "Auto · chosen when you send" or the picked id. The model is chosen on the next send, as now.
- [x] **D4** Core, a model chosen and no run in progress: run `select_model` with the new settings. On success:
  - replace `state.model`;
  - keep `messages`, `transcript`, `system`, `context_sent`, the cost and the staged changes;
  - emit `ModelSelected { header }`, then `Notice { "Switched to <id>." }`.
  
  On failure, keep the old model and emit `Error` with the reason, for example "Couldn't switch to <id>: …". The old model keeps working.
- [x] **D4** Core, a run in progress: the switch waits until the run ends. Store `pending_model_change = true`, emit `Notice { "Switching to <id> after this reply." }`, and apply the change at the start of `Finished` handling, before the next send. A run is never moved to another model halfway through its tool loop.
- [x] **D4** Core, auto mode: switching *to* `auto` mid-conversation runs the auto rule with the usual 24-hour cache (spec §6.3). If it chooses the model already in use, the header just shows "Auto · <id>" and no "Switched" notice is added.
- [x] **D4** Core, history the new model can't take: before each request, `messages` is adapted to the current model's capabilities.
  - If `image_input` is false, `image_url` parts from earlier turns are replaced with the text part `[image <name> not sent: <model id> doesn't accept images]`.
  - The same happens for `file` parts when `file_input` is false.
  - The stored history keeps the original parts, so switching back to a capable model sends them again.
  - `tools::attachment_outcome` keeps deciding new attachments by the current model.
- [x] **D4** Core, a context window that is too small: if the new model's `context_length` is known (not 0) and the estimated history size (characters ÷ 4) is more than it, the switch still happens, but the notice says: "Switched to <id>. This conversation (~N tokens) is longer than its context window (M); start a New Chat if requests fail." An error from OpenRouter about context length is shown with that same hint.
- [x] **D4** Core: `Retry` after a switch uses the new model.
- [x] **D4** Mac: `AISettingsView.save()` posts `Notification.Name.aiSettingsChanged`. `AssistantModel` observes it, calls `core?.modelSettingChanged()`, and handles `ModelCleared`/`ModelSelected` by updating `header`. Web access is re-read the same way.
- [ ] **D4** Windows: `assistant::settings_changed` calls `engine.model_setting_changed()` on the engine's runtime. The header is updated from the resulting events, not read straight from `model_header()`.
- [x] **D4** TUI: after the settings command or an edit to `config.toml` made through the app, call `model_setting_changed()` the same way.
- [ ] **D5** Windows `settings.rs`: leave the search box empty in `WM_INITDIALOG`. After the list loads, select the current model and scroll to it (`LB_SETCURSEL` + `LB_SETTOPINDEX`). Show "Loading…" and load errors in a static text control above the list, not as list rows. Keep the offline fallback (a typed id containing `/` with no list loaded), but use a separate "Model id" edit box that is only enabled when the list failed to load.
- [x] **D6** Core:
  - `model_list()` writes the time it fetched the list next to `models.json` (for example `models.json` + `models_fetched_at` in `prices.json`, or a small `{fetched_at, list}` wrapper with a fallback that still reads the old bare-array format).
  - `select_model` for a picked model fetches the list when `models.json` is missing, more than 24 hours old, or doesn't contain the picked id. The 24-hour limit in spec §6.3 still holds for the `auto` choice.
  - If the fetch fails, it falls back to the cached entry or the placeholder, as now, and emits a notice: "Couldn't load details for <id>; prices and attachment support are unknown."

## Tests

- [x] Core unit test (`core/src/ai/mod.rs`, mock provider): picked model, stale `models.json` without the id, mock list with it → `select_model` fetches once and returns the model's real prices and `image_input`.
- [x] Core unit test: picked model, fresh `models.json` containing the id → no fetch (`models_calls == 0`).
- [x] Core unit test: `model_list()` followed by `select_model` for a picked id in the list → no second fetch.
- [x] Core unit test (mock provider): `model_setting_changed()` with nothing sent clears the model and emits `ModelCleared`.
- [x] Core unit test: after one exchange on model A, set the model to B and call `model_setting_changed()` → `ModelSelected(B)` and the "Switched to B." notice. The next chat request goes to B (the mock records the model id) and carries the full earlier `messages`.
- [x] Core unit test: `model_setting_changed()` during a run → the "after this reply" notice. The rest of the run's requests still go to A, and the first request after `Finished` goes to B.
- [x] Core unit test: an earlier turn with an image, then a switch to a model with `image_input: false` → the request has the text placeholder instead of the `image_url` part. Switching back sends the image again.
- [x] Core unit test: a switch to an id the mock list doesn't know and a failing list fetch → the model stays A and an `Error` is emitted.
- [x] Core unit test: setting unchanged → no events, no fetch.
- [ ] XCUITest (Mac, mock): Settings › AI › click **Choose a model** → the radio button stays on Choose a model and a progress indicator appears. The list loads. Pressing the down arrow and Return picks the first model, **Selected** shows its id, and `config.toml` has it. — implemented with a different key sequence: the test clicks the first row, then presses Down to pick the second row (`config.toml` updated). Down-then-Return on the first row isn't tested.
- [x] XCUITest (Mac, mock with no `models`): **Choose a model** shows the error under the list with **Try Again**.
- [x] XCUITest (Mac, mock): send a message, change the model in Settings, close Settings → `modelHeader` shows the new id at once, and the transcript shows "Switched to <id>." Send again → the reply arrives, the earlier messages are still in the transcript, and the cost has gone up, not been reset.
- [ ] UI Automation test (Windows, mock): reopening Settings with a picked model shows an empty search box, the full list and the current model selected.
- [ ] UI Automation test (Windows, mock): the same change-model-mid-conversation check as on the Mac.

## Done when

- [ ] All of D1–D6 have been reproduced, or marked "not reproduced" with a note, on macOS and Windows 11 before fixing.
- [ ] Every fix step and test above is checked, and `./build.sh test` passes.
- [ ] Manual check on both apps with a real key:
  - load the list, search, pick a model;
  - close and reopen Settings: the selection is kept;
  - switch from a Claude model to a GPT model in the middle of a conversation: the next reply comes from the new model and follows on from the earlier context;
  - switch back to Auto: the header and the model actually used (OpenRouter activity page) match the setting each time.

## Design notes

- **Model switching (decided 2026-11-28).** Conversations allow switching models. `spec.md` §6.3 was updated on 2026-11-28 to match D4 and D6, in the "When it is checked", "A picked model" and "Switching models in a conversation" bullets. The old rule, "A conversation keeps its model until it ends", is gone.
- **History is sent as is.** OpenRouter takes the same OpenAI-style message format for every model, including tool calls and tool results, so the history doesn't need translating. Only attachment parts depend on the model's capabilities, and they are adapted per request rather than rewritten in the stored history.
- **Switching only through Settings.** A model menu in the panel header (Auto, recent models, "Choose…") would make switching quicker. That is a separate feature; it can use the same `model_setting_changed()` path.
- The TUI (`tui/src`) also reads the model setting. Check it against D4 and D6 during the fix. The `select_model` part of D6 is shared core code, so the TUI gets that fix for free.

## Implementation log

### 2026-11-28
- Implemented: D1–D3 on the Mac (mode state, progress view, error with Try Again under the list, `List(selection:)` with preselect and scroll). D4 in the core (`model_setting_changed()`, `ModelCleared`, switching when idle, after the reply when a run is going, auto rule, history adapted to the model's capabilities via a private `_name` key that is stripped before sending, context-window warning, Retry on the new model), plus the Mac and TUI hooks. D6 (`models.json` saved as `{fetched_at, list}` and still readable in the old bare-array format; a picked model refetches when the list is missing, stale or lacks the id). Every core test and the Mac XCUITests listed, except the keyboard detail noted on its line.
- Deviation: `model_setting_changed()` returns at once and reports through events, as the other `Assistant` calls do; it isn't an async FFI function. A switch to an id that can't be loaded reports an `Error` and keeps the old model. When a new conversation starts on such an id, the placeholder model and the "Couldn't load details" notice are used, as spec §6.3 says.
- Not done: D4 and D5 on Windows, and their UI Automation tests, are written and type-check but haven't run. The defects were found by reading the code and by the new tests, not reproduced by hand on macOS or Windows 11 before fixing. Manual check with a real key not done. Windows code is written and type-checks for x86_64-pc-windows-msvc (app, unit tests, UI tests, release build), but it has not been built or run on Windows, so no Windows-only box is checked.
- Files: core/src/ai/mod.rs, core/src/ai/models.rs, core/src/ai/tools.rs, core/tests/assistant.rs, mac/Sources/PlannerExplorer/Settings/AISettingsView.swift, mac/Sources/PlannerExplorer/Assistant/AssistantModel.swift, tui/src/app.rs, windows/src/settings.rs, windows/src/assistant.rs, windows/tests/ui.rs
- Commit/PR: not committed yet

### 2026-11-30
- Implemented: Windows fix found by running `changing_the_model_switches_the_open_conversation` on the desktop. Selecting a model row through UI Automation (as screen readers do) sends no `LBN_SELCHANGE`, so the Auto radio stayed checked and OK saved `model = "auto"`. Now a selected row decides the model; clicking Auto clears the selection; refilling the list for a search doesn't reselect the saved model while Auto is checked. The test passes, as does `settings_show_the_full_list_with_the_current_model_selected`.
- Not done: no boxes checked in this change; the Windows-only boxes can be reviewed against the passing UI tests. Manual check with a real key not done.
- Files: windows/src/settings.rs
- Commit/PR: not committed yet
