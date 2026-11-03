use super::*;

const HOST: &str = include_str!("../../../../tests/fixtures/tools/powercfg-a.en.txt");
const SANDBOX: &str = include_str!("../../../../tests/fixtures/tools/powercfg-a-sandbox.en.txt");

#[test]
fn the_real_report_from_a_pc_without_hibernation_reads_correctly() {
    let s = parse_sleep_states(HOST).unwrap();
    assert_eq!(s.available, ["Standby (S3)"]);
    assert!(!s.is_available("Hibernate"));
    assert!(s.mentions("Hibernate") && s.mentions("Fast Startup"));
    let hibernate = s
        .unavailable
        .iter()
        .find(|(n, _)| n == "Hibernate")
        .unwrap();
    assert_eq!(hibernate.1, ["Hibernation has not been enabled."]);
    let hybrid = s
        .unavailable
        .iter()
        .find(|(n, _)| n == "Hybrid Sleep")
        .unwrap();
    assert_eq!(hybrid.1.len(), 2, "several reasons for one state");
}

#[test]
fn the_real_report_from_the_sandbox_has_nothing_available() {
    let s = parse_sleep_states(SANDBOX).unwrap();
    assert_eq!(s.available.len(), 0);
    assert_eq!(s.unavailable.len(), 7);
    assert!(!s.is_available("Fast Startup"));
}

#[test]
fn windows_line_ends_and_a_byte_order_mark_do_not_matter() {
    let crlf = HOST.replace('\n', "\r\n");
    assert_eq!(parse_sleep_states(&crlf), parse_sleep_states(HOST));
    let bom = format!("\u{feff}{HOST}");
    assert_eq!(
        parse_sleep_states(&bom).unwrap().available,
        ["Standby (S3)"]
    );
}

#[test]
fn a_report_with_hibernate_listed_as_available_says_so() {
    let text = "The following sleep states are available on this system:\n    Standby (S3)\n    Hibernate\n    Fast Startup\n";
    let s = parse_sleep_states(text).unwrap();
    assert!(s.is_available("hibernate") && s.is_available("Fast Startup"));
    assert_eq!(s.unavailable.len(), 0);
}

#[test]
fn anything_else_is_not_recognised() {
    for bad in [
        "",
        "\n\n",
        "Invalid Parameters -- try \"/?\" for help",
        // Another language: refused, never guessed.
        "Die folgenden Standbymodi sind auf diesem System verfügbar:\n    Standby (S3)\n",
        // A state before any heading.
        "    Standby (S3)\n",
        // A reason for an available state, or before any state.
        "The following sleep states are available on this system:\n\tsomething\n",
        "The following sleep states are not available on this system:\n\tsomething\n",
        // A heading that is not about sleep states.
        "Something else entirely:\n    x\n",
    ] {
        assert_eq!(
            parse_sleep_states(bad),
            Err(SleepError::NotRecognised),
            "{bad:?}"
        );
    }
    assert_ne!(SleepError::NotRecognised.to_string(), "");
}
