//! Development builds cannot hurt the developer's machine (invariant S16).
//!
//! Why it exists: LeanWin is built and tested on a real PC by an automated agent. Any build with
//! `debug_assertions`, and any build run with `LEANWIN_DEV=1`, is *confined*: the Guard refuses
//! every action unless its target is inside a test root (a folder holding a
//! `.leanwin-test-root` marker file made by the test harness) or the program runs inside Windows
//! Sandbox. In a debug build there is no way to build an unconfined [`Confinement`].

use lw_win::fs::open_query;

use crate::canonical::CanonicalPath;

/// Name of the marker file that makes a folder a test root.
pub const TEST_ROOT_MARKER: &str = ".leanwin-test-root";
/// The account Windows Sandbox runs as.
const SANDBOX_USER: &str = "WDAGUtilityAccount";

/// Where actions are allowed to happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confinement {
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
        match Confinement::for_build(debug_build, dev_flag) {
            Confinement::Off => Some(Confinement::Off),
            _ => None,
        }
    }

    /// The decision itself, with the build kind passed in so every case can be tested.
    pub(crate) fn for_build(debug_build: bool, dev_flag: bool) -> Confinement {
        if debug_build || dev_flag {
            Confinement::TestRoots(Vec::new())
        } else {
            Confinement::Off
        }
    }

    /// Sandbox mode, only for the sandbox's own account name.
    #[must_use]
    pub fn sandbox(user_name: &str) -> Option<Confinement> {
        user_name
            .eq_ignore_ascii_case(SANDBOX_USER)
            .then_some(Confinement::Sandbox)
    }

    /// Registers `root` as a test root after checking its marker file exists on disk.
    pub fn with_test_root(self, root: CanonicalPath) -> Result<Confinement, ConfineError> {
        let Confinement::TestRoots(mut roots) = self else {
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
        Ok(Confinement::TestRoots(roots))
    }

    /// True when an action on `target` is allowed to happen.
    #[must_use]
    pub fn permits(&self, target: &CanonicalPath) -> bool {
        match self {
            Confinement::Off | Confinement::Sandbox => true,
            Confinement::TestRoots(roots) => roots.iter().any(|r| target.starts_with(r)),
        }
    }
}

#[cfg(test)]
#[path = "confine_tests.rs"]
mod tests;
