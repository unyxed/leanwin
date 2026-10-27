//! Read-only disk scanning: the parallel directory walker, the NTFS MFT reader and the analyzer index.
//!
//! Why it exists: the analyzer and every rule scanner need fast, correct size accounting. This
//! crate is read-only by construction; the forbidden-API scan in `cargo xtask check` enforces it.
//! Empty until milestone M4.
