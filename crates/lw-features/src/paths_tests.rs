use super::*;
use lw_catalog::Catalog;
use lw_testkit::{TestRoot, Traps, set_attrib};

/// A rule claiming `%LOCALAPPDATA%\Cache`, with the given extra TOML lines.
fn rule_with(extra: &str) -> Rule {
    let text = format!(
        r#"
[[rule]]
id = "test.cache"
name = "Test cache"
group = "Tests"
tier = "safe"
default_mode = "ask"
max_mode = "auto"
kind = "paths"
roots = ['%LOCALAPPDATA%\Cache']
{extra}
evidence = "test"
verified = true
[rule.explain]
what = "Test data."
effect = "None."
returns = "Never."
"#
    );
    let catalog = Catalog::parse(&[("test.toml", &text)]).unwrap();
    catalog.rules()[0].clone()
}

fn setup() -> (TestRoot, Tokens) {
    let root = TestRoot::new().unwrap();
    let tokens = Tokens::new().with("LOCALAPPDATA", root.path().to_str().unwrap());
    (root, tokens)
}

fn names(finding: &Finding) -> Vec<String> {
    let mut names: Vec<String> = finding
        .items
        .iter()
        .map(|i| {
            i.identity
                .path
                .components()
                .last()
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    names.sort();
    names
}

fn run(rule: &Rule, tokens: &Tokens, now: i64) -> Finding {
    scan(rule, &Claim::of(rule, tokens).unwrap(), now)
}

#[test]
fn a_catch_all_rule_lists_everything_inside_and_never_the_root() {
    let (root, tokens) = setup();
    root.write("Cache/a.tmp", b"aaaa").unwrap();
    root.write("Cache/sub/b.bin", b"bb").unwrap();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    assert_eq!(names(&finding), ["a.tmp", "b.bin", "sub"]);
    assert_eq!(finding.rule.as_str(), "test.cache");
    let files: u64 = finding
        .items
        .iter()
        .filter(|i| !i.identity.is_dir)
        .map(|i| i.allocated)
        .sum();
    assert_eq!(finding.total, ByteSize(files));
    assert!(files > 0);
}

#[test]
fn folders_come_after_their_contents() {
    let (root, tokens) = setup();
    root.write("Cache/sub/deep/c.bin", b"c").unwrap();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    let depths: Vec<usize> = finding
        .items
        .iter()
        .map(|i| i.identity.path.depth())
        .collect();
    assert!(depths.windows(2).all(|w| w[0] >= w[1]), "{depths:?}");
    assert_eq!(finding.items.last().map(|i| i.identity.is_dir), Some(true));
}

#[test]
fn s1_include_and_exclude_limit_what_is_listed() {
    let (root, tokens) = setup();
    root.write("Cache/a.tmp", b"a").unwrap();
    root.write("Cache/b.db", b"b").unwrap();
    root.write("Cache/keep/c.tmp", b"c").unwrap();
    let only_tmp = rule_with("include = [\"**/*.tmp\"]\nexclude = [\"keep\"]");
    let finding = run(&only_tmp, &tokens, now_filetime());
    assert_eq!(names(&finding), ["a.tmp"]);
}

#[test]
fn a_missing_root_is_counted_not_an_error() {
    let (_root, tokens) = setup();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    assert_eq!(finding.items, Vec::<Item>::new());
    assert_eq!(finding.skips.roots_missing, 1);
    assert_eq!(finding.total, ByteSize(0));
}

#[test]
fn files_newer_than_the_minimum_age_are_left_out_and_counted() {
    let (root, tokens) = setup();
    root.write("Cache/new.tmp", b"n").unwrap();
    let rule = rule_with("min_age_hours = 24");
    let now = now_filetime();
    let finding = run(&rule, &tokens, now);
    assert_eq!(finding.items, Vec::<Item>::new());
    assert_eq!(finding.skips.too_new, 1);
    // Two days later the same file is old enough.
    let later = now + 48 * TICKS_PER_HOUR;
    assert_eq!(names(&run(&rule, &tokens, later)), ["new.tmp"]);
}

#[test]
fn s4_links_are_never_followed_or_listed() {
    let (root, tokens) = setup();
    root.write("Cache/real.tmp", b"r").unwrap();
    let traps = Traps::new().unwrap();
    traps.plant(&root, "Cache/trap").unwrap();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    assert_eq!(names(&finding), ["real.tmp", "trap.hard"]);
    assert_eq!(finding.skips.links, 1);
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn system_files_are_skipped_and_hidden_or_read_only_ones_are_not() {
    let (root, tokens) = setup();
    let hidden = root.write("Cache/hidden.tmp", b"h").unwrap();
    let readonly = root.write("Cache/ro.tmp", b"r").unwrap();
    let system = root.write("Cache/sys.tmp", b"s").unwrap();
    set_attrib("+h", &hidden).unwrap();
    set_attrib("+r", &readonly).unwrap();
    set_attrib("+s", &system).unwrap();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    assert_eq!(names(&finding), ["hidden.tmp", "ro.tmp"]);
    assert_eq!(finding.skips.system, 1);
}

#[test]
fn a_root_that_is_itself_a_link_is_not_walked() {
    let (root, tokens) = setup();
    let traps = Traps::new().unwrap();
    traps.plant(&root, "Cache").unwrap();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    assert_eq!(finding.items, Vec::<Item>::new());
    assert_eq!(finding.skips.links, 1);
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn a_root_that_is_a_file_is_unreadable_not_listed() {
    let (root, tokens) = setup();
    root.write("Cache", b"not a folder").unwrap();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    assert_eq!(finding.items, Vec::<Item>::new());
    assert_eq!(finding.skips.unreadable, 1);
}

#[test]
fn identities_match_what_is_on_disk() {
    let (root, tokens) = setup();
    let file = root.write("Cache/a.tmp", b"abc").unwrap();
    let finding = run(&rule_with(""), &tokens, now_filetime());
    let item = &finding.items[0];
    assert_eq!(item.identity.size, 3);
    assert!(!item.identity.is_dir);
    let facts = open_query(&file.to_string_lossy())
        .unwrap()
        .facts()
        .unwrap();
    assert!(item.identity.matches(&facts));
}

#[test]
fn a_rule_whose_token_has_no_folder_cannot_be_scanned() {
    let rule = rule_with("");
    let err = Claim::of(&rule, &Tokens::new()).unwrap_err();
    assert!(matches!(err, ScanError::Token(_)));
    assert_ne!(err.to_string(), "");
}

#[test]
fn errors_from_each_stage_convert_and_read_as_words() {
    let token: ScanError = TokenError::Unresolved("X".into()).into();
    let path: ScanError = CanonError::Unresolvable.into();
    let pattern: ScanError = Patterns::new(&["../x"]).unwrap_err().into();
    for e in [token, path, pattern] {
        assert_ne!(e.to_string(), "");
    }
}

#[test]
fn the_clock_is_after_2020() {
    // 2020-01-01 as FILETIME ticks.
    assert!(now_filetime() > 132_223_104_000_000_000);
}
