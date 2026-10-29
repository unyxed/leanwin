//! Canonicalization against a fake disk, to provoke answers a healthy disk never gives.

use std::collections::HashMap;

use super::*;

/// A disk that answers from a table.
struct FakeDisk {
    real: HashMap<&'static str, &'static str>,
    errors: HashMap<&'static str, WinError>,
}

impl DiskView for FakeDisk {
    fn real_path(&self, path: &str) -> Result<String, WinError> {
        if let Some(e) = self.errors.get(path) {
            return Err(*e);
        }
        self.real
            .get(path)
            .map(|s| (*s).to_string())
            .ok_or(WinError {
                api: "CreateFileW",
                hresult: WinError::FILE_NOT_FOUND,
            })
    }
}

fn fake(real: &[(&'static str, &'static str)], errors: &[(&'static str, i32)]) -> FakeDisk {
    FakeDisk {
        real: real.iter().copied().collect(),
        errors: errors
            .iter()
            .map(|(k, h)| {
                (
                    *k,
                    WinError {
                        api: "CreateFileW",
                        hresult: *h,
                    },
                )
            })
            .collect(),
    }
}

#[test]
fn s7_a_disk_error_other_than_not_found_is_refused() {
    let disk = fake(
        &[("D:\\", "D:\\")],
        &[("D:\\locked\\x", WinError::ACCESS_DENIED)],
    );
    assert_eq!(
        canonicalize_with(&disk, "D:\\locked\\x"),
        Err(CanonError::Os(WinError {
            api: "CreateFileW",
            hresult: WinError::ACCESS_DENIED
        }))
    );
}

#[test]
fn s7_a_sharing_violation_on_an_ancestor_is_refused_not_skipped() {
    let disk = fake(
        &[("D:\\", "D:\\")],
        &[("D:\\a", WinError::SHARING_VIOLATION)],
    );
    assert!(matches!(
        canonicalize_with(&disk, "D:\\a\\b"),
        Err(CanonError::Os(_))
    ));
}

#[test]
fn s5_a_final_path_that_is_not_a_plain_drive_path_is_refused() {
    let disk = fake(&[("D:\\a", "\\\\server\\share\\a")], &[]);
    assert_eq!(
        canonicalize_with(&disk, "D:\\a"),
        Err(CanonError::Path(PathError::NetworkPath))
    );
}

#[test]
fn s5_the_deepest_existing_ancestor_decides_the_spelling() {
    let disk = fake(&[("D:\\", "D:\\"), ("D:\\DATA", "D:\\Data")], &[]);
    let got = canonicalize_with(&disk, "d:\\DATA\\new\\file.txt").unwrap();
    assert_eq!(got.to_string(), "D:\\Data\\new\\file.txt");
}

#[test]
fn s5_an_unmounted_drive_is_an_error_not_a_guess() {
    let disk = fake(&[], &[]);
    assert_eq!(
        canonicalize_with(&disk, "Z:\\x"),
        Err(CanonError::Os(WinError {
            api: "CreateFileW",
            hresult: WinError::PATH_NOT_FOUND
        }))
    );
}

#[test]
fn s5_the_volume_root_alone_resolves() {
    let disk = fake(&[("D:\\", "D:\\")], &[]);
    assert_eq!(
        canonicalize_with(&disk, "d:\\").unwrap().to_string(),
        "D:\\"
    );
}

#[test]
fn s5_a_short_name_in_the_missing_tail_is_refused() {
    let disk = fake(&[("D:\\", "D:\\")], &[]);
    assert_eq!(
        canonicalize_with(&disk, "D:\\NEWDIR~1"),
        Err(CanonError::Unresolvable)
    );
}

#[test]
fn errors_convert_from_their_sources() {
    assert_eq!(
        CanonError::from(PathError::Empty),
        CanonError::Path(PathError::Empty)
    );
    let w = WinError {
        api: "X",
        hresult: 5,
    };
    assert_eq!(CanonError::from(w), CanonError::Os(w));
}

#[test]
fn s5_a_handles_final_path_becomes_a_canonical_path_without_a_second_open() {
    let handle = lw_win::fs::open_query("C:\\PROGRA~1").unwrap();
    let from_handle = CanonicalPath::from_final_path(&handle.final_path().unwrap()).unwrap();
    assert_eq!(from_handle.to_string(), "C:\\Program Files");
    assert_eq!(from_handle, canonicalize("c:\\program files").unwrap());
}

#[test]
fn accessors_describe_the_path() {
    let p = canonicalize("C:\\Windows\\System32").unwrap();
    assert_eq!(p.drive(), 'C');
    assert_eq!(
        p.components(),
        ["Windows".to_string(), "System32".to_string()]
    );
}
