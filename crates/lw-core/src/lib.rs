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

    /// The name used in catalog files and JSON output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Safe => "safe",
            Tier::Moderate => "moderate",
            Tier::System => "system",
            Tier::Review => "review",
        }
    }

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

    /// The name used in catalog files, config files and JSON output.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Ask => "ask",
            Mode::Auto => "auto",
        }
    }

    /// Reads a mode from its exact lower-case name; anything else is `None`, never a guess.
    #[must_use]
    pub fn parse(text: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|mode| mode.as_str() == text)
    }

    /// True when this mode is not stronger than `limit` (`Off` < `Ask` < `Auto`).
    #[must_use]
    pub fn within(self, limit: Mode) -> bool {
        self.strength() <= limit.strength()
    }

    fn strength(self) -> u8 {
        match self {
            Mode::Off => 0,
            Mode::Ask => 1,
            Mode::Auto => 2,
        }
    }
}

/// The fixed allowlist of programs a `tool` rule may ask the Executor to run (invariant S6).
///
/// A catalog names a tool by its text id; anything not listed here is a build failure. The
/// arguments of each tool are fixed in the Executor, never taken from the catalog or the user.
/// Only the developer-cache tools exist so far; the Windows system tools arrive with M5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolId {
    /// `npm cache clean --force`.
    NpmCacheClean,
    /// `pnpm store prune`.
    PnpmStorePrune,
    /// `yarn cache clean`.
    YarnCacheClean,
    /// `bun pm cache rm`.
    BunCacheRm,
    /// `pip cache purge`.
    PipCachePurge,
    /// `uv cache prune`.
    UvCachePrune,
    /// `dotnet nuget locals http-cache --clear`.
    DotnetNugetHttpCache,
    /// `dotnet nuget locals plugins-cache --clear`.
    DotnetNugetPluginsCache,
    /// `dotnet nuget locals global-packages --clear`.
    DotnetNugetGlobalPackages,
    /// `go clean -cache`.
    GoCleanCache,
    /// `go clean -modcache`.
    GoCleanModCache,
}

impl ToolId {
    /// Every tool, for exhaustive tests.
    pub const ALL: [ToolId; 11] = [
        ToolId::NpmCacheClean,
        ToolId::PnpmStorePrune,
        ToolId::YarnCacheClean,
        ToolId::BunCacheRm,
        ToolId::PipCachePurge,
        ToolId::UvCachePrune,
        ToolId::DotnetNugetHttpCache,
        ToolId::DotnetNugetPluginsCache,
        ToolId::DotnetNugetGlobalPackages,
        ToolId::GoCleanCache,
        ToolId::GoCleanModCache,
    ];

    /// The id used in catalog files.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ToolId::NpmCacheClean => "npm-cache-clean",
            ToolId::PnpmStorePrune => "pnpm-store-prune",
            ToolId::YarnCacheClean => "yarn-cache-clean",
            ToolId::BunCacheRm => "bun-cache-rm",
            ToolId::PipCachePurge => "pip-cache-purge",
            ToolId::UvCachePrune => "uv-cache-prune",
            ToolId::DotnetNugetHttpCache => "dotnet-nuget-http-cache",
            ToolId::DotnetNugetPluginsCache => "dotnet-nuget-plugins-cache",
            ToolId::DotnetNugetGlobalPackages => "dotnet-nuget-global-packages",
            ToolId::GoCleanCache => "go-clean-cache",
            ToolId::GoCleanModCache => "go-clean-modcache",
        }
    }

    /// Looks a catalog id up. Unknown ids are `None`, never a guess.
    #[must_use]
    pub fn parse(text: &str) -> Option<ToolId> {
        ToolId::ALL.into_iter().find(|t| t.as_str() == text)
    }
}

/// The Windows-managed storage areas a `system` rule may stand for (docs/CATALOG.md 2.8).
///
/// A `system` rule never names paths or commands. It names one of these, and the Executor's own
/// code decides what that area's report and action are (invariant S6). The text id is also the
/// rule's catalog id, so the Guard can check that a tool operation belongs to the rule asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemArea {
    /// The component store (WinSxS).
    ComponentStore,
    /// The component store, including making installed updates permanent.
    ComponentStoreResetBase,
    /// Old copies of drivers in the driver store.
    DriverStore,
    /// System Restore points.
    RestorePoints,
    /// The hibernation file.
    Hibernation,
    /// Space Windows reserves for updates.
    ReservedStorage,
    /// Windows Installer files that no program refers to (report only in M5).
    InstallerOrphans,
    /// `Windows.old` and the other upgrade leftovers (report only in M5).
    WindowsOld,
    /// The installer package cache (report only, always).
    PackageCache,
    /// The paging file (report only, always).
    Pagefile,
    /// The Delivery Optimization cache (files other PCs may fetch updates from).
    DeliveryOptimization,
}

impl SystemArea {
    /// Every area, for exhaustive tests.
    pub const ALL: [SystemArea; 11] = [
        SystemArea::ComponentStore,
        SystemArea::ComponentStoreResetBase,
        SystemArea::DriverStore,
        SystemArea::RestorePoints,
        SystemArea::Hibernation,
        SystemArea::ReservedStorage,
        SystemArea::InstallerOrphans,
        SystemArea::WindowsOld,
        SystemArea::PackageCache,
        SystemArea::Pagefile,
        SystemArea::DeliveryOptimization,
    ];

    /// The area's id as written in the catalog, which is also its rule id.
    #[must_use]
    pub fn rule_id(self) -> &'static str {
        match self {
            SystemArea::ComponentStore => "system.component-store",
            SystemArea::ComponentStoreResetBase => "system.component-store-resetbase",
            SystemArea::DriverStore => "system.driver-store",
            SystemArea::RestorePoints => "system.restore-points",
            SystemArea::Hibernation => "system.hibernation",
            SystemArea::ReservedStorage => "system.reserved-storage",
            SystemArea::InstallerOrphans => "system.installer-orphans",
            SystemArea::WindowsOld => "system.windows-old",
            SystemArea::PackageCache => "system.package-cache-report",
            SystemArea::Pagefile => "system.pagefile-report",
            SystemArea::DeliveryOptimization => "windows.delivery-optimization",
        }
    }

    /// Looks a catalog id up. Unknown ids are `None`, never a guess.
    #[must_use]
    pub fn parse(text: &str) -> Option<SystemArea> {
        SystemArea::ALL.into_iter().find(|a| a.rule_id() == text)
    }

    /// True for areas that only report and take no action in this version (docs/CATALOG.md 2.8,
    /// decision D22). Reserved storage is included: turning it off is not available yet.
    #[must_use]
    pub fn report_only(self) -> bool {
        matches!(
            self,
            SystemArea::InstallerOrphans
                | SystemArea::WindowsOld
                | SystemArea::PackageCache
                | SystemArea::Pagefile
                | SystemArea::ReservedStorage
        )
    }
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
    fn modes_are_parsed_from_their_exact_lower_case_names_only() {
        for mode in Mode::ALL {
            assert_eq!(Mode::parse(mode.as_str()), Some(mode));
        }
        for bad in ["", "Ask", "AUTO", " ask", "yes", "automatic"] {
            assert_eq!(Mode::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_mode_is_within_a_limit_when_it_is_not_stronger_than_it() {
        for mode in Mode::ALL {
            assert!(mode.within(mode));
            assert!(Mode::Off.within(mode));
            assert!(mode.within(Mode::Auto));
        }
        assert!(Mode::Ask.within(Mode::Ask));
        assert!(!Mode::Auto.within(Mode::Ask));
        assert!(!Mode::Auto.within(Mode::Off));
        assert!(!Mode::Ask.within(Mode::Off));
    }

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
    fn s6_tool_ids_round_trip_and_unknown_ones_are_not_guessed() {
        for tool in ToolId::ALL {
            assert_eq!(ToolId::parse(tool.as_str()), Some(tool));
        }
        assert_eq!(ToolId::parse("powershell"), None);
        assert_eq!(ToolId::parse("NPM-CACHE-CLEAN"), None);
        assert_eq!(ToolId::parse(""), None);
    }

    #[test]
    fn every_mode_is_listed() {
        assert_eq!(Mode::ALL.len(), 3);
    }

    #[test]
    fn tiers_and_modes_have_distinct_lower_case_names() {
        let tiers: Vec<&str> = Tier::ALL.iter().map(|t| t.as_str()).collect();
        assert_eq!(tiers, ["safe", "moderate", "system", "review"]);
        let modes: Vec<&str> = Mode::ALL.iter().map(|m| m.as_str()).collect();
        assert_eq!(modes, ["off", "ask", "auto"]);
    }
}
