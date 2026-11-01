//! Saving the settings file: confined like every other change (S16), narrow by design (it can
//! only ever write a file called `config.toml`), and atomic (a crash leaves the old file or the
//! new one, never half of one).

mod common;

use std::fs;

use common::fixture;
use lw_exec::config_store::{ConfigSaveError, MAX_CONFIG_BYTES, save_config};
use lw_safety::Confinement;

#[test]
fn writes_the_file_and_creates_the_folder() {
    let f = fixture();
    let path = f.root_path.join("settings").join("config.toml");
    save_config(&path, "version = 1\n", &f.ctx.confinement).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "version = 1\n");
    let names: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["config.toml"], "no temporary file is left behind");
}

#[test]
fn replaces_an_existing_file() {
    let f = fixture();
    let path = f.root.write("settings/config.toml", b"old").unwrap();
    save_config(&path, "new", &f.ctx.confinement).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "new");
}

#[test]
fn s16_refuses_outside_the_test_roots() {
    let f = fixture();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().join("config.toml");
    let result = save_config(&path, "version = 1\n", &f.ctx.confinement);
    assert!(
        matches!(result, Err(ConfigSaveError::Refused(_))),
        "{result:?}"
    );
    assert!(!path.exists(), "nothing was written");
}

#[test]
fn s16_a_build_with_no_test_roots_writes_nothing() {
    let nowhere = Confinement::for_this_build(true);
    let f = fixture();
    let path = f.root_path.join("config.toml");
    let result = save_config(&path, "version = 1\n", &nowhere);
    assert!(
        matches!(result, Err(ConfigSaveError::Refused(_))),
        "{result:?}"
    );
    assert!(!path.exists());
}

#[test]
fn only_a_file_called_config_toml_can_be_written() {
    let f = fixture();
    for name in ["notes.txt", "config.toml.bak", "config", "config.toml."] {
        let path = f.root_path.join(name);
        let result = save_config(&path, "x", &f.ctx.confinement);
        assert!(
            matches!(result, Err(ConfigSaveError::NotTheConfigFile)),
            "{name}: {result:?}"
        );
    }
}

#[test]
fn s5_dots_cannot_climb_out_of_the_test_root() {
    let f = fixture();
    let path = f.root_path.join("..").join("config.toml");
    let result = save_config(&path, "x", &f.ctx.confinement);
    assert!(
        matches!(result, Err(ConfigSaveError::Refused(_))),
        "{result:?}"
    );
}

#[test]
fn a_huge_text_is_refused() {
    let f = fixture();
    let path = f.root_path.join("config.toml");
    let big = "x".repeat(MAX_CONFIG_BYTES + 1);
    assert!(matches!(
        save_config(&path, &big, &f.ctx.confinement),
        Err(ConfigSaveError::TooBig)
    ));
    assert!(!path.exists());
}

#[test]
fn a_folder_where_the_file_should_be_is_an_error_and_is_left_alone() {
    let f = fixture();
    let folder = f.root.mkdir("config.toml").unwrap();
    f.root.write("config.toml/keep.txt", b"data").unwrap();
    let result = save_config(&folder, "version = 1\n", &f.ctx.confinement);
    assert!(result.is_err());
    assert!(folder.join("keep.txt").exists());
    let leftovers: Vec<_> = fs::read_dir(f.root_path.as_path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp") || n.to_lowercase().ends_with(".new"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}
