//! Shared, path-free vocabulary used by every other crate: tiers, modes, rule ids, sizes.
//!
//! Why it exists: the read-only crates, the Guard and the Executor must agree on one vocabulary
//! without depending on each other. Anything that carries a *path* lives in `lw-safety` instead
//! (decision T11), because only that crate can make a path type nobody else can forge. This
//! crate has no dependencies.

use std::fmt;

/// How risky a catalog rule is. The tier decides modes, removal method and confirmation strength
/// (`docs/SAFETY.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tier {
    /// Regenerates on its own; worst case is a one-time slowdown.
    Safe,
    /// Harmless to Windows, but the user loses something (debug info, an old version).
    Moderate,
    /// Windows-managed storage; changed only through the official tool.
    System,
    /// Heuristic findings that the user approves one by one.
    Review,
}

impl Tier {
    /// Every tier, for exhaustive tests.
    pub const ALL: [Tier; 4] = [Tier::Safe, Tier::Moderate, Tier::System, Tier::Review];

    /// True when the tier may ever run unattended (invariant S9): only `Safe`.
    #[must_use]
    pub fn may_be_auto(self) -> bool {
        matches!(self, Tier::Safe)
    }
}

/// What the user chose for a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Never touched.
    Off,
    /// Shown in a plan the user approves.
    Ask,
    /// Cleaned without asking, then reported (invariant S9 limits this).
    Auto,
}

impl Mode {
    /// Every mode, for exhaustive tests.
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::Ask, Mode::Auto];
}

/// Stable id of a catalog rule, such as `browser.chrome-cache`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleId(String);

impl RuleId {
    /// Wraps an id. Validation of the id syntax belongs to the catalog crate.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        RuleId(id.into())
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A number of bytes, with plain-language formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct ByteSize(pub u64);

impl ByteSize {
    /// Adds two sizes, stopping at `u64::MAX` instead of wrapping (a quota must never wrap).
    #[must_use]
    pub fn saturating_add(self, other: ByteSize) -> ByteSize {
        ByteSize(self.0.saturating_add(other.0))
    }
}

impl fmt::Display for ByteSize {
    // Only used to print one decimal place, so losing low bits of a huge size is fine.
    #[allow(clippy::cast_precision_loss)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
        let mut value = self.0 as f64;
        let mut unit = 0;
        while value >= 1024.0 && unit < UNITS.len() - 1 {
            value /= 1024.0;
            unit += 1;
        }
        if unit == 0 {
            write!(f, "{} B", self.0)
        } else {
            write!(f, "{value:.1} {}", UNITS[unit])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s9_only_the_safe_tier_may_ever_be_auto() {
        let auto: Vec<Tier> = Tier::ALL.into_iter().filter(|t| t.may_be_auto()).collect();
        assert_eq!(auto, vec![Tier::Safe]);
    }

    #[test]
    fn byte_sizes_read_naturally() {
        assert_eq!(ByteSize(0).to_string(), "0 B");
        assert_eq!(ByteSize(1023).to_string(), "1023 B");
        assert_eq!(ByteSize(1024).to_string(), "1.0 KiB");
        assert_eq!(ByteSize(5 * 1024 * 1024 * 1024).to_string(), "5.0 GiB");
    }

    #[test]
    fn sizes_saturate_instead_of_wrapping() {
        assert_eq!(
            ByteSize(u64::MAX).saturating_add(ByteSize(1)),
            ByteSize(u64::MAX)
        );
    }

    #[test]
    fn rule_ids_round_trip() {
        let id = RuleId::new("browser.chrome-cache");
        assert_eq!(id.as_str(), "browser.chrome-cache");
        assert_eq!(id.to_string(), "browser.chrome-cache");
    }

    #[test]
    fn every_mode_is_listed() {
        assert_eq!(Mode::ALL.len(), 3);
    }
}
