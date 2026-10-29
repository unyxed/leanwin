//! Lexical path parsing: the first half of canonicalization (invariant S5).
//!
//! Why it exists: every decision the Guard makes starts from a path in exactly one shape.
//! This stage is pure (no disk access), so every rule can be tested with a plain string. It
//! accepts only `X:\...` paths (optionally with the `\\?\` prefix), turns `/` into `\`, removes
//! `.` and `..`, strips trailing dots and spaces from each component the way Win32 does, and
//! **rejects** everything else: device paths, UNC paths, alternate data streams, drive-relative
//! and relative paths, reserved device names, illegal characters, control characters, and
//! lookalike drive letters. The second half (expanding 8.3 names and reading the real final path
//! through an open handle) needs the disk and lives in the full canonicalizer.

use std::fmt;

/// Longest path Win32 handles, in UTF-16 code units. Longer input is refused.
const MAX_PATH_UNITS: usize = 32_767;
/// Longest single path component on NTFS, in UTF-16 code units.
const MAX_COMPONENT_UNITS: usize = 255;
/// Characters that can never appear in a file name. `:` is included so alternate data streams
/// (`file:stream`) are refused wherever they hide.
const ILLEGAL_IN_NAME: [char; 7] = ['<', '>', '"', '|', '?', '*', ':'];

/// Why a path string was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    /// The input was empty.
    Empty,
    /// The input contained a NUL, tab, newline or other control character.
    ControlCharacter,
    /// The input was longer than Windows allows.
    TooLong,
    /// A device path (`\\.\`, `\\?\GLOBALROOT`, `\??\`, volume GUID, ...).
    DevicePath,
    /// A network path (`\\server\share`). Not supported in v1.
    NetworkPath,
    /// A path that is relative or rooted without a drive letter.
    NotAbsolute,
    /// `C:` or `C:name`, which means "relative to the current directory of drive C".
    DriveRelative,
    /// The drive designator is not a plain ASCII letter (lookalike letters are refused).
    BadDrive,
    /// `..` tried to climb above the volume root.
    EscapesRoot,
    /// A component contains a character Windows forbids (including `:` for data streams).
    IllegalCharacter,
    /// A component is a reserved device name such as `CON` or `NUL.txt`.
    ReservedName,
    /// A component is empty after trailing dots and spaces were removed, or is too long.
    BadComponent,
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PathError::Empty => "the path is empty",
            PathError::ControlCharacter => "the path contains a control character",
            PathError::TooLong => "the path is longer than Windows allows",
            PathError::DevicePath => "device paths are not allowed",
            PathError::NetworkPath => "network paths are not supported",
            PathError::NotAbsolute => "the path is not a full path with a drive letter",
            PathError::DriveRelative => "the path is relative to a drive's current folder",
            PathError::BadDrive => "the drive designator is not a plain letter A to Z",
            PathError::EscapesRoot => "the path climbs above the drive root",
            PathError::IllegalCharacter => "a name contains a character Windows does not allow",
            PathError::ReservedName => "a name is a reserved Windows device name",
            PathError::BadComponent => "a name is empty or too long",
        })
    }
}

impl std::error::Error for PathError {}

/// A path that has been parsed and normalized as text only. Not yet checked against the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexicalPath {
    drive: char,
    components: Vec<String>,
    needs_resolution: bool,
}

impl LexicalPath {
    /// Parses and normalizes `input`, or says why it is refused.
    pub fn parse(input: &str) -> Result<LexicalPath, PathError> {
        if input.is_empty() {
            return Err(PathError::Empty);
        }
        if input.chars().any(|c| c < ' ' || c == '\u{7f}') {
            return Err(PathError::ControlCharacter);
        }
        if input.encode_utf16().count() > MAX_PATH_UNITS {
            return Err(PathError::TooLong);
        }

        let unified = input.replace('/', "\\");
        let rest = split_prefix(&unified)?;

        let mut chars = rest.chars();
        let drive = chars.next().ok_or(PathError::NotAbsolute)?;
        if chars.next() != Some(':') {
            return Err(PathError::NotAbsolute);
        }
        if !drive.is_ascii_alphabetic() {
            return Err(PathError::BadDrive);
        }
        let after_colon = chars.as_str();
        if !after_colon.is_empty() && !after_colon.starts_with('\\') {
            return Err(PathError::DriveRelative);
        }
        if after_colon.is_empty() {
            return Err(PathError::DriveRelative);
        }

        let mut components: Vec<String> = Vec::new();
        let mut needs_resolution = false;
        for raw in after_colon.split('\\') {
            if raw.is_empty() || raw == "." {
                continue;
            }
            if raw == ".." {
                if components.pop().is_none() {
                    return Err(PathError::EscapesRoot);
                }
                continue;
            }
            let name = raw.trim_end_matches(['.', ' ']);
            if name.is_empty() || name.encode_utf16().count() > MAX_COMPONENT_UNITS {
                return Err(PathError::BadComponent);
            }
            if name.contains(ILLEGAL_IN_NAME) {
                return Err(PathError::IllegalCharacter);
            }
            if is_reserved_name(name) {
                return Err(PathError::ReservedName);
            }
            needs_resolution |= looks_like_short_name(name);
            components.push(name.to_string());
        }

        Ok(LexicalPath {
            drive: drive.to_ascii_uppercase(),
            components,
            needs_resolution,
        })
    }

    /// The drive letter, upper case.
    #[must_use]
    pub fn drive(&self) -> char {
        self.drive
    }

    /// The path components below the drive root, in order, with the spelling the caller used.
    #[must_use]
    pub fn components(&self) -> &[String] {
        &self.components
    }

    /// True when some component looks like an 8.3 short name (`PROGRA~1`). Such a path cannot be
    /// trusted until the real disk has expanded it.
    #[must_use]
    pub fn needs_resolution(&self) -> bool {
        self.needs_resolution
    }
}

impl fmt::Display for LexicalPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:\\{}", self.drive, self.components.join("\\"))
    }
}

/// Removes a `\\?\` prefix, and refuses device, network and rooted-without-drive forms.
fn split_prefix(unified: &str) -> Result<&str, PathError> {
    if let Some(rest) = unified.strip_prefix("\\\\?\\") {
        // Anything after the verbatim prefix must itself start with `X:`. `UNC\`, `GLOBALROOT`,
        // `Volume{...}` and friends do not, so they are device paths.
        let mut chars = rest.chars();
        let looks_like_drive = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || !c.is_ascii())
            && chars.next() == Some(':');
        return if looks_like_drive {
            Ok(rest)
        } else {
            Err(PathError::DevicePath)
        };
    }
    if unified.starts_with("\\\\.\\") {
        return Err(PathError::DevicePath);
    }
    if unified.starts_with("\\\\") {
        return Err(PathError::NetworkPath);
    }
    if unified.starts_with('\\') {
        return Err(PathError::NotAbsolute);
    }
    Ok(unified)
}

/// `CON`, `PRN`, `AUX`, `NUL`, `COM0`-`COM9`, `LPT0`-`LPT9` (also with the superscript digits
/// `¹ ² ³`), `CONIN$`, `CONOUT$`, with or without an extension. Microsoft's list has changed
/// between Windows versions, so this errs on the side of refusing.
fn is_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    let upper = stem.to_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = upper.strip_prefix(prefix) {
            let mut it = rest.chars();
            if let (Some(c), None) = (it.next(), it.next())
                && (c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
            {
                return true;
            }
        }
    }
    false
}

/// True for names shaped like `NAME~1` or `NAME~12.EXT` (up to 6 characters before the tilde).
pub(crate) fn looks_like_short_name(name: &str) -> bool {
    let Some((base, after)) = name.split_once('~') else {
        return false;
    };
    if base.is_empty() || base.chars().count() > 6 || base.contains('.') {
        return false;
    }
    let digits = after.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    match after[digits..].strip_prefix('.') {
        None => after[digits..].is_empty(),
        Some(ext) => ext.chars().count() <= 3 && !ext.contains('.'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const CORPUS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/paths/adversarial.txt"
    );

    enum Expect {
        Reject,
        Canon(String),
    }

    fn corpus() -> Vec<(Expect, String)> {
        // `<SP>` stands for a space, so editors that trim trailing whitespace cannot change a case.
        let text = fs::read_to_string(CORPUS)
            .expect("corpus file must exist")
            .replace("<SP>", " ");
        let mut entries = Vec::new();
        for line in text.lines() {
            if line.trim_start().starts_with('#') || line.trim().is_empty() {
                continue;
            }
            if let Some(path) = line.strip_prefix("REJECT|") {
                entries.push((Expect::Reject, path.to_string()));
            } else if let Some(rest) = line.strip_prefix("CANON|") {
                let (expected, path) = rest.split_once('|').expect("CANON needs two fields");
                entries.push((Expect::Canon(expected.to_string()), path.to_string()));
            } else {
                panic!("unrecognized corpus line: {line:?}");
            }
        }
        entries
    }

    #[test]
    fn s5_the_corpus_has_at_least_200_entries() {
        assert!(corpus().len() >= 200, "only {} entries", corpus().len());
    }

    #[test]
    fn s5_every_corpus_entry_is_refused_or_normalized_as_expected() {
        let mut failures = Vec::new();
        for (expect, path) in corpus() {
            let got = LexicalPath::parse(&path);
            match (&expect, &got) {
                (Expect::Reject, Err(_)) => {}
                (Expect::Canon(want), Ok(p)) if p.to_string() == *want => {}
                _ => failures.push(format!(
                    "{path:?}: expected {} got {got:?}",
                    match &expect {
                        Expect::Reject => "REJECT".to_string(),
                        Expect::Canon(w) => format!("CANON {w}"),
                    }
                )),
            }
        }
        assert!(
            failures.is_empty(),
            "{} corpus failures:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    #[test]
    fn s5_rejects_empty_blank_and_control_characters() {
        assert_eq!(LexicalPath::parse(""), Err(PathError::Empty));
        assert_eq!(LexicalPath::parse(" "), Err(PathError::NotAbsolute));
        for bad in [
            "C:\\a\0b",
            "C:\\a\tb",
            "C:\\a\nb",
            "C:\\a\rb",
            "C:\\a\u{7f}b",
            "\0",
            "C:\\\u{1b}",
        ] {
            assert_eq!(
                LexicalPath::parse(bad),
                Err(PathError::ControlCharacter),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn s5_rejects_paths_longer_than_windows_allows() {
        let long = format!("C:\\{}", "a\\".repeat(20_000));
        assert_eq!(LexicalPath::parse(&long), Err(PathError::TooLong));
        let long_name = format!("C:\\{}", "a".repeat(256));
        assert_eq!(LexicalPath::parse(&long_name), Err(PathError::BadComponent));
        let max_name = format!("C:\\{}", "a".repeat(255));
        assert!(LexicalPath::parse(&max_name).is_ok());
    }

    #[test]
    fn s5_short_names_are_flagged_for_resolution() {
        for p in [
            "C:\\PROGRA~1",
            "C:\\PROGRA~1\\COMMON~1",
            "C:\\Users\\x\\FILE~1.TXT",
            "C:\\a~1",
            "C:\\PROGRA~10",
        ] {
            assert!(LexicalPath::parse(p).unwrap().needs_resolution(), "{p}");
        }
        for p in [
            "C:\\Windows",
            "C:\\a~b",
            "C:\\LONGNAME~1",
            "C:\\x~",
            "C:\\Users\\~1x",
            "C:\\a.b~1",
        ] {
            assert!(!LexicalPath::parse(p).unwrap().needs_resolution(), "{p}");
        }
    }

    #[test]
    fn s5_the_volume_root_is_a_valid_path_with_no_components() {
        let root = LexicalPath::parse("c:\\").unwrap();
        assert_eq!(root.drive(), 'C');
        assert_eq!(root.components(), &[] as &[String]);
        assert_eq!(root.to_string(), "C:\\");
    }

    #[test]
    fn s5_error_messages_are_plain_words() {
        assert!(PathError::DevicePath.to_string().contains("device"));
        assert!(PathError::EscapesRoot.to_string().contains("above"));
    }
}
