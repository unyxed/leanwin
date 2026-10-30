use super::*;
use lw_engine::Check;

fn report(levels: &[Level]) -> DoctorReport {
    DoctorReport {
        version: "1.2.3",
        checks: levels
            .iter()
            .map(|level| Check {
                id: "x",
                level: *level,
                detail: format!("detail {level:?}"),
            })
            .collect(),
    }
}

#[test]
fn a_healthy_report_says_so_and_marks_each_line() {
    let text = render(&report(&[Level::Ok, Level::Note]));
    assert!(text.starts_with("LeanWin 1.2.3"));
    assert!(text.contains("ok       detail Ok"));
    assert!(text.contains("note     detail Note"));
    assert!(text.contains(strings::DOCTOR_HEALTHY));
}

#[test]
fn a_problem_is_shouted_and_changes_the_verdict() {
    let text = render(&report(&[Level::Ok, Level::Problem]));
    assert!(text.contains("PROBLEM  detail Problem"));
    assert!(text.contains(strings::DOCTOR_PROBLEMS));
}

#[test]
fn the_check_on_this_pc_runs_and_is_valid_json() {
    let output = run_command(true).unwrap();
    let value: serde_json::Value = serde_json::from_str(&output.text).unwrap();
    assert_eq!(value["schema"], 1);
    assert!(value["report"]["checks"].as_array().unwrap().len() >= 5);
    assert_eq!(output.code, 0);
    assert!(run_command(false).unwrap().text.contains("LeanWin"));
}
