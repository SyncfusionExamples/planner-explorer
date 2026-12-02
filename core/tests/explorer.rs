// SPDX-License-Identifier: Apache-2.0
//! Planner Explorer additions: rule 4.1, the done filter, spec attachments, extraction and the self-test.

use planner_core::extract::{self, Extracted};
use planner_core::*;
use std::fs;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn repo() -> (tempfile::TempDir, std::sync::Arc<PlannerRepo>) {
    std::env::set_var("PLANNER_TODAY", "2026-11-27");
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join(".git")).unwrap();
    write(tmp.path(), "src/main.rs", "fn main() {}\n");
    let r = PlannerRepo::open(tmp.path().to_string_lossy().to_string()).unwrap();
    (tmp, r)
}

/// Writes the fixture files. Run with `cargo test -p planner-core -- --ignored regenerate_fixtures`.
#[test]
#[ignore]
fn regenerate_fixtures() {
    let f = fixtures();
    fs::create_dir_all(&f).unwrap();
    fs::write(f.join("sample.docx"), testdata::docx("Login requirements\nUsers sign in with email & password")).unwrap();
    fs::write(f.join("sample.xlsx"), testdata::xlsx("Budget", &[&["Item", "Cost"], &["Servers", "1200"], &["Licenses", "300"]])).unwrap();
    fs::write(f.join("sample.pptx"), testdata::pptx(&[&["Roadmap", "Q1: core"], &["Risks", "Scope creep"]])).unwrap();
    fs::write(f.join("sample.pdf"), testdata::pdf("Hello from a PDF")).unwrap();
    fs::write(f.join("sample.zip"), testdata::zip(&[("logs/app.log", "error: boom\n"), ("readme.txt", "zip readme")])).unwrap();
    fs::write(f.join("sample.png"), testdata::png()).unwrap();
}

/// Entity and character references in Office XML come through as text: quick-xml reports them as events of their
/// own, apart from the text around them.
#[test]
fn office_text_keeps_escaped_characters() {
    let docx = testdata::docx("Tom & Jerry <b> \"quoted\"");
    assert_eq!(extract::docx_text(&docx).unwrap(), "Tom & Jerry <b> \"quoted\"");
    // Character references, as Word writes some characters.
    let xml = r#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>A&#x2013;B &#8364;5 &apos;x&apos;</w:t></w:r></w:p></w:body></w:document>"#;
    let raw = testdata::zip(&[("word/document.xml", xml)]);
    assert_eq!(extract::docx_text(&raw).unwrap(), "A–B €5 'x'");
    let xlsx = testdata::xlsx("R&D <plan>", &[&["Cost & time", "3"]]);
    let text = extract::xlsx_text(&xlsx).unwrap();
    assert!(text.contains("## R&D <plan>"), "{text}");
    assert!(text.contains("Cost & time\t3"), "{text}");
}

#[test]
fn target_rule_ignores_unrelated_selection() {
    let (tmp, r) = repo();
    let root = tmp.path();
    // No .plans yet: Set Up is needed.
    let t = r.target_folder_for_new(Some("src".into()), ItemType::Feature);
    assert!(t.needs_setup);
    assert_eq!(t.folder, ".plans/features");
    let res = r.create_item_for(ItemType::Feature, "First".into(), Some("src".into())).unwrap();
    assert!(res.notice.is_some());
    assert_eq!(res.item.folder, ".plans/features");
    // A legacy single-type folder elsewhere is never a target.
    write(root, "docs/bugs/old-bug.md", "# Old bug\n");
    let t = r.target_folder_for_new(Some("docs/bugs".into()), ItemType::Bug);
    assert_eq!(t.folder, ".plans/bugs");
    // Selecting a bugs folder when creating a feature doesn't change the target.
    let t = r.target_folder_for_new(Some(".plans/bugs".into()), ItemType::Feature);
    assert_eq!(t.folder, ".plans/features");
    // A component with its own .plans.
    write(root, "backend/spec.md", "# Backend\n");
    r.initialize(Some("backend".into())).unwrap();
    for sel in ["backend", "backend/spec.md", "backend/.plans/bugs", "backend/src/x"] {
        let t = r.target_folder_for_new(Some(sel.into()), ItemType::Task);
        assert_eq!(t.folder, "backend/.plans/tasks", "selection {sel}");
    }
    // A missing type folder is created without asking.
    fs::remove_dir_all(root.join(".plans/tasks")).unwrap();
    let res = r.create_item_for(ItemType::Task, "Chore".into(), Some("docs".into())).unwrap();
    assert_eq!(res.item.folder, ".plans/tasks");
    assert!(res.notice.is_none());
    for f in ["AGENTS.md", "CLAUDE.md", ".planner.toml"] {
        assert!(root.join(".plans/tasks").join(f).is_file(), "{f}");
    }
}

#[test]
fn legacy_plans_folder_is_used_until_moved() {
    let (tmp, r) = repo();
    let root = tmp.path();
    r.create_folder(None, "plans".into(), Some(FolderKind::Mixed)).unwrap();
    assert!(r.uses_legacy_plans());
    let t = r.target_folder_for_new(None, ItemType::Bug);
    assert_eq!(t.folder, "plans/bugs");
    assert!(t.legacy);
    let res = r.create_item_for(ItemType::Bug, "Crash".into(), None).unwrap();
    assert_eq!(res.item.folder, "plans/bugs");
    r.migrate_plans_folder(None).unwrap();
    assert!(root.join(".plans/bugs").is_dir());
    assert_eq!(r.target_folder_for_new(None, ItemType::Bug).folder, ".plans/bugs");
}

#[test]
fn approve_by_id_and_filter() {
    let (_tmp, r) = repo();
    r.set_up().unwrap();
    let f = r.create_item_for(ItemType::Feature, "A".into(), None).unwrap().item;
    let b = r.create_item_for(ItemType::Bug, "B".into(), None).unwrap().item;
    let ids = vec![f.id.clone().unwrap(), b.id.clone().unwrap().to_lowercase()];
    let out = r.approve(ids.clone()).unwrap();
    assert!(out.iter().all(|i| i.approved == Some(true) && i.approved_on.as_deref() == Some("2026-11-27")));
    r.revoke(ids).unwrap();
    assert!(r.all_items(ItemFilter::All).iter().all(|i| i.approved == Some(false) && i.approved_on.is_none()));
    r.set_status(b.md_path.clone(), "duplicate".into()).unwrap();
    assert_eq!(r.items(".plans/bugs".into(), ItemFilter::Open).unwrap().len(), 0);
    assert_eq!(r.items(".plans/bugs".into(), ItemFilter::Done).unwrap().len(), 1);
    assert!(r.approve(vec!["FEAT-nope-nope-1AAA".into()]).is_err());
}

#[test]
fn spec_attachments_live_in_spec_assets() {
    let (tmp, r) = repo();
    let root = tmp.path();
    r.set_up().unwrap();
    let src = root.join("../shot.png");
    fs::write(&src, testdata::png()).unwrap();
    let a = r.add_attachment("spec.md".into(), src.to_string_lossy().to_string()).unwrap();
    assert_eq!(a.info.file, "images/shot.png");
    assert_eq!(a.link, "spec-assets/images/shot.png");
    assert_eq!(a.markdown, "![](spec-assets/images/shot.png)");
    // Clash → -2.
    let a2 = r.add_attachment("spec.md".into(), src.to_string_lossy().to_string()).unwrap();
    assert_eq!(a2.info.file, "images/shot-2.png");
    let yaml = fs::read_to_string(root.join("spec-assets/attachments.yaml")).unwrap();
    assert!(yaml.contains("file: images/shot.png") && yaml.contains("kind: image"), "{yaml}");
    // Description, rename (updates links), linked check, remove.
    r.set_attachment_description("spec.md".into(), "images/shot.png".into(), "Login screen".into()).unwrap();
    let mut spec = fs::read_to_string(root.join("spec.md")).unwrap();
    spec.push_str("\n![Login](spec-assets/images/shot.png)\n");
    fs::write(root.join("spec.md"), &spec).unwrap();
    assert!(r.attachment_is_linked("spec.md".into(), "images/shot.png".into()).unwrap());
    let new = r.rename_attachment("spec.md".into(), "images/shot.png".into(), "login.png".into()).unwrap();
    assert_eq!(new, "images/login.png");
    let spec = fs::read_to_string(root.join("spec.md")).unwrap();
    assert!(spec.contains("](spec-assets/images/login.png)"));
    let list = r.list_attachments("spec.md".into()).unwrap();
    assert_eq!(list.iter().find(|a| a.file == "images/login.png").unwrap().description, "Login screen");
    let list = r.remove_attachment("spec.md".into(), "images/shot-2.png".into()).unwrap();
    assert_eq!(list.len(), 1);
    // Pasted bytes.
    let p = r.add_attachment_bytes("spec.md".into(), "notes.txt".into(), b"hi".to_vec()).unwrap();
    assert_eq!(p.info.file, "attachments/notes.txt");
    assert_eq!(p.markdown, "[notes.txt](spec-assets/attachments/notes.txt)");
    assert!(planning::needs_confirmation("tool.exe"));
}

#[test]
fn extraction_of_every_type() {
    let f = fixtures();
    let text = |name: &str| match extract::extract_file(&f.join(name)) {
        Extracted::Text(t) => t,
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(text("sample.docx"), "Login requirements\nUsers sign in with email & password");
    let x = text("sample.xlsx");
    assert!(x.contains("## Budget") && x.contains("Servers\t1200") && x.contains("Item\tCost"), "{x}");
    let p = text("sample.pptx");
    assert!(p.contains("## Slide 1\nRoadmap\nQ1: core") && p.contains("## Slide 2\nRisks"), "{p}");
    match extract::extract_file(&f.join("sample.pdf")) {
        Extracted::Pdf { bytes, text } => {
            assert!(bytes.starts_with(b"%PDF"));
            assert!(text.contains("Hello from a PDF"), "{text}");
        }
        other => panic!("{other:?}"),
    }
    match extract::extract_file(&f.join("sample.zip")) {
        Extracted::ZipListing(list) => assert!(list.iter().any(|(n, _)| n == "logs/app.log")),
        other => panic!("{other:?}"),
    }
    let zip = fs::read(f.join("sample.zip")).unwrap();
    assert_eq!(extract::zip_read(&zip, "logs/app.log").unwrap(), "error: boom\n");
    assert!(extract::zip_read(&zip, "missing.txt").is_err());
    match extract::extract_file(&f.join("sample.png")) {
        Extracted::Image { mime, .. } => assert_eq!(mime, "image/png"),
        other => panic!("{other:?}"),
    }
    match extract::extract_file(&f.join("diagram.svg")) {
        Extracted::Image { mime, bytes } => {
            assert_eq!(mime, "image/png");
            assert!(bytes.len() > 50);
        }
        other => panic!("{other:?}"),
    }
    assert!(text("notes.md").starts_with("# Notes"));
    match extract::extract_file(&f.join("legacy.doc")) {
        Extracted::Unsupported(m) => assert!(m.contains("not supported")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn highlighter_marks_ids() {
    let spans = highlight::highlight_markdown("See FEAT-brave-otter-7K2M.".into());
    assert!(spans.iter().any(|s| s.kind == highlight::SpanKind::ItemId));
}

#[test]
fn full_selftest_passes() {
    let steps = selftest::run(None, &mut |s| println!("{}", s.line()));
    let failed: Vec<String> = steps.iter().filter(|s| !s.passed).map(|s| s.line()).collect();
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(steps.len(), 10);
}
