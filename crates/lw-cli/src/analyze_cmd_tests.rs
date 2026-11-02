use lw_testkit::TestRoot;

use super::*;

#[test]
fn a_bare_drive_letter_means_the_drive_root() {
    assert_eq!(normalize("C:"), "C:\\");
    assert_eq!(normalize("c:/"), "c:\\");
    assert_eq!(normalize("C:\\Users"), "C:\\Users");
}

#[test]
fn json_has_a_schema_and_the_right_totals() {
    let root = TestRoot::new().unwrap();
    root.write("movies/a.mkv", &vec![1u8; 2_000_000]).unwrap();
    root.write("docs/b.pdf", &vec![1u8; 10_000]).unwrap();
    let path = root.path().to_string_lossy().into_owned();
    let out = analyze_command(&path, 5, true, Method::Auto).unwrap();
    assert_eq!(out.code, 0);
    let v: serde_json::Value = serde_json::from_str(&out.text).unwrap();
    assert_eq!(v["schema"], 1);
    let a = &v["analysis"];
    assert_eq!(a["totals"]["size"], 2_010_000);
    assert_eq!(a["method"], "walker");
    assert_eq!(a["top_level"][0]["name"], "movies");
    assert!(
        a["volume"].is_null(),
        "a folder has no whole-drive comparison"
    );
    assert_eq!(a["by_type"][0]["label"], "Video");
}

#[test]
fn text_report_has_the_sections() {
    let root = TestRoot::new().unwrap();
    root.write("movies/a.mkv", &vec![1u8; 2_000_000]).unwrap();
    let path = root.path().to_string_lossy().into_owned();
    let text = analyze_command(&path, 5, false, Method::Auto).unwrap().text;
    for heading in [
        strings::ANALYZE_TITLE,
        strings::ANALYZE_FOLDERS,
        strings::ANALYZE_FILES,
        strings::ANALYZE_TYPES,
    ] {
        assert!(text.contains(heading), "missing {heading}: {text}");
    }
    assert!(text.contains("a.mkv"));
}

#[test]
fn a_bad_path_is_a_plain_error() {
    let e = analyze_command("not a path", 5, false, Method::Auto).unwrap_err();
    assert!(e.contains("not a full path"), "{e}");
}

#[test]
fn a_whole_drive_is_compared_with_what_windows_reports() {
    // Read-only: scans a small real drive root's summary through the engine only if cheap, so
    // here we just check the comparison arithmetic on a synthetic volume record.
    let v = lw_engine::VolumeUse {
        total: 100,
        free: 40,
        used: 60,
        not_counted: 10,
        reserved: 0,
    };
    let summary = lw_engine::Summary {
        root: "C:\\".to_string(),
        elapsed_ms: 1500,
        method: "walker",
        peak_memory_bytes: 0,
        note: None,
        totals: lw_engine::Totals {
            files: 3,
            dirs: 2,
            alloc: 50,
            size: 50,
            unreadable: 1,
            links: 0,
            cloud: 0,
            cancelled: false,
        },
        volume: Some(v),
        top_level: Vec::new(),
        largest: Vec::new(),
        by_type: Vec::new(),
        by_extension: Vec::new(),
    };
    let text = render(&summary);
    assert!(text.contains("Windows says"));
    assert!(text.contains("Not visible"));
    assert!(text.contains("1 folders could not be opened"));
}
