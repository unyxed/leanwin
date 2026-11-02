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
    format!(
        "      Shadow Copy ID: {{00000{n:03}-0000-0000-0000-000000000000}}\n         Original Volume: (C:)\\\\?\\Volume{{00000001-0000-0000-0000-000000000000}}\\\n         Shadow Copy Volume: \\\\?\\GLOBALROOT\\Device\\HarddiskVolumeShadowCopy{n}\n         Provider: 'Microsoft Software Shadow Copy provider 1.0'\n"
    )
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
    assert_eq!(count_shadow_copies(SHADOWS).unwrap(), 1);
}

#[test]
fn copies_are_counted_across_sets() {
    let text = with_header(&format!(
        "Contents of shadow copy set ID: {{00000900-0000-0000-0000-000000000000}}\n   Contained 2 shadow copies at creation time: 1/1/2026\n{}{}\nContents of shadow copy set ID: {{00000901-0000-0000-0000-000000000000}}\n   Contained 1 shadow copies at creation time: 1/2/2026\n{}",
        copy_entry(1),
        copy_entry(2),
        copy_entry(3)
    ));
    assert_eq!(count_shadow_copies(&text).unwrap(), 3);
}

#[test]
fn a_set_id_alone_is_not_a_copy() {
    let text = with_header(
        "Contents of shadow copy set ID: {00000900-0000-0000-0000-000000000000}\n   Contained 0 shadow copies at creation time: 1/1/2026\n",
    );
    assert_eq!(count_shadow_copies(&text).unwrap(), 0);
}

#[test]
fn the_empty_answer_counts_zero() {
    let text = with_header("No items found that satisfy the query.\n");
    assert_eq!(count_shadow_copies(&text).unwrap(), 0);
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
        count_shadow_copies(&SHADOWS.replace('\n', "\r\n")).unwrap(),
        1
    );
    assert!(parse_shadow_storage(&STORAGE.replace('\n', "\r\n")).is_ok());
}

#[test]
fn deleting_the_oldest_needs_at_least_two_copies() {
    assert!(!may_delete_oldest(0));
    assert!(!may_delete_oldest(1));
    assert!(may_delete_oldest(2));
    assert!(may_delete_oldest(10));
}
