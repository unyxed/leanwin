use super::*;

const FIXTURE: &str = include_str!("../../../../tests/fixtures/tools/pnputil-enum-drivers.en.txt");

fn block(published: &str, original: &str, date_version: &str) -> String {
    format!(
        "Published Name:     {published}\nOriginal Name:      {original}\nProvider Name:      Acme\nClass Name:         System\nClass GUID:         {{4d36e97d-e325-11ce-bfc1-08002be10318}}\nDriver Version:     {date_version}\nSigner Name:        Acme Signer\nAttributes:         Legacy\nWHCP Version:       Unknown\n"
    )
}

fn listing(blocks: &[String]) -> String {
    format!("Microsoft PnP Utility\n\n{}", blocks.join("\n"))
}

#[test]
fn recorded_listing_parses_every_block() {
    let drivers = parse_driver_list(FIXTURE).unwrap();
    assert!(drivers.len() >= 10, "got {}", drivers.len());
    for d in &drivers {
        assert!(d.published.starts_with("oem") && d.published.contains(".inf"));
        assert!(d.original.to_lowercase().contains(".inf"));
        assert!(d.date.is_some(), "{} has no date", d.published);
        assert!(d.version.contains('.'));
    }
}

#[test]
fn recorded_listing_finds_older_copies_and_keeps_the_newest() {
    let drivers = parse_driver_list(FIXTURE).unwrap();
    let older = older_versions(&drivers);
    assert!(older.len() > 1);
    for old in &older {
        let newest = drivers
            .iter()
            .filter(|d| d.group_key() == old.group_key())
            .max_by_key(|d| d.rank())
            .unwrap();
        assert_ne!(old.published, newest.published);
        assert!(old.rank() < newest.rank());
    }
}

#[test]
fn older_versions_never_includes_a_driver_that_is_alone() {
    let text = listing(&[block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0")]);
    let drivers = parse_driver_list(&text).unwrap();
    assert_eq!(older_versions(&drivers).len(), 0);
}

#[test]
fn newest_by_date_then_version_is_kept() {
    let text = listing(&[
        block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        block("oem2.inf", "a.inf", "03/04/2022 1.0.0.0"),
        block("oem3.inf", "a.inf", "03/04/2022 1.0.0.5"),
        block("oem4.inf", "a.inf", "03/04/2022 1.0.0.10"),
    ]);
    let drivers = parse_driver_list(&text).unwrap();
    let older: Vec<&str> = older_versions(&drivers)
        .iter()
        .map(|d| d.published.as_str())
        .collect();
    assert_eq!(older, ["oem1.inf", "oem2.inf", "oem3.inf"]);
}

#[test]
fn version_numbers_compare_as_numbers_not_text() {
    let text = listing(&[
        block("oem1.inf", "a.inf", "03/04/2022 1.0.0.9"),
        block("oem2.inf", "a.inf", "03/04/2022 1.0.0.10"),
    ]);
    let drivers = parse_driver_list(&text).unwrap();
    let older = older_versions(&drivers);
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].published, "oem1.inf");
}

#[test]
fn identical_date_and_version_are_a_tie_and_nothing_is_offered() {
    let text = listing(&[
        block("oem1.inf", "a.inf", "03/04/2022 1.0.0.9"),
        block("oem2.inf", "a.inf", "03/04/2022 1.0.0.9"),
    ]);
    let drivers = parse_driver_list(&text).unwrap();
    assert_eq!(older_versions(&drivers).len(), 0);
}

#[test]
fn different_providers_or_classes_are_different_drivers() {
    let mut other = block("oem2.inf", "a.inf", "03/04/2022 1.0.0.9");
    other = other.replace("Provider Name:      Acme", "Provider Name:      Other");
    let text = listing(&[block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"), other]);
    let drivers = parse_driver_list(&text).unwrap();
    assert_eq!(older_versions(&drivers).len(), 0);
}

#[test]
fn a_date_in_an_unknown_layout_means_that_group_is_never_offered() {
    // 03.04.2022 could be 3 April or 4 March; we do not guess.
    let text = listing(&[
        block("oem1.inf", "a.inf", "01.02.2020 1.0.0.0"),
        block("oem2.inf", "a.inf", "03.04.2022 1.0.0.0"),
        block("oem3.inf", "b.inf", "01/02/2020 1.0.0.0"),
        block("oem4.inf", "b.inf", "03/04/2022 1.0.0.0"),
    ]);
    let drivers = parse_driver_list(&text).unwrap();
    let older: Vec<&str> = older_versions(&drivers)
        .iter()
        .map(|d| d.published.as_str())
        .collect();
    assert_eq!(older, ["oem3.inf"]);
}

#[test]
fn labels_in_another_language_still_parse_by_position() {
    let text = "Microsoft PnP-Dienstprogramm\n\nVeröffentlichter Name: oem7.inf\nOriginalname:      a.inf\nAnbietername:      Acme\nKlassenname:       System\nKlassen-GUID:      {4d36e97d-e325-11ce-bfc1-08002be10318}\nTreiberversion:    01/02/2020 1.0.0.0\nSignaturgeber:     Acme\n";
    let drivers = parse_driver_list(text).unwrap();
    assert_eq!(drivers.len(), 1);
    assert_eq!(drivers[0].published, "oem7.inf");
}

#[test]
fn garbage_fails_closed() {
    for text in [
        "",
        "   \n\n",
        "Access is denied.",
        "Microsoft PnP Utility\n\n",
        "Microsoft PnP Utility\n\nPublished Name: notadriver.txt\nOriginal Name: a.inf\n",
        "\u{0}\u{1}\u{2}",
    ] {
        assert!(parse_driver_list(text).is_err(), "accepted: {text:?}");
    }
}

#[test]
fn one_bad_block_rejects_the_whole_listing() {
    let mut bad = block("oem2.inf", "a.inf", "03/04/2022 1.0.0.9");
    bad = bad.replace("{4d36e97d-e325-11ce-bfc1-08002be10318}", "not-a-guid");
    let text = listing(&[block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"), bad]);
    assert!(parse_driver_list(&text).is_err());
}

#[test]
fn published_names_must_be_unique() {
    let text = listing(&[
        block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        block("oem1.inf", "a.inf", "03/04/2022 1.0.0.0"),
    ]);
    assert!(parse_driver_list(&text).is_err());
}

#[test]
fn published_name_is_normalised_to_lowercase() {
    let text = listing(&[block("OEM9.INF", "A.inf", "01/02/2020 1.0.0.0")]);
    let drivers = parse_driver_list(&text).unwrap();
    assert_eq!(drivers[0].published, "oem9.inf");
}

#[test]
fn windows_line_endings_and_a_byte_order_mark_are_fine() {
    let text = format!(
        "\u{feff}{}",
        listing(&[block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0")]).replace('\n', "\r\n")
    );
    assert_eq!(parse_driver_list(&text).unwrap().len(), 1);
}

#[test]
fn wrapped_attribute_lines_are_part_of_their_block() {
    let wrapped = block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0").replace(
        "Attributes:         Legacy
",
        "Attributes:         Universal
                    Attested
",
    );
    let drivers = parse_driver_list(&listing(&[wrapped])).unwrap();
    assert_eq!(drivers.len(), 1);
}
