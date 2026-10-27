//! User configuration: per-rule modes, exclusions, ignore lists, schema version and migration.
//!
//! Why it exists: settings must survive upgrades, and an invalid file must never stop LeanWin
//! from starting (it falls back to defaults). Empty until milestone M2.
