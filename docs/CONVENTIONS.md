# Planner Explorer conventions (format version 1)

This is the on-disk format Planner Explorer reads and writes. It is the same format as the Planner app's, so a repo can move between the two apps. Every planner folder gets an `AGENTS.md` that states the same rules for coding agents. The Rust core (`core/src/instructions.rs`) generates that file, so both always agree.

## Planner folders

A folder is a planner folder when any of these holds (checked up to two levels below the repo root; hidden folders other than `.plans`, `node_modules`, `target`, `build` and similar, and bundle-like folders such as `.xcodeproj`, `.xcassets`, `.app` and `.lproj` are skipped):

1. It contains `.planner.toml`.
2. Its name is a convention (case, `-`, `_` and spaces are ignored) and it looks like a documents folder: it is empty, or it holds Markdown (at its top or up to two levels down) and no source code at its top. A source folder named `Planner` or `issues` is therefore not a planner folder.
   - features: `.plans`, `plans`, `plan`, `features`, `feature`, `feature requests`, `specs`, `spec`, `specifications`, `roadmap`, `requirements`, `stories`, `user stories`, `enhancements`, `ideas`, `proposals`
   - bugs: `bugs`, `bug`, `bug reports`, `bugreports`, `issues`, `issue`, `defects`, `problems`, `incidents`, `crashes`, `crash reports`
   - tasks: `tasks`, `task`, `todo`, `todos`, `to do`, `chores`, `action items`
   - mixed: `backlog`, `tickets`, `planner`, `planning`, `work items`, `tracker`, `triage`
3. Its Markdown files (or item folders) carry planner ids in their front matter.

**`.plans`.** Set Up creates the repo's planner folder as `.plans` (with `features`, `bugs` and `tasks` inside it), next to `.git` and `.github`, and `.plans` is the default folder for new items. Repos made before this keep `plans` working; a banner and the folder's context menu offer **Move to .plans**, which renames it and keeps open items open. Commit the rename afterwards.

**Kind.** A folder whose `.planner.toml` says `mixed` stays mixed. Otherwise, a quick scan reads up to 300 items (the first 8 KB of each) and counts features, bugs and tasks. More than one type present means **mixed**; only one type means **features**, **bugs** or **tasks**. An empty folder takes its kind from `.planner.toml`, then from its name, and is otherwise **mixed**. Sub-folders of a planner folder are item folders or groups (for example `bugs/2026/`), except **nested planner folders**: a sub-folder with a `.planner.toml`, or with a conventional name that looks like a documents folder (for example `plans/bugs`). Nested planner folders are listed under their parent, and their items belong to them, not to the parent.

**New folders.** New Planner Folder… can create the folder together with `plans` (features), `bugs` and `tasks` inside it. This is on by default, and the parent becomes mixed. **New Feature / New Bug / New Task** always create the item in the matching type folder (`features`, `bugs` or `tasks`) of the `.plans/` the item belongs to, whatever is selected: the `.plans/` of the nearest component folder above the selection that has one, else the repo's `.plans/`. A missing type folder is created without asking; a missing `.plans/` is created by Set Up first. A repo that still uses `plans/` gets its items in `plans/<type>/` until it is moved to `.plans`. Legacy single-type folders elsewhere (for example `docs/bugs/`) stay listed and editable but never receive new items.

**Files Planner Explorer writes** into each planner folder:

| File | Purpose |
| --- | --- |
| `.planner.toml` | `kind = "features" \| "bugs" \| "tasks" \| "mixed"`, `format = 1` |
| `AGENTS.md` | The rules for agents (instructions version 3; older versions are upgraded automatically). The part between `<!-- planner:begin … -->` and `<!-- planner:end -->` is rewritten on upgrade; text outside it is kept. |
| `CLAUDE.md` | `@AGENTS.md`, so Claude Code loads the same rules. |

## Items

```
bugs/
  BUG-brave-otter-7K2M-login-crash/
    README.md                      ← the item
    images/                        ← pasted and dropped images
    attachments/                   ← everything else
```

Older single-file items (`bugs/login-crash.md`) are listed too. *Convert to Item Folder* moves them into the layout above and fixes their relative links.

### Front matter

```yaml
---
id: BUG-brave-otter-7K2M   # FEAT-…, BUG-… or TASK-…, unique in the repo, never changed
type: bug               # feature | bug | task
title: Login crashes on an empty password
status: open
fix: none               # bugs: none | in-progress | fixed | wont-fix   (features: implementation: none | partial | done; tasks: done: no | yes)
verified: no            # bugs: no | yes
approved: no            # no | yes — set by people; approving also writes approved-on: <date>
priority: medium        # low | medium | high | critical
created: 2026-11-16
updated: 2026-11-16
attachments: []
---
```

When it writes front matter, Planner Explorer edits single lines and leaves your comments, key order and custom keys alone.

### IDs

- **New ids** (FEAT-0023) are the type's prefix, two random words (an adjective and a noun) and a four-character code with at least one digit, from `23456789ABCDEFGHJKMNPQRSTUVWXYZ`: `FEAT-sweet-salmon-46TF`, `BUG-brave-otter-7K2M`, `TASK-calm-heron-9XQ2`. A new id is checked against every id in **all** planner folders, counting both front matter ids and ids at the start of item folder names. Random names keep ids made on different branches (and branch names that include them) from colliding.
- **Numbered ids** (`FEAT-0007`) from before FEAT-0023 stay valid and are never changed. Item lists show numbered ids in order, then named ids oldest first.
- **Duplicates** can still appear, for example when an item is copied. Planner Explorer lists them, and *New ID for Newer* gives every copy except the oldest (by `created`) a new id and renames its folder.
- **Missing front matter.** Items without front matter get it (id, type, title, status and dates) when their folder is opened. The type comes from the `type:` field, then the id, then the file name and content (for example "Steps to reproduce" means a bug), then the folder's kind. Items whose type can't be told are left alone.

### Status and progress

| Type | Statuses (in order) |
| --- | --- |
| feature | `proposed`, `planned`, `in-progress`, `partial`, `done`, `dropped` |
| bug | `open`, `confirmed`, `in-progress`, `fixed`, `verified`, `wont-fix`, `duplicate` |
| task | `todo`, `in-progress`, `done`, `dropped` |

**Tasks** (FEAT-0022) are work that needs doing but is neither a feature nor a bug, such as upgrading a dependency or setting up CI. They have `Steps` and `Done when` checklists.

**Approval.** Only items with `approved: yes` are implemented. People approve items in the app, which also writes `approved-on`. Agents may write or refine unapproved items but never implement them or change `approved`. New items start unapproved; items that predate the field get `yes` if they are already finished, otherwise `no`.

Whether something is built is recorded on its own, next to the workflow status: features have `implementation: none | partial | done`; bugs have `fix: none | in-progress | fixed | wont-fix` and `verified: no | yes`; tasks have `done: no | yes`. A verified bug still says `fix: fixed`. Setting a status sets the implied fields (feature `partial`/`done` → `implementation` of the same name; bug `fixed` → `fix: fixed`; `verified` → `fix: fixed`, `verified: yes`; `wont-fix` → `fix: wont-fix`; task `done` → `done: yes`, other task statuses → `done: no`). Items missing the fields get them, derived from their status, when their folder is opened.

Checklists (`- [ ]` / `- [x]` outside code blocks; empty boxes don't count) are the source of truth for progress. Agents check a box only when that line is fully implemented, set `status` (none checked → leave it; some → `partial`; all → `done`; bugs → `fixed`/`verified`), set `updated`, and append a dated entry to `## Implementation log`.

## Attachments

Storage: the item's own folder, in git.

- Images (`png jpg gif webp heic svg …`) go in `images/`; all other files go in `attachments/`. A file with an existing name gets `-2`, `-3`, … added.
- The front matter lists every file:

  ```yaml
  attachments:
    - file: attachments/crash.log   # relative to the item folder
      kind: log                     # image | word | excel | powerpoint | pdf | markdown | archive | text | log | other
      size: 18233                   # bytes
      added: 2026-11-16
      description: Crash log from the first launch
  ```

- The list is **reconciled** with the folders (files found on disk are added; entries whose file is gone are dropped; descriptions are kept) whenever the app adds, pastes or removes a file. Copying a file into `attachments/` by hand works too.
- Kinds by extension: Word `doc docx rtf odt pages`, Excel `xls xlsx csv tsv ods numbers`, PowerPoint `ppt pptx key odp`, PDF `pdf`, Markdown `md markdown`, archive `zip gz tgz tar 7z rar bz2 xz zst dmg`, log `log out err trace crash ips dmp jsonl har`, text `txt json xml yaml toml ini html`.

**Later: storing by reference.** An entry will be able to carry `ref:` (for example `ref: sql://attachments/42` or an object-store URL) instead of `file:`. The `AttachmentStore` trait in `core/src/attachments.rs` is where a SQL or object-store backend plugs in, next to today's `FolderStore`.
