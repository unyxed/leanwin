//! Relaunching LeanWin as administrator, with a hand-off file (SAFETY section 6).
//!
//! Why it exists: only `lw-exec` may start processes (S3). The request is narrow: the program is
//! always the running executable, the only argument is a hand-off file that was written by
//! [`crate::handoff_store`], and a development build never does it (S16), so the consent prompt
//! can never appear during development or tests. Whatever the elevated copy then does is decided
//! by the Guard again; this only gets the process started.

use std::fmt;
use std::os::windows::process::CommandExt;
use std::path::Path;

use lw_safety::{GuardContext, Refusal};
use lw_win::WinError;
use lw_win::mutate::elevate::{ELEVATED_COMMAND, build_parameters, run_as_admin};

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

/// `CREATE_NEW_CONSOLE`: the new copy gets a window of its own, where it shows its plan and asks.
const NEW_CONSOLE_FLAG: u32 = 0x0000_0010;

/// The arguments for a copy started directly (no consent prompt): `elevated` and the path.
fn new_console_arguments(handoff: &Path) -> Result<Vec<String>, ElevateError> {
    parameters_for(handoff)?;
    let path = handoff.to_str().ok_or(ElevateError::BadHandoffPath)?;
    Ok(vec![ELEVATED_COMMAND.to_string(), path.to_string()])
}

/// Starts the administrator copy for `handoff`: through the Windows consent prompt when this
/// process is not an administrator, or, when it already is, as a fresh process with a console of
/// its own (never in this process: it may already have used COM, and the restore point needs its
/// security set up first). A development build never does either (S16).
pub fn start_elevated_copy(ctx: &GuardContext, handoff: &Path) -> Result<(), ElevateError> {
    if !ctx.elevated {
        return relaunch_elevated(ctx, handoff);
    }
    if !ctx.confinement.permits_system_tools() {
        return Err(ElevateError::Refused(Refusal::ToolsConfined));
    }
    let arguments = new_console_arguments(handoff)?;
    let exe = std::env::current_exe().map_err(|_| ElevateError::BadHandoffPath)?;
    std::process::Command::new(exe)
        .args(arguments)
        .creation_flags(NEW_CONSOLE_FLAG)
        .spawn()
        .map(|_child| ())
        .map_err(|e| {
            ElevateError::Windows(WinError {
                api: "CreateProcessW",
                hresult: e
                    .raw_os_error()
                    .map_or(0x8000_4005_u32.cast_signed(), |code| {
                        (0x8007_0000_u32 | (code.cast_unsigned() & 0xFFFF)).cast_signed()
                    }),
            })
        })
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
    fn a_development_build_never_starts_the_administrator_copy_either_way() {
        let path = Path::new("C:\\x\\handoff-1.json");
        for elevated in [false, true] {
            assert!(
                matches!(
                    start_elevated_copy(&ctx(elevated), path),
                    Err(ElevateError::Refused(Refusal::ToolsConfined))
                ),
                "elevated={elevated}"
            );
        }
    }

    #[test]
    fn an_already_elevated_process_starts_a_fresh_copy_in_its_own_console() {
        // A fresh process, never this one: this process has already used COM, and the
        // restore point needs its security set up first thing.
        assert_eq!(NEW_CONSOLE_FLAG, 0x0000_0010);
        let good = "C:\\Users\\a\\LeanWin\\handoff\\handoff-1.json";
        assert_eq!(
            new_console_arguments(Path::new(good)).unwrap(),
            vec!["elevated".to_string(), good.to_string()]
        );
        for bad in [
            "C:\\x\\notes.json",
            "C:\\x\\handoff-.json",
            "C:\\x\\handoff-1.json\\",
            "",
        ] {
            assert!(
                matches!(
                    new_console_arguments(Path::new(bad)),
                    Err(ElevateError::BadHandoffPath)
                ),
                "{bad:?}"
            );
        }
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
