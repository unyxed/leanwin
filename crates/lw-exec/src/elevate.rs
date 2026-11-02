//! Relaunching LeanWin as administrator, with a hand-off file (SAFETY section 6).
//!
//! Why it exists: only `lw-exec` may start processes (S3). The request is narrow: the program is
//! always the running executable, the only argument is a hand-off file that was written by
//! [`crate::handoff_store`], and a development build never does it (S16), so the consent prompt
//! can never appear during development or tests. Whatever the elevated copy then does is decided
//! by the Guard again; this only gets the process started.

use std::fmt;
use std::path::Path;

use lw_safety::{GuardContext, Refusal};
use lw_win::WinError;
use lw_win::mutate::elevate::{build_parameters, run_as_admin};

use crate::handoff_store::is_handoff_name;

/// Why the administrator copy was not started.
#[derive(Debug)]
pub enum ElevateError {
    /// This process already has administrator rights.
    AlreadyElevated,
    /// The Guard refused (development builds never relaunch).
    Refused(Refusal),
    /// The path is not a hand-off file, or cannot be passed safely.
    BadHandoffPath,
    /// Windows could not tell where this program is, or refused (including the user saying no
    /// at the consent prompt).
    Windows(WinError),
}

impl fmt::Display for ElevateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyElevated => f.write_str("LeanWin already has administrator rights."),
            Self::Refused(r) => write!(f, "{r}"),
            Self::BadHandoffPath => f.write_str("The hand-off file cannot be used."),
            Self::Windows(e) => write!(f, "Windows did not start the administrator copy: {e}."),
        }
    }
}

impl std::error::Error for ElevateError {}

/// The parameter string for `handoff`, if it is a hand-off file that can be passed safely.
fn parameters_for(handoff: &Path) -> Result<String, ElevateError> {
    let named_right = handoff
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_handoff_name);
    if !named_right {
        return Err(ElevateError::BadHandoffPath);
    }
    handoff
        .to_str()
        .and_then(build_parameters)
        .ok_or(ElevateError::BadHandoffPath)
}

/// Starts this program again with administrator rights, passing `handoff`. Shows the Windows
/// consent prompt; returns once Windows accepted the request.
pub fn relaunch_elevated(ctx: &GuardContext, handoff: &Path) -> Result<(), ElevateError> {
    if ctx.elevated {
        return Err(ElevateError::AlreadyElevated);
    }
    if !ctx.confinement.permits_system_tools() {
        return Err(ElevateError::Refused(Refusal::ToolsConfined));
    }
    let parameters = parameters_for(handoff)?;
    let exe = std::env::current_exe().map_err(|_| ElevateError::BadHandoffPath)?;
    let exe = exe.to_str().ok_or(ElevateError::BadHandoffPath)?;
    run_as_admin(exe, &parameters).map_err(ElevateError::Windows)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use lw_safety::{
        Confinement, ExtraProtected, Limits, ProtectedList, SystemLayout, canonicalize,
    };

    use super::*;

    fn ctx(elevated: bool) -> GuardContext {
        let canon = |t: &str| canonicalize(t).unwrap();
        let system = SystemLayout {
            system_root: canon("C:\\Windows"),
            program_files: vec![canon("C:\\Program Files")],
            program_data: canon("C:\\ProgramData"),
            users_root: canon("C:\\Users"),
        };
        GuardContext {
            protected: ProtectedList::new(&system, &ExtraProtected::default()).unwrap(),
            // This is the real setting for this build: confined, so nothing is ever started.
            confinement: Confinement::for_this_build(false),
            elevated,
            now: 0,
            limits: Limits::standard(),
            large_run_confirmed: HashSet::new(),
        }
    }

    #[test]
    fn a_development_build_never_relaunches() {
        let path = Path::new("C:\\x\\handoff-1.json");
        assert!(matches!(
            relaunch_elevated(&ctx(false), path),
            Err(ElevateError::Refused(Refusal::ToolsConfined))
        ));
    }

    #[test]
    fn an_already_elevated_process_does_not_relaunch() {
        let path = Path::new("C:\\x\\handoff-1.json");
        assert!(matches!(
            relaunch_elevated(&ctx(true), path),
            Err(ElevateError::AlreadyElevated)
        ));
    }

    #[test]
    fn only_a_handoff_file_can_be_passed() {
        let good = "C:\\Users\\a\\LeanWin\\handoff\\handoff-1.json";
        assert_eq!(
            parameters_for(Path::new(good)).unwrap(),
            format!("elevated \"{good}\"")
        );
        for bad in [
            "C:\\x\\notes.json",
            "C:\\x\\handoff-1.txt",
            "C:\\x\\handoff-.json",
            "C:\\x\\handoff-a b.json",
            "C:\\x\\run.exe",
            "",
        ] {
            assert!(
                matches!(
                    parameters_for(Path::new(bad)),
                    Err(ElevateError::BadHandoffPath)
                ),
                "{bad:?}"
            );
        }
    }
}
