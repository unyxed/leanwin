use lw_testkit::{TestRoot, Traps, set_attrib};

use super::gather;

#[test]
fn a_single_file_is_one_item() {
    let root = TestRoot::new().unwrap();
    let file = root.write("a.bin", &[1u8; 5000]).unwrap();
    let got = gather(&file.to_string_lossy()).unwrap();
    assert!(!got.is_dir);
    assert_eq!(got.items.len(), 1);
    assert_eq!(got.items[0].identity.size, 5000);
}

#[test]
fn a_folder_gives_every_file_below_it() {
    let root = TestRoot::new().unwrap();
    root.write("d/a.txt", b"aa").unwrap();
    root.write("d/e/b.txt", b"bbb").unwrap();
    root.write("d/e/f/c.txt", b"c").unwrap();
    root.write("other.txt", b"x").unwrap();
    let dir = root.join("d").unwrap();
    let got = gather(&dir.to_string_lossy()).unwrap();
    assert!(got.is_dir);
    assert_eq!(got.items.len(), 3);
    assert_eq!(got.unreadable, 0);
}

#[test]
fn links_are_counted_and_never_entered() {
    let root = TestRoot::new().unwrap();
    let traps = Traps::new().unwrap();
    root.write("d/keep.txt", b"k").unwrap();
    let (junction, hard) = traps.plant(&root, "d/trap").unwrap();
    assert!(junction.exists() && hard.exists());
    let got = gather(&root.join("d").unwrap().to_string_lossy()).unwrap();
    assert_eq!(got.links, 1, "the junction is left alone");
    // keep.txt and the hard link (a file, so it is a normal item); the sentinel is untouched.
    assert_eq!(got.items.len(), 2);
    assert!(
        got.items
            .iter()
            .all(|i| !i.identity.path.to_string().contains("sentinel"))
    );
    assert_eq!(traps.changes().unwrap().len(), 0);
}

#[test]
fn a_chosen_link_is_not_followed() {
    let root = TestRoot::new().unwrap();
    let traps = Traps::new().unwrap();
    let (junction, _) = traps.plant(&root, "j").unwrap();
    let got = gather(&junction.to_string_lossy()).unwrap();
    assert_eq!(got.items.len(), 0);
    assert_eq!(got.links, 1);
}

#[test]
fn system_files_are_left_out_and_counted() {
    let root = TestRoot::new().unwrap();
    root.write("d/plain.txt", b"p").unwrap();
    let sys = root.write("d/sys.dat", b"s").unwrap();
    set_attrib("+s", &sys).unwrap();
    let got = gather(&root.join("d").unwrap().to_string_lossy()).unwrap();
    assert_eq!(got.items.len(), 1);
    assert_eq!(got.system, 1);
}

#[test]
fn a_missing_path_gives_nothing() {
    assert!(gather("C:\\this\\does\\not\\exist-3b7d").is_none());
}
