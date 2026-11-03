use super::*;

const STORAGE: &str = include_str!("../../../../tests/fixtures/tools/vss-shadowstorage.en.txt");
const SHADOWS: &str = include_str!("../../../../tests/fixtures/tools/vss-shadows.en.txt");

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn gib(bytes: u64) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64 / GIB;
    value
}

fn storage_block(drive: &str, used: &str, allocated: &str, max: &str) -> String {
    format!(
        "Shadow Copy Storage association\n   For volume: ({drive}:)\\\\?\\Volume{{00000001-0000-0000-0000-000000000000}}\\\n   Shadow Copy Storage volume: ({drive}:)\\\\?\\Volume{{00000001-0000-0000-0000-000000000000}}\\\n   Used Shadow Copy Storage space: {used} (0%)\n   Allocated Shadow Copy Storage space: {allocated} (0%)\n   Maximum Shadow Copy Storage space: {max} (3%)\n\n"
    )
}

fn with_header(body: &str) -> String {
    format!(
        "vssadmin 1.1 - Volume Shadow Copy Service administrative command-line tool\n(C) Copyright 2001-2013 Microsoft Corp.\n\n{body}"
    )
}

fn copy_entry(n: u32) -> String {
    copy_entry_on('C', n)
}

const PROVIDER: &str = "Microsoft Software Shadow Copy provider 1.0";
const RESTORE_POINT_TYPE: &str = "ClientAccessibleWriters";

fn copy_entry_on(drive: char, n: u32) -> String {
    entry(drive, n, PROVIDER, RESTORE_POINT_TYPE)
}

/// One copy, laid out like the recorded listing.
fn entry(drive: char, n: u32, provider: &str, ty: &str) -> String {
    format!(
        "      Shadow Copy ID: {{00000{n:03}-0000-0000-0000-000000000000}}\n         Original Volume: ({drive}:)\\\\?\\Volume{{00000001-0000-0000-0000-000000000000}}\\\n         Shadow Copy Volume: \\\\?\\GLOBALROOT\\Device\\HarddiskVolumeShadowCopy{n}\n         Originating Machine: ???\n         Service Machine: ???\n         Provider: '{provider}'\n         Type: {ty}\n         Attributes: Persistent, Client-accessible\n"
    )
}

#[test]
fn the_total_counts_every_drive() {
    let text = with_header(&format!(
        "{}{}{}",
        copy_entry_on('C', 1),
        copy_entry_on('C', 2),
        copy_entry_on('D', 3)
    ));
    assert_eq!(count_shadow_copies(&text).unwrap().total(), 3);
    assert_eq!(count_shadow_copies(&with_header("")).unwrap().total(), 0);
}

#[test]
fn only_ordinary_restore_points_count_toward_deleting_the_oldest() {
    let text = with_header(&format!(
        "{}{}{}",
        entry('C', 1, PROVIDER, RESTORE_POINT_TYPE),
        entry('C', 2, PROVIDER, RESTORE_POINT_TYPE),
        entry('C', 3, "Some Backup Vendor provider", RESTORE_POINT_TYPE)
    ));
    let counts = count_shadow_copies(&text).unwrap();
    assert_eq!(counts.get('C'), 3);
    assert_eq!(counts.restore_points('C'), 2);
    // A copy we cannot vouch for is on the drive, so the drive is not offered at all.
    assert!(!counts.may_delete_oldest('C'));
}

#[test]
fn a_copy_of_another_type_makes_the_drive_ineligible() {
    for ty in [
        "Backup",
        "DataVolumeRollback",
        "clientaccessible",
        "",
        "Zugriff",
    ] {
        let text = with_header(&format!(
            "{}{}{}",
            entry('C', 1, PROVIDER, RESTORE_POINT_TYPE),
            entry('C', 2, PROVIDER, RESTORE_POINT_TYPE),
            entry('C', 3, PROVIDER, ty)
        ));
        let counts = count_shadow_copies(&text).unwrap();
        assert!(!counts.may_delete_oldest('C'), "type {ty:?}");
    }
}

#[test]
fn another_drives_odd_copy_does_not_block_this_drive() {
    let text = with_header(&format!(
        "{}{}{}",
        entry('C', 1, PROVIDER, RESTORE_POINT_TYPE),
        entry('C', 2, PROVIDER, RESTORE_POINT_TYPE),
        entry('D', 3, "Other", "Backup")
    ));
    let counts = count_shadow_copies(&text).unwrap();
    assert!(counts.may_delete_oldest('C'));
    assert!(!counts.may_delete_oldest('D'));
}

#[test]
fn a_copy_whose_provider_and_type_lines_are_missing_is_not_recognised() {
    let bare = "      Shadow Copy ID: {00000009-0000-0000-0000-000000000000}\n         Original Volume: (C:)\\\\?\\Volume{00000001-0000-0000-0000-000000000000}\\\n";
    let text = with_header(&format!(
        "{}{}{bare}",
        copy_entry_on('C', 1),
        copy_entry_on('C', 2)
    ));
    let counts = count_shadow_copies(&text).unwrap();
    assert_eq!(counts.get('C'), 3);
    assert!(!counts.may_delete_oldest('C'));
}

#[test]
fn the_recorded_copy_is_an_ordinary_restore_point() {
    let counts = count_shadow_copies(SHADOWS).unwrap();
    assert_eq!(counts.restore_points('C'), 1);
}

#[test]
fn recorded_storage_is_read() {
    let all = parse_shadow_storage(STORAGE).unwrap();
    assert_eq!(all.len(), 1);
    let c = &all[0];
    assert_eq!(c.drive, 'C');
    assert!((gib(c.used) - 2.03).abs() < 0.01);
    assert!((gib(c.allocated) - 2.44).abs() < 0.01);
    assert!((gib(c.maximum.unwrap()) - 8.98).abs() < 0.01);
}

#[test]
fn several_volumes_are_read_separately() {
    let text = with_header(&format!(
        "{}{}",
        storage_block("C", "1 GB", "2 GB", "3 GB"),
        storage_block("D", "512 MB", "1 GB", "10 GB")
    ));
    let all = parse_shadow_storage(&text).unwrap();
    assert_eq!(all.iter().map(|c| c.drive).collect::<Vec<_>>(), ['C', 'D']);
    assert_eq!(all[1].used, 512 * 1024 * 1024);
}

#[test]
fn unbounded_maximum_is_none() {
    let text = with_header(&storage_block("C", "1 GB", "2 GB", "UNBOUNDED"));
    assert_eq!(parse_shadow_storage(&text).unwrap()[0].maximum, None);
}

#[test]
fn an_unreadable_maximum_in_another_language_rejects_the_listing() {
    let text = with_header(&storage_block("C", "1 GB", "2 GB", "UNBEGRENZT"));
    assert!(parse_shadow_storage(&text).is_err());
}

#[test]
fn storage_garbage_fails_closed() {
    for text in [
        "",
        "Error: Access is denied.",
        "vssadmin 1.1 - Volume Shadow Copy Service administrative command-line tool\n",
        "vssadmin 1.1\n\nShadow Copy Storage association\n   For volume: (C:)\n",
        "\u{0}\u{1}",
    ] {
        assert!(parse_shadow_storage(text).is_err(), "accepted {text:?}");
    }
}

#[test]
fn storage_without_a_drive_letter_is_rejected() {
    let text = with_header(&storage_block("C", "1 GB", "2 GB", "3 GB").replace("(C:)", ""));
    assert!(parse_shadow_storage(&text).is_err());
}

#[test]
fn recorded_shadow_list_counts_one() {
    assert_eq!(count_shadow_copies(SHADOWS).unwrap().get('C'), 1);
}

#[test]
fn copies_are_counted_across_sets() {
    let text = with_header(&format!(
        "Contents of shadow copy set ID: {{00000900-0000-0000-0000-000000000000}}\n   Contained 2 shadow copies at creation time: 1/1/2026\n{}{}\nContents of shadow copy set ID: {{00000901-0000-0000-0000-000000000000}}\n   Contained 1 shadow copies at creation time: 1/2/2026\n{}",
        copy_entry(1),
        copy_entry(2),
        copy_entry(3)
    ));
    assert_eq!(count_shadow_copies(&text).unwrap().get('C'), 3);
}

#[test]
fn a_set_id_alone_is_not_a_copy() {
    let text = with_header(
        "Contents of shadow copy set ID: {00000900-0000-0000-0000-000000000000}\n   Contained 0 shadow copies at creation time: 1/1/2026\n",
    );
    assert_eq!(count_shadow_copies(&text).unwrap().get('C'), 0);
}

#[test]
fn the_empty_answer_counts_zero() {
    let text = with_header("No items found that satisfy the query.\n");
    assert_eq!(count_shadow_copies(&text).unwrap().get('C'), 0);
}

#[test]
fn shadow_list_without_the_tool_header_is_rejected() {
    assert!(count_shadow_copies("").is_err());
    assert!(count_shadow_copies("Error: Access is denied.").is_err());
    assert!(count_shadow_copies(&copy_entry(1)).is_err());
}

#[test]
fn windows_line_endings_are_fine() {
    assert_eq!(
        count_shadow_copies(&SHADOWS.replace('\n', "\r\n"))
            .unwrap()
            .get('C'),
        1
    );
    assert!(parse_shadow_storage(&STORAGE.replace('\n', "\r\n")).is_ok());
}

#[test]
fn copies_are_counted_per_drive_and_one_drive_never_counts_for_another() {
    let text = with_header(&format!(
        "{}{}",
        copy_entry_on('C', 1),
        copy_entry_on('D', 2)
    ));
    let counts = count_shadow_copies(&text).unwrap();
    assert_eq!(counts.get('C'), 1);
    assert_eq!(counts.get('D'), 1);
    assert_eq!(counts.get('E'), 0);
    assert!(!counts.may_delete_oldest('C'));
    assert!(!counts.may_delete_oldest('D'));
}

#[test]
fn deleting_the_oldest_needs_at_least_two_copies_on_that_drive() {
    let text = with_header(&format!(
        "{}{}{}",
        copy_entry_on('C', 1),
        copy_entry_on('C', 2),
        copy_entry_on('D', 3)
    ));
    let counts = count_shadow_copies(&text).unwrap();
    assert!(counts.may_delete_oldest('C'));
    assert!(counts.may_delete_oldest('c'));
    assert!(!counts.may_delete_oldest('D'));
    assert!(!counts.may_delete_oldest('E'));
}

#[test]
fn a_storage_entry_whose_storage_is_on_another_volume_rejects_the_listing() {
    let text = with_header(&storage_block("C", "1 GB", "2 GB", "3 GB").replacen(
        "Shadow Copy Storage volume: (C:)",
        "Shadow Copy Storage volume: (D:)",
        1,
    ));
    assert!(parse_shadow_storage(&text).is_err());
}

// ---- real answers from a PC that has no restore points (Windows Sandbox) ----

const EMPTY_SHADOWS: &str =
    include_str!("../../../../tests/fixtures/tools/vss-empty-shadows.en.txt");
const EMPTY_STORAGE: &str =
    include_str!("../../../../tests/fixtures/tools/vss-empty-storage.en.txt");

#[test]
fn a_pc_with_no_restore_points_counts_zero_and_offers_nothing() {
    let counts = count_shadow_copies(EMPTY_SHADOWS).unwrap();
    assert_eq!(counts.get('C'), 0);
    assert!(!counts.may_delete_oldest('C'));
}

#[test]
fn no_storage_entry_is_not_mistaken_for_a_reading() {
    // The tool also exits with 1 here, so the engine must judge by the text, not the exit code.
    assert!(parse_shadow_storage(EMPTY_STORAGE).is_err());
}

// ---- another language (synthetic samples written by hand; no real capture) ----

const GERMAN_COPIES: &str = include_str!("../../../../tests/fixtures/tools/vss-shadows.de.txt");
const GERMAN_STORAGE: &str =
    include_str!("../../../../tests/fixtures/tools/vss-shadowstorage.de.txt");

#[test]
fn a_german_copy_listing_is_read_by_shape_and_counts_two_restore_points() {
    // Labels are translated and never read; the quoted provider and the type identifier are not
    // translated, and the lines are recognised by where they are.
    let counts = count_shadow_copies(GERMAN_COPIES).unwrap();
    assert_eq!((counts.get('C'), counts.restore_points('C')), (2, 2));
    assert!(counts.may_delete_oldest('C'));
}

#[test]
fn a_german_storage_listing_with_decimal_commas_is_rejected_not_guessed() {
    // "2,03 GB" is not read: a size we cannot read for certain is never shown as a figure.
    assert_eq!(
        parse_shadow_storage(GERMAN_STORAGE),
        Err(ShadowError::BadFigure)
    );
}

#[test]
fn a_real_sandbox_listing_with_two_restore_points_is_read() {
    // Captured in Windows Sandbox on 2026-11-02 after two real restore points existed.
    let real = include_str!("../../../../tests/fixtures/tools/vss-shadows-two-sandbox.en.txt");
    let counts = count_shadow_copies(real).unwrap();
    assert_eq!((counts.get('C'), counts.restore_points('C')), (2, 2));
    assert!(counts.may_delete_oldest('C'));
}
