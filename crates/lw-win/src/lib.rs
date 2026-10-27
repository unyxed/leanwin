//! Safe wrappers over Win32/WinRT: paths, file IDs, reparse points, known folders, elevation, ...
//!
//! Why it exists: it is the single place where `unsafe` is allowed, so every other crate can
//! stay `#![forbid(unsafe_code)]`. The few mutating wrappers will live in `src/mutate/` and be
//! usable only by `lw-exec`. Empty until milestone M1.
