// SPDX-License-Identifier: Apache-2.0
//! Command-line interface: the interactive app and the scripting subcommands.
//!
//! Exit codes: 0 success, 1 user error (message on stderr), 2 internal error.

use clap::{Args, Parser, Subcommand, ValueEnum};
use planner_core::settings::{self, KeySource};
use planner_core::{ItemFilter, ItemSummary, ItemType, PlannerError, PlannerRepo};
use serde_json::json;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const BANNER: &str = include_str!("../../assets/icon/icon-tui.txt");
pub const LICENSES: &str = include_str!("../../THIRD_PARTY_LICENSES.md");

#[derive(Parser, Debug)]
#[command(
    name = "planner-explorer",
    version,
    about = "Planner Explorer in the terminal: specs, features, bugs and tasks in .plans/, made ready for AI with an OpenRouter assistant.",
    before_help = BANNER,
    after_help = "Without a subcommand, opens the interactive app on REPO (default: the git repo containing the current folder).\n\nExamples:\n  planner-explorer\n  planner-explorer ~/src/shop\n  planner-explorer new feature \"Checkout with Apple Pay\"\n  planner-explorer list --filter open --json\n  planner-explorer approve FEAT-brave-otter-7K2M\n  planner-explorer config set-key",
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    /// The repo to open (default: the current folder, resolved to its git root).
    pub repo: Option<PathBuf>,

    /// Print the third-party licenses and exit.
    #[arg(long)]
    pub licenses: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Args, Debug, Clone)]
pub struct RepoArg {
    /// The repo to work on (default: the current folder, resolved to its git root).
    #[arg(long, short = 'C', value_name = "PATH")]
    pub repo: Option<PathBuf>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum TypeArg {
    Feature,
    Bug,
    Task,
}

impl From<TypeArg> for ItemType {
    fn from(t: TypeArg) -> ItemType {
        match t {
            TypeArg::Feature => ItemType::Feature,
            TypeArg::Bug => ItemType::Bug,
            TypeArg::Task => ItemType::Task,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum FilterArg {
    All,
    Open,
    Done,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    On,
    Off,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// List the items of every planner folder.
    #[command(after_help = "Examples:\n  planner-explorer list\n  planner-explorer list --type bug --filter open\n  planner-explorer list --json")]
    List {
        /// Only items of this type.
        #[arg(long = "type", value_enum)]
        item_type: Option<TypeArg>,
        /// All items, open ones only, or finished ones only (done, dropped, fixed, verified, wont-fix, duplicate).
        #[arg(long, value_enum, default_value = "all")]
        filter: FilterArg,
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        repo: RepoArg,
    },
    /// Create a feature, bug or task in .plans/<type>/ and print its id and path.
    #[command(after_help = "The item always goes in the matching folder of the repo's .plans/ (features/, bugs/ or tasks/), which is created if needed. A repo without .plans/ is set up first.\n\nExample:\n  planner-explorer new bug \"Login fails with an empty password\"")]
    New {
        #[arg(value_enum)]
        item_type: TypeArg,
        /// The item's title.
        title: String,
        #[command(flatten)]
        repo: RepoArg,
    },
    /// Approve items for implementation (approved: yes, approved-on: today).
    Approve {
        /// Item ids (or paths of their README.md).
        #[arg(required = true)]
        ids: Vec<String>,
        #[command(flatten)]
        repo: RepoArg,
    },
    /// Revoke approval (approved: no, approved-on removed).
    Revoke {
        /// Item ids (or paths of their README.md).
        #[arg(required = true)]
        ids: Vec<String>,
        #[command(flatten)]
        repo: RepoArg,
    },
    /// Copy a file into an item's or a spec's images/ or attachments/ and list it.
    #[command(after_help = "Without --to, the file is attached to the repo's spec.md (stored in spec-assets/ next to it).\nImages go to images/, everything else to attachments/; name clashes get -2, -3, ...\n\nExamples:\n  planner-explorer attach screenshot.png --to BUG-brave-otter-7K2M\n  planner-explorer attach requirements.pdf\n  planner-explorer attach diagram.svg --to backend/spec.md")]
    Attach {
        /// The file to attach.
        path: PathBuf,
        /// The item id or the spec's path (default: the repo's spec.md).
        #[arg(long, value_name = "ITEM-ID|SPEC-PATH")]
        to: Option<String>,
        #[command(flatten)]
        repo: RepoArg,
    },
    /// Set Up the repo: spec.md and .plans/ with features/, bugs/ and tasks/.
    Setup {
        #[command(flatten)]
        repo: RepoArg,
    },
    /// Show or change the AI settings and the OpenRouter API key.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Run the self-test (spec section 10.2) with the mock AI; exits 0 only if every step passes.
    Selftest {
        /// Run in this folder instead of a temporary repo (use an empty or throwaway folder).
        #[arg(long, value_name = "PATH")]
        repo: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigAction {
    /// Store the OpenRouter API key in the OS secret store (asks for it without echoing; or pipe it on stdin).
    #[command(name = "set-key", after_help = "Get a key at https://openrouter.ai/keys. Without a secret store, set OPENROUTER_API_KEY instead.")]
    SetKey,
    /// Remove the stored API key.
    #[command(name = "delete-key")]
    DeleteKey,
    /// Show the settings and where the key comes from (only its last 4 characters).
    Show,
    /// Change a setting.
    Set {
        #[command(subcommand)]
        setting: SetAction,
    },
    /// Set the instruction Expand Spec sends (the file name and editing rules are added automatically).
    #[command(name = "set-expand-instruction", after_help = "An empty text resets it to the default:\n  \"Expand this spec. Ask any questions in an interactive manner to clarify.\"\n\nExample:\n  planner-explorer config set-expand-instruction \"List the edge cases and ask about each one.\"")]
    SetExpandInstruction {
        /// The instruction text.
        text: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum SetAction {
    /// The model: "auto" or an OpenRouter model id such as anthropic/claude-sonnet-5.5.
    Model {
        /// auto or a model id.
        id: String,
    },
    /// Web access for the assistant (OpenRouter's web search plugin).
    Web {
        #[arg(value_enum)]
        state: OnOff,
    },
}

/// An error with its exit code.
#[derive(Debug)]
pub struct CliError {
    pub code: i32,
    pub message: String,
}

impl CliError {
    pub fn user(m: impl Into<String>) -> CliError {
        CliError { code: 1, message: m.into() }
    }
    pub fn internal(m: impl Into<String>) -> CliError {
        CliError { code: 2, message: m.into() }
    }
}

impl From<PlannerError> for CliError {
    fn from(e: PlannerError) -> CliError {
        match e {
            PlannerError::Io { msg } => CliError::internal(msg),
            other => CliError::user(other.to_string()),
        }
    }
}

type R = Result<(), CliError>;

/// The repo for `path` (default: the current folder), resolved to its git root when there is one.
pub fn resolve_repo(path: Option<&Path>) -> Result<String, CliError> {
    let start = match path {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir().map_err(|e| CliError::internal(format!("Couldn't read the current folder: {e}")))?,
    };
    if !start.is_dir() {
        return Err(CliError::user(format!("{} isn't a folder.", start.display())));
    }
    let abs = start.canonicalize().map_err(|e| CliError::user(format!("{}: {e}", start.display())))?;
    let s = abs.to_string_lossy().to_string();
    Ok(planner_core::find_repo_root(s.clone()).unwrap_or(s))
}

fn open(repo: &RepoArg) -> Result<Arc<PlannerRepo>, CliError> {
    Ok(PlannerRepo::open(resolve_repo(repo.repo.as_deref())?)?)
}

fn item_json(i: &ItemSummary) -> serde_json::Value {
    json!({
        "id": i.id,
        "type": i.item_type.map(|t| t.as_str()),
        "title": i.title,
        "status": i.status,
        "priority": i.priority,
        "approved": i.approved == Some(true),
        "approved_on": i.approved_on,
        "done": planner_core::planning::is_done(i),
        "created": i.created,
        "updated": i.updated,
        "checked": i.done_count,
        "checklist": i.task_count,
        "attachments": i.attachment_count,
        "folder": i.folder,
        "path": i.md_path,
    })
}

pub fn list(repo: &PlannerRepo, item_type: Option<ItemType>, filter: ItemFilter, as_json: bool, out: &mut dyn Write) -> R {
    let items: Vec<ItemSummary> = repo.all_items(filter).into_iter().filter(|i| item_type.is_none() || i.item_type == item_type).collect();
    let w = |out: &mut dyn Write, s: String| writeln!(out, "{s}").map_err(|e| CliError::internal(e.to_string()));
    if as_json {
        let v: Vec<serde_json::Value> = items.iter().map(item_json).collect();
        return w(out, serde_json::to_string_pretty(&v).unwrap_or_default());
    }
    if items.is_empty() {
        return w(out, "No items.".into());
    }
    let idw = items.iter().map(|i| i.id.as_deref().unwrap_or("-").len()).max().unwrap_or(2).max(2);
    w(out, format!("{:<idw$}  {:<7}  {:<11}  {:<8}  {}", "ID", "TYPE", "STATUS", "APPROVED", "TITLE"))?;
    for i in &items {
        w(
            out,
            format!(
                "{:<idw$}  {:<7}  {:<11}  {:<8}  {}",
                i.id.as_deref().unwrap_or("-"),
                i.item_type.map(|t| t.as_str()).unwrap_or("-"),
                i.status.as_deref().unwrap_or("-"),
                if i.approved == Some(true) { "yes" } else { "no" },
                i.title
            ),
        )?;
    }
    Ok(())
}

fn read_key_interactively() -> Result<String, CliError> {
    use crossterm::event::{read, Event, KeyCode, KeyModifiers};
    let mut err = std::io::stderr();
    let _ = write!(err, "OpenRouter API key (get one at https://openrouter.ai/keys): ");
    let _ = err.flush();
    crossterm::terminal::enable_raw_mode().map_err(|e| CliError::internal(e.to_string()))?;
    let mut key = String::new();
    let result = loop {
        match read() {
            Ok(Event::Key(k)) if k.kind != crossterm::event::KeyEventKind::Release => match k.code {
                KeyCode::Enter => break Ok(()),
                KeyCode::Esc => break Err(CliError::user("Cancelled.")),
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => break Err(CliError::user("Cancelled.")),
                KeyCode::Backspace => {
                    key.pop();
                }
                KeyCode::Char(c) => key.push(c),
                _ => {}
            },
            Ok(Event::Paste(s)) => key.push_str(s.trim()),
            Ok(_) => continue,
            Err(e) => break Err(CliError::internal(e.to_string())),
        }
        // Only the last four characters are shown.
        let n = key.chars().count();
        let tail: String = key.chars().skip(n.saturating_sub(4)).collect();
        let _ = write!(err, "\r\x1b[2KOpenRouter API key: {}{}", "•".repeat(n.saturating_sub(4).min(40)), tail);
        let _ = err.flush();
    };
    let _ = crossterm::terminal::disable_raw_mode();
    let _ = writeln!(err);
    result.map(|_| key)
}

fn config(action: ConfigAction, out: &mut dyn Write) -> R {
    let w = |out: &mut dyn Write, s: String| writeln!(out, "{s}").map_err(|e| CliError::internal(e.to_string()));
    match action {
        ConfigAction::SetKey => {
            let key = if std::io::stdin().is_terminal() {
                read_key_interactively()?
            } else {
                let mut s = String::new();
                std::io::stdin().read_line(&mut s).map_err(|e| CliError::internal(e.to_string()))?;
                s
            };
            settings::save_api_key(key)?;
            let st = settings::api_key_status();
            w(out, format!("Saved the key ending in {}. {}.", st.last4, st.description))
        }
        ConfigAction::DeleteKey => {
            settings::delete_api_key()?;
            w(out, "Removed the stored key.".into())
        }
        ConfigAction::Show => {
            let s = settings::load_ai_settings();
            let k = settings::api_key_status();
            w(out, format!("config file:   {}", settings::config_path().display()))?;
            w(out, format!("model:         {}", if s.is_auto() { "auto" } else { s.model.trim() }))?;
            w(out, format!("web access:    {}", if s.web_access { "on" } else { "off" }))?;
            w(out, format!("blend weights: prompt {} / completion {}", s.blend_input_weight, s.blend_output_weight))?;
            w(out, format!("expand spec:   {}", s.expand_instruction_or_default()))?;
            let key = match k.source {
                KeySource::None => "not set (get one at https://openrouter.ai/keys, then run planner-explorer config set-key)".to_string(),
                KeySource::Environment => format!("…{} (from the OPENROUTER_API_KEY environment variable)", k.last4),
                KeySource::SecretStore => format!("…{} ({})", k.last4, k.description),
            };
            w(out, format!("api key:       {key}"))
        }
        ConfigAction::SetExpandInstruction { text } => {
            let mut s = settings::load_ai_settings();
            let text = text.trim().to_string();
            s.expand_instruction = if text.is_empty() { settings::DEFAULT_EXPAND_INSTRUCTION.to_string() } else { text };
            let msg = format!("expand spec instruction: {}", s.expand_instruction);
            settings::save_ai_settings(s)?;
            w(out, msg)
        }
        ConfigAction::Set { setting } => {
            let mut s = settings::load_ai_settings();
            let msg = match setting {
                SetAction::Model { id } => {
                    let id = id.trim().to_string();
                    if id.is_empty() {
                        return Err(CliError::user("Give a model id or auto."));
                    }
                    s.model = if id.eq_ignore_ascii_case("auto") { "auto".into() } else { id.clone() };
                    format!("model: {}", s.model)
                }
                SetAction::Web { state } => {
                    s.web_access = state == OnOff::On;
                    format!("web access: {}", if s.web_access { "on" } else { "off" })
                }
            };
            settings::save_ai_settings(s)?;
            w(out, msg)
        }
    }
}

/// Runs a subcommand, writing its normal output to `out`.
pub fn run_command(cmd: Command, out: &mut dyn Write) -> R {
    let w = |out: &mut dyn Write, s: String| writeln!(out, "{s}").map_err(|e| CliError::internal(e.to_string()));
    match cmd {
        Command::List { item_type, filter, json, repo } => {
            let r = open(&repo)?;
            let f = match filter {
                FilterArg::All => ItemFilter::All,
                FilterArg::Open => ItemFilter::Open,
                FilterArg::Done => ItemFilter::Done,
            };
            list(&r, item_type.map(Into::into), f, json, out)
        }
        Command::New { item_type, title, repo } => {
            let r = open(&repo)?;
            let res = r.create_item_for(item_type.into(), title, None)?;
            if let Some(n) = res.notice {
                eprintln!("{n}");
            }
            w(out, format!("{} {}", res.item.id.unwrap_or_default(), res.item.md_path))
        }
        Command::Approve { ids, repo } => {
            let r = open(&repo)?;
            for i in r.approve(ids)? {
                w(out, format!("Approved {} ({}) on {}", i.id.unwrap_or_default(), i.md_path, i.approved_on.unwrap_or_default()))?;
            }
            Ok(())
        }
        Command::Revoke { ids, repo } => {
            let r = open(&repo)?;
            for i in r.revoke(ids)? {
                w(out, format!("Revoked approval of {} ({})", i.id.unwrap_or_default(), i.md_path))?;
            }
            Ok(())
        }
        Command::Attach { path, to, repo } => {
            let r = open(&repo)?;
            if !path.is_file() {
                return Err(CliError::user(format!("{} isn't a file.", path.display())));
            }
            let target = match to {
                Some(t) => r.resolve_item(t)?,
                None => r
                    .spec_files()
                    .into_iter()
                    .find(|s| s.dir.is_empty())
                    .map(|s| s.md_path)
                    .ok_or_else(|| CliError::user("This repo has no spec.md. Run planner-explorer setup, or pass --to <item-id>."))?,
            };
            let abs = path.canonicalize().map_err(|e| CliError::user(format!("{}: {e}", path.display())))?;
            let added = r.add_attachment(target.clone(), abs.to_string_lossy().to_string())?;
            w(out, format!("Attached {} to {} ({}, {} bytes)", added.link, target, added.info.kind.as_str(), added.info.size))?;
            w(out, format!("Link: {}", added.markdown))
        }
        Command::Setup { repo } => {
            let r = open(&repo)?;
            let res = r.set_up()?;
            if res.spec.is_none() && res.folders.is_empty() {
                return w(out, format!("{} is already set up.", r.root()));
            }
            if let Some(s) = res.spec {
                w(out, format!("Created {}", s.md_path))?;
            }
            for f in res.folders {
                w(out, format!("Created {}/", f.rel_path))?;
            }
            Ok(())
        }
        Command::Config { action } => config(action, out),
        Command::Selftest { repo } => {
            if let Some(p) = &repo {
                std::fs::create_dir_all(p).map_err(|e| CliError::user(format!("{}: {e}", p.display())))?;
            }
            if planner_core::selftest::run_and_print(repo.as_deref()) {
                Ok(())
            } else {
                Err(CliError { code: 1, message: String::new() })
            }
        }
    }
}

/// The whole program: parses `args` and returns the exit code.
pub fn main_with(args: Vec<String>) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) => {
            use clap::error::ErrorKind;
            let code = match e.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => 0,
                _ => 1,
            };
            let _ = e.print();
            return code;
        }
    };
    if cli.licenses {
        // A closed pipe (`| head`) is not an error.
        let _ = std::io::stdout().write_all(LICENSES.as_bytes());
        return 0;
    }
    let result = match cli.command {
        Some(cmd) => run_command(cmd, &mut std::io::stdout()),
        None => interactive(cli.repo.as_deref()),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            if !e.message.is_empty() {
                eprintln!("planner-explorer: {}", e.message);
            }
            e.code
        }
    }
}

fn interactive(repo: Option<&Path>) -> R {
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        return Err(CliError::user("The interactive app needs a terminal. Use a subcommand for scripting (see --help)."));
    }
    let root = resolve_repo(repo)?;
    crate::term::run(&root).map_err(CliError::internal)
}
