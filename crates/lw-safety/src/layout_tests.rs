#![allow(clippy::assert_is_empty)]

use super::*;
use crate::protected::{ExtraProtected, Origin, ProtectedList};
use lw_core::RuleId;

#[test]
fn the_detected_layout_matches_what_windows_says_about_this_pc() {
    let layout = SystemLayout::detect().unwrap();
    let system_root = canonicalize(&std::env::var("SystemRoot").unwrap()).unwrap();
    assert_eq!(layout.system_root, system_root);

    let program_files = canonicalize(&std::env::var("ProgramFiles").unwrap()).unwrap();
    assert!(layout.program_files.contains(&program_files));
    assert!(!layout.program_files.is_empty());
    assert!(layout.program_files.len() <= 2, "duplicates are removed");

    let program_data = canonicalize(&std::env::var("ProgramData").unwrap()).unwrap();
    assert_eq!(layout.program_data, program_data);

    let profile = canonicalize(&std::env::var("USERPROFILE").unwrap()).unwrap();
    assert_eq!(profile.parent().unwrap(), layout.users_root);
}

#[test]
fn the_user_data_folders_are_real_folders_below_or_beside_the_profile() {
    let folders = detect_user_data_folders().unwrap();
    assert!(
        !folders.is_empty(),
        "every Windows user has at least Documents and Desktop"
    );
    for folder in &folders {
        assert!(
            std::path::Path::new(&folder.to_string()).is_dir(),
            "{folder} is not a folder"
        );
    }
}

#[test]
fn a_protected_list_built_from_this_pc_protects_the_real_documents_folder() {
    let layout = SystemLayout::detect().unwrap();
    let data = detect_user_data_folders().unwrap();
    let extra = ExtraProtected {
        user_data_folders: data.clone(),
        ..ExtraProtected::default()
    };
    let list = ProtectedList::new(&layout, &extra).unwrap();
    let rule = RuleId::new("browser.chrome-cache");
    for folder in &data {
        let file = canonicalize(&format!("{folder}\\some-file.txt")).unwrap();
        // A catalog rule never reaches user data; a user-approved review feature may.
        assert!(list.check(&file, Origin::Rule(&rule)).is_err(), "{file}");
        assert!(list.check(&file, Origin::UserReview).is_ok(), "{file}");
    }
    // And the system folders are protected from everyone.
    let kernel = canonicalize(&format!("{}\\System32\\kernel32.dll", layout.system_root)).unwrap();
    assert!(list.check(&kernel, Origin::Rule(&rule)).is_err());
    assert!(list.check(&kernel, Origin::UserReview).is_err());
}

#[test]
fn a_missing_folder_is_skipped_but_any_other_failure_is_an_error() {
    let missing = WinError {
        api: "SHGetKnownFolderPath",
        hresult: WinError::FILE_NOT_FOUND,
    };
    let denied = WinError {
        api: "SHGetKnownFolderPath",
        hresult: WinError::ACCESS_DENIED,
    };
    assert_eq!(
        keep_or_fail(Ok("C:\\x".to_string())),
        Ok(Some("C:\\x".to_string()))
    );
    assert_eq!(keep_or_fail(Err(missing)), Ok(None));
    assert_eq!(keep_or_fail(Err(denied)), Err(CanonError::Os(denied)));
}
