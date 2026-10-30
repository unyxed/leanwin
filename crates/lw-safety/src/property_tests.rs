//! Property tests: random compositions of path pieces must never get past the protected list.
//!
//! The pieces are the nasty ones from the adversarial corpus (`..`, `.git`, odd casing, trailing
//! dots and spaces, mixed slashes, `\\?\` prefixes). A separate, deliberately simple "oracle"
//! says which of the resulting paths are protected; the Guard must refuse every one of them, even
//! though the test rule claims all of `C:\` and confinement is off.

use std::collections::HashSet;
use std::sync::OnceLock;

use lw_core::{Mode, RuleId, Tier};
use lw_win::fs::FileFacts;
use proptest::prelude::*;

use crate::action::{Action, ItemIdentity};
use crate::canonical::CanonicalPath;
use crate::claim::Patterns;
use crate::confine::Confinement;
use crate::guard::{GuardContext, Limits, Requester, RuleMeta, TargetFacts, Usage, authorize};
use crate::path::LexicalPath;
use crate::protected::{ExtraProtected, ProtectedList, SystemLayout};

const PIECES: &[&str] = &[
    "..",
    ".",
    "Windows",
    "System32",
    "SysWOW64",
    "WinSxS",
    "Users",
    "testuser",
    "other",
    "Default",
    "Public",
    "All Users",
    "Documents",
    "Desktop",
    "Pictures",
    "Downloads",
    "OneDrive",
    "OneDrive - Contoso",
    "AppData",
    "Local",
    "Roaming",
    "Microsoft",
    "Credentials",
    "Protect",
    "Crypto",
    "Temp",
    "Packages",
    ".git",
    ".ssh",
    ".gnupg",
    "config",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "Package Cache",
    "$Recycle.Bin",
    "System Volume Information",
    "Recovery",
    "Boot",
    "pagefile.sys",
    "hiberfil.sys",
    "NTUSER.DAT",
    "ntuser.ini",
    "vault.kdbx",
    "disk.vhdx",
    "notes.txt",
    "cache",
    "junk.tmp",
    "x",
    "é",
    "日本語",
];

fn p(text: &str) -> CanonicalPath {
    CanonicalPath::from_lexical(&LexicalPath::parse(text).unwrap()).unwrap()
}

/// A Guard context with confinement off and a rule that claims everything on `C:`.
fn setup() -> &'static (GuardContext, RuleMeta) {
    static SETUP: OnceLock<(GuardContext, RuleMeta)> = OnceLock::new();
    SETUP.get_or_init(|| {
        let system = SystemLayout {
            system_root: p("C:\\Windows"),
            program_files: vec![p("C:\\Program Files"), p("C:\\Program Files (x86)")],
            program_data: p("C:\\ProgramData"),
            users_root: p("C:\\Users"),
        };
        let ctx = GuardContext {
            protected: ProtectedList::new(&system, &ExtraProtected::default()).unwrap(),
            confinement: Confinement::off_for_test(),
            elevated: true,
            now: 0,
            limits: Limits::standard(),
            large_run_confirmed: HashSet::new(),
        };
        let meta = RuleMeta {
            id: RuleId::new("test.property"),
            tier: Tier::Safe,
            mode: Mode::Ask,
            max_mode: Mode::Auto,
            roots: vec![p("C:\\")],
            include: Patterns::new(&["**/*"]).unwrap(),
            exclude: Patterns::none(),
            needs_admin: false,
            min_age_ticks: None,
            quarantine_optout: false,
            allow_link_target: false,
        };
        (ctx, meta)
    })
}

fn regular_file() -> FileFacts {
    FileFacts {
        attributes: 0x20,
        reparse_tag: 0,
        volume_serial: 1,
        file_id: 1,
        size: 1,
        allocated: 1,
        links: 1,
        last_write: 1,
        is_dir: false,
        delete_pending: false,
    }
}

/// True if the Guard says yes to deleting `path` as the test rule.
fn authorized(path: &CanonicalPath) -> bool {
    let (ctx, meta) = setup();
    let facts = TargetFacts {
        final_path: path.clone(),
        file: regular_file(),
    };
    let identity = ItemIdentity::from_facts(path.clone(), &facts.file);
    authorize(
        ctx,
        &mut Usage::default(),
        &Action::Delete(identity),
        Requester::Rule(meta),
        &facts,
    )
    .is_ok()
}

/// A hand-written description of what must be protected on `C:`. It is a subset of the real list
/// and shares no code with it, so agreeing with it is evidence, not an echo.
// Names are lower-cased on the next lines, so the plain `ends_with` checks are case-correct.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
fn oracle_protected(path: &CanonicalPath) -> bool {
    let parts: Vec<String> = path
        .components()
        .iter()
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let Some(first) = parts.first() else {
        return true; // the volume root
    };
    let always = [
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "$recycle.bin",
        "system volume information",
        "recovery",
        "boot",
        "efi",
        "$winreagent",
        "$sysreset",
        "pagefile.sys",
        "swapfile.sys",
        "hiberfil.sys",
        "bootmgr",
        "bootnxt",
    ];
    if always.contains(&first.as_str()) {
        return true;
    }
    let secret_dirs = [".git", ".ssh", ".gnupg", ".aws", ".azure", ".kube"];
    if parts.iter().any(|c| secret_dirs.contains(&c.as_str())) {
        return true;
    }
    let last = parts.last().map_or("", String::as_str);
    if last.ends_with(".kdbx")
        || last.ends_with(".vhdx")
        || last.ends_with(".vhd")
        || last.starts_with("ntuser.")
    {
        return true;
    }
    if first == "users" {
        if parts.len() <= 2 {
            return true; // the users folder and every profile root
        }
        if ["default", "public", "all users"].contains(&parts[1].as_str()) {
            return true;
        }
        let user_data = [
            "documents",
            "desktop",
            "pictures",
            "videos",
            "music",
            "downloads",
            "saved games",
        ];
        if user_data.contains(&parts[2].as_str()) || parts[2].starts_with("onedrive") {
            return true;
        }
        if parts.len() >= 6
            && parts[2] == "appdata"
            && parts[4] == "microsoft"
            && ["credentials", "protect", "crypto", "vault"].contains(&parts[5].as_str())
        {
            return true;
        }
    }
    false
}

fn piece() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => prop::sample::select(PIECES).prop_map(str::to_string),
        1 => "[A-Za-z0-9 ._~$()-]{1,10}",
    ]
}

/// Optionally upper-cases a piece or adds trailing dots/spaces, the way a hostile path might.
fn decorated() -> impl Strategy<Value = String> {
    (piece(), 0u8..6).prop_map(|(text, how)| match how {
        1 => text.to_uppercase(),
        2 => text.to_lowercase(),
        3 => format!("{text}."),
        4 => format!("{text} "),
        _ => text,
    })
}

fn composed_path() -> impl Strategy<Value = String> {
    let prefix = prop::sample::select(vec!["C:\\", "c:\\", "C:/", "\\\\?\\C:\\", "//?/C:/"]);
    let separator = prop::sample::select(vec!["\\", "/", "\\\\"]);
    (
        prefix,
        prop::collection::vec((decorated(), separator), 0..9),
    )
        .prop_map(|(prefix, parts)| {
            let mut text = prefix.to_string();
            for (i, (piece, sep)) in parts.iter().enumerate() {
                if i > 0 {
                    text.push_str(sep);
                }
                text.push_str(piece);
            }
            text
        })
}

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 10_000,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn s2_no_composed_path_that_lands_in_a_protected_place_is_ever_authorized(text in composed_path()) {
        if let Ok(lexical) = LexicalPath::parse(&text)
            && !lexical.needs_resolution()
        {
            let canonical = CanonicalPath::from_lexical(&lexical).unwrap();
            if oracle_protected(&canonical) {
                prop_assert!(!authorized(&canonical), "authorized {canonical} (from {text:?})");
            }
        }
    }

    #[test]
    fn s5_parsing_never_panics_and_a_parsed_path_reparses_to_itself(text in "\\PC{0,60}") {
        if let Ok(first) = LexicalPath::parse(&text) {
            prop_assert_eq!(LexicalPath::parse(&first.to_string()), Ok(first));
        }
    }

    #[test]
    fn s5_composed_paths_reparse_to_themselves(text in composed_path()) {
        if let Ok(first) = LexicalPath::parse(&text) {
            prop_assert_eq!(LexicalPath::parse(&first.to_string()), Ok(first));
        }
    }
}

/// The property tests above would pass trivially if the generator never produced anything the
/// Guard accepts or anything protected. This checks that both kinds really occur.
#[test]
fn the_generator_produces_both_protected_and_allowed_paths() {
    let allowed = p("C:\\Users\\testuser\\AppData\\Local\\Temp\\junk.tmp");
    assert!(
        authorized(&allowed),
        "an ordinary cache path must be authorized"
    );
    assert!(!oracle_protected(&allowed));

    for protected in [
        "C:\\Windows\\System32\\x.dll",
        "C:\\Users\\testuser\\Documents\\a.docx",
        "C:\\Users\\testuser\\proj\\.git\\config",
        "C:\\Program Files (x86)\\App\\a.exe",
        "C:\\",
    ] {
        let path = p(protected);
        assert!(oracle_protected(&path), "{protected}");
        assert!(!authorized(&path), "{protected}");
    }
}
