//! Development builds cannot hurt the developer's machine (invariant S16).
//!
//! Why it exists: LeanWin is built and tested on a real PC by an automated agent. Any build with
//! `debug_assertions`, and any build run with `LEANWIN_DEV=1`, is *confined*: the Guard refuses
//! every action unless its target is inside a test root (a folder holding a
//! `.leanwin-test-root` marker file made by the test harness) or the program runs inside Windows
//! Sandbox.
//!
//! [`Confinement`] is an opaque struct on purpose. Outside this crate the only ways to get one are
//! [`Confinement::for_this_build`] (confined in a debug build, with no roots), registering a test
//! root that really has the marker file, and [`Confinement::unconfined`], which returns `None` in
//! every debug build. There is no way to name an unconfined value.
//!
//! ```compile_fail
//! // The modes are private, so no other crate can build an unconfined Guard in a debug build.
//! let _ = lw_safety::Confinement::Off;
//! ```

use lw_win::fs::open_query;

use crate::canonical::CanonicalPath;

/// Name of the marker file that makes a folder a test root.
pub const TEST_ROOT_MARKER: &str = ".leanwin-test-root";
/// The account Windows Sandbox runs as.
const SANDBOX_USER: &str = "WDAGUtilityAccount";

/// Where actions are allowed to happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confinement {
    mode: Mode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    /// Release build on a real machine: no confinement.
    Off,
    /// Only inside these test roots.
    TestRoots(Vec<CanonicalPath>),
    /// Inside Windows Sandbox, a disposable machine: everything is allowed.
    Sandbox,
}

/// Why a test root could not be registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfineError {
    /// The marker file is missing, is a folder, or is a link.
    MissingMarker,
    /// The confinement is not in test-root mode, so roots cannot be added.
    NotConfined,
}

impl Confinement {
    /// The confinement for this build: confined (with no roots yet) for debug builds and when
    /// `dev_flag` is set, otherwise off. Pass `std::env::var("LEANWIN_DEV").is_ok_and(|v| v == "1")`.
    #[must_use]
    pub fn for_this_build(dev_flag: bool) -> Confinement {
        Confinement::for_build(cfg!(debug_assertions), dev_flag)
    }

    /// An unconfined setting, available only in release builds without the dev flag.
    #[must_use]
    pub fn unconfined(dev_flag: bool) -> Option<Confinement> {
        Confinement::unconfined_for(cfg!(debug_assertions), dev_flag)
    }

    pub(crate) fn unconfined_for(debug_build: bool, dev_flag: bool) -> Option<Confinement> {
        let c = Confinement::for_build(debug_build, dev_flag);
        (c.mode == Mode::Off).then_some(c)
    }

    /// The decision itself, with the build kind passed in so every case can be tested.
    pub(crate) fn for_build(debug_build: bool, dev_flag: bool) -> Confinement {
        let mode = if debug_build || dev_flag {
            Mode::TestRoots(Vec::new())
        } else {
            Mode::Off
        };
        Confinement { mode }
    }

    /// Sandbox mode, only for the sandbox's own account name. Not public: a caller-supplied
    /// string must never switch confinement off. The sandbox end-to-end step adds a constructor
    /// that reads the real user name from the operating system.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn sandbox(user_name: &str) -> Option<Confinement> {
        user_name
            .eq_ignore_ascii_case(SANDBOX_USER)
            .then_some(Confinement {
                mode: Mode::Sandbox,
            })
    }

    /// Sandbox mode, if (and only if) Windows itself says this process runs as the Windows
    /// Sandbox account. The name comes from the operating system, never from the caller. Used by
    /// the sandbox end-to-end run, which executes on a disposable Windows.
    #[must_use]
    pub fn detect_sandbox() -> Option<Confinement> {
        lw_win::known::current_user_name()
            .ok()
            .and_then(|name| Confinement::sandbox(&name))
    }

    /// Registers `root` as a test root after checking its marker file exists on disk.
    pub fn with_test_root(self, root: CanonicalPath) -> Result<Confinement, ConfineError> {
        let Mode::TestRoots(mut roots) = self.mode else {
            return Err(ConfineError::NotConfined);
        };
        let marker = format!("{root}\\{TEST_ROOT_MARKER}");
        // Any failure to look at the marker, or a marker that is a folder or a link, means "no".
        let is_marker_file = open_query(&marker)
            .and_then(|handle| handle.facts())
            .is_ok_and(|facts| !facts.is_dir && !facts.is_reparse_point());
        if !is_marker_file {
            return Err(ConfineError::MissingMarker);
        }
        roots.push(root);
        Ok(Confinement {
            mode: Mode::TestRoots(roots),
        })
    }

    /// True when official Windows tools may be started: only in a release build on a real
    /// machine, or inside Windows Sandbox. A development build never runs them, because a
    /// test-root folder says nothing about what a system tool would change (S16).
    #[must_use]
    pub fn permits_system_tools(&self) -> bool {
        matches!(self.mode, Mode::Off | Mode::Sandbox)
    }

    /// True when an action on `target` is allowed to happen.
    #[must_use]
    pub fn permits(&self, target: &CanonicalPath) -> bool {
        match &self.mode {
            Mode::Off | Mode::Sandbox => true,
            Mode::TestRoots(roots) => roots.iter().any(|r| target.starts_with(r)),
        }
    }
}

/// Constructors for this crate's own tests, which need unconfined and fixed-root values without
/// touching the disk. They do not exist outside `cfg(test)`.
#[cfg(test)]
impl Confinement {
    pub(crate) fn off_for_test() -> Confinement {
        Confinement { mode: Mode::Off }
    }

    pub(crate) fn roots_for_test(roots: Vec<CanonicalPath>) -> Confinement {
        Confinement {
            mode: Mode::TestRoots(roots),
        }
    }

    pub(crate) fn sandbox_for_test() -> Confinement {
        Confinement {
            mode: Mode::Sandbox,
        }
    }
}

#[cfg(test)]
#[path = "confine_tests.rs"]
mod tests;
