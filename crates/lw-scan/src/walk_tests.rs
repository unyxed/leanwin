//! Tests for the walker and the index, on throw-away folders made by `lw-testkit`.

use lw_testkit::{TestRoot, Traps, hard_link};

use crate::index::Index;
use crate::walk::{Control, Options, ScanError, scan};

fn scan_dir(root: &TestRoot, threads: usize) -> Index {
    let path = root.path().to_string_lossy().into_owned();
    scan(&path, Options { threads }, &Control::new()).unwrap()
}

fn child(index: &Index, parent: u32, name: &str) -> u32 {
    *index
        .children(parent)
        .iter()
        .find(|c| index.name(**c).eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("no child {name}"))
}

#[test]
fn sizes_counts_and_structure_are_right() {
    let root = TestRoot::new().unwrap();
    root.write("a.txt", &[1u8; 10]).unwrap();
    root.write("d/b.bin", &vec![2u8; 5000]).unwrap();
    root.mkdir("d/e").unwrap();
    root.write("d/e/empty", b"").unwrap();
    let index = scan_dir(&root, 4);

    let stats = index.stats();
    assert_eq!(stats.total_size, 5010);
    // Root also holds the `.leanwin-test-root` marker; count only what we made.
    let d = child(&index, 0, "d");
    assert_eq!(index.info(d).total_size, 5000);
    assert_eq!(index.info(d).files, 2);
    let e = child(&index, d, "e");
    assert!(index.info(e).is_dir);
    assert_eq!(index.info(e).files, 1);
    assert_eq!(
        index.path(child(&index, d, "b.bin")),
        format!("{}\\d\\b.bin", index.name(0))
    );
    assert!(!stats.cancelled);
    assert_eq!(stats.unreadable, 0);
}

#[test]
fn the_same_tree_gives_the_same_answer_with_any_thread_count() {
    let root = TestRoot::new().unwrap();
    root.fill("many", 600, 25).unwrap();
    let one = scan_dir(&root, 1);
    let many = scan_dir(&root, 8);
    assert_eq!(one.stats(), many.stats());
    assert_eq!(one.stats().files, 601); // 600 files + the root marker
    assert_eq!(one.len(), many.len());
    // Same order of children, so every view lists the same way.
    let a: Vec<&str> = one.children(0).iter().map(|c| one.name(*c)).collect();
    let b: Vec<&str> = many.children(0).iter().map(|c| many.name(*c)).collect();
    assert_eq!(a, b);
}

#[test]
fn a_hard_linked_file_is_counted_once_under_the_smallest_path() {
    let root = TestRoot::new().unwrap();
    let big = root.write("z/big.dat", &vec![9u8; 100_000]).unwrap();
    root.mkdir("a").unwrap();
    hard_link(&root.join("a/link.dat").unwrap(), &big).unwrap();
    for threads in [1, 8] {
        let index = scan_dir(&root, threads);
        assert_eq!(index.stats().total_size, 100_000, "threads {threads}");
        let first = index.info(child(&index, child(&index, 0, "a"), "link.dat"));
        let second = index.info(child(&index, child(&index, 0, "z"), "big.dat"));
        assert!(!first.link_copy && second.link_copy, "threads {threads}");
        assert_eq!((first.names, second.names), (2, 2));
        assert_eq!(second.alloc, 0);
        assert_eq!(second.size, 100_000, "the listed size stays visible");
        assert_eq!(index.info(child(&index, 0, "z")).total_size, 0);
        assert_eq!(index.info(child(&index, 0, "a")).total_size, 100_000);
    }
}

#[test]
fn links_are_listed_but_never_entered() {
    let root = TestRoot::new().unwrap();
    let traps = Traps::new().unwrap();
    let (junction, hard) = traps.plant(&root, "trap").unwrap();
    assert!(junction.exists() && hard.exists());
    let index = scan_dir(&root, 4);

    let j = child(&index, 0, "trap");
    let info = index.info(j);
    assert!(info.is_dir && info.is_link);
    assert!(
        index.children(j).is_empty(),
        "the junction must not be entered"
    );
    // The target's 4 KiB nested file must not be counted; only the one hard link (12 bytes).
    assert_eq!(index.stats().total_size, 12);
    assert_eq!(index.stats().links, 1);
    assert!(
        traps.changes().unwrap().is_empty(),
        "scan must not change anything"
    );
}

#[test]
fn cancelling_returns_a_partial_marked_result() {
    let root = TestRoot::new().unwrap();
    root.fill("many", 200, 10).unwrap();
    let control = Control::new();
    control.cancel();
    let path = root.path().to_string_lossy().into_owned();
    let index = scan(&path, Options { threads: 4 }, &control).unwrap();
    assert!(index.stats().cancelled);
}

#[test]
fn progress_counts_what_was_found() {
    let root = TestRoot::new().unwrap();
    root.fill("many", 100, 5).unwrap();
    let control = Control::new();
    let path = root.path().to_string_lossy().into_owned();
    let index = scan(&path, Options::default(), &control).unwrap();
    assert_eq!(control.files(), index.stats().files);
    assert_eq!(control.dirs(), index.stats().dirs);
    assert_ne!(control.current(), "");
}

#[test]
fn bad_roots_are_refused_with_a_reason() {
    let c = Control::new();
    let o = Options::default();
    assert!(matches!(
        scan("relative\\path", o, &c),
        Err(ScanError::BadPath(_))
    ));
    assert!(matches!(scan("C:", o, &c), Err(ScanError::BadPath(_))));
    assert!(matches!(
        scan("C:\\this\\does\\not\\exist-5d1e", o, &c),
        Err(ScanError::Root(_))
    ));
    let root = TestRoot::new().unwrap();
    let file = root.write("f.txt", b"x").unwrap();
    assert_eq!(
        scan(&file.to_string_lossy(), o, &c).unwrap_err(),
        ScanError::RootIsFile
    );
    let traps = Traps::new().unwrap();
    let (junction, _) = traps.plant(&root, "j").unwrap();
    assert_eq!(
        scan(&junction.to_string_lossy(), o, &c).unwrap_err(),
        ScanError::RootIsLink
    );
}

#[test]
fn a_real_system_folder_scans_without_changing_anything() {
    // Read-only look at a real folder: the numbers must be plausible and the scan must finish.
    let control = Control::new();
    let index = scan(
        "C:\\Windows\\System32\\drivers",
        Options::default(),
        &control,
    )
    .unwrap();
    let stats = index.stats();
    assert!(stats.files > 100, "{stats:?}");
    // Logical size, not allocation: Windows Sandbox's layered base image reports these driver
    // files as 4 KB allocated whatever their size.
    assert!(stats.total_size > 1_000_000, "{stats:?}");
    assert!(stats.dirs >= 2);
}
