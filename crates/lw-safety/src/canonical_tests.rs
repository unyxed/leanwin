use super::*;

#[test]
fn s5_real_casing_and_long_names_come_from_the_disk() {
    let p = canonicalize("c:\\WINDOWS\\system32").unwrap();
    assert_eq!(p.to_string(), "C:\\Windows\\System32");
    let p = canonicalize("C:\\PROGRA~1").unwrap();
    assert_eq!(p.to_string(), "C:\\Program Files");
}

#[test]
fn s5_dot_dot_and_trailing_junk_are_cleaned() {
    let p = canonicalize("C:/Windows/./System32/../System32/").unwrap();
    assert_eq!(p.to_string(), "C:\\Windows\\System32");
}

#[test]
fn s5_the_volume_root_is_canonical() {
    let p = canonicalize("c:\\").unwrap();
    assert_eq!(p.to_string(), "C:\\");
    assert!(p.is_root());
    assert_eq!(p.parent(), None);
    assert_eq!(p.file_name(), None);
}

#[test]
fn s5_a_missing_tail_is_kept_after_the_existing_ancestor_is_resolved() {
    let p = canonicalize("c:\\windows\\nope-9f2a\\inner").unwrap();
    assert_eq!(p.to_string(), "C:\\Windows\\nope-9f2a\\inner");
}

#[test]
fn s5_a_missing_8_3_name_cannot_be_trusted() {
    assert_eq!(
        canonicalize("C:\\PROGRA~1\\NOSUCH~1"),
        Err(CanonError::Unresolvable)
    );
    assert_eq!(
        canonicalize("C:\\Windows\\NOSUCH~7"),
        Err(CanonError::Unresolvable)
    );
}

#[test]
fn s5_text_that_is_not_a_path_is_refused_with_the_lexical_reason() {
    assert_eq!(
        canonicalize("\\\\.\\C:\\Windows"),
        Err(CanonError::Path(PathError::DevicePath))
    );
    assert_eq!(
        canonicalize("C:\\a:b"),
        Err(CanonError::Path(PathError::IllegalCharacter))
    );
}

#[test]
fn comparison_ignores_case_and_prefix_tests_work_per_name() {
    let a = canonicalize("C:\\Windows").unwrap();
    let b = canonicalize("c:\\WINDOWS\\system32").unwrap();
    let c = canonicalize("C:\\WindowsX").unwrap();
    assert!(b.starts_with(&a));
    assert!(a.starts_with(&a));
    assert!(!a.starts_with(&b));
    // "Windows" must not be treated as a prefix of "WindowsX": compare whole names.
    assert!(!c.starts_with(&a));
    assert_eq!(a, canonicalize("c:\\windows").unwrap());
    assert_eq!(b.parent().unwrap(), canonicalize("C:\\Windows").unwrap());
    assert_eq!(b.file_name(), Some("System32"));
    assert_eq!(b.depth(), 2);
}

#[test]
fn paths_on_different_drives_are_never_prefixes() {
    let c = LexicalPath::parse("C:\\a").unwrap();
    let d = LexicalPath::parse("D:\\a").unwrap();
    let c = CanonicalPath::from_lexical(&c).unwrap();
    let d = CanonicalPath::from_lexical(&d).unwrap();
    assert!(!c.starts_with(&d));
    assert_ne!(c, d);
}

#[test]
fn equal_paths_hash_equally() {
    use std::collections::HashSet;
    let mut set = HashSet::new();
    set.insert(canonicalize("C:\\Windows").unwrap());
    assert!(set.contains(&canonicalize("c:\\WINDOWS").unwrap()));
}

#[test]
fn errors_read_as_plain_words() {
    assert!(CanonError::Unresolvable.to_string().contains("short"));
    assert!(
        CanonError::Path(PathError::Empty)
            .to_string()
            .contains("empty")
    );
    let os = CanonError::Os(WinError {
        api: "X",
        hresult: 0,
    });
    assert!(os.to_string().contains("Windows could not"));
}
