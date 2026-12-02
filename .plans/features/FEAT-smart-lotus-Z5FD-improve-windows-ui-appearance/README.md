---
id: FEAT-smart-lotus-Z5FD
type: feature
title: Improve Windows UI appearance
status: partial
implementation: partial
approved: yes
approved-on: 2026-11-28
priority: medium
created: 2026-11-28
updated: 2026-11-30
attachments:
  - file: images/image-20261128-084719.png
    kind: image
    size: 15221
    added: 2026-11-28
    description: ""
  - file: images/dark-toolbar-composer-20261128.png
    kind: image
    size: 42366
    added: 2026-11-28
    description: Dark mode at 100 % on Windows 11 after the change, toolbar icons and the new composer
  - file: images/dark-composer-30-lines-20261128.png
    kind: image
    size: 44137
    added: 2026-11-28
    description: Dark mode, 30 lines in the message box, grown to 160 DIP with a dark scroll bar
  - file: images/dark-view-menu-20261128.png
    kind: image
    size: 20459
    added: 2026-11-28
    description: Dark mode View menu with icons; checked items (Source, Assistant) on an accent square
---

# Improve Windows UI appearance

## Summary

* Add icons to menu items and toolbar
* Improve appearance.

As an example see this screenshot. Scrollbars - can they show on demand? The button takes up too much space. Can the button be moved down for more optimal use of space.

![image-20261128-084719](images/image-20261128-084719.png)


Can buttons have icons?

### What the screenshot shows (dark mode, assistant composer)

- The message box (`IDC_ASSIST_INPUT`, a plain `EDIT`) is created with `WS_VSCROLL`, so it always shows a scroll bar, even when it is empty. In dark mode that bar is drawn light, because the edit box never gets a dark theme.
- The **Send** button (76 px wide) sits to the right of the message box for its whole height. The 📎 button sits to the left, pinned to the bottom. Together they take about 130 px of the panel's width, and the area under Send is empty.
- The 📎 is an emoji drawn as text, so it renders as a small colour glyph that doesn't match anything else.
- The toolbar (`create_toolbar` in `windows/src/app.rs`) shows text only (`I_IMAGENONE`). The menus (`windows/src/menus.rs`) have no images.

## Requirements

### Icons: source and rendering

- [x] Add `windows/src/icons.rs`. It renders monochrome icons from the system icon font: **Segoe Fluent Icons** on Windows 11, falling back to **Segoe MDL2 Assets** on Windows 10. Pick the font with the existing `font_exists` / `pick_face` helpers in `theme.rs`. Both fonts ship with Windows, so nothing is added to the repo and nothing changes in the licence list.
- [x] `icons.rs` defines `enum Icon` with one variant per icon in the table below. `fn glyph(icon) -> char` returns its code point.
- [x] `fn bitmap(icon, size_px, color: COLORREF) -> HBITMAP` draws the glyph centred in a 32-bit top-down DIB section with premultiplied alpha and a transparent background. Draw with DirectWrite or GDI+ antialiasing; plain GDI `DrawText` is not enough. Results are cached by `(icon, size_px, color)` and the cache is cleared in `theme::rebuild` (DPI or light/dark change). — implemented with GDI grayscale antialiasing (`ANTIALIASED_QUALITY`, white on black) used only as a coverage mask that becomes the alpha channel, which gives the same antialiased alpha without DirectWrite or GDI+. It returns `Option<HBITMAP>` (None without the icon font). `theme::rebuild` retires the cache instead of clearing it, and the old bitmaps are freed once menus and buttons use new ones.
- [x] Icon sizes come from the current DPI through `theme::px`: 16 DIP in menus, 20 DIP in the toolbar, 16 DIP in buttons.
- [x] Icon colour is the theme's normal text colour from `theme::palette()`. Disabled items use the palette's disabled text colour, or 40 % alpha if the palette has none. This covers both dark and light mode.

| Icon | Used for | Code point (Fluent / MDL2) |
| --- | --- | --- |
| `Add` | New ▾, New Feature/Bug/Task | U+E710 |
| `Accept` | Approve, Approve for Implementation | U+E8FB |
| `Completed` | Verify, Mark as Verified | U+E930 |
| `Code` | Source | U+E943 |
| `Split` | Split | U+E89F |
| `View` | Preview | U+E890 |
| `Filter` | Hide Done, Filter ▸ | U+E71C |
| `Chat` | Assistant, Complete with AI | U+E8BD |
| `Attach` | 📎 button, Add Attachment… | U+E723 |
| `Send` | Send | U+E724 |
| `Stop` | Stop | U+E71A |
| `Folder` | Open Repository…, Show in Explorer | U+E838 |
| `Save` | Save | U+E74E |
| `Settings` | Settings… | U+E713 |
| `Undo` / `Redo` | Undo / Redo | U+E7A7 / U+E7A6 |
| `Cut` / `Copy` / `Paste` | Cut / Copy / Paste | U+E8C6 / U+E8C8 / U+E77F |
| `Find` | Find…, Find Next, Replace… | U+E721 |
| `Refresh` | Refresh, Check Progress, Check Folder | U+E72C |
| `Favorite` | Add to Favorites | U+E734 |
| `Help` | About, Third-Party Licenses | U+E897 |

- [x] A unit test in `icons.rs` checks every `Icon` variant against both fonts with `GetGlyphIndicesW` and `GGI_MARK_NONEXISTING_GLYPHS`. A code point missing from either font fails the test. If one is missing, replace it in the table with a glyph present in both and update this item.

### Toolbar icons

- [x] `create_toolbar` creates an image list (`ImageList_Create`, `ILC_COLOR32`, 20 DIP square) and assigns it with `TB_SETIMAGELIST`. A second, disabled-colour list is assigned with `TB_SETDISABLEDIMAGELIST`.
- [x] `TbButton` gets an `icon: Option<Icon>` field. Each non-separator button in `TOOLBAR` uses the icon from the table, and `iBitmap` is its image-list index instead of `I_IMAGENONE`.
- [x] Buttons keep their text labels to the right of the icon (`TBSTYLE_LIST` and `BTNS_SHOWTEXT` stay). The New ▾ dropdown arrow stays.
- [x] On a DPI change (`WM_DPICHANGED`) or theme change (`App::apply_theme`), both image lists are rebuilt at the new size and colour, then `update_rebar_band` is called so the band height fits.
- [ ] Checked buttons (Source/Split/Preview, Hide Done, Assistant) keep their checked highlight, and their icons stay readable in both modes.

### Menu icons

- [x] Every menu item whose command appears in the icon table shows its icon, in the menu bar menus, the New ▾ menu and the context menus. `add` in `menus.rs` takes an optional `Icon` and sets `MENUITEMINFOW.hbmpItem` (`MIIM_BITMAP`) to the 16 DIP premultiplied bitmap.
- [x] Items without an icon (for example Exit, Revoke Approval, New ID for Newer Duplicates…, Status ▸ and Priority ▸ entries) keep the same text indent as items with one, so labels line up.
- [x] Menus rebuilt after a theme or DPI change (`menu_bar`, `fill_recents`, `replace_status_submenu`) use bitmaps of the new size and colour. The old bitmaps are not deleted while a menu still references them.
- [x] Checked items (Hide Done Items, Source/Split/Preview, Assistant) still show their check mark. With an icon, the check is shown as the menu's checked state (`MFS_CHECKED`), not as a replacement for the icon. — `MFS_CHECKED` is still set, but themed (dark) menus draw nothing for it beside an item bitmap. So `menus::check` also swaps the bitmap for the same glyph on an accent-tinted rounded square (`icons::checked`), which keeps the icon and shows the state.

### Assistant composer layout

- [x] The message box spans the full panel width (panel width minus the 10 px margins on both sides). Nothing sits beside it.
- [x] Below the message box is one button row, 30 DIP high with 6 DIP above it:
  - left: the attach button, icon only (`Attach`), 32 × 30 DIP. The tooltip and accessible name stay "Attach files for this conversation".
  - right: **Send**, with the `Send` icon and the text "Send". While a run is in progress, **Stop** (`Stop` icon and "Stop") takes Send's place in the same spot, and Send is hidden.
- [ ] The message box is 72 DIP high by default. It grows with its content up to 160 DIP, then scrolls. It never shrinks below 72 DIP. The transcript gives up the space. — dropped: FEAT-sunny-swan-RE5T replaces this with a user-set height (default 120 DIP, splitter-resizable).
- [ ] The attached-files label, question cards and error row keep their current order above the composer. `layout` in `assistant.rs` measures from the bottom: button row, then message box, then everything else. — dropped: FEAT-fair-clover-UR5X removed the attached-files label; question cards and the error row sit above the splitter composer.
- [x] Buttons with an icon and text (Send, Stop, New Chat, Complete with AI, Check Progress, Check Folder, Retry, Save Key, Submit Answers) get icons: `BM_SETIMAGE` with `IMAGE_BITMAP`, without `BS_BITMAP`, so the text stays. Buttons whose icon has no table entry keep text only. — uses `BCM_SETIMAGELIST`, the image-list form, for icon margins, a centred icon on the text-less attach button, and a disabled image. It also has no `BS_BITMAP`, so the text stays. Glyphs from the table: Send, Stop, New Chat (Add), Complete with AI (Chat), Check Progress / Check Folder / Retry (Refresh), Save Key (Save), Submit Answers (Accept). A button too narrow for its icon and its whole label shows the label only. Since the merge with FEAT-fair-clover-UR5X, the panel's buttons and the quick actions (now above the item list) use `BM_SETIMAGE` through `icons::button_bitmap`.
- [x] The 🌐 emoji in the "Web on/off" toggle is removed. The toggle uses text only ("Web on" / "Web off").

### Scroll bars on demand

- [x] The message box no longer has `WS_VSCROLL` permanently. On `EN_CHANGE`, `WM_SIZE` and font or DPI change, the app counts the lines (`EM_GETLINECOUNT`) and compares them with the visible lines (client height ÷ line height). It shows the vertical scroll bar with `ShowScrollBar(SB_VERT, true)` only when the text no longer fits at the 160 DIP maximum height, and hides it again when the text fits.
- [x] The transcript RichEdit keeps `WS_VSCROLL` but must not have `ES_DISABLENOSCROLL`, so its bar appears only when the transcript overflows. Check that it does.
- [x] The editor RichEdit and the item list follow the same rule. Their scroll bars appear only when content overflows, and they don't use `ES_DISABLENOSCROLL` or `LVS_NOSCROLL` tricks.
- [x] In dark mode, every scroll bar the app shows is dark: message box, transcript, editor, item list, tree view. Each control that can show a scroll bar is passed through `theme::style_control(…, Kind::Explorer)` (`DarkMode_Explorer`) when it is created and again on theme changes. The message box is the one known to be missing this today.
- [x] Windows' own "Always show scroll bars" setting (Settings ▸ Accessibility ▸ Visual effects) is respected wherever the standard controls already respect it. The app does not override it.

### Edge cases

- [ ] High contrast mode: icons use `GetSysColor(COLOR_BTNTEXT)` / `COLOR_GRAYTEXT` instead of the palette, and Mica or dark styling is not forced.
- [ ] A missing icon font (unusual, for example on Server Core): `icons.rs` returns no bitmap, toolbar buttons fall back to `I_IMAGENONE`, menus and buttons fall back to text only, and the app logs one warning. Nothing crashes.
- [x] A very narrow assistant panel (its 280 DIP minimum): the button row still fits the attach button and Send without overlapping. (FEAT-fair-clover-UR5X later removed the attach button, so the row holds only Send/Stop)
- [ ] Changing DPI by moving the window between a 100 % and a 200 % monitor gives crisp icons at the new size, with no blurry scaled bitmaps.

## Acceptance criteria

- [ ] `./build.sh test` passes, including the new glyph-coverage test in `icons.rs`.
- [x] UI Automation test (`windows/tests/`): in the assistant panel, the top of the `Send` element is at or below the bottom of `AssistantInput`, and `AssistantInput` is at least `panel width − 24 px` wide.
- [x] UI Automation test: with an empty message box, its vertical scroll bar is not visible (`GetScrollBarInfo` reports `STATE_SYSTEM_INVISIBLE`). After 30 lines are typed it is visible. After they are deleted it is hidden again.
- [x] UI Automation test: while a mock run is in progress (`PLANNER_EXPLORER_AI_MOCK`), `Stop` is visible and `Send` is not, both at the same position. After the run, the reverse.
- [x] UI Automation test: every toolbar button except separators reports a non-negative image index (`TB_GETBUTTON` → `iBitmap` ≥ 0).
- [x] Test or self-test step: every menu item whose command is in the icon table has a non-null `hbmpItem`.
- [x] The `AttachFiles`, `Send`, `Stop` and `WebToggle` automation ids and accessible names are unchanged, so the existing UI tests still pass. (`AttachFiles` was later removed on purpose by FEAT-fair-clover-UR5X)
- [ ] Manual check on Windows 11 and Windows 10, in light mode, dark mode and high contrast, at 100 % and 150 % scaling: icons are crisp and the right colour, no light scroll bars appear in dark mode, and the composer matches the layout above. Screenshots go in `images/` with this item.

## Design notes

- This changes `spec.md` §9:
  - "a toolbar (rebar with buttons: …)" becomes buttons with icons and text;
  - the assistant panel bullet gets "the edit box with an icon button row under it (attach, Send/Stop)";
  - a line is added: menu items show Segoe Fluent Icons / MDL2 glyphs.
  
  Update §9 when this item is implemented.
- Icons come from system fonts rather than bundled PNG/ICO files. Fonts scale cleanly to any DPI, follow light and dark colours for free, and add no files or licences. `shared/icon/` (the app icon) is not affected.
- `hbmpItem` with a premultiplied 32-bit bitmap is the documented way to get alpha icons in Win32 menus on Vista and later. Owner-drawn menus are not needed.
- The Mac app and the TUI are out of scope. The Mac app already uses SF Symbols.
- The themed toolbar and rebar ignore custom colours and stay light in dark mode, so the light icons were unreadable on them. In dark mode the rebar is now drawn unthemed with the window colour, and each toolbar button is painted in `NM_CUSTOMDRAW`: a rounded highlight for hot, pressed and checked, the image-list icon, the label and the New ▾ arrow. Light mode keeps the native themed drawing. The menu bar itself is still light in dark mode, as before; dark menu-bar painting is not part of this item.

## Implementation log

### 2026-11-28
- Implemented: every requirement under Icons, Toolbar icons (except checked-button readability in light mode), Menu icons, Assistant composer layout and Scroll bars on demand; edge case: narrow assistant panel; acceptance: the four UI Automation tests (composer layout, message box scroll bar, Stop in place of Send, toolbar images), the menu-icon self-test step (`--selftest` steps W1–W3), and unchanged automation ids (all 13 Windows UI tests pass). The icon-font glyph test passes: every code point in the table exists in both Segoe Fluent Icons and Segoe MDL2 Assets. The scroll-bar test sets the 30 lines through UI Automation's Value pattern, not keystrokes. A multiline EDIT sends no `EN_CHANGE` for `WM_SETTEXT`, so the message box's subclass now posts one.
- Not done: checked toolbar buttons verified in dark mode only (light mode keeps native drawing and was not checked on screen). High contrast colours and the missing-font fallback are implemented but not tested. A DPI change between monitors was not tried. `./build.sh test` passes every test but stops at its `cargo deny` licence step because cargo-deny isn't installed on this machine. The manual check (Windows 10, light mode, high contrast, 150 %) is not done; dark mode at 100 % on Windows 11 is in `images/`. Updating `spec.md` §9 is left for the user to ask for (planner rule 7).
- Files: windows/src/icons.rs (new), windows/src/app.rs, windows/src/menus.rs, windows/src/assistant.rs, windows/src/theme.rs, windows/src/util.rs, windows/src/main.rs, windows/Cargo.toml, windows/tests/ui.rs
- Commit/PR: d1fe163

### 2026-11-28 (spec)
- Implemented: `spec.md` §9 updated as the Design notes asked (toolbar buttons with icons and text, the composer with the icon button row under the edit box, menu icons from Segoe Fluent Icons / MDL2, scroll bars on demand, high contrast, the Windows self-test steps), at the user's request. §6's web-toggle line now says Windows uses a "Web on" / "Web off" button.
- Not done: the open boxes above are unchanged.
- Files: spec.md

### 2026-11-29 (merge)
- Merged origin/main (FEAT-fair-clover-UR5X, FEAT-sunny-swan-RE5T, FEAT-royal-cougar-M8RU, BUG-hearty-dolphin-E89H). That branch had its own, untested Windows icon work; this item's tested `icons.rs`, toolbar and menu code was kept, with its extra strip icons (Photo, Zip, Document, Pdf, Page, Markdown), `button_bitmap`/`BUTTON_DIP`/`available`, and menu icons for Expand Spec and the attachment context menu. The assistant panel follows origin/main: splitter-sized composer with no attach button, and the quick actions above the item list. The grow-with-text composer and the per-button image lists were removed. Duplicate UI tests were merged: origin/main's composer, scroll-bar and Stop tests, plus this item's toolbar-image test. The menu unit test now also fails if no menu items are found.
- Tested on the Windows desktop: unit tests 6/6 (glyph test included), `--selftest` passes (steps 1–10, W1–W3), and the UI tests pass 19 of 23, including all of this item's (composer row, message box scroll bar, Stop in Send's place, toolbar images, web toggle).
- Not done: 4 UI tests from origin/main fail, and they fail the same way on origin/main itself (0ba1993) without this merge: `changing_the_model_switches_the_open_conversation` (new header), `composer_splitter_drags_persists_and_resets` (splitter height), `expand_spec_sends_the_custom_instruction` (Value pattern on the message box), `shift_return_adds_a_line_and_return_sends` (Ctrl+Enter send). They belong to FEAT-trusty-robin-K62K, FEAT-sunny-swan-RE5T and FEAT-fair-clover-UR5X, not this item. (Correction 2026-11-30: the model test belongs to BUG-kind-narwhal-3X5U, and the Expand Spec failure was the Settings label sharing the edit's name, not the message box. All four are fixed and logged in those items; the UI tests now pass 23 of 23.)
- Files: windows/src/icons.rs, windows/src/menus.rs, windows/src/app.rs, windows/src/assistant.rs, windows/src/theme.rs, windows/src/util.rs, windows/Cargo.toml, windows/tests/ui.rs, spec.md §9