// SPDX-License-Identifier: Apache-2.0
//! Small helpers: dates, slugs, safe file names, atomic writes and relative paths.

use crate::model::{PlannerError, Result};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Today's local date as YYYY-MM-DD (UTC if the local offset can't be read).
pub fn today() -> String {
    if let Ok(d) = std::env::var("PLANNER_TODAY") {
        if d.len() == 10 {
            return d;
        }
    }
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let fmt = time::macros::format_description!("[year]-[month]-[day]");
    now.format(&fmt).unwrap_or_else(|_| "1970-01-01".into())
}

/// A random number for new ids. Uses the standard library's randomly keyed hasher with the time and a counter,
/// so no extra dependency is needed; ids are also checked against the repo's existing ones.
///
/// UI snapshot tests set `PLANNER_EXPLORER_ID_SEED` to get the same ids on every run: the numbers then come from
/// the seed and a per-thread counter, so each test (one thread) sees the same sequence whatever runs beside it.
pub fn random_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(seed) = std::env::var("PLANNER_EXPLORER_ID_SEED").ok().and_then(|s| s.parse::<u64>().ok()) {
        thread_local!(static SEEDED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
        let n = SEEDED.with(|c| {
            let n = c.get();
            c.set(n + 1);
            n
        });
        // splitmix64
        let mut z = seed.wrapping_add(n.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        return z ^ (z >> 31);
    }
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.finish()
}

/// A lowercase, dash-separated slug of at most `max` characters (ASCII letters and digits only).
pub fn slug(title: &str, max: usize) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.chars() {
        let c = fold_ascii(ch);
        if c.is_ascii_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c.to_ascii_lowercase());
        } else {
            dash = true;
        }
        if out.len() >= max {
            break;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "item".into()
    } else {
        out
    }
}

fn fold_ascii(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'A',
        'È' | 'É' | 'Ê' | 'Ë' => 'E',
        'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'O',
        'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
        'Ñ' => 'N',
        'Ç' => 'C',
        _ => c,
    }
}

/// A file name that is safe on macOS, Windows and in git: no path separators, control or reserved characters,
/// no leading dot, at most 120 bytes. The extension is kept.
pub fn safe_file_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    s = s.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        s = "file".into();
    }
    if s.len() > 120 {
        let p = Path::new(&s);
        let ext = p.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
        let mut stem: String = p.file_stem().and_then(|e| e.to_str()).unwrap_or("file").to_string();
        while stem.len() + ext.len() > 120 {
            stem.pop();
        }
        s = format!("{stem}{ext}");
    }
    let upper = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "LPT1", "LPT2", "LPT3"].contains(&upper.as_str()) {
        s = format!("_{s}");
    }
    s
}

/// `dir/name`, or `dir/stem-2.ext`, `dir/stem-3.ext`… if it exists.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = p.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    for n in 2.. {
        let c = dir.join(format!("{stem}-{n}{ext}"));
        if !c.exists() {
            return c;
        }
    }
    unreachable!()
}

/// Writes a file through a temporary sibling and a rename, so readers never see half a file.
pub fn write_atomic(path: &Path, contents: &str) -> Result<()> {
    let dir = path.parent().ok_or_else(|| PlannerError::invalid(format!("{} has no parent folder", path.display())))?;
    fs::create_dir_all(dir).map_err(|e| PlannerError::io(dir.display(), e))?;
    let tmp = dir.join(format!(".{}.planner-tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
    fs::write(&tmp, contents).map_err(|e| PlannerError::io(tmp.display(), e))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        PlannerError::io(path.display(), e)
    })
}

pub fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| PlannerError::io(path.display(), e))
}

/// Reads at most `limit` bytes (cut at a character boundary).
pub fn read_prefix(path: &Path, limit: usize) -> Option<String> {
    use std::io::Read;
    let mut f = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; limit];
    let mut n = 0;
    while n < limit {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    buf.truncate(n);
    match String::from_utf8(buf) {
        Ok(s) => Some(s),
        Err(e) => {
            let valid = e.utf8_error().valid_up_to();
            let mut b = e.into_bytes();
            b.truncate(valid);
            String::from_utf8(b).ok()
        }
    }
}

/// Joins a repo-relative path to the root, refusing absolute paths and `..` so callers can't escape the repo.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel_path = Path::new(rel);
    let mut out = root.to_path_buf();
    for c in rel_path.components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return Err(PlannerError::invalid(format!("“{rel}” isn't a path inside the repo"))),
        }
    }
    Ok(out)
}

/// The path of `p` relative to `root`, with `/` separators.
pub fn rel(root: &Path, p: &Path) -> String {
    let r = p.strip_prefix(root).unwrap_or(p);
    r.components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str().map(str::to_string),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Folders the scanner never enters: hidden folders, build output, dependency caches, and bundle-like
/// folders such as `Planner.xcodeproj` or `Assets.xcassets`.
pub fn is_ignored_dir(name: &str) -> bool {
    if name.starts_with('.') {
        // `.plans` (FEAT-0019) is the default planner folder; every other dot folder is skipped.
        return name != crate::classify::PLANS_DIR;
    }
    if matches!(
        name,
        "node_modules" | "target" | "build" | "Build" | "DerivedData" | "Pods" | "vendor" | "dist" | "out" | "__pycache__" | "venv" | "bin" | "obj"
    ) {
        return true;
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    BUNDLE_EXTENSIONS.contains(&ext.as_str())
}

/// Extensions of folders that are packages or generated resources, never planner folders.
pub const BUNDLE_EXTENSIONS: &[&str] = &[
    "xcodeproj", "xcworkspace", "xcassets", "xcdatamodeld", "xcframework", "app", "framework", "bundle", "lproj",
    "playground", "appex", "docc", "swiftpm", "egg-info", "dSYM",
];

/// File extensions that mean "this is a source folder, not a documents folder".
pub const SOURCE_EXTENSIONS: &[&str] = &[
    "swift", "rs", "c", "h", "cc", "cpp", "hpp", "m", "mm", "py", "js", "mjs", "cjs", "ts", "tsx", "jsx", "go", "java", "kt",
    "cs", "rb", "php", "sh", "zsh", "ps1", "vue", "svelte", "dart", "scala", "lua", "sql",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Login crashes on empty password!", 40), "login-crashes-on-empty-password");
        assert_eq!(slug("  Café — déjà vu  ", 40), "cafe-deja-vu");
        assert_eq!(slug("日本語", 40), "item");
        assert_eq!(slug("a very long title that keeps going and going", 16), "a-very-long-titl");
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("a/b:c?.txt"), "a-b-c-.txt");
        assert_eq!(safe_file_name("..hidden"), "hidden");
        assert_eq!(safe_file_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_file_name(""), "file");
    }

    #[test]
    fn resolve_refuses_escape() {
        let root = Path::new("/r");
        assert!(resolve(root, "../x").is_err());
        assert!(resolve(root, "/etc").is_err());
        assert_eq!(resolve(root, "bugs/x.md").unwrap(), Path::new("/r/bugs/x.md"));
    }

    #[test]
    fn ignores_bundles() {
        assert!(is_ignored_dir("Planner.xcodeproj"));
        assert!(is_ignored_dir("Assets.xcassets"));
        assert!(is_ignored_dir("en.lproj"));
        assert!(!is_ignored_dir("bug.reports"));
        assert!(!is_ignored_dir("plans"));
        assert!(!is_ignored_dir(".plans"));
        assert!(is_ignored_dir(".github"));
    }
}
