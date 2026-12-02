// SPDX-License-Identifier: Apache-2.0
//! The assistant's tools (spec 6.5). Reading tools look at the repo; writing tools only stage proposals, which
//! the user reviews when the run ends.

use super::staging::{self, Staging};
use crate::extract::{self, Extracted};
use crate::items;
use crate::model::*;
use crate::planning;
use crate::util;
use crate::PlannerRepo;
use base64::Engine;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

type R = std::result::Result<String, String>;

pub const MAX_READ_LINES: usize = 2000;
pub const MAX_SEARCH_MATCHES: usize = 200;

/// One clarifying question from `ask_user`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct AskQuestion {
    pub question: String,
    /// 2–4 options; the UI adds "Other" with a text field.
    pub options: Vec<String>,
}

/// The tool definitions sent to the model.
pub fn definitions() -> Value {
    let f = |name: &str, desc: &str, params: Value| json!({"type": "function", "function": {"name": name, "description": desc, "parameters": params}});
    json!([
        f("list_dir", "List a directory inside the repo (respects .gitignore). Use \"\" or \".\" for the repo root.",
          json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]})),
        f("read_file", "Read a text file inside the repo, up to 2000 lines per call. offset is the first line (1-based).",
          json!({"type":"object","properties":{"path":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}},"required":["path"]})),
        f("search", "Regex search of file contents inside the repo (at most 200 matches). path limits it to a folder; glob filters file names, for example \"*.rs\".",
          json!({"type":"object","properties":{"pattern":{"type":"string"},"path":{"type":"string"},"glob":{"type":"string"}},"required":["pattern"]})),
        f("read_attachment", "Read an attachment of the current item or spec, for example \"attachments/report.pdf\" or \"images/screen.png\". For a file inside a zip attachment use \"attachments/logs.zip!folder/file.txt\".",
          json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]})),
        f("write_file", "Propose the full new content of an item (a .md file in a planner folder) or a spec.md. Nothing is written until the user accepts it in the review.",
          json!({"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"]})),
        f("edit_file", "Propose replacing one exact occurrence of `old` with `new` in an item or spec.md. `old` must appear exactly once. Nothing is written until the user accepts it.",
          json!({"type":"object","properties":{"path":{"type":"string"},"old":{"type":"string"},"new":{"type":"string"}},"required":["path","old","new"]})),
        f("new_item", "Propose a new item. The app assigns its id and folder. body is optional Markdown for the item (after the front matter); without it the standard template is used.",
          json!({"type":"object","properties":{"type":{"type":"string","enum":["feature","bug","task"]},"title":{"type":"string"},"body":{"type":"string"}},"required":["type","title"]})),
        f("ask_user", "Ask the user 1–4 clarifying questions, each with 2–4 short options (the user can also type another answer). Wait for the answers before going on.",
          json!({"type":"object","properties":{"questions":{"type":"array","minItems":1,"maxItems":4,"items":{"type":"object","properties":{"question":{"type":"string"},"options":{"type":"array","minItems":2,"maxItems":4,"items":{"type":"string"}}},"required":["question","options"]}}},"required":["questions"]}))
    ])
}

/// What running a tool produced.
pub enum ToolOutcome {
    Output {
        /// The tool result for the model.
        text: String,
        /// Content parts (images, files) to send in a user message after the tool results.
        extra_parts: Vec<Value>,
    },
    /// `ask_user`: the engine shows the questions and waits.
    Ask(Vec<AskQuestion>),
}

fn out(text: impl Into<String>) -> ToolOutcome {
    ToolOutcome::Output { text: text.into(), extra_parts: Vec::new() }
}

pub struct ToolContext<'a> {
    pub repo: &'a PlannerRepo,
    pub root: &'a Path,
    /// The current item or spec (repo-relative Markdown path).
    pub context_md: Option<String>,
    pub staging: &'a mut Staging,
    pub image_input: bool,
    pub file_input: bool,
}

fn s<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k).and_then(|v| v.as_str())
}

/// A one-line description of a tool call for the panel ("Read src/main.rs").
pub fn summary(name: &str, args: &Value) -> String {
    let p = s(args, "path").unwrap_or("");
    match name {
        "list_dir" => format!("Listed {}", if p.is_empty() || p == "." { "the repo root" } else { p }),
        "read_file" => format!("Read {p}"),
        "search" => format!("Searched for “{}”{}", s(args, "pattern").unwrap_or(""), if p.is_empty() { String::new() } else { format!(" in {p}") }),
        "read_attachment" => format!("Read attachment {p}"),
        "write_file" | "edit_file" => format!("Proposed a change to {p}"),
        "new_item" => format!("Proposed a new {}: {}", s(args, "type").unwrap_or("item"), s(args, "title").unwrap_or("")),
        "ask_user" => {
            let n = args.get("questions").and_then(|q| q.as_array()).map(|a| a.len()).unwrap_or(0);
            format!("Asked {n} question{}", if n == 1 { "" } else { "s" })
        }
        other => format!("Called {other}"),
    }
}

/// Runs one tool call.
pub fn execute(ctx: &mut ToolContext, name: &str, args: &Value) -> ToolOutcome {
    let r = match name {
        "list_dir" => list_dir(ctx, s(args, "path").unwrap_or("")),
        "read_file" => read_file(ctx, s(args, "path").unwrap_or(""), args.get("offset").and_then(|v| v.as_u64()), args.get("limit").and_then(|v| v.as_u64())),
        "search" => search(ctx, s(args, "pattern").unwrap_or(""), s(args, "path"), s(args, "glob")),
        "read_attachment" => return read_attachment(ctx, s(args, "path").unwrap_or("")),
        "write_file" => write_file(ctx, s(args, "path").unwrap_or(""), s(args, "content").unwrap_or("").to_string()),
        "edit_file" => edit_file(ctx, s(args, "path").unwrap_or(""), s(args, "old").unwrap_or(""), s(args, "new").unwrap_or("")),
        "new_item" => new_item(ctx, s(args, "type").unwrap_or(""), s(args, "title").unwrap_or(""), s(args, "body")),
        "ask_user" => return ask_user(args),
        other => Err(format!("There is no tool named {other}.")),
    };
    match r {
        Ok(t) => out(t),
        Err(e) => out(format!("Error: {e}")),
    }
}

fn rel_of(ctx: &ToolContext, abs: &Path) -> String {
    let root = ctx.root.canonicalize().unwrap_or_else(|_| ctx.root.to_path_buf());
    util::rel(&root, abs)
}

fn list_dir(ctx: &ToolContext, path: &str) -> R {
    let abs = staging::resolve_in_repo(ctx.root, path).map_err(|e| e.to_string())?;
    if !abs.is_dir() {
        return Err(format!("“{path}” isn't a folder."));
    }
    let mut entries: Vec<String> = Vec::new();
    let walker = ignore::WalkBuilder::new(&abs).max_depth(Some(1)).hidden(false).git_ignore(true).git_global(false).parents(true).require_git(false).build();
    for e in walker.flatten() {
        if e.depth() == 0 {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name == ".git" {
            continue;
        }
        if e.file_type().is_some_and(|t| t.is_dir()) {
            entries.push(format!("{name}/"));
        } else {
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            entries.push(format!("{name} ({size} bytes)"));
        }
    }
    // Staged new items show up too.
    let prefix = if rel_of(ctx, &abs).is_empty() { String::new() } else { format!("{}/", rel_of(ctx, &abs)) };
    for (p, st) in &ctx.staging.files {
        if st.original.is_none() {
            if let Some(rest) = p.strip_prefix(&prefix) {
                let first = rest.split('/').next().unwrap_or(rest);
                let label = if rest.contains('/') { format!("{first}/ (proposed)") } else { format!("{first} (proposed)") };
                if !entries.iter().any(|e| e.starts_with(first)) {
                    entries.push(label);
                }
            }
        }
    }
    entries.sort();
    if entries.is_empty() {
        return Ok("(empty)".into());
    }
    Ok(entries.join("\n"))
}

fn read_file(ctx: &ToolContext, path: &str, offset: Option<u64>, limit: Option<u64>) -> R {
    let abs = staging::resolve_in_repo(ctx.root, path).map_err(|e| e.to_string())?;
    let rel = rel_of(ctx, &abs);
    let text = match ctx.staging.files.get(&rel) {
        Some(st) => st.current.clone(),
        None => {
            if abs.is_dir() {
                return Err(format!("“{path}” is a folder; use list_dir."));
            }
            let bytes = std::fs::read(&abs).map_err(|e| format!("Couldn't read “{path}”: {e}"))?;
            if bytes.iter().take(8000).any(|b| *b == 0) {
                return Err(format!("“{path}” is a binary file."));
            }
            String::from_utf8_lossy(&bytes).to_string()
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = offset.unwrap_or(1).max(1) as usize;
    let count = (limit.unwrap_or(MAX_READ_LINES as u64) as usize).clamp(1, MAX_READ_LINES);
    if start > lines.len().max(1) {
        return Err(format!("“{path}” has only {} lines.", lines.len()));
    }
    let end = (start - 1 + count).min(lines.len());
    let mut outp = String::new();
    for (i, l) in lines[start - 1..end].iter().enumerate() {
        outp.push_str(&format!("{:>5}\t{}\n", start + i, l));
    }
    if end < lines.len() {
        outp.push_str(&format!("[Lines {start}–{end} of {}. Read on with offset {}.]\n", lines.len(), end + 1));
    }
    Ok(outp)
}

fn search(ctx: &ToolContext, pattern: &str, path: Option<&str>, glob: Option<&str>) -> R {
    let re = regex::Regex::new(pattern).map_err(|e| format!("Invalid regex: {e}"))?;
    let base = staging::resolve_in_repo(ctx.root, path.unwrap_or("")).map_err(|e| e.to_string())?;
    let mut builder = ignore::WalkBuilder::new(&base);
    builder.hidden(false).git_ignore(true).git_global(false).require_git(false).filter_entry(|e| e.file_name() != ".git");
    if let Some(g) = glob.filter(|g| !g.is_empty()) {
        let mut ob = ignore::overrides::OverrideBuilder::new(&base);
        ob.add(g).map_err(|e| format!("Invalid glob: {e}"))?;
        builder.overrides(ob.build().map_err(|e| format!("Invalid glob: {e}"))?);
    }
    let mut hits = Vec::new();
    'files: for e in builder.build().flatten() {
        if !e.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        if e.metadata().map(|m| m.len()).unwrap_or(0) > 2 * 1024 * 1024 {
            continue;
        }
        let Ok(bytes) = std::fs::read(e.path()) else { continue };
        if bytes.iter().take(8000).any(|b| *b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let rel = rel_of(ctx, e.path());
        for (n, line) in text.lines().enumerate() {
            if re.is_match(line) {
                let l: String = line.chars().take(300).collect();
                hits.push(format!("{rel}:{}: {l}", n + 1));
                if hits.len() >= MAX_SEARCH_MATCHES {
                    hits.push(format!("[Stopped at {MAX_SEARCH_MATCHES} matches. Narrow the search with path or glob.]"));
                    break 'files;
                }
            }
        }
    }
    if hits.is_empty() {
        return Ok("No matches.".into());
    }
    Ok(hits.join("\n"))
}

/// The folder the current item's or spec's attachments are relative to.
fn attachment_base(ctx: &ToolContext) -> Option<PathBuf> {
    let md = ctx.context_md.as_ref()?;
    let abs = ctx.root.join(md);
    if planning::is_spec_path(ctx.root, &abs) {
        Some(planning::spec_assets_dir(&abs))
    } else {
        abs.parent().map(Path::to_path_buf)
    }
}

fn read_attachment(ctx: &ToolContext, path: &str) -> ToolOutcome {
    let Some(base) = attachment_base(ctx) else { return out("Error: there is no current item or spec, so there are no attachments.") };
    let (file, inner) = match path.split_once('!') {
        Some((f, i)) => (f, Some(i)),
        None => (path, None),
    };
    let file = file.trim().trim_start_matches("./").replace('\\', "/");
    // Accept paths relative to the item folder / spec-assets, or repo-relative ones that lead there.
    let candidates = [util::resolve(&base, &file).ok(), util::resolve(ctx.root, &file).ok()];
    let base_canon = base.canonicalize().unwrap_or(base.clone());
    let Some(abs) = candidates.into_iter().flatten().find(|p| p.is_file() && p.canonicalize().map(|c| c.starts_with(&base_canon)).unwrap_or(false)) else {
        return out(format!("Error: “{file}” isn't an attachment of the current item or spec."));
    };
    let top = abs.canonicalize().ok().and_then(|c| c.strip_prefix(&base_canon).ok().map(|r| r.components().next().map(|c| c.as_os_str().to_string_lossy().to_string()).unwrap_or_default()));
    if !matches!(top.as_deref(), Some(items::IMAGES_DIR) | Some(items::ATTACHMENTS_DIR)) {
        return out(format!("Error: “{file}” isn't in images/ or attachments/."));
    }
    let name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
    if let Some(inner) = inner {
        return match std::fs::read(&abs) {
            Ok(bytes) => match extract::zip_read(&bytes, inner) {
                Ok(t) => out(t),
                Err(e) => out(format!("Error: {e}")),
            },
            Err(e) => out(format!("Error: {e}")),
        };
    }
    let e = extract::extract_file(&abs);
    attachment_outcome(&name, e, ctx.image_input, ctx.file_input)
}

/// Turns an extraction into a tool result plus optional content parts.
pub fn attachment_outcome(name: &str, e: Extracted, image_input: bool, file_input: bool) -> ToolOutcome {
    match e {
        Extracted::Image { ref mime, ref bytes } if image_input => ToolOutcome::Output {
            text: format!("{name} is an image; it follows in the next message."),
            extra_parts: vec![named(image_part(mime, bytes), name)],
        },
        Extracted::Image { ref bytes, .. } => out(format!("{name} is an image ({} bytes). The current model can't read images, so only its name and size are available.", bytes.len())),
        Extracted::Pdf { ref bytes, .. } if file_input => ToolOutcome::Output { text: format!("{name} is a PDF; it follows in the next message."), extra_parts: vec![pdf_part(name, bytes)] },
        other => out(extract::describe_as_text(name, &other)),
    }
}

/// Records the file name on a content part (`_name`), so a later request to a model that can't take the part can
/// name what it left out. `_name` is removed before a request is sent.
fn named(mut part: Value, name: &str) -> Value {
    part["_name"] = json!(name);
    part
}

pub fn image_part(mime: &str, bytes: &[u8]) -> Value {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    json!({"type": "image_url", "image_url": {"url": format!("data:{mime};base64,{b64}")}})
}

pub fn pdf_part(name: &str, bytes: &[u8]) -> Value {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    json!({"type": "file", "file": {"filename": name, "file_data": format!("data:application/pdf;base64,{b64}")}})
}

fn editable(ctx: &ToolContext, path: &str) -> R {
    let abs = staging::resolve_in_repo(ctx.root, path).map_err(|e| e.to_string())?;
    let rel = rel_of(ctx, &abs);
    // Staged new items are editable before they exist on disk.
    if ctx.staging.files.get(&rel).is_some_and(|s| s.new_item.is_some()) {
        return Ok(rel);
    }
    staging::check_editable(ctx.root, &abs)
}

fn write_file(ctx: &mut ToolContext, path: &str, content: String) -> R {
    let rel = editable(ctx, path)?;
    let exists = ctx.staging.files.contains_key(&rel) || ctx.root.join(&rel).is_file();
    if !exists {
        return Err(format!("“{rel}” doesn't exist. Use new_item to propose a new item."));
    }
    ctx.staging.propose(ctx.root, &rel, content)?;
    Ok(format!("Proposed new content for {rel}. It will be shown to the user for review when you finish."))
}

fn edit_file(ctx: &mut ToolContext, path: &str, old: &str, new: &str) -> R {
    let rel = editable(ctx, path)?;
    let text = ctx.staging.current_text(ctx.root, &rel).ok_or_else(|| format!("“{rel}” doesn't exist."))?;
    if old.is_empty() {
        return Err("`old` is empty. Give the exact text to replace.".into());
    }
    let n = text.matches(old).count();
    if n == 0 {
        return Err(format!("`old` wasn't found in {rel}. Read the file again and copy the text exactly."));
    }
    if n > 1 {
        return Err(format!("`old` appears {n} times in {rel}. Include more surrounding text so it appears once."));
    }
    let proposed = text.replacen(old, new, 1);
    ctx.staging.propose(ctx.root, &rel, proposed)?;
    Ok(format!("Proposed the edit to {rel}. It will be shown to the user for review when you finish."))
}

fn new_item(ctx: &mut ToolContext, t: &str, title: &str, body: Option<&str>) -> R {
    let item_type = ItemType::parse(t).ok_or_else(|| format!("“{t}” isn't an item type. Use feature, bug or task."))?;
    let title = title.trim();
    if title.is_empty() {
        return Err("Give the new item a title.".into());
    }
    let target = planning::target_for_new(ctx.root, ctx.context_md.as_deref(), item_type);
    let mut used: Vec<String> = ctx.repo.all_ids_pub();
    used.extend(ctx.staging.files.values().filter_map(|s| s.new_item.as_ref().and(crate::frontmatter::parse(&s.current).str("id"))));
    let id = items::IdAllocator::new(used).next(item_type);
    let dir = items::item_dir_name(&id, title);
    let rel = format!("{}/{dir}/{}", target.folder, items::ITEM_FILE);
    let today = util::today();
    let body = match body.map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) if b.starts_with("# ") => format!("{b}\n"),
        Some(b) => format!("# {title}\n\n{b}\n"),
        None => items::template(item_type, title),
    };
    let text = items::new_front_matter(&id, item_type, title, &today) + &body;
    // The body must follow the same rules (no checked boxes on an unapproved item).
    staging::check_change(None, &text)?;
    ctx.staging.propose_new_item(&rel, &target.folder, item_type, text);
    Ok(format!("Proposed new item {id} at {rel}. It will be created only if the user accepts it in the review. You can refine it with edit_file on that path."))
}

fn ask_user(args: &Value) -> ToolOutcome {
    let Some(qs) = args.get("questions").and_then(|q| q.as_array()) else { return out("Error: `questions` must be a list.") };
    let mut questions = Vec::new();
    for q in qs.iter().take(4) {
        let question = q.get("question").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let options: Vec<String> = q.get("options").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|o| o.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).take(4).collect()).unwrap_or_default();
        if question.is_empty() || options.len() < 2 {
            return out("Error: each question needs text and 2–4 options.");
        }
        questions.push(AskQuestion { question, options });
    }
    if questions.is_empty() {
        return out("Error: ask at least one question.");
    }
    ToolOutcome::Ask(questions)
}
