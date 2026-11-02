use super::*;

#[derive(Debug, Clone)]
struct Fake {
    restart: Result<bool, String>,
    busy: Result<bool, String>,
}

impl SystemState for Fake {
    fn restart_pending(&self) -> Result<bool, String> {
        self.restart.clone()
    }
    fn updates_busy(&self) -> Result<bool, String> {
        self.busy.clone()
    }
}

fn quiet() -> Fake {
    Fake {
        restart: Ok(false),
        busy: Ok(false),
    }
}

#[test]
fn the_update_download_rule_runs_only_when_nothing_is_pending_and_nothing_installs() {
    assert_eq!(precondition("windows.update-download", &quiet()), Ok(()));

    let pending = Fake {
        restart: Ok(true),
        ..quiet()
    };
    assert!(
        precondition("windows.update-download", &pending)
            .unwrap_err()
            .contains("waiting for a restart")
    );

    let busy = Fake {
        busy: Ok(true),
        ..quiet()
    };
    assert!(
        precondition("windows.update-download", &busy)
            .unwrap_err()
            .contains("installing updates")
    );
}

#[test]
fn anything_windows_will_not_say_means_not_now() {
    let cannot_tell_restart = Fake {
        restart: Err("access denied".to_string()),
        ..quiet()
    };
    let why = precondition("windows.update-download", &cannot_tell_restart).unwrap_err();
    assert!(
        why.contains("would not say") && why.contains("access denied"),
        "{why}"
    );

    let cannot_tell_busy = Fake {
        busy: Err("no snapshot".to_string()),
        ..quiet()
    };
    let why = precondition("windows.update-download", &cannot_tell_busy).unwrap_err();
    assert!(
        why.contains("would not say") && why.contains("no snapshot"),
        "{why}"
    );

    // A pending restart is reported even when the other question could not be answered.
    let both = Fake {
        restart: Ok(true),
        busy: Err("x".to_string()),
    };
    assert!(
        precondition("windows.update-download", &both)
            .unwrap_err()
            .contains("waiting for a restart")
    );
}

#[test]
fn other_rules_have_no_precondition_and_ask_nothing() {
    #[derive(Debug)]
    struct Never;
    impl SystemState for Never {
        fn restart_pending(&self) -> Result<bool, String> {
            panic!("must not be asked");
        }
        fn updates_busy(&self) -> Result<bool, String> {
            panic!("must not be asked");
        }
    }
    for id in ["windows.temp", "crash.minidump", "windows.wer-machine"] {
        assert_eq!(precondition(id, &Never), Ok(()));
        assert!(!has_precondition(id));
    }
    assert!(has_precondition("windows.update-download"));
}

#[test]
fn the_real_state_answers_on_this_pc_without_changing_anything() {
    // Whatever the answers are, they must be answers (no error) on a normal Windows.
    let state = RealState;
    assert!(state.restart_pending().is_ok());
    assert!(state.updates_busy().is_ok());
}
