//! Snapshots and flows for the Analyzer screen. Sizes and names are made up.

#![allow(clippy::unwrap_used)]

use crate::app::{AnalyzerTab, Cmd, Load, Msg, Screen};
use crate::exec::Driver;
use crate::model::AnalyzeProgress;
use crate::snapshot_tests::*;
use crate::theme::ColorMode;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn analyzer_ready(b: &Fake, size: (u16, u16)) -> Driver<'_> {
    let mut d = driver(b, size, ColorMode::Basic16);
    d.send(key('5'));
    d.send(code(KeyCode::Enter));
    d
}

#[test]
fn picker() {
    screens("analyzer_picker", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('5'));
        d
    });
}

#[test]
fn scanning() {
    screens("analyzer_scanning", &BOTH, |b, size| {
        let mut d = driver(b, size, ColorMode::Basic16);
        d.send(key('5'));
        d.app.analyzer.state = Load::Loading;
        d.app.analyzer.target = "C:\\".into();
        d.app.analyzer.progress = Some(AnalyzeProgress {
            files: 412_345,
            dirs: 90_210,
            bytes: 61 * GIB,
            current: "C:\\Users\\testuser\\AppData\\Local\\Packages\\Example".into(),
        });
        d
    });
}

#[test]
fn folders() {
    screens("analyzer_folders", &BOTH, analyzer_ready);
}

#[test]
fn inside_a_folder() {
    screens("analyzer_inside", &BOTH, |b, size| {
        let mut d = analyzer_ready(b, size);
        d.send(code(KeyCode::Enter)); // the biggest folder
        d.send(code(KeyCode::Enter)); // and the biggest one inside it
        d
    });
}

#[test]
fn map_largest_files_and_kinds() {
    screens("analyzer_map", &BOTH, |b, size| {
        let mut d = analyzer_ready(b, size);
        d.send(key('v'));
        d
    });
    screens("analyzer_largest", &BOTH, |b, size| {
        let mut d = analyzer_ready(b, size);
        d.send(key('v'));
        d.send(key('v'));
        d
    });
    screens("analyzer_kinds", &BOTH, |b, size| {
        let mut d = analyzer_ready(b, size);
        d.send(key('v'));
        d.send(key('v'));
        d.send(key('v'));
        d
    });
}

#[test]
fn map_in_true_color_and_inside_a_folder() {
    for &(w, h) in &BOTH {
        let backend = Fake::new();
        let mut d = driver(&backend, (w, h), ColorMode::TrueColor);
        d.send(key('5'));
        d.send(code(KeyCode::Enter));
        d.send(key('v'));
        d.send(code(KeyCode::Enter));
        insta::assert_snapshot!(format!("analyzer_map_true_color_{w}x{h}"), render(&d.app));
    }
}

#[test]
fn true_color() {
    for &(w, h) in &BOTH {
        let backend = Fake::new();
        let mut d = driver(&backend, (w, h), ColorMode::TrueColor);
        d.send(key('5'));
        d.send(code(KeyCode::Enter));
        insta::assert_snapshot!(format!("analyzer_true_color_{w}x{h}"), render(&d.app));
    }
}

#[test]
fn asks_for_the_chosen_drive_and_a_typed_folder() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('5'));
    d.send(key('j'));
    d.send(code(KeyCode::Enter));
    assert_eq!(backend.analyses.lock().unwrap().as_slice(), ["D:\\"]);
    d.send(key('n'));
    d.send(key('/'));
    for c in "e:/Games".chars() {
        d.send(key(c));
    }
    d.send(code(KeyCode::Enter));
    assert_eq!(
        backend.analyses.lock().unwrap().last().unwrap(),
        "e:\\Games"
    );
}

#[test]
fn navigation_goes_down_up_and_to_where_a_big_file_lives() {
    let backend = Fake::new();
    let mut d = analyzer_ready(&backend, (100, 30));
    let first = d.app.analyzer.folder_rows[0];
    d.send(code(KeyCode::Enter));
    assert_ne!(d.app.analyzer.folder, d.app.analyzer.folder_rows[0]);
    d.send(code(KeyCode::Backspace));
    assert_eq!(d.app.analyzer.folder_rows[d.app.analyzer.cursor], first);
    // Largest files: Enter shows the file inside its folder, with the cursor on it.
    d.send(key('v'));
    d.send(key('v'));
    let top = d.app.analyzer.largest[0];
    d.send(code(KeyCode::Enter));
    assert_eq!(d.app.analyzer.tab, AnalyzerTab::Folders);
    assert_eq!(d.app.analyzer.folder_rows[d.app.analyzer.cursor], top);
}

#[test]
fn a_failed_scan_is_shown_and_the_picker_stays_usable() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('5'));
    d.send(key('/'));
    for c in "Z:\\x".chars() {
        d.send(key(c));
    }
    d.send(code(KeyCode::Enter));
    assert!(render(&d.app).contains("cannot be read"));
    d.send(code(KeyCode::Enter));
    assert_eq!(backend.analyses.lock().unwrap().len(), 2);
}

#[test]
fn escape_stops_a_running_scan_and_leaves_the_picker_for_home() {
    let backend = Fake::new();
    let mut d = driver(&backend, (100, 30), ColorMode::Basic16);
    d.send(key('5'));
    d.app.analyzer.state = Load::Loading;
    let cmds = d
        .app
        .update(Msg::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    assert!(matches!(cmds.as_slice(), [Cmd::Cancel]));
    d.app.analyzer.state = Load::Idle;
    d.send(code(KeyCode::Esc));
    assert_eq!(d.app.screen, Screen::Home);
}

fn open_folder(d: &mut Driver<'_>, name: &str) {
    let pos = d
        .app
        .analyzer
        .folder_rows
        .iter()
        .position(|id| {
            d.app
                .analyzer
                .state
                .ready()
                .is_some_and(|a| a.index.name(*id) == name)
        })
        .unwrap();
    d.app.analyzer.cursor = pos;
}

/// Moves the cursor to `C:\Users\testuser\Videos`: the top-level folders and the profile folder are
/// protected on a real PC, but a folder inside the profile is the user's to remove.
fn to_videos(d: &mut Driver<'_>) {
    open_folder(d, "Users");
    d.send(code(KeyCode::Enter));
    open_folder(d, "testuser");
    d.send(code(KeyCode::Enter));
    open_folder(d, "Videos");
}

#[test]
fn windows_is_locked_and_documents_can_be_planned() {
    let backend = Fake::new();
    let mut d = analyzer_ready(&backend, (100, 30));
    // The made-up C:\Windows is protected on every Windows PC: `d` explains instead of asking.
    open_folder(&mut d, "Windows");
    d.send(key('d'));
    assert!(backend.deletes.lock().unwrap().is_empty());
    assert!(d.app.overlay.is_none());
    assert!(
        d.app
            .toast
            .as_deref()
            .is_some_and(|t| t.starts_with("Protected: "))
    );
    assert!(render(&d.app).contains("[P]"));
    // A normal folder is planned and the question is shown; nothing runs until `y`.
    to_videos(&mut d);
    d.send(key('d'));
    assert_eq!(backend.deletes.lock().unwrap().len(), 1);
    assert!(backend.runs.lock().unwrap().is_empty());
    assert!(render(&d.app).contains("undo store"));
}

#[test]
fn nothing_is_removed_unless_the_question_is_answered_yes() {
    let backend = Fake::new();
    let mut d = analyzer_ready(&backend, (100, 30));
    to_videos(&mut d);
    d.send(key('d'));
    d.send(key('n'));
    assert!(backend.runs.lock().unwrap().is_empty());
    assert!(d.app.overlay.is_none());
    d.send(key('d'));
    d.send(key('y'));
    assert_eq!(backend.runs.lock().unwrap().len(), 1);
    assert!(backend.runs.lock().unwrap()[0].starts_with("delete "));
    assert!(d.app.analyzer.stale);
    assert_eq!(d.app.screen, Screen::Results);
}

#[test]
fn the_delete_question_snapshot() {
    screens("analyzer_delete_question", &BOTH, |b, size| {
        let mut d = analyzer_ready(b, size);
        to_videos(&mut d);
        d.send(key('d'));
        d
    });
}

#[test]
fn a_locked_row_and_its_detail_are_marked() {
    screens("analyzer_locked", &BOTH, |b, size| {
        let mut d = analyzer_ready(b, size);
        open_folder(&mut d, "Windows");
        d
    });
}
