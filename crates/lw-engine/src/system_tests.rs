use std::cell::RefCell;
use std::io;

use lw_exec::{Launch, RawRun, Spawner};
use lw_safety::QueryOp;

use super::*;

const STORE: &str = include_str!("../../../tests/fixtures/tools/dism-analyze-store.en.txt");
const DRIVERS: &str = include_str!("../../../tests/fixtures/tools/pnputil-enum-drivers.en.txt");
const STORAGE: &str = include_str!("../../../tests/fixtures/tools/vss-shadowstorage.en.txt");
const SHADOWS: &str = include_str!("../../../tests/fixtures/tools/vss-shadows.en.txt");
const NO_DRIVERS: &str = include_str!("../../../tests/fixtures/tools/pnp-empty-drivers.en.txt");
const NO_COPIES: &str = include_str!("../../../tests/fixtures/tools/vss-empty-shadows.en.txt");
const NO_STORAGE: &str = include_str!("../../../tests/fixtures/tools/vss-empty-storage.en.txt");

/// Answers each question with canned text and remembers which were asked.
struct Fake {
    answers: Vec<(QueryOp, io::Result<&'static str>)>,
    asked: RefCell<Vec<QueryOp>>,
}

impl Fake {
    fn new(answers: Vec<(QueryOp, &'static str)>) -> Fake {
        Fake {
            answers: answers.into_iter().map(|(q, t)| (q, Ok(t))).collect(),
            asked: RefCell::new(Vec::new()),
        }
    }

    fn real_pc() -> Fake {
        Fake::new(vec![
            (QueryOp::ComponentStore, STORE),
            (QueryOp::DriverList, DRIVERS),
            (QueryOp::ShadowStorage, STORAGE),
            (QueryOp::ShadowCopies, SHADOWS),
        ])
    }
}

impl Spawner for Fake {
    fn run(&self, launch: &Launch) -> io::Result<RawRun> {
        let asked = [
            QueryOp::ComponentStore,
            QueryOp::DriverList,
            QueryOp::ShadowStorage,
            QueryOp::ShadowCopies,
        ]
        .into_iter()
        .find(|q| q.command() == *launch.command())
        .expect("only fixed queries may be asked");
        self.asked.borrow_mut().push(asked);
        match self.answers.iter().find(|(q, _)| *q == asked) {
            Some((_, Ok(text))) => Ok(RawRun {
                // Real tools exit with 1 when a list is empty; the text decides, not the code.
                exit_code: Some(1),
                output: text.as_bytes().to_vec(),
            }),
            Some((_, Err(e))) => Err(io::Error::new(e.kind(), "x")),
            None => Err(io::Error::from(io::ErrorKind::NotFound)),
        }
    }
}

/// Folder and file sizes from a table; anything not in it is missing.
struct Table(Vec<(&'static str, Result<u64, &'static str>)>);

impl FsProbe for Table {
    fn size_of(&self, path: &str) -> Result<Option<u64>, String> {
        match self.0.iter().find(|(p, _)| p.eq_ignore_ascii_case(path)) {
            Some((_, Ok(n))) => Ok(Some(*n)),
            Some((_, Err(why))) => Err((*why).to_string()),
            None => Ok(None),
        }
    }
}

fn paths() -> SystemPaths {
    SystemPaths {
        system_drive: 'C',
        program_data: "C:\\ProgramData".to_string(),
    }
}

fn disk() -> Table {
    Table(vec![
        ("C:\\hiberfil.sys", Ok(6_000_000_000)),
        ("C:\\pagefile.sys", Ok(2_500_000_000)),
        ("C:\\swapfile.sys", Ok(16_000_000)),
        ("C:\\Windows.old", Ok(12_000_000_000)),
        ("C:\\ProgramData\\Package Cache", Ok(900_000_000)),
    ])
}

#[test]
fn an_administrator_report_reads_every_section() {
    let spawner = Fake::real_pc();
    let report = gather(&spawner, &disk(), &paths(), true);
    let Section::Ready(store) = &report.store else {
        panic!("store: {:?}", report.store)
    };
    assert_eq!(store.reclaimable_packages, 3);
    let Section::Ready(drivers) = &report.drivers else {
        panic!("drivers: {:?}", report.drivers)
    };
    assert!(drivers.total >= 10);
    assert!(drivers.older.len() > 1);
    let Section::Ready(restore) = &report.restore else {
        panic!("restore: {:?}", report.restore)
    };
    assert_eq!(restore.storage.len(), 1);
    assert_eq!(restore.storage[0].drive, 'C');
    assert_eq!(restore.copies.get('C'), 1);
    assert!(
        restore.deletable_drives.is_empty(),
        "one restore point is never offered"
    );
    assert_eq!(report.hibernation, Section::Ready(Some(6_000_000_000)));
    let Section::Ready(pagefile) = &report.pagefile else {
        panic!("pagefile: {:?}", report.pagefile)
    };
    assert_eq!(pagefile.pagefile, Some(2_500_000_000));
    assert_eq!(pagefile.swapfile, Some(16_000_000));
    let Section::Ready(left) = &report.upgrade_leftovers else {
        panic!("{:?}", report.upgrade_leftovers)
    };
    assert_eq!(left, &vec![("Windows.old".to_string(), 12_000_000_000)]);
    assert_eq!(report.package_cache, Section::Ready(Some(900_000_000)));
}

#[test]
fn without_administrator_rights_the_admin_questions_are_not_even_asked() {
    let spawner = Fake::real_pc();
    let report = gather(&spawner, &disk(), &paths(), false);
    assert_eq!(report.store, Section::NeedsAdmin);
    assert_eq!(report.restore, Section::NeedsAdmin);
    assert_eq!(*spawner.asked.borrow(), [QueryOp::DriverList]);
    // Everything that needs no rights is still read.
    assert!(matches!(report.drivers, Section::Ready(_)));
    assert_eq!(report.hibernation, Section::Ready(Some(6_000_000_000)));
}

#[test]
fn a_pc_with_nothing_to_report_says_so_plainly() {
    let spawner = Fake::new(vec![
        (QueryOp::ComponentStore, STORE),
        (QueryOp::DriverList, NO_DRIVERS),
        (QueryOp::ShadowStorage, NO_STORAGE),
        (QueryOp::ShadowCopies, NO_COPIES),
    ]);
    let report = gather(&spawner, &Table(vec![]), &paths(), true);
    assert_eq!(report.hibernation, Section::Ready(None));
    assert_eq!(report.package_cache, Section::Ready(None));
    let Section::Ready(left) = &report.upgrade_leftovers else {
        panic!("{:?}", report.upgrade_leftovers)
    };
    assert_eq!(left.len(), 0);
    let Section::Ready(restore) = &report.restore else {
        panic!("{:?}", report.restore)
    };
    assert_eq!(restore.storage.len(), 0);
    assert_eq!(restore.copies.get('C'), 0);
    // No third-party drivers, and the tool's own wording is not guessed at in other languages.
    assert!(matches!(report.drivers, Section::Unreadable(_)));
}

#[test]
fn an_answer_that_cannot_be_read_is_reported_as_unreadable_not_guessed() {
    let spawner = Fake::new(vec![
        (QueryOp::ComponentStore, "Fehler: etwas ist schiefgelaufen"),
        (QueryOp::DriverList, "Access is denied."),
        (QueryOp::ShadowStorage, "garbage"),
        (QueryOp::ShadowCopies, "garbage"),
    ]);
    let report = gather(&spawner, &disk(), &paths(), true);
    for section in [
        matches!(report.store, Section::Unreadable(_)),
        matches!(report.drivers, Section::Unreadable(_)),
        matches!(report.restore, Section::Unreadable(_)),
    ] {
        assert!(section);
    }
}

#[test]
fn a_tool_that_cannot_be_started_is_unreadable() {
    let spawner = Fake {
        answers: vec![
            (
                QueryOp::ComponentStore,
                Err(io::Error::from(io::ErrorKind::NotFound)),
            ),
            (
                QueryOp::DriverList,
                Err(io::Error::from(io::ErrorKind::NotFound)),
            ),
        ],
        asked: RefCell::new(Vec::new()),
    };
    let report = gather(&spawner, &disk(), &paths(), true);
    assert!(matches!(report.store, Section::Unreadable(_)));
    assert!(matches!(report.drivers, Section::Unreadable(_)));
}

#[test]
fn a_size_that_cannot_be_read_is_unreadable_never_zero() {
    let fs = Table(vec![
        ("C:\\hiberfil.sys", Err("access denied")),
        ("C:\\Windows.old", Err("access denied")),
    ]);
    let report = gather(&Fake::real_pc(), &fs, &paths(), true);
    assert!(matches!(report.hibernation, Section::Unreadable(_)));
    assert!(matches!(report.upgrade_leftovers, Section::Unreadable(_)));
}

#[test]
fn several_restore_point_drives_are_judged_separately() {
    let two_drives = "vssadmin 1.1 - Volume Shadow Copy Service administrative command-line tool\n(C) Copyright 2001-2013 Microsoft Corp.\n\nContents of shadow copy set ID: {00000900-0000-0000-0000-000000000000}\n   Contained 2 shadow copies at creation time: 1/1/2026\n      Shadow Copy ID: {00000001-0000-0000-0000-000000000000}\n         Original Volume: (C:)\\\\?\\Volume{00000001-0000-0000-0000-000000000000}\\\n         Shadow Copy Volume: \\\\?\\GLOBALROOT\\Device\\HarddiskVolumeShadowCopy1\n         Originating Machine: ???\n         Service Machine: ???\n         Provider: 'Microsoft Software Shadow Copy provider 1.0'\n         Type: ClientAccessibleWriters\n         Attributes: Persistent\n      Shadow Copy ID: {00000002-0000-0000-0000-000000000000}\n         Original Volume: (C:)\\\\?\\Volume{00000001-0000-0000-0000-000000000000}\\\n         Shadow Copy Volume: \\\\?\\GLOBALROOT\\Device\\HarddiskVolumeShadowCopy2\n         Originating Machine: ???\n         Service Machine: ???\n         Provider: 'Microsoft Software Shadow Copy provider 1.0'\n         Type: ClientAccessibleWriters\n         Attributes: Persistent\n";
    let spawner = Fake::new(vec![
        (QueryOp::ComponentStore, STORE),
        (QueryOp::DriverList, DRIVERS),
        (QueryOp::ShadowStorage, STORAGE),
        (QueryOp::ShadowCopies, two_drives),
    ]);
    let report = gather(&spawner, &disk(), &paths(), true);
    let Section::Ready(restore) = &report.restore else {
        panic!("{:?}", report.restore)
    };
    assert_eq!(restore.deletable_drives, vec!['C']);
}

#[test]
fn only_fixed_queries_are_ever_asked() {
    // The fake panics on any command that is not one of the four fixed questions.
    let spawner = Fake::real_pc();
    let _ = gather(&spawner, &disk(), &paths(), true);
    assert_eq!(spawner.asked.borrow().len(), 4);
}

// ---- the real file measurer, on a temporary folder ----

#[test]
fn the_real_measurer_counts_files_and_never_follows_a_link() {
    use lw_testkit::{TestRoot, Traps, junction};
    let root = TestRoot::new().unwrap();
    root.write("measure/a.bin", &[1u8; 5000]).unwrap();
    root.write("measure/sub/b.bin", &[2u8; 5000]).unwrap();
    let before = RealFs.size_of(root.path().join("measure").to_str().unwrap());
    let before = before.unwrap().unwrap();
    assert!(before >= 10_000, "{before}");

    // A junction to a folder with a big file must add nothing.
    let traps = Traps::new().unwrap();
    junction(&root.path().join("measure").join("link"), traps.dir()).unwrap();
    let after = RealFs
        .size_of(root.path().join("measure").to_str().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(after, before, "the link target was counted");
}

#[test]
fn the_real_measurer_reports_a_missing_path_as_missing_not_zero() {
    use lw_testkit::TestRoot;
    let root = TestRoot::new().unwrap();
    let missing = root.path().join("nothing-here");
    assert_eq!(RealFs.size_of(missing.to_str().unwrap()), Ok(None));
    let missing_in_missing = root.path().join("no").join("such").join("file.sys");
    assert_eq!(
        RealFs.size_of(missing_in_missing.to_str().unwrap()),
        Ok(None)
    );
}

#[test]
fn the_real_measurer_measures_a_single_file() {
    use lw_testkit::TestRoot;
    let root = TestRoot::new().unwrap();
    let file = root.write("one.sys", &[7u8; 123]).unwrap();
    let size = RealFs.size_of(file.to_str().unwrap()).unwrap().unwrap();
    assert!(size >= 123, "{size}");
}

#[test]
fn a_file_in_the_windows_folder_is_found_by_listing_its_folder() {
    // Found means Some. The size can legitimately read 0 where Windows stores a system file as a
    // link-like (compressed) file, which the measurer never follows (seen on the CI image).
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let size = RealFs
        .size_of(&format!(r"{drive}\Windows\explorer.exe"))
        .unwrap();
    assert!(size.is_some(), "explorer.exe was not found: {size:?}");
}

#[test]
fn the_drive_root_is_listed_as_a_root() {
    // `C:` + `\name` splits into ("C:", "name"); the root must be listed as `C:\`. A missing entry
    // there is Ok(None) only if the listing itself worked, and it must not be an error.
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    let missing = RealFs
        .size_of(&format!(r"{drive}\ThisEntryDoesNotExist-lw"))
        .unwrap();
    assert_eq!(missing, None);
}
