use super::*;
use lw_safety::canonicalize;
use lw_testkit::{TestRoot, Traps};

fn root_of(root: &TestRoot) -> SearchRoot {
    SearchRoot {
        path: canonicalize(root.path().to_str().unwrap()).unwrap(),
        dot_folders_only: false,
    }
}

fn nothing_known(_: &CanonicalPath) -> bool {
    false
}

fn run(root: &TestRoot) -> Discovery {
    discover(&Search {
        roots: vec![root_of(root)],
        known: &nothing_known,
        excluded: &|_| false,
        contains_known: &|_| false,
        min_bytes: 0,
    })
}

fn paths(found: &Discovery) -> Vec<String> {
    let mut paths: Vec<String> = found
        .candidates
        .iter()
        .map(|c| c.path.to_string().to_lowercase())
        .collect();
    paths.sort();
    paths
}

fn ends(found: &Discovery, suffix: &str) -> bool {
    paths(found)
        .iter()
        .any(|p| p.ends_with(&suffix.to_lowercase()))
}

#[test]
fn cache_like_names_are_recognised_and_everything_else_is_not() {
    for yes in [
        "Cache",
        "cache",
        "Code Cache",
        "GPUCache",
        "ShaderCache",
        "D3DSCache",
        "DawnCache",
        "cache2",
        "npm-cache",
        "component_crx_cache",
        "Caches",
        "Tmp",
        "temp",
    ] {
        assert!(looks_like_a_cache(yes), "{yes}");
    }
    for no in [
        "Local Storage",
        "Documents",
        "logs",
        "cachet",
        "Bookmarks",
        "Profiles",
        "",
        "Cach",
    ] {
        assert!(!looks_like_a_cache(no), "{no:?}");
    }
}

#[test]
fn names_that_suggest_secrets_or_accounts_are_never_candidates() {
    for no in [
        "TokenCache",
        "AuthCache",
        "CredentialCache",
        "SessionCache",
        "CookieCache",
        "WalletCache",
        "PasswordCache",
        "VaultCache",
        "KeyCache",
        "login_cache",
    ] {
        assert!(!looks_like_a_cache(no), "{no}");
    }
}

#[test]
fn a_cache_folder_inside_an_app_folder_is_found_with_its_size_and_app() {
    let root = TestRoot::new().unwrap();
    root.write("SomeApp/Cache/a.bin", &[1u8; 5000]).unwrap();
    root.write("SomeApp/Cache/sub/b.bin", &[2u8; 10]).unwrap();
    root.write("SomeApp/settings.json", b"{}").unwrap();
    let found = run(&root);
    assert_eq!(found.candidates.len(), 1);
    let candidate = &found.candidates[0];
    assert_eq!(candidate.app, "SomeApp");
    assert!(candidate.path.to_string().ends_with("SomeApp\\Cache"));
    assert_eq!(candidate.files.len(), 2);
    assert!(candidate.bytes >= 5010);
    assert!(candidate.newest > 0);
}

#[test]
fn only_files_are_offered_never_folders() {
    let root = TestRoot::new().unwrap();
    root.write("App/Cache/deep/er/x.bin", b"x").unwrap();
    let found = run(&root);
    assert!(found.candidates[0].files.iter().all(|f| !f.identity.is_dir));
}

#[test]
fn a_cache_inside_a_cache_is_one_candidate_not_two() {
    let root = TestRoot::new().unwrap();
    root.write("App/Cache/inner/Cache/x.bin", b"x").unwrap();
    let found = run(&root);
    assert_eq!(found.candidates.len(), 1);
    assert_eq!(found.candidates[0].files.len(), 1);
}

#[test]
fn non_cache_folders_and_loose_files_are_ignored() {
    let root = TestRoot::new().unwrap();
    root.write("App/Documents/x.txt", b"x").unwrap();
    root.write("App/Local Storage/leveldb/y.ldb", b"y").unwrap();
    root.write("App/Cache", b"a file called Cache, not a folder")
        .unwrap();
    assert_eq!(run(&root).candidates, Vec::<Candidate>::new());
}

#[test]
fn candidates_deeper_than_four_levels_below_the_app_folder_are_not_looked_for() {
    let root = TestRoot::new().unwrap();
    root.write("App/a/b/c/Cache/x.bin", b"x").unwrap();
    root.write("App/a/b/c/d/Cache/y.bin", b"y").unwrap();
    let found = run(&root);
    assert!(ends(&found, "App\\a\\b\\c\\Cache"));
    assert!(!ends(&found, "d\\Cache"));
}

#[test]
fn whole_areas_that_belong_to_windows_are_never_searched() {
    let root = TestRoot::new().unwrap();
    root.write("Packages/Vendor.App/LocalCache/x.bin", b"x")
        .unwrap();
    root.write("Microsoft/Windows/WebCache/x.bin", b"x")
        .unwrap();
    root.write("Programs/Tool/Cache/x.bin", b"x").unwrap();
    root.write("LeanWin/Cache/x.bin", b"x").unwrap();
    root.write("Temp/Cache/x.bin", b"x").unwrap();
    root.write("Microsoft/FontCache/x.bin", b"x").unwrap();
    root.write("Microsoft/SomethingElse/Cache/x.bin", b"x")
        .unwrap();
    let found = run(&root);
    assert_eq!(paths(&found).len(), 1, "{:?}", paths(&found));
    assert!(ends(&found, "Microsoft\\SomethingElse\\Cache"));
}

#[test]
fn folders_the_catalog_already_covers_are_skipped_without_looking_inside() {
    let root = TestRoot::new().unwrap();
    root.write("Covered/Cache/x.bin", b"x").unwrap();
    root.write("Free/Cache/x.bin", b"x").unwrap();
    let covered = canonicalize(root.join("Covered").unwrap().to_str().unwrap()).unwrap();
    let found = discover(&Search {
        roots: vec![root_of(&root)],
        known: &|path| path.starts_with(&covered),
        excluded: &|_| false,
        contains_known: &|_| false,
        min_bytes: 0,
    });
    assert_eq!(paths(&found).len(), 1);
    assert!(ends(&found, "Free\\Cache"));
}

#[test]
fn protected_places_are_left_out() {
    let root = TestRoot::new().unwrap();
    root.write("Secret/Cache/x.bin", b"x").unwrap();
    root.write("Open/Cache/x.bin", b"x").unwrap();
    let found = discover(&Search {
        roots: vec![root_of(&root)],
        known: &nothing_known,
        excluded: &|path| path.to_string().contains("Secret"),
        contains_known: &|_| false,
        min_bytes: 0,
    });
    assert_eq!(paths(&found).len(), 1);
    assert!(ends(&found, "Open\\Cache"));
}

#[test]
fn small_candidates_are_left_out_by_the_size_limit() {
    let root = TestRoot::new().unwrap();
    root.write("Small/Cache/x.bin", b"x").unwrap();
    root.write("Big/Cache/x.bin", &vec![0u8; 3 * 1024 * 1024])
        .unwrap();
    let found = discover(&Search {
        roots: vec![root_of(&root)],
        known: &nothing_known,
        excluded: &|_| false,
        contains_known: &|_| false,
        min_bytes: 1024 * 1024,
    });
    assert_eq!(paths(&found).len(), 1);
    assert!(ends(&found, "Big\\Cache"));
}

#[test]
fn empty_cache_folders_are_not_worth_listing() {
    let root = TestRoot::new().unwrap();
    root.mkdir("App/Cache/empty").unwrap();
    assert_eq!(run(&root).candidates, Vec::<Candidate>::new());
}

#[test]
fn links_are_never_followed_and_a_link_named_cache_is_not_a_candidate() {
    let root = TestRoot::new().unwrap();
    let traps = Traps::new().unwrap();
    let (link, _target) = traps.plant(&root, "App/Cache").unwrap();
    root.write("Other/Cache/real.bin", b"x").unwrap();
    let found = run(&root);
    assert!(link.exists());
    assert_eq!(paths(&found).len(), 1, "{:?}", paths(&found));
    assert!(ends(&found, "Other\\Cache"));
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn a_link_inside_a_cache_is_skipped_and_its_target_is_not_listed() {
    let root = TestRoot::new().unwrap();
    let traps = Traps::new().unwrap();
    root.write("App/Cache/real.bin", b"x").unwrap();
    traps.plant(&root, "App/Cache/trap").unwrap();
    let found = run(&root);
    // The real file and the hard link's name (a plain file; removing it never touches the
    // sentinel). Nothing from behind the junction (`deep.bin`, `precious.txt`) is listed.
    let listed: Vec<String> = found.candidates[0]
        .files
        .iter()
        .map(|f| f.identity.path.to_string().to_lowercase())
        .collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(
        listed
            .iter()
            .all(|p| !p.ends_with("deep.bin") && !p.ends_with("precious.txt"))
    );
    assert_eq!(traps.changes().unwrap(), Vec::<String>::new());
}

#[test]
fn in_a_profile_only_hidden_dot_folders_are_searched() {
    let root = TestRoot::new().unwrap();
    root.write(".gradle/caches/x.bin", b"x").unwrap();
    root.write("Documents/Cache/y.bin", b"y").unwrap();
    root.write("Downloads/Cache/z.bin", b"z").unwrap();
    let found = discover(&Search {
        roots: vec![SearchRoot {
            dot_folders_only: true,
            ..root_of(&root)
        }],
        known: &nothing_known,
        excluded: &|_| false,
        contains_known: &|_| false,
        min_bytes: 0,
    });
    assert_eq!(paths(&found).len(), 1);
    assert!(ends(&found, ".gradle\\caches"));
}

#[test]
fn the_result_is_sorted_biggest_first() {
    let root = TestRoot::new().unwrap();
    root.write("A/Cache/x.bin", &[0u8; 10]).unwrap();
    root.write("B/Cache/x.bin", &vec![0u8; 200_000]).unwrap();
    let found = run(&root);
    assert_eq!(found.candidates[0].app, "B");
}

#[test]
fn a_missing_search_root_is_counted_not_an_error() {
    let root = TestRoot::new().unwrap();
    let found = discover(&Search {
        roots: vec![SearchRoot {
            path: canonicalize(root.join("nope").unwrap().to_str().unwrap()).unwrap(),
            dot_folders_only: false,
        }],
        known: &nothing_known,
        excluded: &|_| false,
        contains_known: &|_| false,
        min_bytes: 0,
    });
    assert_eq!(found.candidates, Vec::<Candidate>::new());
    assert_eq!(found.unreadable, 1);
}
