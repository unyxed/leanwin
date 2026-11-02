//! Safe wrappers over Win32: paths, file IDs, reparse points, known folders, elevation, ...
//!
//! Why it exists: it is the single place where `unsafe` is allowed, so every other crate can
//! stay `#![forbid(unsafe_code)]`. Everything here is read-only. The few mutating wrappers will
//! live in `src/mutate/`, which the forbidden-API scan allows only for `lw-exec` (decision T12).
//! Built up piece by piece during milestone M1.

pub mod drives;
pub mod enumerate;
pub mod error;
pub mod fs;
pub mod known;
pub mod mutate;
pub mod process;
pub mod profile;
pub mod rawvol;
pub mod registry;
pub mod text;

pub use error::WinError;
