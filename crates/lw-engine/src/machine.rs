//! What the administrator copy knows about this PC, apart from the user it works for.
//!
//! Why it exists: an administrator file rule (Windows temp, crash dumps, ...) is planned and run by
//! the elevated copy, which may belong to a *different* account than the user it cleans for. The
//! machine-wide folders (Windows, ProgramData, the drive Windows is on) are the same whoever asks;
//! the user's folders come from the verified hand-off, never from the elevated process's own
//! environment. Keeping the machine side in one value lets the tests point it at a test root.

use std::sync::Arc;

use lw_catalog::Tokens;
use lw_safety::{SystemLayout, canonicalize};
use lw_win::known::{KnownFolder, known_folder};

use crate::EngineError;
use crate::env::EnvError;
use crate::system_state::{AlwaysQuiet, RealState, SystemState};

/// The machine-wide folders, as the catalog's tokens and the protected list need them.
#[derive(Debug, Clone)]
pub struct Machine {
    /// The folders the protected list is built around.
    pub layout: SystemLayout,
    /// `%SYSTEMROOT%`, as text.
    pub system_root: String,
    /// `%PROGRAMDATA%`, as text.
    pub program_data: String,
    /// `%SYSTEMDRIVE%` (`C:`), as text.
    pub system_drive: String,
    /// Whether Windows is waiting for a restart or installing updates (read-only questions).
    pub state: Arc<dyn SystemState>,
}

impl Machine {
    /// Asks Windows. Fails closed: if any folder is unknown, no file rule can be planned.
    pub fn detect() -> Result<Machine, EngineError> {
        let layout = SystemLayout::detect().map_err(|e| EngineError::Environment(e.into()))?;
        let folder = |f: KnownFolder| -> Result<String, EngineError> {
            known_folder(f).map_err(|e| EngineError::Environment(EnvError::Windows(e)))
        };
        let system_root = folder(KnownFolder::Windows)?;
        let system_drive = system_root.get(..2).unwrap_or("C:").to_string();
        Ok(Machine {
            layout,
            system_root,
            program_data: folder(KnownFolder::ProgramData)?,
            system_drive,
            state: Arc::new(RealState),
        })
    }

    /// A machine whose Windows, Program Files, ProgramData and users folders are the given
    /// paths. For tests, which point them into a test root; the paths must exist.
    pub fn from_folders(
        system_root: &str,
        program_files: &str,
        program_data: &str,
        users_root: &str,
    ) -> Result<Machine, EngineError> {
        let resolve = |p: &str| canonicalize(p).map_err(|e| EngineError::Environment(e.into()));
        Ok(Machine {
            layout: SystemLayout {
                system_root: resolve(system_root)?,
                program_files: vec![resolve(program_files)?],
                program_data: resolve(program_data)?,
                users_root: resolve(users_root)?,
            },
            system_root: system_root.to_string(),
            program_data: program_data.to_string(),
            system_drive: system_root.get(..2).unwrap_or("C:").to_string(),
            state: Arc::new(AlwaysQuiet),
        })
    }

    /// The same machine with other answers about restarts and installs (tests).
    #[must_use]
    pub fn with_state(mut self, state: Arc<dyn SystemState>) -> Machine {
        self.state = state;
        self
    }

    /// The machine-wide catalog tokens. The user's own tokens are added from the hand-off.
    #[must_use]
    pub fn tokens(&self) -> Tokens {
        Tokens::new()
            .with("SYSTEMROOT", &self.system_root)
            .with("PROGRAMDATA", &self.program_data)
            .with("SYSTEMDRIVE", &self.system_drive)
    }
}
