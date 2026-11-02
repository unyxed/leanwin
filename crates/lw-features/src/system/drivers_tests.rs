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

// ---- the check right before a removal ----

use lw_safety::DriverTarget;

fn listing_with(blocks: &[(&str, &str, &str)]) -> Vec<DriverPackage> {
    let text = listing(
        &blocks
            .iter()
            .map(|(published, original, dv)| block(published, original, dv))
            .collect::<Vec<_>>(),
    );
    parse_driver_list(&text).unwrap()
}

fn target_of(drivers: &[DriverPackage], published: &str) -> DriverTarget {
    let package = drivers.iter().find(|d| d.published == published).unwrap();
    target_for(package).unwrap()
}

#[test]
fn a_target_carries_everything_that_identifies_the_package() {
    let drivers = listing_with(&[("oem1.inf", "a.inf", "01/02/2020 1.0.0.0")]);
    let target = target_of(&drivers, "oem1.inf");
    assert_eq!(target.name().as_str(), "oem1.inf");
    assert_eq!(target.original(), "a.inf");
    assert_eq!(target.provider(), "Acme");
    assert_eq!(target.version(), "1.0.0.0");
    assert_eq!(target.date(), Some((2020, 1, 2)));
    assert_eq!(
        target.class_guid(),
        "{4d36e97d-e325-11ce-bfc1-08002be10318}"
    );
}

#[test]
fn a_package_with_no_vendor_cannot_become_a_target() {
    let text = listing(&[block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0")
        .replace("Provider Name:      Acme", "Provider Name:      ")]);
    let drivers = parse_driver_list(&text).unwrap();
    assert!(target_for(&drivers[0]).is_none());
}

#[test]
fn an_unchanged_older_package_passes_the_check() {
    let drivers = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03/04/2022 2.0.0.0"),
    ]);
    let target = target_of(&drivers, "oem1.inf");
    assert_eq!(recheck_driver(&drivers, &target), Ok(()));
}

#[test]
fn a_package_that_is_gone_fails_the_check() {
    let before = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03/04/2022 2.0.0.0"),
    ]);
    let target = target_of(&before, "oem1.inf");
    let after = listing_with(&[("oem2.inf", "a.inf", "03/04/2022 2.0.0.0")]);
    assert_eq!(recheck_driver(&after, &target), Err("driver_gone"));
}

#[test]
fn a_reused_name_for_a_different_package_fails_the_check() {
    let before = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03/04/2022 2.0.0.0"),
    ]);
    let target = target_of(&before, "oem1.inf");
    // Windows gave `oem1.inf` to something else, which also happens to be an older copy.
    for (original, dv) in [
        ("other.inf", "01/02/2020 1.0.0.0"),
        ("a.inf", "01/02/2020 1.0.0.1"),
        ("a.inf", "01/03/2020 1.0.0.0"),
    ] {
        let after = listing_with(&[
            ("oem1.inf", original, dv),
            ("oem2.inf", original, "03/04/2022 2.0.0.0"),
        ]);
        assert_eq!(
            recheck_driver(&after, &target),
            Err("driver_changed"),
            "{original} {dv}"
        );
    }
    let mut other_vendor = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03/04/2022 2.0.0.0"),
    ]);
    other_vendor[0].provider = "Someone Else".to_string();
    assert_eq!(
        recheck_driver(&other_vendor, &target),
        Err("driver_changed")
    );
    let mut other_class = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03/04/2022 2.0.0.0"),
    ]);
    other_class[0].class_guid = "{00000000-0000-0000-0000-000000000000}".to_string();
    assert_eq!(recheck_driver(&other_class, &target), Err("driver_changed"));
}

#[test]
fn a_package_that_became_the_newest_fails_the_check() {
    let before = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03/04/2022 2.0.0.0"),
    ]);
    let target = target_of(&before, "oem1.inf");
    // The newer copy was removed meanwhile; this one is now the only (newest) copy.
    let after = listing_with(&[("oem1.inf", "a.inf", "01/02/2020 1.0.0.0")]);
    assert_eq!(recheck_driver(&after, &target), Err("driver_not_older"));
    // Or it now ties with another copy.
    let tie = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem3.inf", "a.inf", "01/02/2020 1.0.0.0"),
    ]);
    assert_eq!(recheck_driver(&tie, &target), Err("driver_not_older"));
}

#[test]
fn a_date_in_an_unknown_layout_never_passes_the_check() {
    let before = listing_with(&[
        ("oem1.inf", "a.inf", "01/02/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03/04/2022 2.0.0.0"),
    ]);
    let target = target_of(&before, "oem1.inf");
    let after = listing_with(&[
        ("oem1.inf", "a.inf", "01.02.2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "03.04.2022 2.0.0.0"),
    ]);
    assert!(recheck_driver(&after, &target).is_err());
}

#[test]
fn a_store_with_no_third_party_drivers_reads_as_nothing_to_offer() {
    // Real answer from Windows Sandbox. In another language the same sentence would be
    // unrecognisable, so "none" and "cannot read" both end the same way: nothing is offered.
    let text = include_str!("../../../../tests/fixtures/tools/pnp-empty-drivers.en.txt");
    assert_eq!(parse_driver_list(text), Err(DriverListError::NoDrivers));
}

// ---- optional lines found in the owner's real driver list ----

#[test]
fn an_extension_id_line_before_the_driver_version_is_fine() {
    let with_extension = block("oem30.inf", "ext.inf", "06/25/2024 6.0.9700.1").replace(
        "Class GUID:         {4d36e97d-e325-11ce-bfc1-08002be10318}
",
        "Class GUID:         {e2f84ce7-8efa-411c-aa69-97454ca4cb57}
Extension ID:       {c3a63edd-2d27-4b66-b155-5e94b43d926a}
",
    );
    let drivers = parse_driver_list(&listing(&[with_extension])).unwrap();
    assert_eq!(drivers[0].version, "6.0.9700.1");
    assert_eq!(
        drivers[0].class_guid,
        "{e2f84ce7-8efa-411c-aa69-97454ca4cb57}"
    );
}

#[test]
fn a_class_version_line_before_the_driver_version_is_fine() {
    let with_class_version = block("oem19.inf", "print.inf", "06/28/2024 1.0.0.1").replace(
        "Driver Version:",
        "Class Version:      4.0
Driver Version:",
    );
    let drivers = parse_driver_list(&listing(&[with_class_version])).unwrap();
    assert_eq!(drivers[0].version, "1.0.0.1");
    assert_eq!(
        drivers[0].date,
        Some(Date {
            year: 2024,
            month: 6,
            day: 28
        })
    );
}

#[test]
fn any_other_extra_line_before_the_driver_version_rejects_the_entry() {
    for extra in [
        "Something:        hello world",
        "Number:           12 13 14",
        "Words:            not a version",
    ] {
        let odd = block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0").replace(
            "Driver Version:",
            &format!(
                "{extra}
Driver Version:"
            ),
        );
        assert!(parse_driver_list(&listing(&[odd])).is_err(), "{extra}");
    }
    // And no more than a few extras are tolerated.
    let many = block("oem1.inf", "a.inf", "01/02/2020 1.0.0.0").replace(
        "Driver Version:",
        "Class Version:      4.0
Class Version:      4.0
Class Version:      4.0
Class Version:      4.0
Driver Version:",
    );
    assert!(parse_driver_list(&listing(&[many])).is_err());
}

#[test]
fn the_recorded_extension_and_class_version_entries_are_in_the_fixture_and_parse() {
    let drivers = parse_driver_list(FIXTURE).unwrap();
    assert!(drivers.iter().any(|d| d.original == "hdx_asusext_rtk.inf"));
    assert!(
        drivers
            .iter()
            .any(|d| d.original == "anydeskprintdriver.inf")
    );
}

// ---- dates that could be read two ways (day first or month first) ----

fn offered(blocks: &[(&str, &str, &str)]) -> Vec<String> {
    let drivers = listing_with(blocks);
    older_versions(&drivers)
        .iter()
        .map(|d| d.published.clone())
        .collect()
}

#[test]
fn dates_that_order_differently_when_read_day_first_offer_nothing() {
    // Month first: 01/03/2023 is 3 January and 10/02/2023 is 2 October, so oem2 is newer.
    // Day first: 1 March and 10 February, so oem1 is newer. The text does not say which, and a
    // wrong guess would remove the newer driver, so neither is offered.
    let blocks = [
        ("oem1.inf", "a.inf", "01/03/2023 1.0.0.0"),
        ("oem2.inf", "a.inf", "10/02/2023 1.0.0.0"),
    ];
    assert_eq!(offered(&blocks), Vec::<String>::new());
}

#[test]
fn dates_that_order_the_same_either_way_still_offer_the_older_copy() {
    // 8 November 2022 or 11 August 2022 is before 10 April 2023 or 4 October 2023 either way.
    let blocks = [
        ("oem1.inf", "a.inf", "08/11/2022 1.0.0.0"),
        ("oem2.inf", "a.inf", "10/04/2023 1.0.0.0"),
    ];
    assert_eq!(offered(&blocks), ["oem1.inf"]);
}

#[test]
fn a_date_with_a_day_above_twelve_can_only_be_month_first() {
    let blocks = [
        ("oem1.inf", "a.inf", "10/31/2020 1.0.0.0"),
        ("oem2.inf", "a.inf", "01/05/2026 1.0.0.0"),
    ];
    assert_eq!(offered(&blocks), ["oem1.inf"]);
}

#[test]
fn the_same_day_read_either_way_falls_back_to_the_version() {
    // 05/05/2022 reads the same both ways, so the version decides, as before.
    let blocks = [
        ("oem1.inf", "a.inf", "05/05/2022 1.0.0.0"),
        ("oem2.inf", "a.inf", "05/05/2022 2.0.0.0"),
    ];
    assert_eq!(offered(&blocks), ["oem1.inf"]);
}

#[test]
fn a_listing_in_french_or_german_is_read_but_a_day_first_date_is_never_trusted() {
    // Synthetic samples written by hand from the documented shape (no real capture): the labels
    // are translated, the values are not.
    let german = "Microsoft PnP-Dienstprogramm\n\nVeröffentlichter Name: oem7.inf\nOriginalname:      a.inf\nAnbietername:      Acme\nKlassenname:       System\nKlassen-GUID:      {4d36e97d-e325-11ce-bfc1-08002be10318}\nTreiberdatum und -version: 31.01.2020 1.0.0.0\nSignaturgeber:     Acme\n\nVeröffentlichter Name: oem8.inf\nOriginalname:      a.inf\nAnbietername:      Acme\nKlassenname:       System\nKlassen-GUID:      {4d36e97d-e325-11ce-bfc1-08002be10318}\nTreiberdatum und -version: 15.03.2022 2.0.0.0\nSignaturgeber:     Acme\n";
    let drivers = parse_driver_list(german).unwrap();
    assert_eq!(drivers.len(), 2);
    assert!(drivers.iter().all(|d| d.date.is_none()));
    assert_eq!(older_versions(&drivers).len(), 0);

    let french = "Utilitaire PnP de Microsoft\n\nNom publié :       oem7.inf\nNom d'origine :    a.inf\nNom du fournisseur : Acme\nNom de classe :    System\nGUID de classe :   {4d36e97d-e325-11ce-bfc1-08002be10318}\nDate et version du pilote : 31/01/2020 1.0.0.0\nNom du signataire : Acme\n\nNom publié :       oem8.inf\nNom d'origine :    a.inf\nNom du fournisseur : Acme\nNom de classe :    System\nGUID de classe :   {4d36e97d-e325-11ce-bfc1-08002be10318}\nDate et version du pilote : 15/03/2022 2.0.0.0\nNom du signataire : Acme\n";
    let drivers = parse_driver_list(french).unwrap();
    assert_eq!(drivers.len(), 2);
    // 31/01/2020 cannot be month first, so the group's dates are unknown and nothing is offered.
    assert_eq!(older_versions(&drivers).len(), 0);
}
