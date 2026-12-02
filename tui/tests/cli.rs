// SPDX-License-Identifier: Apache-2.0
//! The scripting subcommands, run as a real process.

use std::path::Path;
use std::process::{Command, Output};

fn run(dir: &Path, config: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_planner-explorer"))
        .args(args)
        .current_dir(dir)
        .env("PLANNER_EXPLORER_CONFIG_DIR", config)
        .env("PLANNER_EXPLORER_KEYRING", "off")
        .env("PLANNER_TODAY", "2026-11-27")
        .env_remove("OPENROUTER_API_KEY")
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}

#[test]
fn subcommands() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("shop");
    let config = tmp.path().join("config");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();

    let o = run(&root, &config, &["setup"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains("Created spec.md"));
    assert!(root.join(".plans/features/AGENTS.md").is_file());

    // From a sub-folder: the repo is the git root, and the item goes to .plans/tasks.
    let o = run(&root.join("src"), &config, &["new", "task", "Upgrade the toolchain"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = stdout(&o);
    let (id, path) = out.trim().split_once(' ').unwrap();
    assert!(id.starts_with("TASK-"));
    assert!(path.starts_with(".plans/tasks/") && root.join(path).is_file());

    let o = run(&root, &config, &["new", "feature", "Gift cards"]);
    let feature = stdout(&o).split_whitespace().next().unwrap().to_string();

    let o = run(&root, &config, &["approve", &feature]);
    assert!(o.status.success());
    let o = run(&root, &config, &["list", "--json", "--type", "feature"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["id"], feature.as_str());
    assert_eq!(v[0]["approved"], true);
    assert_eq!(v[0]["approved_on"], "2026-11-27");

    let o = run(&root, &config, &["revoke", &feature]);
    assert!(o.status.success());
    let o = run(&root, &config, &["list", "--filter", "open"]);
    assert!(stdout(&o).contains("Gift cards") && stdout(&o).contains("Upgrade the toolchain"));

    let file = tmp.path().join("notes.txt");
    std::fs::write(&file, "hello").unwrap();
    let o = run(&root, &config, &["attach", file.to_str().unwrap()]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(root.join("spec-assets/attachments/notes.txt").is_file());
    let o = run(&root, &config, &["attach", file.to_str().unwrap(), "--to", &feature]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&stdout(&run(&root, &config, &["list", "--json", "--type", "feature"]))).unwrap();
    assert_eq!(v[0]["attachments"], 1);
    let item_dir = root.join(v[0]["path"].as_str().unwrap()).parent().unwrap().to_path_buf();
    assert!(item_dir.join("attachments/notes.txt").is_file());

    // User errors exit with 1 and a message on stderr.
    let o = run(&root, &config, &["approve", "FEAT-nope-nope-1234"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(!o.stderr.is_empty());
    let o = run(&root, &config, &["list", "--filter", "nonsense"]);
    assert_eq!(o.status.code(), Some(1));
    let o = run(&root, &config, &["new", "epic", "x"]);
    assert_eq!(o.status.code(), Some(1));

    // Settings.
    assert!(run(&root, &config, &["config", "set", "web", "off"]).status.success());
    assert!(run(&root, &config, &["config", "set", "model", "openai/gpt-6.1-astra"]).status.success());
    let show = stdout(&run(&root, &config, &["config", "show"]));
    assert!(show.contains("web access:    off") && show.contains("openai/gpt-6.1-astra") && show.contains("api key:       not set"));
    assert!(show.contains("expand spec:   Expand this spec."), "{show}");
    assert!(run(&root, &config, &["config", "set-expand-instruction", "List the edge cases."]).status.success());
    assert!(stdout(&run(&root, &config, &["config", "show"])).contains("expand spec:   List the edge cases."));
    assert!(run(&root, &config, &["config", "set-expand-instruction", ""]).status.success());
    assert!(stdout(&run(&root, &config, &["config", "show"])).contains("expand spec:   Expand this spec."));

    // Help and licenses.
    let o = run(&root, &config, &["--help"]);
    assert!(o.status.success() && stdout(&o).contains("P L A N N E R"));
    for sub in ["list", "new", "approve", "revoke", "attach", "setup", "config", "selftest"] {
        assert!(run(&root, &config, &[sub, "--help"]).status.success(), "{sub} --help");
    }
    assert!(stdout(&run(&root, &config, &["--licenses"])).contains("Third-party licenses"));
}
