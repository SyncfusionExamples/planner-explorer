// SPDX-License-Identifier: Apache-2.0
//! YAML front matter: reading with a real YAML parser, writing with line-level edits so that
//! untouched lines (comments, key order, custom fields) stay exactly as they were and git diffs stay small.

use serde_yaml::{Mapping, Value};

/// The front matter block of a document.
#[derive(Debug, Clone)]
pub struct Block {
    /// Byte range of the YAML between the fences (excluding the fences).
    pub yaml_start: usize,
    pub yaml_end: usize,
    /// Byte offset just past the closing fence line (including its newline, if any).
    pub end: usize,
}

/// Finds the front matter block: the document must start with a `---` line (an optional UTF-8 BOM is allowed),
/// and the block ends at the next `---` or `...` line.
pub fn find(text: &str) -> Option<Block> {
    let start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let rest = &text[start..];
    let first_end = rest.find('\n')?;
    if rest[..first_end].trim_end_matches('\r').trim_end() != "---" {
        return None;
    }
    let yaml_start = start + first_end + 1;
    let mut pos = yaml_start;
    while pos <= text.len() {
        let line_end = text[pos..].find('\n').map(|i| pos + i);
        let line = &text[pos..line_end.unwrap_or(text.len())];
        let t = line.trim_end_matches('\r').trim_end();
        if t == "---" || t == "..." {
            let end = line_end.map(|e| e + 1).unwrap_or(text.len());
            return Some(Block { yaml_start, yaml_end: pos, end });
        }
        match line_end {
            Some(e) => pos = e + 1,
            None => break,
        }
    }
    None
}

/// Parsed front matter.
#[derive(Debug, Clone, Default)]
pub struct FrontMatter {
    pub present: bool,
    pub invalid: bool,
    pub map: Mapping,
    /// Byte length of the whole block (fences included).
    pub block_len: usize,
}

impl FrontMatter {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.map.get(Value::String(key.to_string()))
    }

    /// A scalar field as a string (numbers and booleans are converted). Empty strings count as missing.
    pub fn str(&self, key: &str) -> Option<String> {
        let s = match self.get(key)? {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => return None,
        };
        let s = s.trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

pub fn parse(text: &str) -> FrontMatter {
    let Some(b) = find(text) else { return FrontMatter::default() };
    let yaml = &text[b.yaml_start..b.yaml_end];
    let mut fm = FrontMatter { present: true, block_len: b.end, ..Default::default() };
    if yaml.trim().is_empty() {
        return fm;
    }
    match serde_yaml::from_str::<Value>(yaml) {
        Ok(Value::Mapping(m)) => fm.map = m,
        Ok(Value::Null) => {}
        _ => fm.invalid = true,
    }
    fm
}

/// The text after the front matter.
pub fn body(text: &str) -> &str {
    match find(text) {
        Some(b) => &text[b.end..],
        None => text.strip_prefix('\u{feff}').unwrap_or(text),
    }
}

/// Formats a string as a YAML scalar, quoting only when needed.
pub fn scalar(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".to_string();
    }
    let plain_ok = !s.starts_with(|c: char| "-?:,[]{}#&*!|>'\"%@` ".contains(c))
        && !s.ends_with(' ')
        && !s.contains(": ")
        && !s.contains(" #")
        && !s.contains('\n')
        && !s.contains('\t')
        && !matches!(s.to_ascii_lowercase().as_str(), "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "~")
        && s.parse::<f64>().is_err();
    if plain_ok {
        s.to_string()
    } else {
        let escaped = s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t");
        format!("\"{escaped}\"")
    }
}

/// Is `line` a top-level `key:` line for `key`?
fn is_key_line(line: &str, key: &str) -> bool {
    line.strip_prefix(key).is_some_and(|rest| rest.starts_with(':'))
}

/// Is `line` part of the previous top-level key's value (indented, a `- ` list item, or blank)?
fn is_continuation(line: &str) -> bool {
    let t = line.trim_end_matches('\r');
    t.is_empty() || t.starts_with(' ') || t.starts_with('\t') || t.starts_with("- ") || t == "-"
}

/// Sets a top-level key. `value_lines` is the full text for the key: either `key: value` on one line,
/// or `key:` followed by indented lines. The key's existing lines are replaced in place; a new key goes at the end.
/// Text without front matter gets a new block.
fn set_raw(text: &str, key: &str, rendered: Option<String>) -> String {
    set_raw_after(text, key, rendered, &[])
}

/// Where a new key goes when it isn't in the front matter yet: right after the first of these keys that exists
/// (and its value lines), else at the end.
fn anchors_for(key: &str) -> &'static [&'static str] {
    match key {
        "implementation" | "fix" | "done" => &["status"],
        "verified" => &["fix", "status"],
        "approved" => &["verified", "fix", "implementation", "done", "status"],
        "approved-on" => &["approved", "status"],
        _ => &[],
    }
}

fn set_raw_after(text: &str, key: &str, rendered: Option<String>, _unused: &[&str]) -> String {
    let Some(b) = find(text) else {
        let Some(r) = rendered else { return text.to_string() };
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        let sep = if body.is_empty() || body.starts_with('\n') { "" } else { "\n" };
        return format!("---\n{r}\n---\n{sep}{body}");
    };
    let yaml = &text[b.yaml_start..b.yaml_end];
    let mut lines: Vec<&str> = yaml.split_inclusive('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 2);
    let mut i = 0;
    let mut replaced = false;
    while i < lines.len() {
        let line = lines[i];
        if !replaced && is_key_line(line, key) {
            replaced = true;
            i += 1;
            // Skip the old value's continuation lines (but keep trailing blank lines before the next key).
            let mut j = i;
            while j < lines.len() && is_continuation(lines[j]) {
                j += 1;
            }
            while j > i && lines[j - 1].trim().is_empty() {
                j -= 1;
            }
            i = j;
            if let Some(r) = &rendered {
                out.push(format!("{r}\n"));
            }
            continue;
        }
        out.push(line.to_string());
        i += 1;
    }
    if !replaced {
        if let Some(r) = &rendered {
            if let Some(last) = out.last_mut() {
                if !last.ends_with('\n') {
                    last.push('\n');
                }
            }
            // After an anchor key (and its continuation lines), if there is one.
            let mut at = None;
            for anchor in anchors_for(key) {
                if let Some(i) = out.iter().position(|l| is_key_line(l, anchor)) {
                    let mut j = i + 1;
                    while j < out.len() && is_continuation(&out[j]) && !out[j].trim().is_empty() {
                        j += 1;
                    }
                    at = Some(j);
                    break;
                }
            }
            match at {
                Some(j) => out.insert(j, format!("{r}\n")),
                None => out.push(format!("{r}\n")),
            }
        }
    }
    lines.clear();
    let mut s = String::with_capacity(text.len() + 64);
    s.push_str(&text[..b.yaml_start]);
    for l in out {
        s.push_str(&l);
    }
    s.push_str(&text[b.yaml_end..]);
    s
}

/// Sets `key: value` (a scalar). Adds front matter if there is none. `verified` takes a plain `yes`/`no`
/// (written unquoted, like the agent instructions show it).
pub fn set_scalar(text: &str, key: &str, value: &str) -> String {
    let rendered = if matches!(key, "verified" | "approved" | "done") && (value == "yes" || value == "no") { value.to_string() } else { scalar(value) };
    set_raw(text, key, Some(format!("{key}: {rendered}")))
}

/// Sets a key to a pre-rendered YAML value block (the lines after `key:`, already indented), or `[]` when empty.
pub fn set_block(text: &str, key: &str, block_lines: &[String]) -> String {
    let rendered = if block_lines.is_empty() {
        format!("{key}: []")
    } else {
        format!("{key}:\n{}", block_lines.join("\n"))
    };
    set_raw(text, key, Some(rendered))
}

/// Removes a key and its value lines.
pub fn remove(text: &str, key: &str) -> String {
    set_raw(text, key, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_parses() {
        let t = "---\nid: BUG-0001\ntitle: \"Crash: on save\"\n---\n# Body\n";
        let fm = parse(t);
        assert!(fm.present && !fm.invalid);
        assert_eq!(fm.str("id").as_deref(), Some("BUG-0001"));
        assert_eq!(fm.str("title").as_deref(), Some("Crash: on save"));
        assert_eq!(body(t), "# Body\n");
    }

    #[test]
    fn no_front_matter() {
        assert!(!parse("# Hi\n---\n").present);
        assert!(!parse("").present);
        assert!(!parse("---").present);
    }

    #[test]
    fn crlf_and_bom() {
        let t = "\u{feff}---\r\nid: FEAT-0002\r\n---\r\nbody";
        assert_eq!(parse(t).str("id").as_deref(), Some("FEAT-0002"));
    }

    #[test]
    fn set_scalar_replaces_in_place() {
        let t = "---\nid: BUG-0001\n# keep me\nstatus: open\ntitle: X\n---\nbody\n";
        let u = set_scalar(t, "status", "fixed");
        assert_eq!(u, "---\nid: BUG-0001\n# keep me\nstatus: fixed\ntitle: X\n---\nbody\n");
    }

    #[test]
    fn set_scalar_appends_and_creates() {
        let t = "---\nid: BUG-0001\n---\nbody";
        assert_eq!(set_scalar(t, "status", "open"), "---\nid: BUG-0001\nstatus: open\n---\nbody");
        assert_eq!(set_scalar("# T\n", "id", "FEAT-0001"), "---\nid: FEAT-0001\n---\n\n# T\n");
    }

    #[test]
    fn progress_keys_go_after_status() {
        let t = "---\nid: BUG-1\nstatus: open\npriority: low\nattachments:\n  - file: a\n---\n";
        let u = set_scalar(t, "fix", "none");
        let u = set_scalar(&u, "verified", "no");
        assert_eq!(u, "---\nid: BUG-1\nstatus: open\nfix: none\nverified: no\npriority: low\nattachments:\n  - file: a\n---\n");
    }

    #[test]
    fn set_block_replaces_list() {
        let t = "---\nid: BUG-1\nattachments:\n  - file: a.txt\n    kind: text\nstatus: open\n---\n";
        let u = set_block(t, "attachments", &["  - file: b.log".into(), "    kind: log".into()]);
        assert_eq!(u, "---\nid: BUG-1\nattachments:\n  - file: b.log\n    kind: log\nstatus: open\n---\n");
        let v = set_block(&u, "attachments", &[]);
        assert_eq!(v, "---\nid: BUG-1\nattachments: []\nstatus: open\n---\n");
        assert_eq!(parse(&v).str("status").as_deref(), Some("open"));
    }

    #[test]
    fn quoting() {
        assert_eq!(scalar("hello world"), "hello world");
        assert_eq!(scalar("a: b"), "\"a: b\"");
        assert_eq!(scalar("yes"), "\"yes\"");
        assert_eq!(scalar("0012"), "\"0012\"");
        assert_eq!(scalar("- x"), "\"- x\"");
        assert_eq!(scalar("say \"hi\" #1"), "\"say \\\"hi\\\" #1\"");
        for s in ["a: b", "yes", "#x", "quote \" here", "back\\slash: x"] {
            let doc = format!("---\nk: {}\n---\n", scalar(s));
            assert_eq!(parse(&doc).str("k").as_deref(), Some(s), "{doc}");
        }
    }
}
