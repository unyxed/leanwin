use super::*;
use crate::path::LexicalPath;

fn p(text: &str) -> CanonicalPath {
    CanonicalPath::from_lexical(&LexicalPath::parse(text).unwrap()).unwrap()
}

fn pats(list: &[&str]) -> Patterns {
    Patterns::new(list).unwrap()
}

const ROOT: &str = "D:\\Users\\testuser\\AppData\\Local\\Cache";

fn claims_with(include: &[&str], exclude: &[&str], path: &str) -> bool {
    claims(&[p(ROOT)], &pats(include), &pats(exclude), &p(path))
}

fn under(rel: &str) -> String {
    format!("{ROOT}\\{rel}")
}

#[test]
fn s1_everything_below_a_root_is_claimed_by_a_catch_all_pattern() {
    assert!(claims_with(&["**/*"], &[], &under("a")));
    assert!(claims_with(&["**/*"], &[], &under("a\\b\\c.bin")));
}

#[test]
fn s1_the_root_itself_is_never_claimed() {
    assert!(!claims_with(&["**/*"], &[], ROOT));
    assert!(!claims_with(&["**"], &[], ROOT));
}

#[test]
fn s1_neighbors_and_parents_of_a_root_are_not_claimed() {
    assert!(!claims_with(
        &["**/*"],
        &[],
        "D:\\Users\\testuser\\AppData\\Local\\Cache2\\x"
    ));
    assert!(!claims_with(
        &["**/*"],
        &[],
        "D:\\Users\\testuser\\AppData\\Local"
    ));
    assert!(!claims_with(
        &["**/*"],
        &[],
        "E:\\Users\\testuser\\AppData\\Local\\Cache\\x"
    ));
}

#[test]
fn s1_a_name_pattern_claims_only_matching_names_directly_below_the_root() {
    let inc = ["thumbcache_*.db"];
    assert!(claims_with(&inc, &[], &under("thumbcache_256.db")));
    assert!(!claims_with(&inc, &[], &under("iconcache_256.db")));
    assert!(!claims_with(&inc, &[], &under("sub\\thumbcache_256.db")));
    assert!(!claims_with(&inc, &[], &under("thumbcache_256.db.bak")));
}

#[test]
fn s1_a_recursive_extension_pattern_reaches_every_depth() {
    let inc = ["**/*.tmp"];
    assert!(claims_with(&inc, &[], &under("a.tmp")));
    assert!(claims_with(&inc, &[], &under("a\\b\\c.tmp")));
    assert!(!claims_with(&inc, &[], &under("a\\b\\c.txt")));
}

#[test]
fn matching_ignores_case_like_ntfs() {
    assert!(claims_with(&["**/*.TMP"], &[], &under("Report.tmp")));
    assert!(claims_with(&["Cache/**"], &[], &under("cache\\x")));
}

#[test]
fn exclude_wins_over_include() {
    assert!(!claims_with(&["**/*"], &["keep.bin"], &under("keep.bin")));
    assert!(claims_with(&["**/*"], &["keep.bin"], &under("other.bin")));
}

#[test]
fn excluding_a_folder_protects_everything_inside_it() {
    let exc = ["keep"];
    assert!(!claims_with(&["**/*"], &exc, &under("keep")));
    assert!(!claims_with(&["**/*"], &exc, &under("keep\\deep\\file")));
    assert!(claims_with(&["**/*"], &exc, &under("keeper\\file")));
    assert!(claims_with(&["**/*"], &exc, &under("sub\\keep")));
}

#[test]
fn no_include_patterns_claim_nothing() {
    assert!(!claims_with(&[], &[], &under("a")));
}

#[test]
fn a_path_is_claimed_if_any_root_claims_it() {
    let roots = [p("D:\\One"), p("D:\\Two")];
    let inc = pats(&["**/*"]);
    let exc = pats(&["skip"]);
    assert!(claims(&roots, &inc, &exc, &p("D:\\Two\\x")));
    assert!(!claims(&roots, &inc, &exc, &p("D:\\Three\\x")));
    assert!(!claims(&roots, &inc, &exc, &p("D:\\One\\skip")));
}

#[test]
fn overlapping_roots_use_the_root_that_claims() {
    let roots = [p("D:\\Cache"), p("D:\\Cache\\Inner")];
    let inc = pats(&["*.tmp"]);
    let exc = pats(&[]);
    // Direct child of the inner root, so the inner root claims it even though the outer
    // root sees it two levels down.
    assert!(claims(&roots, &inc, &exc, &p("D:\\Cache\\Inner\\a.tmp")));
    assert!(!claims(
        &roots,
        &inc,
        &exc,
        &p("D:\\Cache\\Inner\\sub\\a.tmp")
    ));
}

#[test]
fn s5_unsafe_pattern_shapes_are_refused() {
    for bad in [
        "", " ", "..", "../x", "a/../b", "/abs", "C:/x", "a\\b", "x:stream", "%TEMP%/x",
    ] {
        assert!(
            matches!(Patterns::new(&[bad]), Err(PatternError::Unsafe { .. })),
            "`{bad}` should be refused"
        );
    }
}

#[test]
fn a_pattern_that_does_not_compile_is_an_error() {
    assert!(matches!(
        Patterns::new(&["[abc"]),
        Err(PatternError::Invalid { .. })
    ));
}

#[test]
fn pattern_problem_explains_each_shape() {
    assert_eq!(pattern_problem("**/*"), None);
    assert_eq!(pattern_problem("thumbcache_*.db"), None);
    for bad in ["", "a\\b", "c:x", "%X%", "/x", "a/../b"] {
        assert!(pattern_problem(bad).is_some(), "{bad}");
    }
}

#[test]
fn errors_read_as_plain_words() {
    let unsafe_ = Patterns::new(&["../x"]).unwrap_err();
    assert!(unsafe_.to_string().contains("../x"));
    let invalid = Patterns::new(&["[abc"]).unwrap_err();
    assert!(invalid.to_string().contains("[abc"));
}
