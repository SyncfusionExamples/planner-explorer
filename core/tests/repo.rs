// SPDX-License-Identifier: Apache-2.0
use planner_core::*;
use std::fs;
use std::path::Path;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn repo() -> (tempfile::TempDir, std::sync::Arc<PlannerRepo>) {
    std::env::set_var("PLANNER_TODAY", "2026-11-16");
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    fs::create_dir_all(r.join(".git")).unwrap();
    write(r, "src/main.rs", "fn main(){}");
    write(r, "src/issues/mod.rs", "");
    write(r, "features/version-1-2-specs.md", "# Version 1.2\n\n## Requirements\n- [x] a\n- [ ] b\n");
    write(r, "bug reports/crash-on-save.md", "# Crash on save\n\nSteps to reproduce\n");
    write(r, "docs/planning/BUG-0007-old/README.md", "---\nid: BUG-0007\ntype: bug\ntitle: Old bug\nstatus: fixed\n---\n# Old bug\n");
    write(r, "docs/planning/FEAT-0003-x/README.md", "---\nid: FEAT-0003\ntype: feature\ntitle: X\n---\n");
    write(r, "notes/random.md", "hello");
    let repo = PlannerRepo::open(r.to_string_lossy().to_string()).unwrap();
    (tmp, repo)
}

/// A new named id of type `t` (FEAT-0023): `FEAT-sweet-salmon-46TF`.
fn assert_named(id: Option<&str>, prefix: &str) -> String {
    let id = id.unwrap_or_else(|| panic!("no id"));
    let parts: Vec<&str> = id.split('-').collect();
    assert_eq!(parts.len(), 4, "{id}");
    assert_eq!(parts[0], prefix, "{id}");
    assert!(parts[1].chars().all(|c| c.is_ascii_lowercase()) && parts[2].chars().all(|c| c.is_ascii_lowercase()), "{id}");
    assert!(parts[3].len() == 4 && parts[3].chars().any(|c| c.is_ascii_digit()), "{id}");
    id.to_string()
}

fn node<'a>(s: &'a RepoScan, rel: &str) -> &'a FolderNode {
    s.folders.iter().find(|f| f.rel_path == rel).unwrap_or_else(|| panic!("{rel} missing: {:?}", s.folders))
}

#[test]
fn scan_classifies_folders() {
    let (_t, repo) = repo();
    let s = repo.scan();
    assert_eq!(node(&s, "features").kind, FolderKind::Features);
    assert_eq!(node(&s, "features").detected_by, "name");
    assert_eq!(node(&s, "bug reports").kind, FolderKind::Bugs);
    let planning = node(&s, "docs/planning");
    assert!(planning.is_planner);
    assert_eq!(planning.kind, FolderKind::Mixed);
    assert_eq!((planning.feature_count, planning.bug_count), (1, 1));
    assert!(!node(&s, "src").is_planner);
    assert!(!node(&s, "src/issues").is_planner);
    assert!(!node(&s, "notes").is_planner);
    assert_eq!(node(&s, "notes").kind, FolderKind::Other);
    // Parents come before children.
    let docs = s.folders.iter().position(|f| f.rel_path == "docs").unwrap();
    let plan = s.folders.iter().position(|f| f.rel_path == "docs/planning").unwrap();
    assert!(docs < plan);
}

#[test]
fn create_item_uses_next_id_and_writes_instructions() {
    let (t, repo) = repo();
    let item = repo.create_item("bug reports".into(), ItemType::Bug, "Login: crashes on empty password".into()).unwrap();
    let id = assert_named(item.id.as_deref(), "BUG");
    assert_eq!(item.md_path, format!("bug reports/{id}-login-crashes-on-empty-password/README.md"));
    assert_eq!(item.title, "Login: crashes on empty password");
    assert_eq!(item.status.as_deref(), Some("open"));
    assert_eq!(item.task_count, 4);
    let dir = t.path().join("bug reports");
    assert!(dir.join("AGENTS.md").is_file());
    assert!(dir.join("CLAUDE.md").is_file());
    assert!(fs::read_to_string(dir.join(".planner.toml")).unwrap().contains("kind = \"bugs\""));
    // A features folder refuses bugs.
    assert!(repo.create_item("features".into(), ItemType::Bug, "x".into()).is_err());
    assert_named(Some(&repo.next_id(ItemType::Feature)), "FEAT");
}

#[test]
fn assign_ids_converts_and_attaches() {
    let (t, repo) = repo();
    let changed = repo.assign_missing_ids("features".into()).unwrap();
    assert_eq!(changed, vec!["features/version-1-2-specs.md".to_string()]);
    let items = repo.list_items("features".into()).unwrap();
    let id = assert_named(items[0].id.as_deref(), "FEAT");
    assert_eq!((items[0].done_count, items[0].task_count), (1, 2));
    assert!(repo.assign_missing_ids("features".into()).unwrap().is_empty());

    // Attachments need an item folder.
    let src = t.path().join("crash.log");
    fs::write(&src, "boom").unwrap();
    assert!(repo.store_attachment(items[0].md_path.clone(), src.to_string_lossy().into(), None).is_err());
    let moved = repo.convert_to_folder(items[0].md_path.clone()).unwrap();
    assert_eq!(moved.md_path, format!("features/{id}-version-1-2/README.md"));
    assert!(!t.path().join("features/version-1-2-specs.md").exists());

    let a = repo.store_attachment(moved.md_path.clone(), src.to_string_lossy().into(), None).unwrap();
    assert_eq!(a.file, "attachments/crash.log");
    assert_eq!(a.kind, AttachmentKind::Log);
    let png = t.path().join("shot.png");
    fs::write(&png, [0u8; 10]).unwrap();
    let b = repo.store_attachment(moved.md_path.clone(), png.to_string_lossy().into(), None).unwrap();
    assert_eq!(b.file, "images/shot.png");
    let list = repo.sync_attachments(moved.md_path.clone()).unwrap();
    assert_eq!(list.len(), 2);
    let again = repo.store_attachment(moved.md_path.clone(), src.to_string_lossy().into(), None).unwrap();
    assert_eq!(again.file, "attachments/crash-2.log");

    let text = fs::read_to_string(t.path().join(&moved.md_path)).unwrap();
    let text = repo.set_attachment_description_in_text(moved.md_path.clone(), text, "images/shot.png".into(), "Main screen: broken".into()).unwrap();
    fs::write(t.path().join(&moved.md_path), &text).unwrap();
    repo.delete_attachment_file(moved.md_path.clone(), "attachments/crash.log".into()).unwrap();
    let list = repo.sync_attachments(moved.md_path.clone()).unwrap();
    assert_eq!(list.iter().map(|a| a.file.as_str()).collect::<Vec<_>>(), vec!["images/shot.png", "attachments/crash-2.log"]);
    assert_eq!(list[0].description, "Main screen: broken");
    assert!(repo.delete_attachment_file(moved.md_path.clone(), "README.md".into()).is_err());
    assert_eq!(repo.item(moved.md_path).unwrap().attachment_count, 2);
}

#[test]
fn duplicates_and_renumber() {
    let (t, repo) = repo();
    write(t.path(), "bug reports/BUG-0007-dupe/README.md", "---\nid: BUG-0007\ntype: bug\ntitle: Dupe\ncreated: 2026-12-01\n---\n");
    let d = repo.duplicate_ids();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].id, "BUG-0007");
    assert_eq!(d[0].md_paths.len(), 2);
    let newer = d[0].md_paths.last().unwrap().clone();
    assert_eq!(newer, "bug reports/BUG-0007-dupe/README.md");
    let s = repo.renumber(newer).unwrap();
    let id = assert_named(s.id.as_deref(), "BUG");
    assert_eq!(s.md_path, format!("bug reports/{id}-dupe/README.md"));
    assert!(repo.duplicate_ids().is_empty());

    // Named ids (FEAT-0023) are found in front matter and folder names, in any case, and duplicates are caught.
    write(t.path(), "bug reports/BUG-brave-otter-7K2M-a/README.md", "---\nid: BUG-brave-otter-7K2M\ntype: bug\ntitle: A\ncreated: 2026-11-01\n---\n");
    write(t.path(), "bug reports/bug-Brave-Otter-7k2m-b/README.md", "# B\n");
    let d = repo.duplicate_ids();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].id, "BUG-brave-otter-7K2M");
    let fixed = repo.renumber("bug reports/bug-Brave-Otter-7k2m-b/README.md".into()).unwrap();
    let new_id = assert_named(fixed.id.as_deref(), "BUG");
    assert_eq!(fixed.md_path, format!("bug reports/{new_id}-b/README.md"));
    assert!(repo.duplicate_ids().is_empty());
    // Listing: numbered ids first, then named ids oldest first.
    let ids: Vec<String> = repo.list_items("bug reports".into()).unwrap().into_iter().filter_map(|i| i.id).collect();
    assert_eq!(ids[0], "BUG-brave-otter-7K2M");
}

#[test]
fn create_folder_picks_kind() {
    let (_t, repo) = repo();
    assert_eq!(repo.create_folder(None, "issues".into(), None).unwrap().kind, FolderKind::Bugs);
    assert_eq!(repo.create_folder(None, "plans".into(), None).unwrap().kind, FolderKind::Features);
    assert_eq!(repo.create_folder(None, "Q3 work".into(), None).unwrap().kind, FolderKind::Mixed);
    assert_eq!(repo.create_folder(Some("docs".into()), "roadmap".into(), None).unwrap().rel_path, "docs/roadmap");
    // Adopting an ordinary folder classifies it by content.
    let notes = repo.create_folder(None, "notes".into(), Some(FolderKind::Bugs)).unwrap();
    assert!(notes.is_planner);
    assert!(repo.create_folder(None, "issues".into(), None).is_err());
    assert!(repo.create_folder(None, "../x".into(), None).is_err());
    let f = repo.set_folder_kind("issues".into(), FolderKind::Mixed).unwrap();
    assert_eq!(f.kind, FolderKind::Mixed);
}

#[test]
fn status_and_text_helpers() {
    let (_t, repo) = repo();
    let p = "docs/planning/BUG-0007-old/README.md".to_string();
    assert!(repo.set_status(p.clone(), "done".into()).is_err());
    let s = repo.set_status(p.clone(), "Verified".into()).unwrap();
    assert_eq!(s.status.as_deref(), Some("verified"));
    assert_eq!(s.updated.as_deref(), Some("2026-11-16"));

    let text = "---\nid: FEAT-0001\nupdated: 2020-01-01\n---\nbody".to_string();
    let e = updated_date_edit(text.clone()).unwrap();
    assert_eq!(e.utf16_start, 18);
    assert_eq!(e.utf16_length, "updated: 2020-01-01".len() as u32);
    assert_eq!(e.replacement, "updated: 2026-11-16");
    let info = parse_front_matter(text);
    assert_eq!(info.id.as_deref(), Some("FEAT-0001"));
    assert_eq!(info.item_type, Some(ItemType::Feature));
    assert_eq!(info.utf16_length, 42);

    let completed = repo.complete_front_matter_in_text("bug reports/crash-on-save.md".into(), "# Crash on save\n".into()).unwrap().unwrap();
    let info = parse_front_matter(completed);
    assert_named(info.id.as_deref(), "BUG");
    assert_eq!(info.item_type, Some(ItemType::Bug));
    let named = parse_front_matter("---\nid: task-calm-heron-9xq2\n---\n".into());
    assert_eq!((named.id.as_deref(), named.item_type), (Some("TASK-calm-heron-9XQ2"), Some(ItemType::Task)));
}

#[test]
fn nested_planner_folders_are_listed_and_kept_apart() {
    // BUG-0001: plans/ (features) with plans/bugs/ (bugs) inside it.
    let (t, repo) = repo();
    let r = t.path();
    write(r, "plans/.planner.toml", "kind = \"features\"\n");
    write(r, "plans/AGENTS.md", "<!-- planner:begin v1 -->\n<!-- planner:end -->\n");
    write(r, "plans/FEAT-0010-x/README.md", "---\nid: FEAT-0010\ntype: feature\ntitle: X\n---\n");
    write(r, "plans/bugs/.planner.toml", "kind = \"bugs\"\n");
    write(r, "plans/bugs/AGENTS.md", "x");
    write(r, "plans/bugs/CLAUDE.md", "@AGENTS.md");
    write(r, "plans/bugs/BUG-0020-y/README.md", "---\nid: BUG-0020\ntype: bug\ntitle: Y\n---\n");
    // A folder named bugs without a marker, created in Finder, also counts.
    write(r, "plans/issues/z.md", "# Z\n\n## Steps to reproduce\n");
    let s = repo.scan();
    let bugs = node(&s, "plans/bugs");
    assert!(bugs.is_planner);
    assert_eq!(bugs.parent.as_deref(), Some("plans"));
    assert_eq!(bugs.depth, 1);
    assert_eq!(bugs.kind, FolderKind::Bugs);
    assert!(node(&s, "plans/issues").is_planner);
    let plans_pos = s.folders.iter().position(|f| f.rel_path == "plans").unwrap();
    assert!(s.folders.iter().position(|f| f.rel_path == "plans/bugs").unwrap() > plans_pos);
    // The parent counts and lists only its own items.
    let plans = node(&s, "plans");
    assert_eq!((plans.feature_count, plans.bug_count, plans.unknown_count), (1, 0, 0));
    assert_eq!(plans.kind, FolderKind::Features);
    let items = repo.list_items("plans".into()).unwrap();
    assert_eq!(items.iter().map(|i| i.id.clone().unwrap()).collect::<Vec<_>>(), vec!["FEAT-0010"]);
    let bug_items = repo.list_items("plans/bugs".into()).unwrap();
    assert_eq!(bug_items.len(), 1);
    assert_eq!(bug_items[0].folder, "plans/bugs");
    // Nested items still count when choosing the next id.
    assert_named(Some(&repo.next_id(ItemType::Bug)), "BUG");
}

#[test]
fn new_items_go_to_a_folder_that_accepts_their_type() {
    // BUG-0002: New Bug with a features folder selected must not create a feature there.
    let (t, repo) = repo();
    write(t.path(), "plans/.planner.toml", "kind = \"features\"\n");
    assert_eq!(repo.target_folder(Some("plans".into()), ItemType::Feature).as_deref(), Some("plans"));
    // No bugs folder in plans or above it: none (never an unrelated top-level folder); a folder is
    // suggested inside plans.
    assert_eq!(repo.target_folder(Some("plans".into()), ItemType::Bug), None);
    assert_eq!(repo.suggested_parent(Some("plans".into())).as_deref(), Some("plans"));
    write(t.path(), "plans/bugs/.planner.toml", "kind = \"bugs\"\n");
    assert_eq!(repo.target_folder(Some("plans".into()), ItemType::Bug).as_deref(), Some("plans/bugs"));
    // From inside plans/bugs, a feature goes to the nearest ancestor that takes features.
    assert_eq!(repo.target_folder(Some("plans/bugs".into()), ItemType::Feature).as_deref(), Some("plans"));
    let bug = repo.create_item("plans/bugs".into(), ItemType::Bug, "Crash".into()).unwrap();
    assert!(bug.id.unwrap().starts_with("BUG-"));
    assert_eq!(bug.item_type, Some(ItemType::Bug));
}

#[test]
fn folder_tree_creates_plans_and_bugs() {
    // FEAT-0006
    let (t, repo) = repo();
    let made = repo.create_folder_tree(None, "work".into(), true).unwrap();
    let kinds: Vec<_> = made.iter().map(|f| (f.rel_path.clone(), f.kind)).collect();
    assert_eq!(kinds, vec![
        ("work".to_string(), FolderKind::Mixed),
        ("work/plans".to_string(), FolderKind::Features),
        ("work/bugs".to_string(), FolderKind::Bugs),
        ("work/tasks".to_string(), FolderKind::Tasks),
    ]);
    assert!(made.iter().all(|f| f.is_planner && f.has_instructions));
    let s = repo.scan();
    assert_eq!(node(&s, "work/bugs").parent.as_deref(), Some("work"));
    // Items created with the parent selected land in the matching sub-folder.
    assert_eq!(repo.target_folder(Some("work".into()), ItemType::Bug).as_deref(), Some("work/bugs"));
    assert_eq!(repo.target_folder(Some("work".into()), ItemType::Feature).as_deref(), Some("work/plans"));
    // Without sub-folders: just the folder.
    let only = repo.create_folder_tree(None, "solo".into(), false).unwrap();
    assert_eq!(only.len(), 1);
    // An existing sub-folder is adopted.
    write(t.path(), "more/bugs/.planner.toml", "kind = \"bugs\"\n");
    let again = repo.create_folder_tree(None, "more".into(), true).unwrap();
    assert_eq!(again.len(), 4);
}

#[test]
fn shortcuts_target_selected_folder_else_default_plans() {
    // FEAT-0009: new items go under the selected folder, else under the default `plans` folder, never top level.
    let (t, repo) = repo();
    let r = t.path();
    write(r, "plans/.planner.toml", "kind = \"mixed\"\n");
    write(r, "plans/features/.planner.toml", "kind = \"features\"\n");
    write(r, "plans/bugs/.planner.toml", "kind = \"bugs\"\n");
    write(r, "features/.planner.toml", "kind = \"features\"\n");
    assert_eq!(repo.default_folder().as_deref(), Some("plans"));
    // Nothing selected: inside plans, not the top-level features/ or bug reports/.
    assert_eq!(repo.target_folder(None, ItemType::Feature).as_deref(), Some("plans/features"));
    assert_eq!(repo.target_folder(None, ItemType::Bug).as_deref(), Some("plans/bugs"));
    // Selected folder wins.
    assert_eq!(repo.target_folder(Some("features".into()), ItemType::Feature).as_deref(), Some("features"));
    assert_eq!(repo.target_folder(Some("bug reports".into()), ItemType::Bug).as_deref(), Some("bug reports"));
    // A bug with plans/features selected goes to its sibling plans/bugs, not into the mixed plans itself.
    assert_eq!(repo.target_folder(Some("plans/features".into()), ItemType::Bug).as_deref(), Some("plans/bugs"));
    // A bug with the top-level features/ selected: nothing above it, so the default plans tree.
    assert_eq!(repo.target_folder(Some("features".into()), ItemType::Bug).as_deref(), Some("plans/bugs"));
}

#[test]
fn folders_and_items_can_be_moved() {
    // FEAT-0007
    let (t, repo) = repo();
    let r = t.path();
    write(r, "plans/.planner.toml", "kind = \"mixed\"\n");
    write(r, "features/.planner.toml", "kind = \"features\"\n");
    write(r, "features/FEAT-0009-x/README.md", "---\nid: FEAT-0009\ntype: feature\ntitle: X\n---\n");
    let moved = repo.move_folder("features".into(), Some("plans".into())).unwrap();
    assert_eq!(moved.rel_path, "plans/features");
    assert!(moved.is_planner);
    assert!(r.join("plans/features/FEAT-0009-x/README.md").is_file());
    assert!(repo.move_folder("plans".into(), Some("plans/features".into())).is_err());
    assert!(repo.move_folder("plans/features".into(), Some("plans".into())).is_ok());
    let back = repo.move_folder("plans/features".into(), None).unwrap();
    assert_eq!(back.rel_path, "features");
    assert_eq!(back.parent, None);
    // Items move between folders that accept them.
    let item = repo.move_item("features/FEAT-0009-x/README.md".into(), "plans".into()).unwrap();
    assert_eq!(item.md_path, "plans/FEAT-0009-x/README.md");
    let bug = repo.move_item("docs/planning/BUG-0007-old/README.md".into(), "bug reports".into()).unwrap();
    assert_eq!(bug.md_path, "bug reports/BUG-0007-old/README.md");
    assert!(repo.move_item("bug reports/BUG-0007-old/README.md".into(), "features".into()).is_err());
    // A single-file item moves as a file.
    let flat = repo.move_item("bug reports/crash-on-save.md".into(), "plans".into()).unwrap();
    assert_eq!(flat.md_path, "plans/crash-on-save.md");
}

#[test]
fn implementation_and_fix_fields() {
    // FEAT-0008
    let (_t, repo) = repo();
    let f = repo.create_item("features".into(), ItemType::Feature, "F".into()).unwrap();
    assert_eq!(f.implementation.as_deref(), Some("none"));
    assert_eq!(f.fix, None);
    let b = repo.create_item("bug reports".into(), ItemType::Bug, "B".into()).unwrap();
    assert_eq!((b.fix.as_deref(), b.verified), (Some("none"), Some(false)));
    // Status changes set the matching fields; a verified bug still reads as fixed.
    let b = repo.set_status(b.md_path, "verified".into()).unwrap();
    assert_eq!((b.fix.as_deref(), b.verified), (Some("fixed"), Some(true)));
    let f = repo.set_status(f.md_path, "partial".into()).unwrap();
    assert_eq!(f.implementation.as_deref(), Some("partial"));
    let f = repo.set_progress_field(f.md_path, "implementation".into(), "done".into()).unwrap();
    assert_eq!(f.implementation.as_deref(), Some("done"));
    assert!(repo.set_progress_field(f.md_path.clone(), "implementation".into(), "fixed".into()).is_err());
    // Existing items without the fields get them from their status.
    let changed = repo.assign_missing_ids("docs/planning".into()).unwrap();
    assert!(changed.contains(&"docs/planning/BUG-0007-old/README.md".to_string()));
    let old = repo.item("docs/planning/BUG-0007-old/README.md".into()).unwrap();
    assert_eq!((old.fix.as_deref(), old.verified), (Some("fixed"), Some(false)));
    let raw = std::fs::read_to_string(_t.path().join(&b.md_path)).unwrap();
    assert!(raw.contains("\nverified: yes\n"), "{raw}");
    let text = apply_status_in_text("---\nid: BUG-0001\ntype: bug\nstatus: open\n---\n".into(), "wont-fix".into());
    assert!(text.contains("fix: wont-fix") && text.contains("status: wont-fix"));
    // The parsed info shows the fields too.
    let info = parse_front_matter(text);
    assert_eq!(info.fix.as_deref(), Some("wont-fix"));
    assert_eq!(info.verified, Some(false));
}

#[test]
fn old_instructions_are_outdated() {
    let (t, repo) = repo();
    write(t.path(), "plans/.planner.toml", "kind = \"features\"\n");
    write(t.path(), "plans/AGENTS.md", "<!-- planner:begin v1 — old -->\nold\n<!-- planner:end -->\nTeam notes\n");
    assert!(repo.instructions_outdated("plans".into()));
    repo.write_instructions("plans".into()).unwrap();
    assert!(!repo.instructions_outdated("plans".into()));
    let text = fs::read_to_string(t.path().join("plans/AGENTS.md")).unwrap();
    assert!(text.contains("implementation: none | partial | done") && text.ends_with("Team notes\n"));
}

#[test]
fn finished_items() {
    // FEAT-0010
    let (_t, repo) = repo();
    let f = repo.create_item("features".into(), ItemType::Feature, "F".into()).unwrap();
    assert!(!item_is_finished(f.clone()));
    let f = repo.set_progress_field(f.md_path, "implementation".into(), "done".into()).unwrap();
    assert!(item_is_finished(f));
    let d = repo.create_item("features".into(), ItemType::Feature, "D".into()).unwrap();
    assert!(item_is_finished(repo.set_status(d.md_path, "dropped".into()).unwrap()));
    let b = repo.create_item("bug reports".into(), ItemType::Bug, "B".into()).unwrap();
    assert!(!item_is_finished(b.clone()));
    let b2 = repo.set_status(b.md_path.clone(), "in-progress".into()).unwrap();
    assert!(!item_is_finished(b2));
    assert!(item_is_finished(repo.set_status(b.md_path.clone(), "fixed".into()).unwrap()));
    assert!(item_is_finished(repo.set_status(b.md_path, "duplicate".into()).unwrap()));
    // Old items with only a status count too.
    assert!(item_is_finished(repo.item("docs/planning/BUG-0007-old/README.md".into()).unwrap()));
}

#[test]
fn approval() {
    // FEAT-0012
    let (t, repo) = repo();
    let f = repo.create_item("features".into(), ItemType::Feature, "F".into()).unwrap();
    assert_eq!(f.approved, Some(false));
    assert!(!item_is_approved(f.clone()));
    let f = repo.set_approved(f.md_path, true).unwrap();
    assert!(item_is_approved(f.clone()));
    assert_eq!(f.approved_on.as_deref(), Some("2026-11-16"));
    let raw = fs::read_to_string(t.path().join(&f.md_path)).unwrap();
    assert!(raw.contains("\nimplementation: none\napproved: yes\napproved-on: 2026-11-16\n"), "{raw}");
    let f = repo.set_approved(f.md_path, false).unwrap();
    assert_eq!((f.approved, f.approved_on), (Some(false), None));
    // Status changes keep approval.
    let f = repo.set_approved(f.md_path, true).unwrap();
    assert!(item_is_approved(repo.set_status(f.md_path, "done".into()).unwrap()));
    // Existing items: finished ones count as approved, open ones don't.
    write(t.path(), "docs/planning/BUG-0009-open/README.md", "---\nid: BUG-0009\ntype: bug\ntitle: Open\nstatus: open\n---\n");
    repo.assign_missing_ids("docs/planning".into()).unwrap();
    assert_eq!(repo.item("docs/planning/BUG-0007-old/README.md".into()).unwrap().approved, Some(true));
    assert_eq!(repo.item("docs/planning/BUG-0009-open/README.md".into()).unwrap().approved, Some(false));
    // In-text helper and parsing.
    let text = set_approved_in_text("---\nid: BUG-0001\ntype: bug\nstatus: open\nfix: none\nverified: no\n---\n".into(), true);
    assert!(text.contains("verified: no\napproved: yes\napproved-on: 2026-11-16\n"), "{text}");
    assert_eq!(parse_front_matter(text).approved, Some(true));
}

#[test]
fn specs_are_found_at_the_root_and_in_components() {
    // FEAT-0018
    let (t, repo) = repo();
    let r = t.path();
    write(r, "spec.md", "# My Product\n\nText");
    write(r, "backend/Spec.md", "No heading");
    write(r, "backend/src/lib.rs", "");
    write(r, "gui/spec.md", "# GUI\n");
    write(r, "gui/plans/README.md", "");
    fs::write(r.join("gui/plans/README.md"), "").unwrap();
    // A spec.md inside a planner folder is an item, not a spec.
    write(r, "docs/planning/sub/spec.md", "# Not a spec\n");
    let s = repo.scan();
    let paths: Vec<_> = s.specs.iter().map(|x| x.md_path.as_str()).collect();
    assert_eq!(paths, vec!["spec.md", "backend/Spec.md", "gui/spec.md"], "{:?}", s.specs);
    assert_eq!(s.specs[0].title, "My Product");
    assert_eq!(s.specs[0].dir, "");
    assert!(s.specs[0].has_planner_folder, "the repo has top-level planner folders");
    assert_eq!(s.specs[1].title, "backend");
    assert!(!s.specs[1].has_planner_folder);
}

#[test]
fn create_spec_and_initialize() {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path().join("shop");
    fs::create_dir_all(r.join(".git")).unwrap();
    write(&r, "backend/main.go", "package main");
    let repo = PlannerRepo::open(r.to_string_lossy().to_string()).unwrap();
    assert!(repo.scan().specs.is_empty());

    // The repo: spec.md plus .plans/{features,bugs}.
    let res = repo.initialize(None).unwrap();
    let spec = res.spec.unwrap();
    assert_eq!(spec.md_path, "spec.md");
    assert_eq!(spec.title, "shop");
    assert!(spec.has_planner_folder);
    let made: Vec<_> = res.folders.iter().map(|f| (f.rel_path.as_str(), f.kind)).collect();
    assert_eq!(made, vec![(".plans", FolderKind::Mixed), (".plans/features", FolderKind::Features), (".plans/bugs", FolderKind::Bugs), (".plans/tasks", FolderKind::Tasks)]);
    assert!(fs::read_to_string(r.join("spec.md")).unwrap().starts_with("# shop\n"));
    assert!(r.join(".plans/features/AGENTS.md").is_file());
    assert!(fs::read_to_string(r.join(".plans/AGENTS.md")).unwrap().contains("## 7. Specs"));
    // Nothing left to do.
    let again = repo.initialize(Some(String::new())).unwrap();
    assert!(again.spec.is_none() && again.folders.is_empty());
    assert!(matches!(repo.create_spec(None), Err(PlannerError::AlreadyExists { .. })));

    // A component: its own spec and plans folder.
    let spec = repo.create_spec(Some("backend".into())).unwrap();
    assert_eq!(spec.md_path, "backend/spec.md");
    assert!(!spec.has_planner_folder);
    let res = repo.initialize(Some("backend".into())).unwrap();
    assert!(res.spec.is_none());
    assert_eq!(res.folders[0].rel_path, "backend/.plans");
    let specs = repo.scan().specs;
    assert!(specs.iter().all(|s| s.has_planner_folder), "{specs:?}");

    // Never inside a planner folder.
    assert!(matches!(repo.create_spec(Some(".plans/features".into())), Err(PlannerError::Invalid { .. })));
    assert!(!r.join("plans").exists());
    assert_eq!(repo.default_folder().as_deref(), Some(".plans"));
    assert_eq!(repo.target_folder(None, ItemType::Bug).as_deref(), Some(".plans/bugs"));
}

#[test]
fn dot_plans_is_scanned_and_plans_migrates_to_it() {
    // FEAT-0019: `.plans` is a planner folder; other dot folders are not; `plans` moves to `.plans`.
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    fs::create_dir_all(r.join(".git")).unwrap();
    write(r, ".github/bugs/BUG-0001-x/README.md", "---\nid: BUG-0001\ntype: bug\ntitle: X\n---\n");
    write(r, ".plans/features/FEAT-0001-x/README.md", "---\nid: FEAT-0001\ntype: feature\ntitle: X\n---\n# X\n");
    let repo = PlannerRepo::open(r.to_string_lossy().to_string()).unwrap();
    let s = repo.scan();
    assert!(node(&s, ".plans").is_planner);
    assert_eq!(node(&s, ".plans").kind, FolderKind::Features);
    assert!(node(&s, ".plans/features").is_planner);
    assert!(!s.folders.iter().any(|f| f.rel_path.starts_with(".github")), "{:?}", s.folders);
    assert_eq!(repo.list_items(".plans/features".into()).unwrap().len(), 1);
    assert!(repo.create_folder(None, ".hidden".into(), None).is_err());
    assert!(repo.create_folder(None, "..".into(), None).is_err());

    // Migration: nothing to move, then `.plans` in the way, then a clean move.
    assert!(matches!(repo.migrate_plans_folder(None), Err(PlannerError::NotFound { .. })));
    write(r, "plans/.planner.toml", "kind = \"mixed\"\n");
    write(r, "plans/bugs/BUG-0002-y/README.md", "---\nid: BUG-0002\ntype: bug\ntitle: Y\n---\n");
    assert_eq!(repo.default_folder().as_deref(), Some(".plans"));
    assert!(matches!(repo.migrate_plans_folder(None), Err(PlannerError::AlreadyExists { .. })));
    fs::remove_dir_all(r.join(".plans")).unwrap();
    assert_eq!(repo.default_folder().as_deref(), Some("plans"));
    let moved = repo.migrate_plans_folder(Some(String::new())).unwrap();
    assert_eq!(moved.rel_path, ".plans");
    assert_eq!(moved.kind, FolderKind::Mixed);
    assert!(r.join(".plans/bugs/BUG-0002-y/README.md").is_file() && !r.join("plans").exists());
    assert_eq!(repo.default_folder().as_deref(), Some(".plans"));
    assert_eq!(repo.list_items(".plans/bugs".into()).unwrap()[0].id.as_deref(), Some("BUG-0002"));

    // A component's plans folder.
    write(r, "gui/plans/.planner.toml", "kind = \"features\"\n");
    assert_eq!(repo.migrate_plans_folder(Some("gui".into())).unwrap().rel_path, "gui/.plans");
}

#[test]
fn tasks() {
    // FEAT-0022
    let (t, repo) = repo();
    // A mixed folder sorted into features and bugs gets no tasks of its own: tasks need a tasks folder.
    let made = repo.create_folder_tree(None, "work".into(), false).unwrap();
    repo.create_folder(Some(made[0].rel_path.clone()), "features".into(), None).unwrap();
    repo.create_folder(Some("work".into()), "bugs".into(), None).unwrap();
    assert_eq!(repo.target_folder(Some("work".into()), ItemType::Task), None);
    let tasks = repo.create_folder(Some("work".into()), "tasks".into(), None).unwrap();
    assert_eq!(tasks.kind, FolderKind::Tasks);
    assert_eq!(repo.target_folder(Some("work".into()), ItemType::Task).as_deref(), Some("work/tasks"));

    let item = repo.create_item("work/tasks".into(), ItemType::Task, "Upgrade dependencies".into()).unwrap();
    let id = assert_named(item.id.as_deref(), "TASK");
    assert_eq!(item.item_type, Some(ItemType::Task));
    assert_eq!(item.status.as_deref(), Some("todo"));
    assert_eq!(item.done, Some(false));
    assert!(item.md_path.starts_with(&format!("work/tasks/{id}-upgrade-dependencies/")));
    let text = fs::read_to_string(t.path().join(&item.md_path)).unwrap();
    assert!(text.contains("\ndone: no\napproved: no\n"));
    assert!(text.contains("## Steps") && text.contains("## Done when"));
    assert!(repo.create_item("work/tasks".into(), ItemType::Bug, "Nope".into()).is_err());
    assert_named(Some(&repo.next_id(ItemType::Task)), "TASK");
    assert_eq!(statuses_for(ItemType::Task), vec!["todo", "in-progress", "done", "dropped"]);

    // Status and done stay in step; done tasks are finished.
    let done = repo.set_status(item.md_path.clone(), "done".into()).unwrap();
    assert_eq!(done.done, Some(true));
    assert!(item_is_finished(done.clone()));
    let back = repo.set_status(item.md_path.clone(), "in-progress".into()).unwrap();
    assert_eq!(back.done, Some(false));
    assert!(!item_is_finished(back));
    assert!(repo.set_status(item.md_path.clone(), "fixed".into()).is_err());
    assert_eq!(repo.set_progress_field(item.md_path.clone(), "done".into(), "yes".into()).unwrap().done, Some(true));

    // A file without front matter in a tasks folder becomes a task.
    write(t.path(), "work/tasks/set-up-ci.md", "# Set up CI\n");
    repo.assign_missing_ids("work/tasks".into()).unwrap();
    let ci = repo.item("work/tasks/set-up-ci.md".into()).unwrap();
    assert_named(ci.id.as_deref(), "TASK");
    assert_eq!((ci.item_type, ci.done), (Some(ItemType::Task), Some(false)));

    // Folder kinds: a tasks folder that also gets a bug becomes mixed; a mixed folder with a task can't become bugs.
    let s = repo.scan();
    assert_eq!(node(&s, "work/tasks").task_count, 2);
    assert_eq!(kind_for_folder_name("To Do".into()), Some(FolderKind::Tasks));
    assert!(fs::read_to_string(t.path().join("work/tasks/AGENTS.md")).unwrap().contains("**tasks** only"));
    assert!(repo.set_folder_kind("work/tasks".into(), FolderKind::Bugs).is_err());
}
