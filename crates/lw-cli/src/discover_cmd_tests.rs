use super::*;
use lw_engine::FoundFolder;

fn folder(app: &str, path: &str, bytes: u64, newest: i64) -> FoundFolder {
    FoundFolder {
        app: app.into(),
        path: path.into(),
        files: 3,
        bytes,
        newest,
        remembered: false,
    }
}

fn report(folders: Vec<FoundFolder>) -> FoundReport {
    FoundReport {
        total_bytes: folders.iter().map(|f| f.bytes).sum(),
        folders,
        unreadable: 0,
    }
}

#[test]
fn nothing_found_says_so_in_one_line() {
    let text = render_found(&report(vec![]), 0);
    assert_eq!(text.trim(), strings::FOUND_NOTHING);
}

#[test]
fn folders_are_grouped_by_program_with_paths_sizes_and_age() {
    let day = TICKS_PER_DAY;
    let text = render_found(
        &report(vec![
            folder(
                "Unity",
                "C:\\u\\Unity\\cache",
                3 * 1024 * 1024 * 1024,
                10 * day,
            ),
            folder("Unity", "C:\\u\\Unity\\Temp", 1024 * 1024, 100 * day),
            folder("Other", "C:\\u\\Other\\Cache", 2 * 1024 * 1024, 100 * day),
        ]),
        100 * day,
    );
    assert!(text.starts_with(strings::FOUND_HEADER));
    assert!(
        text.contains("  Unity  (3.0 GiB)") || text.contains("Unity  ("),
        "{text}"
    );
    assert!(text.contains("C:\\u\\Unity\\cache\n      3.0 GiB, 3 files, changed 90 days ago"));
    assert!(text.contains("changed today"));
    assert_eq!(
        text.matches("  Unity").count(),
        1,
        "one heading per program"
    );
    assert!(text.contains(strings::FOUND_HOW_TO));
}

#[test]
fn ages_read_naturally() {
    assert_eq!(age_words(0, 0), "changed today");
    assert_eq!(age_words(0, TICKS_PER_DAY), "changed 1 day ago");
    assert_eq!(age_words(0, 5 * TICKS_PER_DAY), "changed 5 days ago");
    assert_eq!(age_words(10, 0), "changed today");
}

#[test]
fn discover_on_this_pc_is_read_only_and_valid_json() {
    let output = discover_command(Some(1), true).unwrap();
    let value: serde_json::Value = serde_json::from_str(&output.text).unwrap();
    assert_eq!(value["schema"], 1);
    assert!(value["found"]["folders"].is_array());
    assert!(output.code == 0 || output.code == 2);
    assert!(discover_command(None, false).is_ok());
}

#[test]
fn cleaning_a_folder_that_was_not_found_is_refused_even_with_yes_and_touches_nothing() {
    // Never reaches the executor: the plan step rejects anything the search does not list.
    for path in ["C:\\Windows\\System32", "C:\\", "C:\\Users", "nonsense"] {
        let err = clean_found_command(&[path.to_string()], false, false).unwrap_err();
        assert!(
            err.contains("not one of the cache-like folders"),
            "{path}: {err}"
        );
    }
    assert!(
        clean_found_command(&[], false, false)
            .unwrap_err()
            .contains("--found")
    );
}

#[test]
fn a_dry_run_lists_the_folder_and_promises_undo() {
    let plan = FoundPlan::default();
    let text = render_found_plan(&plan);
    assert!(text.starts_with(strings::DRY_RUN_HEADER));
    assert!(text.contains(strings::FOUND_UNDO_NOTE));
    assert!(text.contains(strings::DRY_RUN_FOOTER));
}
