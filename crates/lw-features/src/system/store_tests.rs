use super::*;

const FIXTURE: &str = include_str!("../../../../tests/fixtures/tools/dism-analyze-store.en.txt");

const GIB: u64 = 1024 * 1024 * 1024;

fn report_text(actual: &str, shared: &str, backups: &str, cache: &str) -> String {
    format!(
        "Component Store (WinSxS) information:\n\nWindows Explorer Reported Size of Component Store : 22.69 GB\n\nActual Size of Component Store : {actual}\n\n    Shared with Windows : {shared}\n    Backups and Disabled Features : {backups}\n    Cache and Temporary Data :  {cache}\n\nDate of Last Cleanup : 2026-10-31 12:54:13\n\nNumber of Reclaimable Packages : 3\nComponent Store Cleanup Recommended : Yes\n\nThe operation completed successfully.\n"
    )
}

fn close(a: u64, gib: f64) -> bool {
    #[allow(clippy::cast_precision_loss)]
    let got = a as f64 / GIB as f64;
    (got - gib).abs() < 0.005
}

#[test]
fn recorded_output_is_read_in_full() {
    let r = parse_store_report(FIXTURE).unwrap();
    assert!(close(r.explorer_reported, 22.69));
    assert!(close(r.actual, 21.32));
    assert!(close(r.shared, 8.78));
    assert!(close(r.backups, 12.54));
    assert_eq!(r.cache, 0);
    assert_eq!(r.last_cleanup.as_deref(), Some("2026-10-31 12:54:13"));
    assert_eq!(r.reclaimable_packages, 3);
    assert!(r.cleanup_recommended);
}

#[test]
fn recommended_no_is_read() {
    let text = FIXTURE.replace("Recommended : Yes", "Recommended : No");
    assert!(!parse_store_report(&text).unwrap().cleanup_recommended);
}

#[test]
fn units_are_understood() {
    let text = report_text("1.50 GB", "512.00 MB", "512.00 MB", "512.00 MB");
    let r = parse_store_report(&text).unwrap();
    assert_eq!(r.actual, GIB + GIB / 2);
    assert_eq!(r.shared, 512 * 1024 * 1024);
    let text = report_text("3 KB", "1 KB", "1 KB", "1 KB");
    assert_eq!(parse_store_report(&text).unwrap().actual, 3 * 1024);
    let text = report_text("12 bytes", "4 bytes", "4 bytes", "4 bytes");
    assert_eq!(parse_store_report(&text).unwrap().actual, 12);
}

#[test]
fn parts_that_do_not_add_up_to_the_total_are_rejected() {
    let text = report_text("21.32 GB", "8.78 GB", "5.00 GB", "0 bytes");
    assert_eq!(
        parse_store_report(&text),
        Err(StoreReportError::PartsDoNotAddUp)
    );
}

#[test]
fn rounding_in_the_last_digit_is_tolerated() {
    let text = report_text("21.33 GB", "8.78 GB", "12.54 GB", "0 bytes");
    assert!(parse_store_report(&text).is_ok());
}

#[test]
fn a_missing_line_is_rejected() {
    for label in [
        "Actual Size of Component Store",
        "Shared with Windows",
        "Backups and Disabled Features",
        "Cache and Temporary Data",
        "Number of Reclaimable Packages",
        "Component Store Cleanup Recommended",
        "Windows Explorer Reported Size of Component Store",
    ] {
        let text: String = FIXTURE
            .lines()
            .filter(|l| !l.contains(label))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            parse_store_report(&text).is_err(),
            "accepted without {label}"
        );
    }
}

#[test]
fn another_language_is_rejected_not_guessed() {
    let text = FIXTURE
        .replace("Actual Size of Component Store", "Tatsächliche Größe")
        .replace("Shared with Windows", "Mit Windows geteilt");
    assert_eq!(
        parse_store_report(&text),
        Err(StoreReportError::NotRecognised)
    );
}

#[test]
fn bad_numbers_are_rejected() {
    for bad in [
        "abc GB",
        "-1 GB",
        "1.2.3 GB",
        "1 PB",
        "NaN GB",
        "1,5 GB",
        " GB",
        "99999999999999999999 GB",
    ] {
        let text = report_text(bad, "1 GB", "1 GB", "0 bytes");
        assert!(parse_store_report(&text).is_err(), "accepted {bad}");
    }
}

#[test]
fn recommended_must_be_yes_or_no() {
    let text = FIXTURE.replace("Recommended : Yes", "Recommended : Maybe");
    assert!(parse_store_report(&text).is_err());
}

#[test]
fn a_failed_run_is_rejected() {
    for text in [
        "",
        "Error: 740\n\nElevated permissions are required to run DISM.\n",
        "Error: 50\n\nThe request is not supported.\n",
        "\u{0}\u{1}",
    ] {
        assert!(parse_store_report(text).is_err(), "accepted {text:?}");
    }
}

#[test]
fn windows_line_endings_are_fine() {
    let text = FIXTURE.replace('\n', "\r\n");
    assert!(parse_store_report(&text).is_ok());
}

#[test]
fn an_error_line_anywhere_rejects_the_output() {
    let text = format!("{FIXTURE}\nError: 87\n");
    assert!(parse_store_report(&text).is_err());
}

// ---- a second real sample: Windows Sandbox's own component store ----

const SANDBOX: &str =
    include_str!("../../../../tests/fixtures/tools/dism-analyze-store-sandbox.en.txt");

#[test]
fn the_sandbox_report_with_an_empty_last_cleanup_date_is_read() {
    let r = parse_store_report(SANDBOX).unwrap();
    assert!(close(r.explorer_reported, 8.14));
    assert!(close(r.actual, 8.14));
    assert_eq!(r.shared, 0);
    assert!(close(r.backups, 7.60));
    assert!(close(r.cache, 536.59 / 1024.0));
    assert_eq!(
        r.last_cleanup, None,
        "a blank date is no date, not an error"
    );
    assert_eq!(r.reclaimable_packages, 0);
    assert!(r.cleanup_recommended);
}

#[test]
fn a_report_in_german_is_not_read_and_nothing_is_offered() {
    // Synthetic sample written by hand. The runner asks for English, but Windows may still print
    // some text translated; anything that is not the expected English report means "do nothing".
    let german = include_str!("../../../../tests/fixtures/tools/dism-analyze-store.de.txt");
    assert_eq!(
        parse_store_report(german),
        Err(StoreReportError::NotRecognised)
    );
}
