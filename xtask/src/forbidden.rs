//! Forbidden-API scan: enforces invariant S3 ("only `lw-exec` mutates state") on the source.
//!
//! Why it exists: the Guard only protects us if no other crate can change the disk behind its
//! back. This scan fails `cargo xtask check` when any crate except `lw-exec` (and
//! `lw-win/src/mutate/`) mentions a mutating API. It looks at code only: comments and the text
//! inside string literals are ignored, and names must match whole identifiers.
//!
//! Scope: `src/` and `build.rs` of every crate. Integration-test directories (`tests/`) are not
//! scanned; they run inside confined test roots (docs/TESTING.md §3). There is deliberately no
//! way to allow a single line: new exceptions need the owner's approval (CLAUDE.md rule 4).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Whole-identifier (or `a::b` path) tokens that change files, processes or system state.
const FORBIDDEN: &[&str] = &[
    // std::fs mutation
    "remove_file",
    "remove_dir",
    "remove_dir_all",
    "fs::rename",
    "fs::write",
    "fs::copy",
    "fs::hard_link",
    "fs::set_permissions",
    "fs::create_dir",
    "fs::create_dir_all",
    "File::create",
    "File::create_new",
    "OpenOptions",
    "symlink_file",
    "symlink_dir",
    // Win32 file mutation
    "DeleteFileW",
    "DeleteFileA",
    "DeleteFileTransactedW",
    "RemoveDirectoryW",
    "RemoveDirectoryA",
    "MoveFileW",
    "MoveFileExW",
    "MoveFileExA",
    "MoveFileTransactedW",
    "ReplaceFileW",
    "CopyFileW",
    "CopyFileExW",
    "CreateHardLinkW",
    "CreateSymbolicLinkW",
    "SetFileInformationByHandle",
    "SetFileAttributesW",
    "SetNamedSecurityInfoW",
    "SetSecurityInfo",
    "SetEndOfFile",
    "WriteFile",
    // Shell / recycle bin
    "IFileOperation",
    "SHFileOperationW",
    "SHEmptyRecycleBinW",
    // Processes, restore points, registry, tasks
    "Command::new",
    "CreateProcessW",
    "ShellExecuteW",
    "ShellExecuteExW",
    "TerminateProcess",
    "SRSetRestorePointW",
    "RegSetValueExW",
    "RegDeleteKeyW",
    "RegDeleteValueW",
    "RegCreateKeyExW",
    // The mutating wrappers themselves (decision T12): only lw-exec may name them.
    "lw_win::mutate",
];

/// Crates that may mention the APIs above. `lw-exec` owns every mutation (S3). `lw-testkit` is a
/// test-only harness that must create and remove files; it is exempt only because a separate
/// dependency rule makes it a dev-dependency everywhere (decision T13).
const EXEMPT_CRATES: &[&str] = &["lw-exec", "lw-testkit"];

/// Names that are only suspicious when imported from `std::fs` with braces or a glob.
const FS_IMPORT_NAMES: &[&str] = &[
    "remove_file",
    "remove_dir",
    "remove_dir_all",
    "rename",
    "write",
    "copy",
    "hard_link",
    "set_permissions",
    "create_dir",
    "create_dir_all",
    "OpenOptions",
    "*",
];

/// One forbidden mention, with enough detail to fix it.
#[derive(Debug, PartialEq, Eq)]
pub struct Violation {
    pub file: PathBuf,
    pub line: usize,
    pub token: String,
}

/// Scans every crate under `<root>/crates`, skipping the places allowed to mutate.
pub fn scan_workspace(root: &Path) -> io::Result<Vec<Violation>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root.join("crates"))? {
        let crate_dir = entry?.path();
        let Some(name) = crate_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if EXEMPT_CRATES.contains(&name) || !crate_dir.is_dir() {
            continue;
        }
        let build_rs = crate_dir.join("build.rs");
        if build_rs.is_file() {
            scan_file(&build_rs, root, &mut found)?;
        }
        let skip = (name == "lw-win").then(|| crate_dir.join("src").join("mutate"));
        scan_dir(&crate_dir.join("src"), skip.as_deref(), root, &mut found)?;
    }
    found.sort_by(|a, b| (&a.file, a.line).cmp(&(&b.file, b.line)));
    Ok(found)
}

fn scan_dir(
    dir: &Path,
    skip: Option<&Path>,
    root: &Path,
    out: &mut Vec<Violation>,
) -> io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if skip.is_some_and(|s| path == s) {
            continue;
        }
        if path.is_dir() {
            scan_dir(&path, skip, root, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            scan_file(&path, root, out)?;
        }
    }
    Ok(())
}

fn scan_file(path: &Path, root: &Path, out: &mut Vec<Violation>) -> io::Result<()> {
    let source = fs::read_to_string(path)?;
    let relative = path.strip_prefix(root).unwrap_or(path).to_path_buf();
    for (line, token) in scan_source(&source) {
        out.push(Violation {
            file: relative.clone(),
            line,
            token,
        });
    }
    Ok(())
}

/// Returns `(line, token)` for every forbidden mention in one Rust source text.
pub fn scan_source(source: &str) -> Vec<(usize, String)> {
    let code = blank_non_code(source);
    let mut hits = Vec::new();
    for token in FORBIDDEN {
        for at in token_positions(&code, token) {
            hits.push((line_of(&code, at), (*token).to_string()));
        }
    }
    for (at, name) in fs_import_names(&code) {
        hits.push((line_of(&code, at), format!("use std::fs::{{{name}}}")));
    }
    hits.sort();
    hits.dedup();
    hits
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn line_of(text: &str, byte_at: usize) -> usize {
    text[..byte_at].bytes().filter(|&b| b == b'\n').count() + 1
}

/// Byte offsets where `token` appears as a whole identifier/path (not inside a longer name).
fn token_positions(code: &str, token: &str) -> Vec<usize> {
    code.match_indices(token)
        .filter(|(at, _)| {
            let before = code[..*at].chars().next_back();
            let after = code[at + token.len()..].chars().next();
            !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
        })
        .map(|(at, _)| at)
        .collect()
}

/// Finds `fs::{a, b}` / `fs::*` imports that bring in a forbidden name unqualified.
fn fs_import_names(code: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (at, _) in code.match_indices("fs::") {
        let rest = &code[at + 4..];
        if rest.starts_with('*') {
            found.push((at, "*".to_string()));
        } else if let Some(body) = rest.strip_prefix('{') {
            let end = body.find('}').unwrap_or(body.len());
            for name in body[..end].split(|c: char| !is_ident(c) && c != '*') {
                if FS_IMPORT_NAMES.contains(&name) {
                    found.push((at, name.to_string()));
                }
            }
        }
    }
    found
}

/// Replaces comments and the insides of string/char literals with spaces (newlines are kept so
/// line numbers stay right). What remains is code only.
fn blank_non_code(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
        } else if let Some(hashes) = raw_string_start(&chars, i) {
            // r"..." / r#"..."# / br"...": skip to the matching closing quote + hashes.
            let open = chars[i..].iter().position(|&x| x == '"').unwrap_or(0);
            for _ in 0..=open {
                out.push(' ');
            }
            i += open + 1;
            while i < chars.len() {
                if chars[i] == '"' && (0..hashes).all(|k| chars.get(i + 1 + k) == Some(&'#')) {
                    for _ in 0..=hashes {
                        out.push(' ');
                    }
                    i += 1 + hashes;
                    break;
                }
                out.push(blank(chars[i]));
                i += 1;
            }
        } else if c == '"' {
            out.push(' ');
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(' ');
                    i += 1;
                }
                out.push(blank(chars[i]));
                i += 1;
            }
            out.push(' ');
            i += 1;
        } else if c == '\'' {
            // A char literal ('x', '\n', '"') is blanked; a lifetime ('a) is left alone.
            let is_escape = next == Some('\\');
            let is_plain = chars.get(i + 2) == Some(&'\'') && next.is_some_and(|n| n != '\\');
            if is_escape {
                let close = chars[i + 2..]
                    .iter()
                    .position(|&x| x == '\'')
                    .map_or(chars.len(), |p| i + 2 + p);
                for _ in i..=close.min(chars.len() - 1) {
                    out.push(' ');
                }
                i = close + 1;
            } else if is_plain {
                out.push_str("   ");
                i += 3;
            } else {
                out.push(c);
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// If a raw string literal starts at `i`, returns its number of `#`s.
fn raw_string_start(chars: &[char], i: usize) -> Option<usize> {
    if i > 0 && is_ident(chars[i - 1]) {
        return None;
    }
    let mut j = i;
    if chars.get(j) == Some(&'b') {
        j += 1;
    }
    if chars.get(j) != Some(&'r') {
        return None;
    }
    j += 1;
    let mut hashes = 0;
    while chars.get(j) == Some(&'#') {
        hashes += 1;
        j += 1;
    }
    (chars.get(j) == Some(&'"')).then_some(hashes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(src: &str) -> Vec<String> {
        scan_source(src).into_iter().map(|(_, t)| t).collect()
    }

    #[test]
    fn flags_qualified_and_imported_calls() {
        assert_eq!(
            tokens("fn f(p: &Path) { std::fs::remove_file(p).ok(); }"),
            ["remove_file"]
        );
        assert_eq!(
            tokens("use std::fs;\nfn f(p: &Path) { fs::remove_dir_all(p).ok(); }"),
            ["remove_dir_all"]
        );
        assert_eq!(tokens("use std::fs::remove_file;"), ["remove_file"]);
        assert_eq!(
            tokens("use std::fs::{self, rename};"),
            ["use std::fs::{rename}"]
        );
        assert_eq!(tokens("use std::fs::*;"), ["use std::fs::{*}"]);
        assert_eq!(tokens("let c = Command::new(\"x\");"), ["Command::new"]);
        assert_eq!(tokens("unsafe { DeleteFileW(p) };"), ["DeleteFileW"]);
    }

    #[test]
    fn flags_multiline_brace_import() {
        let src = "use std::fs::{\n    read_to_string,\n    write,\n};\n";
        assert_eq!(scan_source(src), [(1, "use std::fs::{write}".to_string())]);
    }

    #[test]
    fn reports_the_right_line() {
        let src = "// header\nfn a() {}\n\nfn b() { std::fs::remove_file(p).ok(); }\n";
        assert_eq!(scan_source(src), [(4, "remove_file".to_string())]);
    }

    #[test]
    fn ignores_comments_strings_and_longer_names() {
        let src = concat!(
            "// std::fs::remove_file(p)\n",
            "/// docs mention DeleteFileW\n",
            "/* block fs::write(a, b) /* nested remove_dir */ still comment */\n",
            "const MSG: &str = \"call fs::remove_file(path)\";\n",
            "const RAW: &str = r#\"Command::new(\"x\") and \"quotes\"\"#;\n",
            "const C: char = '\"';\n",
            "fn my_remove_file() {}\n",
            "fn remove_file_count() {}\n",
            "fn f<'a>(x: &'a str) -> &'a str { x }\n",
        );
        assert_eq!(scan_source(src), Vec::<(usize, String)>::new());
    }

    #[test]
    fn code_after_a_string_with_comment_markers_is_still_scanned() {
        let src = "let u = \"http://x\"; std::fs::remove_file(p).ok();";
        assert_eq!(tokens(src), ["remove_file"]);
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn planted_remove_file_in_lw_scan_is_caught() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "crates/lw-scan/src/lib.rs",
            "pub fn oops(p: &std::path::Path) { std::fs::remove_file(p).ok(); }\n",
        );
        let found = scan_workspace(tmp.path()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].token, "remove_file");
        assert!(found[0].file.ends_with("lib.rs"));
        assert_eq!(found[0].line, 1);
    }

    #[test]
    fn naming_the_mutators_outside_lw_exec_is_flagged() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "crates/lw-scan/src/lib.rs",
            "use lw_win::mutate::delete_by_handle;\n",
        );
        let found = scan_workspace(tmp.path()).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].token, "lw_win::mutate");
    }

    #[test]
    fn only_lw_exec_lw_testkit_and_lw_win_mutate_are_exempt() {
        let tmp = tempfile::tempdir().unwrap();
        let bad = "fn f() { std::fs::remove_file(p).ok(); }\n";
        write(tmp.path(), "crates/lw-exec/src/lib.rs", bad);
        write(tmp.path(), "crates/lw-testkit/src/lib.rs", bad);
        write(tmp.path(), "crates/lw-win/src/mutate/delete.rs", bad);
        assert_eq!(scan_workspace(tmp.path()).unwrap(), []);

        write(tmp.path(), "crates/lw-win/src/paths.rs", bad);
        write(tmp.path(), "crates/lw-engine/build.rs", bad);
        let found = scan_workspace(tmp.path()).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn the_real_workspace_is_clean() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert_eq!(scan_workspace(root).unwrap(), []);
    }
}
