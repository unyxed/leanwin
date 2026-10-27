//! Orchestration: scan, findings, plan, execute, with progress events and cancellation.
//!
//! Why it exists: the TUI and the CLI must behave identically, so both drive this one engine.
//! Also owns the elevation handoff. Empty until milestone M2.
