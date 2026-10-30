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

/// Found by the property tests: `C:\A~0\..` is the volume root, so nothing in it needs the disk
/// to expand a short name, and parsing it again must say the same.
#[test]
fn s5_a_short_name_cancelled_by_dot_dot_does_not_count() {
    let root = LexicalPath::parse("C:\\A~0\\..").unwrap();
    assert_eq!(root.components(), &[] as &[String]);
    assert!(!root.needs_resolution());
    assert_eq!(LexicalPath::parse(&root.to_string()), Ok(root));

    // The other direction: a short name that survives still counts, wherever it is.
    assert!(
        LexicalPath::parse("C:\\x\\..\\PROGRA~1")
            .unwrap()
            .needs_resolution()
    );
    assert!(
        LexicalPath::parse("C:\\PROGRA~1\\x")
            .unwrap()
            .needs_resolution()
    );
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

#[test]
fn every_path_error_has_a_message() {
    let all = [
        PathError::Empty,
        PathError::ControlCharacter,
        PathError::TooLong,
        PathError::DevicePath,
        PathError::NetworkPath,
        PathError::NotAbsolute,
        PathError::DriveRelative,
        PathError::BadDrive,
        PathError::EscapesRoot,
        PathError::IllegalCharacter,
        PathError::ReservedName,
        PathError::BadComponent,
    ];
    let messages: std::collections::BTreeSet<String> =
        all.iter().map(ToString::to_string).collect();
    assert_eq!(messages.len(), all.len(), "two errors share a message");
    assert!(messages.iter().all(|m| m.starts_with("the ")
        || m.starts_with("device")
        || m.starts_with("network")
        || m.starts_with("a ")));
}
