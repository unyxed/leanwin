//! The checks one rule must pass before it becomes a [`Rule`].
//!
//! Why it exists: this is where the safety invariants meet the catalog. S9 (Auto only for safe
//! rules), S10 (undo unless a reason is documented), S6 (tools come from a fixed list) and the
//! "verified or disabled" rule (CLAUDE.md, hard rule 5) are each enforced by one function below,
//! and each function collects every problem it finds instead of stopping at the first.

use lw_core::{Mode, RuleId, SystemArea, Tier, ToolId};
use lw_safety::pattern_problem;

use crate::rule::{Explain, Kind, Rule};
use crate::schema::RawRule;
use crate::tokens::Tokens;

/// Longest allowed `explain.*` sentence, in characters.
pub const MAX_EXPLAIN_CHARS: usize = 200;

fn mode_rank(mode: Mode) -> u8 {
    match mode {
        Mode::Off => 0,
        Mode::Ask => 1,
        Mode::Auto => 2,
    }
}

fn parse_tier(text: &str) -> Option<Tier> {
    match text {
        "safe" => Some(Tier::Safe),
        "moderate" => Some(Tier::Moderate),
        "system" => Some(Tier::System),
        "review" => Some(Tier::Review),
        _ => None,
    }
}

fn parse_mode(text: &str) -> Option<Mode> {
    match text {
        "off" => Some(Mode::Off),
        "ask" => Some(Mode::Ask),
        "auto" => Some(Mode::Auto),
        _ => None,
    }
}

/// `group.name` style: two or more dot-separated parts of lower-case letters, digits and `-`.
fn id_is_well_formed(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('-')
                && !p.ends_with('-')
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// The part of a root after its token: empty, or `\folder\...` with no wildcards, `..` or
/// stream colon.
fn root_tail_problem(tail: &str) -> Option<&'static str> {
    if tail.is_empty() {
        return None;
    }
    if !tail.starts_with('\\') {
        Some("must continue with a backslash after the token")
    } else if tail.contains(['*', '?']) {
        Some("has a wildcard (patterns belong in `include`)")
    } else if tail.contains(':') || tail.contains('/') {
        Some("has a colon or forward slash")
    } else if tail.split('\\').any(|part| part == "..") {
        Some("contains ..")
    } else {
        None
    }
}

fn check_identity(raw: &RawRule, out: &mut Vec<String>) {
    if !id_is_well_formed(&raw.id) {
        out.push(format!(
            "`{}` is not a valid id (use lower-case parts joined by dots, like `shader.nvidia`)",
            raw.id
        ));
    }
    for (field, value) in [("name", &raw.name), ("group", &raw.group)] {
        if value.trim().is_empty() {
            out.push(format!("{field} is empty"));
        }
    }
}

fn check_explain(raw: &RawRule, out: &mut Vec<String>) -> Option<Explain> {
    let mut take = |field: &str, value: &Option<String>| -> Option<String> {
        match value.as_deref().map(str::trim) {
            None | Some("") => {
                out.push(format!("explain.{field} is missing"));
                None
            }
            Some(text) if text.chars().count() > MAX_EXPLAIN_CHARS => {
                out.push(format!(
                    "explain.{field} is longer than {MAX_EXPLAIN_CHARS} characters"
                ));
                None
            }
            Some(text) => Some(text.to_string()),
        }
    };
    let what = take("what", &raw.explain.what);
    let effect = take("effect", &raw.explain.effect);
    let returns = take("returns", &raw.explain.returns);
    Some(Explain {
        what: what?,
        effect: effect?,
        returns: returns?,
    })
}

/// Tier and modes (S9). Returns the parsed values when all three are understood.
fn check_modes(raw: &RawRule, out: &mut Vec<String>) -> Option<(Tier, Mode, Mode)> {
    let tier = parse_tier(&raw.tier);
    if tier.is_none() {
        out.push(format!("unknown tier `{}`", raw.tier));
    }
    let default_mode = parse_mode(&raw.default_mode);
    if default_mode.is_none() {
        out.push(format!("unknown default_mode `{}`", raw.default_mode));
    }
    let max_mode = parse_mode(&raw.max_mode);
    if max_mode.is_none() {
        out.push(format!("unknown max_mode `{}`", raw.max_mode));
    }
    if let (Some(default), Some(max)) = (default_mode, max_mode)
        && mode_rank(default) > mode_rank(max)
    {
        out.push("default_mode is stronger than max_mode".to_string());
    }
    // S9: unattended cleaning is for safe rules only.
    if let (Some(tier), Some(Mode::Auto)) = (tier, max_mode)
        && !tier.may_be_auto()
    {
        out.push("max_mode = \"auto\" is only allowed for tier \"safe\" (S9)".to_string());
    }
    if raw.auto_threshold_mb.is_some() && max_mode != Some(Mode::Auto) {
        out.push("auto_threshold_mb only makes sense when max_mode is \"auto\"".to_string());
    }
    Some((tier?, default_mode?, max_mode?))
}

/// How the rule finds candidates (S6 for tools).
fn check_kind(raw: &RawRule, out: &mut Vec<String>) -> Option<Kind> {
    match raw.kind.as_str() {
        "paths" => {
            if raw.tool.is_some() {
                out.push("a `paths` rule cannot name a tool".to_string());
            }
            if raw.roots.is_empty() {
                out.push("a `paths` rule needs at least one root".to_string());
            }
            Some(Kind::Paths)
        }
        "tool" => match raw.tool.as_deref() {
            None => {
                out.push("a `tool` rule must say which tool".to_string());
                None
            }
            Some(name) => {
                let tool = ToolId::parse(name);
                if tool.is_none() {
                    out.push(format!("tool `{name}` is not on the fixed list (S6)"));
                }
                tool.map(Kind::Tool)
            }
        },
        "system" => match raw.system.as_deref() {
            None => {
                out.push("a `system` rule must say which area".to_string());
                None
            }
            Some(name) => {
                let area = SystemArea::parse(name);
                if area.is_none() {
                    out.push(format!(
                        "system area `{name}` is not on the fixed list (S6)"
                    ));
                }
                if area.is_some_and(|a| a.rule_id() != raw.id) {
                    out.push(format!("a `system` rule's id must be its area `{name}`"));
                }
                if !raw.roots.is_empty() || raw.tool.is_some() {
                    out.push("a `system` rule names no roots or tool".to_string());
                }
                area.map(Kind::System)
            }
        },
        other => {
            out.push(format!("kind `{other}` is not supported yet"));
            None
        }
    }
}

/// What the rule claims (S1): roots, patterns and the programs that must be closed.
fn check_claims(raw: &RawRule, out: &mut Vec<String>) {
    for root in &raw.roots {
        match Tokens::split(root) {
            Ok((_, tail)) => {
                if let Some(why) = root_tail_problem(tail) {
                    out.push(format!("root `{root}` {why}"));
                }
            }
            Err(e) => out.push(e.to_string()),
        }
    }
    if raw.include.is_empty() {
        out.push("include is empty (a rule must claim something)".to_string());
    }
    for (field, patterns) in [("include", &raw.include), ("exclude", &raw.exclude)] {
        for pattern in patterns {
            if let Some(why) = pattern_problem(pattern) {
                out.push(format!("{field} pattern `{pattern}` {why}"));
            }
        }
    }
    for app in &raw.apps_closed {
        let is_exe = std::path::Path::new(app)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
        let plain = is_exe
            && app.len() > 4
            && !app.contains(['\\', '/', ':'])
            && app.to_lowercase() == *app;
        if !plain {
            out.push(format!(
                "apps_closed `{app}` must be a lower-case program name ending in .exe"
            ));
        }
    }
}

/// Undo versus direct delete (S10) and the admin need of system rules. Returns the trimmed
/// opt-out reason when one applies.
fn check_removal(raw: &RawRule, tier: Option<Tier>, out: &mut Vec<String>) -> Option<String> {
    let optout = raw
        .quarantine_optout_reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    if raw.quarantine_optout_reason.is_some() && optout.is_none() {
        out.push("quarantine_optout_reason is empty".to_string());
    }
    match tier {
        Some(Tier::Moderate) if !raw.quarantine && optout.is_none() => out.push(
            "a moderate rule with quarantine = false must give quarantine_optout_reason (S10)"
                .to_string(),
        ),
        Some(Tier::Review) if !raw.quarantine => {
            out.push("a review rule must quarantine (S10)".to_string());
        }
        _ => {}
    }
    if optout.is_some() && (tier != Some(Tier::Moderate) || raw.quarantine) {
        out.push(
            "quarantine_optout_reason only belongs on a moderate rule with quarantine = false"
                .to_string(),
        );
    }
    if tier == Some(Tier::System) && !raw.admin {
        out.push("a system rule needs admin = true".to_string());
    }
    optout.map(str::to_string)
}

/// CLAUDE.md hard rule 5: a rule is on only if its claim was checked and the source recorded.
fn check_status(raw: &RawRule, out: &mut Vec<String>) {
    if raw.enabled && !raw.verified {
        out.push("an enabled rule must be verified (or ship with enabled = false)".to_string());
    }
    if raw.enabled && raw.evidence.trim().is_empty() {
        out.push("an enabled rule must record its evidence".to_string());
    }
    if !raw.enabled && raw.note.trim().is_empty() {
        out.push("a disabled rule must say why in `note`".to_string());
    }
}

/// The extra rules for the system tier: it exists only for official Windows tools (S6), and an
/// unproven system rule starts switched off (decision D22).
fn check_system(
    raw: &RawRule,
    tier: Option<Tier>,
    max_mode: Option<Mode>,
    kind: Option<Kind>,
    out: &mut Vec<String>,
) {
    match (kind, tier) {
        (Some(Kind::System(_)), Some(t)) if t != Tier::System => {
            out.push("a `system` rule must have tier \"system\"".to_string());
        }
        (Some(Kind::Paths | Kind::Tool(_)), Some(Tier::System)) => out.push(
            "tier \"system\" is only for `system` rules; the Guard refuses file actions at that              tier (S6)"
                .to_string(),
        ),
        _ => {}
    }
    if let Some(Kind::System(area)) = kind {
        let wanted = if area.report_only() {
            Mode::Off
        } else {
            Mode::Ask
        };
        if max_mode.is_some_and(|m| m != wanted) {
            out.push(format!(
                "this system area needs max_mode = \"{}\"",
                if area.report_only() { "off" } else { "ask" }
            ));
        }
        if !raw.verified && raw.default_mode != "off" {
            out.push("an unverified system rule must default to \"off\" (D22)".to_string());
        }
    }
}

/// Checks one raw rule completely and returns every problem found.
pub(crate) fn check_rule(raw: RawRule) -> Result<Rule, Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    check_identity(&raw, &mut out);
    let modes = check_modes(&raw, &mut out);
    let explain = check_explain(&raw, &mut out);
    let kind = check_kind(&raw, &mut out);
    check_claims(&raw, &mut out);
    let optout = check_removal(&raw, modes.map(|m| m.0), &mut out);
    check_status(&raw, &mut out);
    check_system(&raw, modes.map(|m| m.0), modes.map(|m| m.2), kind, &mut out);

    match (modes, explain, kind) {
        (Some((tier, default_mode, max_mode)), Some(explain), Some(kind)) if out.is_empty() => {
            Ok(Rule {
                id: RuleId::new(raw.id),
                name: raw.name,
                group: raw.group,
                tier,
                default_mode,
                max_mode,
                admin: raw.admin,
                explain,
                kind,
                roots: raw.roots,
                include: raw.include,
                exclude: raw.exclude,
                min_age_hours: raw.min_age_hours,
                apps_closed: raw.apps_closed,
                auto_threshold_mb: raw.auto_threshold_mb,
                quarantine: raw.quarantine,
                quarantine_optout_reason: optout,
                evidence: raw.evidence,
                verified: raw.verified,
                enabled: raw.enabled,
                note: raw.note,
            })
        }
        _ => {
            if out.is_empty() {
                out.push("rule could not be built".to_string());
            }
            Err(out)
        }
    }
}
