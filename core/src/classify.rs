// SPDX-License-Identifier: Apache-2.0
//! Conventions: which folder names are planner folders, how an item's type is told, and the ID format.

use crate::model::{FolderKind, ItemType};

/// Lowercases and turns `-`, `_`, `.` and runs of spaces into single spaces: `Bug_Reports` → `bug reports`.
pub fn normalize_name(name: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in name.chars() {
        if c == '-' || c == '_' || c == '.' || c.is_whitespace() {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// The name of the planner folder the Planner creates (FEAT-0019). It is the one dot folder the scan looks in.
pub const PLANS_DIR: &str = ".plans";
/// The name it had before FEAT-0019, which `migrate_plans_folder` renames.
pub const LEGACY_PLANS_DIR: &str = "plans";

/// Folder names that hold features (compared after `normalize_name`).
pub const FEATURE_NAMES: &[&str] = &[
    "plans", "plan", "features", "feature", "feature requests", "feature specs", "specs", "spec",
    "specifications", "roadmap", "requirements", "stories", "user stories", "enhancements", "ideas", "proposals",
];
/// Folder names that hold bug reports.
pub const BUG_NAMES: &[&str] = &[
    "bugs", "bug", "bug reports", "bugreports", "bug report", "issues", "issue", "defects", "problems",
    "incidents", "crashes", "crash reports",
];
/// Folder names that hold tasks (FEAT-0022).
pub const TASK_NAMES: &[&str] = &["tasks", "task", "todo", "todos", "to do", "chores", "action items"];
/// Folder names that hold more than one type.
pub const MIXED_NAMES: &[&str] = &["backlog", "tickets", "planner", "planning", "work items", "tracker", "triage"];

/// The kind a folder name suggests, or None when the name isn't a planner convention.
pub fn kind_from_name(name: &str) -> Option<FolderKind> {
    let n = normalize_name(name);
    if FEATURE_NAMES.contains(&n.as_str()) {
        Some(FolderKind::Features)
    } else if BUG_NAMES.contains(&n.as_str()) {
        Some(FolderKind::Bugs)
    } else if TASK_NAMES.contains(&n.as_str()) {
        Some(FolderKind::Tasks)
    } else if MIXED_NAMES.contains(&n.as_str()) {
        Some(FolderKind::Mixed)
    } else {
        None
    }
}

/// A parsed item id. New ids are named (FEAT-0023): the type's prefix, two words and a four-character code,
/// `FEAT-sweet-salmon-46TF`. Older ids are numbered, `FEAT-0042`, and stay valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemId {
    pub item_type: ItemType,
    /// The number of a numbered id; None for a named id.
    pub number: Option<u32>,
    /// Upper-case prefix; numbers padded to four digits; named ids with lower-case words and an upper-case code.
    pub canonical: String,
}

/// Characters of the code at the end of a named id: no 0/O, 1/I/L to keep it readable.
pub const ID_CODE_CHARS: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
pub const ID_CODE_LEN: usize = 4;

fn is_id_word(w: &str) -> bool {
    (2..=12).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_alphabetic())
}

/// The code of a named id: four letters or digits, at least one of them a digit (so a title word never passes).
fn is_id_code(c: &str) -> bool {
    c.len() == ID_CODE_LEN && c.bytes().all(|b| b.is_ascii_alphanumeric()) && c.bytes().any(|b| b.is_ascii_digit())
}

fn named_id(t: ItemType, w1: &str, w2: &str, code: &str) -> ItemId {
    ItemId {
        item_type: t,
        number: None,
        canonical: format!("{}-{}-{}-{}", t.prefix(), w1.to_ascii_lowercase(), w2.to_ascii_lowercase(), code.to_ascii_uppercase()),
    }
}

/// Parses `FEAT-sweet-salmon-46TF` or `FEAT-0042` / `BUG-7` / `TASK-3` (case-insensitive).
pub fn parse_id(id: &str) -> Option<ItemId> {
    let id = id.trim();
    let (prefix, rest) = id.split_once('-')?;
    let t = ItemType::from_prefix(prefix)?;
    if !rest.is_empty() && rest.len() <= 9 && rest.bytes().all(|b| b.is_ascii_digit()) {
        return Some(numbered_id(t, rest.parse().ok()?));
    }
    let parts: Vec<&str> = rest.split('-').collect();
    match parts.as_slice() {
        [w1, w2, code] if is_id_word(w1) && is_id_word(w2) && is_id_code(code) => Some(named_id(t, w1, w2, code)),
        _ => None,
    }
}

fn numbered_id(t: ItemType, n: u32) -> ItemId {
    ItemId { item_type: t, number: Some(n), canonical: format_id(t, n) }
}

/// The canonical form of a numbered id: prefix and at least four digits.
pub fn format_id(t: ItemType, n: u32) -> String {
    format!("{}-{:04}", t.prefix(), n)
}

/// An id at the start of a file or folder name: `BUG-0012-login-crash` → `BUG-0012`,
/// `BUG-brave-otter-7K2M-login-crash` → `BUG-brave-otter-7K2M`.
pub fn id_in_name(name: &str) -> Option<ItemId> {
    let (prefix, rest) = name.split_once('-')?;
    let t = ItemType::from_prefix(prefix)?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && digits.len() <= 9 {
        let after = &rest[digits.len()..];
        if after.is_empty() || after.starts_with(['-', '.', ' ', '_']) {
            return Some(numbered_id(t, digits.parse().ok()?));
        }
    }
    let stem = rest.split('.').next().unwrap_or(rest);
    let parts: Vec<&str> = stem.splitn(4, '-').collect();
    match parts.as_slice() {
        [w1, w2, code, ..] if is_id_word(w1) && is_id_word(w2) && is_id_code(code) => Some(named_id(t, w1, w2, code)),
        _ => None,
    }
}

/// First words of new ids (FEAT-0023): short, plain adjectives.
pub const ID_ADJECTIVES: &[&str] = &[
    "able", "amber", "ample", "azure", "bold", "brave", "breezy", "bright", "brisk", "calm", "candid", "cheery", "civic",
    "clever", "cosmic", "cozy", "crisp", "curious", "dapper", "daring", "deft", "eager", "early", "easy", "elegant",
    "epic", "fair", "fancy", "fast", "fearless", "fond", "frank", "fresh", "friendly", "frosty", "gentle", "giddy",
    "glad", "golden", "grand", "green", "happy", "hardy", "hearty", "honest", "humble", "jolly", "jovial", "keen",
    "kind", "lively", "loyal", "lucky", "lunar", "magic", "mellow", "merry", "mighty", "misty", "modest", "neat",
    "nimble", "noble", "plucky", "polite", "proud", "quick", "quiet", "rapid", "ready", "regal", "rosy", "royal",
    "rustic", "silent", "silver", "simple", "sleek", "smart", "snowy", "solar", "sound", "spry", "steady", "stellar",
    "sturdy", "sunny", "super", "sweet", "swift", "tidy", "tranquil", "trusty", "upbeat", "vivid", "warm", "wise",
    "witty", "zesty",
];

/// Second words of new ids: animals, fruit and other friendly nouns.
pub const ID_NOUNS: &[&str] = &[
    "alpaca", "apple", "badger", "beaver", "bison", "cedar", "cherry", "clover", "comet", "condor", "coral", "cougar",
    "coyote", "crane", "cricket", "dolphin", "dove", "eagle", "falcon", "ferret", "finch", "fox", "gazelle", "gecko",
    "ginkgo", "heron", "ibis", "iguana", "jaguar", "kestrel", "kiwi", "koala", "lemur", "lily", "lotus", "lynx",
    "magpie", "mango", "maple", "marlin", "meadow", "mink", "moose", "narwhal", "newt", "ocelot", "olive", "orca",
    "osprey", "otter", "owl", "panda", "panther", "parrot", "peach", "pelican", "pepper", "pine", "plum", "puffin",
    "quail", "rabbit", "raven", "robin", "salmon", "sparrow", "spruce", "squid", "starling", "stork", "swan", "tapir",
    "thistle", "tiger", "toucan", "trout", "tulip", "turtle", "walnut", "walrus", "willow", "wombat", "wren", "yak",
    "zebra",
];

/// A new named id for `t`, drawn with `next_random` (FEAT-0023).
pub fn generate_id(t: ItemType, next_random: &mut dyn FnMut() -> u64) -> String {
    let adj = ID_ADJECTIVES[(next_random() % ID_ADJECTIVES.len() as u64) as usize];
    let noun = ID_NOUNS[(next_random() % ID_NOUNS.len() as u64) as usize];
    let code = loop {
        let c: String = (0..ID_CODE_LEN).map(|_| ID_CODE_CHARS[(next_random() % ID_CODE_CHARS.len() as u64) as usize] as char).collect();
        if is_id_code(&c) {
            break c;
        }
    };
    format!("{}-{adj}-{noun}-{code}", t.prefix())
}

/// Guesses an item's type from text without front matter: its file name and opening text.
/// Returns None when there are no clear clues.
pub fn guess_type(file_name: &str, text: &str) -> Option<ItemType> {
    if let Some(id) = id_in_name(file_name) {
        return Some(id.item_type);
    }
    let name = normalize_name(file_name);
    let head: String = text.chars().take(4000).collect::<String>().to_lowercase();
    let mut bug = 0;
    let mut feat = 0;
    let mut task = 0;
    for w in ["task", "chore", "todo"] {
        if name.split(' ').any(|p| p == w || p.starts_with(w)) {
            task += 3;
        }
    }
    for w in ["## steps\n", "## done when"] {
        if head.contains(w) {
            task += 2;
        }
    }
    if task >= 2 && task > bug && task > feat {
        return Some(ItemType::Task);
    }
    for w in ["bug", "crash", "defect", "regression", "error", "issue", "broken", "fails"] {
        if name.split(' ').any(|p| p == w || p.starts_with(w)) {
            bug += 3;
        }
    }
    for w in ["feature", "spec", "specs", "plan", "proposal", "roadmap", "version", "design", "rfc"] {
        if name.split(' ').any(|p| p == w || p.starts_with(w)) {
            feat += 3;
        }
    }
    for w in ["steps to reproduce", "expected result", "actual result", "expected behavior", "actual behavior", "stack trace", "repro steps", "workaround"] {
        if head.contains(w) {
            bug += 2;
        }
    }
    for w in ["acceptance criteria", "requirements", "user story", "as a user", "motivation", "out of scope", "## goals", "design notes"] {
        if head.contains(w) {
            feat += 2;
        }
    }
    match bug.cmp(&feat) {
        std::cmp::Ordering::Greater if bug >= 2 => Some(ItemType::Bug),
        std::cmp::Ordering::Less if feat >= 2 => Some(ItemType::Feature),
        _ => None,
    }
}

/// How many items of each type a folder holds, and how many couldn't be classified.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TypeCounts {
    pub feature: u32,
    pub bug: u32,
    pub task: u32,
    pub unknown: u32,
}

impl TypeCounts {
    pub fn add(&mut self, t: Option<ItemType>) {
        match t {
            Some(ItemType::Feature) => self.feature += 1,
            Some(ItemType::Bug) => self.bug += 1,
            Some(ItemType::Task) => self.task += 1,
            None => self.unknown += 1,
        }
    }
    pub fn of(&self, t: ItemType) -> u32 {
        match t {
            ItemType::Feature => self.feature,
            ItemType::Bug => self.bug,
            ItemType::Task => self.task,
        }
    }
    pub fn typed(&self) -> u32 {
        self.feature + self.bug + self.task
    }
}

/// The kind of a planner folder from what's in it. Falls back to `fallback` when nothing is known.
pub fn kind_from_counts(c: &TypeCounts, fallback: FolderKind) -> FolderKind {
    let present: Vec<ItemType> = ItemType::ALL.into_iter().filter(|t| c.of(*t) > 0).collect();
    match present.as_slice() {
        [] => fallback,
        [only] => FolderKind::for_type(*only),
        _ => FolderKind::Mixed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(kind_from_name("Bug Reports"), Some(FolderKind::Bugs));
        assert_eq!(kind_from_name("bug_reports"), Some(FolderKind::Bugs));
        assert_eq!(kind_from_name("ISSUES"), Some(FolderKind::Bugs));
        assert_eq!(kind_from_name("plans"), Some(FolderKind::Features));
        assert_eq!(kind_from_name(".plans"), Some(FolderKind::Features));
        assert_eq!(kind_from_name("feature-requests"), Some(FolderKind::Features));
        assert_eq!(kind_from_name("backlog"), Some(FolderKind::Mixed));
        assert_eq!(kind_from_name("src"), None);
    }

    fn num(id: Option<ItemId>) -> Option<(ItemType, u32)> {
        id.map(|i| (i.item_type, i.number.unwrap()))
    }

    fn canon(id: Option<ItemId>) -> Option<String> {
        id.map(|i| i.canonical)
    }

    #[test]
    fn ids() {
        assert_eq!(num(parse_id("BUG-0012")), Some((ItemType::Bug, 12)));
        assert_eq!(num(parse_id("feat-7")), Some((ItemType::Feature, 7)));
        assert_eq!(canon(parse_id("feat-7")).as_deref(), Some("FEAT-0007"));
        assert_eq!(num(parse_id("TASK-1")), Some((ItemType::Task, 1)));
        assert_eq!(parse_id("TODO-1"), None);
        assert_eq!(num(id_in_name("TASK-0003-update-deps")), Some((ItemType::Task, 3)));
        assert_eq!(kind_from_name("Tasks"), Some(FolderKind::Tasks));
        assert_eq!(parse_id("BUG-"), None);
        assert_eq!(parse_id("BUG-12a"), None);
        assert_eq!(format_id(ItemType::Feature, 42), "FEAT-0042");
        assert_eq!(format_id(ItemType::Bug, 12345), "BUG-12345");
        assert_eq!(num(id_in_name("BUG-0012-login-crash")), Some((ItemType::Bug, 12)));
        assert_eq!(num(id_in_name("FEAT-3.md")), Some((ItemType::Feature, 3)));
        assert_eq!(id_in_name("BUGS"), None);
        assert_eq!(id_in_name("BUG-12abc-x"), None);
    }

    #[test]
    fn named_ids() {
        // FEAT-0023
        let id = parse_id("FEAT-sweet-salmon-46TF").unwrap();
        assert_eq!((id.item_type, id.number, id.canonical.as_str()), (ItemType::Feature, None, "FEAT-sweet-salmon-46TF"));
        assert_eq!(canon(parse_id("bug-Brave-Otter-7k2m")).as_deref(), Some("BUG-brave-otter-7K2M"));
        assert_eq!(parse_id("FEAT-sweet-salmon-ABCD"), None, "the code needs a digit");
        assert_eq!(parse_id("FEAT-sweet-salmon-46T"), None);
        assert_eq!(parse_id("FEAT-sweet-46TF"), None);
        assert_eq!(canon(id_in_name("TASK-calm-heron-9XQ2-update-deps")).as_deref(), Some("TASK-calm-heron-9XQ2"));
        assert_eq!(canon(id_in_name("BUG-brave-otter-7K2M")).as_deref(), Some("BUG-brave-otter-7K2M"));
        assert_eq!(canon(id_in_name("BUG-brave-otter-7K2M.md")).as_deref(), Some("BUG-brave-otter-7K2M"));
        // A title slug never reads as an id: no digit in its third word.
        assert_eq!(id_in_name("BUG-login-crash-when-saving"), None);
        assert_eq!(guess_type("TASK-calm-heron-9XQ2-x", ""), Some(ItemType::Task));

        let mut seed = 7u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            seed >> 33
        };
        for t in ItemType::ALL {
            for _ in 0..200 {
                let g = generate_id(t, &mut rnd);
                let p = parse_id(&g).unwrap_or_else(|| panic!("{g} doesn't parse"));
                assert_eq!((p.item_type, p.canonical.as_str()), (t, g.as_str()));
                assert!(g.starts_with(&format!("{}-", t.prefix())));
            }
        }
        assert!(ID_ADJECTIVES.iter().chain(ID_NOUNS).all(|w| is_id_word(w)));
    }

    #[test]
    fn guesses() {
        assert_eq!(guess_type("version-1-6-specs.md", "# Version 1.6"), Some(ItemType::Feature));
        assert_eq!(guess_type("login.md", "## Steps to reproduce\n1. x\n## Expected result"), Some(ItemType::Bug));
        assert_eq!(guess_type("crash-on-save.md", ""), Some(ItemType::Bug));
        assert_eq!(guess_type("notes.md", "hello"), None);
    }
}
