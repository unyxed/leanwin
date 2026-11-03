use super::*;
use std::collections::BTreeSet;

fn p(text: &str) -> CanonicalPath {
    CanonicalPath::from_lexical(&crate::path::LexicalPath::parse(text).unwrap()).unwrap()
}

fn list() -> ProtectedList {
    let system = SystemLayout {
        system_root: p("C:\\Windows"),
        program_files: vec![p("C:\\Program Files"), p("C:\\Program Files (x86)")],
        program_data: p("C:\\ProgramData"),
        users_root: p("C:\\Users"),
    };
    let extra = ExtraProtected {
        user_data_folders: vec![p("D:\\Docs")],
        leanwin_roots: vec![
            p("C:\\.leanwin"),
            p("C:\\Users\\testuser\\AppData\\Local\\LeanWin"),
        ],
        exclusions: vec![p("C:\\Games\\Keep")],
    };
    ProtectedList::new(&system, &extra).unwrap()
}

#[test]
fn text_checks_agree_with_path_checks_and_ignore_unusable_text() {
    let l = list();
    assert_eq!(
        l.check_text("C:\\Windows\\System32\\x.dll", Origin::UserReview)
            .map(|h| h.id),
        Some("system-root")
    );
    assert!(
        l.check_text("D:\\Docs\\thesis.pdf", Origin::UserReview)
            .is_none(),
        "user data is open to a user-approved review"
    );
    assert!(
        l.check_text("C:\\Temp\\a.tmp", Origin::UserReview)
            .is_none()
    );
    assert!(l.check_text("not a path", Origin::UserReview).is_none());
    assert!(l.check_text("C:\\a\\..\\b", Origin::UserReview).is_none());
}

fn rule(id: &str) -> RuleId {
    RuleId::new(id)
}

fn refused_by(list: &ProtectedList, path: &str, origin: Origin<'_>) -> Vec<&'static str> {
    list.refusing_ids(&p(path), origin)
}

/// One path per entry id. Each must be refused for an unrelated rule, with that entry named.
const ENTRY_CASES: &[(&str, &str)] = &[
    ("volume-root", "C:\\"),
    ("volume-root", "D:\\"),
    (
        "system-volume-information",
        "D:\\System Volume Information\\x",
    ),
    ("recycle-bin", "C:\\$Recycle.Bin\\S-1-5-21\\x"),
    ("recovery", "C:\\Recovery\\WindowsRE"),
    ("boot", "C:\\Boot\\BCD"),
    ("efi", "C:\\EFI\\Microsoft"),
    ("winre-agent", "C:\\$WinREAgent\\x"),
    ("sysreset", "C:\\$SysReset\\x"),
    ("pagefile", "C:\\pagefile.sys"),
    ("swapfile", "C:\\swapfile.sys"),
    ("hiberfil", "C:\\hiberfil.sys"),
    ("bootmgr", "C:\\bootmgr"),
    ("bootnxt", "C:\\BOOTNXT"),
    ("system-root", "C:\\Windows"),
    ("system-root", "C:\\Windows\\System32\\kernel32.dll"),
    ("system-root", "C:\\Windows\\SysWOW64\\x.dll"),
    ("system-root", "C:\\Windows\\WinSxS\\x"),
    ("system-root", "C:\\Windows\\servicing\\x"),
    ("system-root", "C:\\Windows\\Installer\\{GUID}\\x.msi"),
    ("system-root", "C:\\Windows\\Installer\\$PatchCache$\\x"),
    ("program-files", "C:\\Program Files"),
    ("program-files", "C:\\Program Files\\App\\a.exe"),
    ("program-files", "C:\\Program Files (x86)\\App"),
    ("program-data", "C:\\ProgramData"),
    ("program-data", "C:\\ProgramData\\App\\x"),
    (
        "program-data-microsoft",
        "C:\\ProgramData\\Microsoft\\Windows\\Start Menu",
    ),
    ("package-cache", "C:\\ProgramData\\Package Cache\\x"),
    ("users-folder", "C:\\Users"),
    ("profile-root", "C:\\Users\\testuser"),
    ("profile-root", "C:\\Users\\someone-else"),
    ("default-profile", "C:\\Users\\Default\\x"),
    ("public-profile", "C:\\Users\\Public\\Documents\\x"),
    ("all-users", "C:\\Users\\All Users\\x"),
    (
        "profile-credentials-roaming",
        "C:\\Users\\testuser\\AppData\\Roaming\\Microsoft\\Credentials\\x",
    ),
    (
        "profile-credentials-local",
        "C:\\Users\\testuser\\AppData\\Local\\Microsoft\\Credentials\\x",
    ),
    (
        "profile-dpapi",
        "C:\\Users\\testuser\\AppData\\Roaming\\Microsoft\\Protect\\S-1\\x",
    ),
    (
        "profile-crypto",
        "C:\\Users\\testuser\\AppData\\Roaming\\Microsoft\\Crypto\\RSA",
    ),
    (
        "profile-vault",
        "C:\\Users\\testuser\\AppData\\Local\\Microsoft\\Vault\\x",
    ),
    (
        "profile-windowsapps",
        "C:\\Users\\testuser\\AppData\\Local\\Microsoft\\WindowsApps\\x.exe",
    ),
    (
        "profile-start-menu",
        "C:\\Users\\testuser\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs",
    ),
    (
        "profile-packages",
        "C:\\Users\\testuser\\AppData\\Local\\Packages\\Some.App_8wekyb3d8bbwe",
    ),
    (
        "profile-usrclass",
        "C:\\Users\\testuser\\AppData\\Local\\Microsoft\\Windows\\UsrClass.dat",
    ),
    (
        "profile-usrclass",
        "C:\\Users\\testuser\\AppData\\Local\\Microsoft\\Windows\\UsrClass.dat.LOG1",
    ),
    ("registry-hive", "C:\\Users\\testuser\\NTUSER.DAT"),
    ("registry-hive", "C:\\Users\\testuser\\ntuser.ini"),
    ("registry-hive", "C:\\Users\\testuser\\NTUSER.DAT.LOG2"),
    (
        "user-documents",
        "C:\\Users\\testuser\\Documents\\report.docx",
    ),
    ("user-desktop", "C:\\Users\\testuser\\Desktop\\x"),
    ("user-pictures", "C:\\Users\\testuser\\Pictures\\x.jpg"),
    ("user-videos", "C:\\Users\\testuser\\Videos\\x.mp4"),
    ("user-music", "C:\\Users\\testuser\\Music\\x.mp3"),
    ("user-downloads", "C:\\Users\\testuser\\Downloads\\x.zip"),
    ("user-saved-games", "C:\\Users\\testuser\\Saved Games\\x"),
    ("user-onedrive", "C:\\Users\\testuser\\OneDrive"),
    (
        "user-onedrive",
        "C:\\Users\\testuser\\OneDrive - Contoso\\x",
    ),
    ("user-data-folder", "D:\\Docs"),
    ("user-data-folder", "D:\\Docs\\x\\y"),
    ("secret-folder", "C:\\Users\\testuser\\proj\\.git"),
    ("secret-folder", "D:\\code\\x\\.git\\objects\\ab"),
    ("secret-folder", "C:\\Users\\testuser\\.ssh\\id_ed25519"),
    ("secret-folder", "C:\\Users\\testuser\\.gnupg"),
    ("secret-folder", "C:\\Users\\testuser\\.aws\\credentials"),
    ("secret-folder", "C:\\Users\\testuser\\.azure\\x"),
    ("secret-folder", "C:\\Users\\testuser\\.kube\\config"),
    ("docker-config", "C:\\Users\\testuser\\.docker\\config.json"),
    ("password-vault", "D:\\x\\Passwords.kdbx"),
    (
        "virtual-disk",
        "C:\\Users\\testuser\\AppData\\Local\\Docker\\wsl\\data\\ext4.vhdx",
    ),
    ("virtual-disk", "D:\\vm\\disk.VHD"),
    ("leanwin-own-folder", "C:\\.leanwin\\quarantine\\s1\\1\\x"),
    (
        "leanwin-own-folder",
        "C:\\Users\\testuser\\AppData\\Local\\LeanWin\\journal\\s.jsonl",
    ),
    ("user-exclusion", "C:\\Games\\Keep"),
    ("user-exclusion", "C:\\Games\\Keep\\saves\\1.sav"),
];

#[test]
fn s2_every_protected_entry_refuses_its_paths_for_an_unrelated_rule() {
    let list = list();
    let unrelated = rule("browser.chrome-cache");
    let mut failures = Vec::new();
    for (id, path) in ENTRY_CASES {
        let hits = refused_by(&list, path, Origin::Rule(&unrelated));
        if !hits.contains(id) {
            failures.push(format!("{path}: expected {id}, got {hits:?}"));
        }
        if list.check(&p(path), Origin::Rule(&unrelated)).is_ok() {
            failures.push(format!("{path}: was allowed"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn s2_no_entry_in_the_list_goes_untested() {
    let list = list();
    let listed: BTreeSet<&str> = list.entries.iter().map(|e| e.id).collect();
    let tested: BTreeSet<&str> = ENTRY_CASES.iter().map(|(id, _)| *id).collect();
    assert_eq!(listed, tested);
    assert!(list.len() >= tested.len() && !list.is_empty());
}

#[test]
fn s2_case_and_spelling_do_not_matter() {
    let list = list();
    let r = rule("browser.chrome-cache");
    for path in [
        "c:\\WINDOWS\\system32\\x",
        "C:\\users\\TESTUSER\\documents\\a",
        "C:\\PROGRAM FILES\\x",
    ] {
        assert!(list.check(&p(path), Origin::Rule(&r)).is_err(), "{path}");
    }
}

#[test]
fn s2_the_review_origin_never_reaches_system_or_secret_paths() {
    let list = list();
    for (id, path) in ENTRY_CASES {
        let user_data = id.starts_with("user-") && *id != "user-exclusion";
        let result = list.check(&p(path), Origin::UserReview);
        if user_data {
            assert!(result.is_ok(), "review should reach {path}");
        } else {
            assert!(result.is_err(), "review must not reach {path} ({id})");
        }
    }
}

#[test]
fn s13_a_catalog_rule_never_reaches_user_data() {
    let list = list();
    let r = rule("shader.nvidia");
    for (id, path) in ENTRY_CASES.iter().filter(|(id, _)| id.starts_with("user-")) {
        assert!(
            list.check(&p(path), Origin::Rule(&r)).is_err(),
            "{path} ({id})"
        );
    }
}

#[test]
fn ordinary_cache_locations_are_not_protected() {
    let list = list();
    let r = rule("browser.chrome-cache");
    for path in [
        "C:\\Users\\testuser\\AppData\\Local\\Temp\\junk.tmp",
        "C:\\Users\\testuser\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Cache",
        "C:\\Users\\testuser\\AppData\\Local\\NVIDIA\\DXCache\\a.bin",
        "C:\\Users\\testuser\\AppData\\LocalLow\\NVIDIA\\PerDriverVersion\\DXCache",
        "D:\\Games\\Steam\\shadercache",
        "C:\\Windowsx\\notwindows",
        "C:\\Program Files Extra\\x",
        "C:\\Users\\testuser2x",
    ] {
        // "C:\\Users\\testuser2x" is a profile root and so protected; the others are free.
        let result = list.check(&p(path), Origin::Rule(&r));
        if path.ends_with("testuser2x") {
            assert!(result.is_err(), "{path}");
        } else {
            assert!(result.is_ok(), "{path} refused by {result:?}");
        }
    }
}

#[test]
fn carve_out_windows_temp_only_for_its_rule() {
    let list = list();
    let ok = rule("windows.temp");
    let other = rule("windows.wer");
    for path in ["C:\\Windows\\Temp", "C:\\Windows\\Temp\\a\\b.tmp"] {
        assert!(list.check(&p(path), Origin::Rule(&ok)).is_ok(), "{path}");
        assert!(
            list.check(&p(path), Origin::Rule(&other)).is_err(),
            "{path}"
        );
    }
    assert!(
        list.check(&p("C:\\Windows\\Tempx"), Origin::Rule(&ok))
            .is_err()
    );
    assert!(list.check(&p("C:\\Windows"), Origin::Rule(&ok)).is_err());
}

#[test]
fn carve_out_update_download_and_crash_dumps() {
    let list = list();
    let dl = rule("windows.update-download");
    assert!(
        list.check(
            &p("C:\\Windows\\SoftwareDistribution\\Download\\a"),
            Origin::Rule(&dl)
        )
        .is_ok()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\SoftwareDistribution\\DataStore\\a"),
            Origin::Rule(&dl)
        )
        .is_err()
    );
    assert!(
        list.check(&p("C:\\Windows\\SoftwareDistribution"), Origin::Rule(&dl))
            .is_err()
    );

    let mini = rule("crash.minidump");
    assert!(
        list.check(&p("C:\\Windows\\Minidump\\a.dmp"), Origin::Rule(&mini))
            .is_ok()
    );
    assert!(
        list.check(&p("C:\\Windows\\Minidump\\a.dmp"), Origin::Rule(&dl))
            .is_err()
    );

    let kernel = rule("crash.kernel");
    assert!(
        list.check(&p("C:\\Windows\\MEMORY.DMP"), Origin::Rule(&kernel))
            .is_ok()
    );
    assert!(
        list.check(&p("C:\\Windows\\memory.dmp.bak"), Origin::Rule(&kernel))
            .is_err()
    );

    let live = rule("crash.livekernel");
    assert!(
        list.check(
            &p("C:\\Windows\\LiveKernelReports\\WATCHDOG\\a.dmp"),
            Origin::Rule(&live)
        )
        .is_ok()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\LiveKernelReports\\WATCHDOG\\a.txt"),
            Origin::Rule(&live)
        )
        .is_err()
    );
    assert!(
        list.check(&p("C:\\Windows\\LiveKernelReports"), Origin::Rule(&live))
            .is_err()
    );
}

#[test]
fn carve_out_cbs_logs_only_the_named_files() {
    let list = list();
    let r = rule("windows.cbs-old-logs");
    assert!(
        list.check(
            &p("C:\\Windows\\Logs\\CBS\\CbsPersist_20200101.cab"),
            Origin::Rule(&r)
        )
        .is_ok()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\Logs\\CBS\\CBSPERSIST_1.LOG"),
            Origin::Rule(&r)
        )
        .is_ok()
    );
    assert!(
        list.check(&p("C:\\Windows\\Logs\\CBS\\CBS.log"), Origin::Rule(&r))
            .is_err()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\Logs\\CBS\\CbsPersist_1.txt"),
            Origin::Rule(&r)
        )
        .is_err()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\Logs\\Other\\CbsPersist_1.cab"),
            Origin::Rule(&r)
        )
        .is_err()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\Logs\\CBS\\sub\\CbsPersist_1.cab"),
            Origin::Rule(&r)
        )
        .is_err()
    );
}

#[test]
fn carve_out_installer_orphans_top_level_msi_and_msp_only() {
    let list = list();
    let r = rule("system.installer-orphans");
    assert!(
        list.check(&p("C:\\Windows\\Installer\\1a2b.msi"), Origin::Rule(&r))
            .is_ok()
    );
    assert!(
        list.check(&p("C:\\Windows\\Installer\\1a2b.MSP"), Origin::Rule(&r))
            .is_ok()
    );
    assert!(
        list.check(&p("C:\\Windows\\Installer\\1a2b.exe"), Origin::Rule(&r))
            .is_err()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\Installer\\{GUID}\\a.msi"),
            Origin::Rule(&r)
        )
        .is_err()
    );
    assert!(
        list.check(
            &p("C:\\Windows\\Installer\\$PatchCache$\\a.msi"),
            Origin::Rule(&r)
        )
        .is_err()
    );
    assert!(
        list.check(&p("C:\\Windows\\Installer"), Origin::Rule(&r))
            .is_err()
    );
}

#[test]
fn carve_out_program_data_cache_folders() {
    let list = list();
    // The machine-wide folders belong to their own administrator rule (D23); the per-user rule
    // `windows.wer` has no business under ProgramData and is refused there.
    let wer = rule("windows.wer-machine");
    let per_user = rule("windows.wer");
    for sub in ["ReportArchive", "ReportQueue", "Temp"] {
        let path = format!("C:\\ProgramData\\Microsoft\\Windows\\WER\\{sub}\\r1\\x.wer");
        assert!(
            list.check(&p(&path), Origin::Rule(&per_user)).is_err(),
            "{path}"
        );
    }
    for sub in ["ReportArchive", "ReportQueue", "Temp"] {
        let path = format!("C:\\ProgramData\\Microsoft\\Windows\\WER\\{sub}\\r1\\x.wer");
        assert!(list.check(&p(&path), Origin::Rule(&wer)).is_ok(), "{path}");
    }
    assert!(
        list.check(
            &p("C:\\ProgramData\\Microsoft\\Windows\\WER\\Other\\x"),
            Origin::Rule(&wer)
        )
        .is_err()
    );
    assert!(
        list.check(
            &p("C:\\ProgramData\\Microsoft\\Windows\\WER"),
            Origin::Rule(&wer)
        )
        .is_err()
    );
    // Any other rule is refused, even inside the carved-out folders.
    assert!(
        list.check(
            &p("C:\\ProgramData\\Microsoft\\Windows\\WER\\Temp\\x"),
            Origin::Rule(&rule("shader.nvidia"))
        )
        .is_err()
    );

    let nv = rule("versions.nvidia-installer");
    assert!(
        list.check(
            &p("C:\\ProgramData\\NVIDIA Corporation\\Downloader\\x"),
            Origin::Rule(&nv)
        )
        .is_ok()
    );
    assert!(
        list.check(
            &p("C:\\ProgramData\\NVIDIA Corporation\\Other\\x"),
            Origin::Rule(&nv)
        )
        .is_err()
    );
}

#[test]
fn carve_out_leftovers_only_strictly_inside_the_install_folders() {
    let list = list();
    let lo = rule("leftovers.program-files");
    for ok in [
        "C:\\Program Files\\OldApp",
        "C:\\Program Files (x86)\\OldApp\\data",
        "C:\\ProgramData\\OldApp",
        "C:\\Users\\testuser\\AppData\\Local\\Packages\\Gone.App_8wekyb3d8bbwe",
        "C:\\Users\\testuser\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Broken.lnk",
    ] {
        assert!(list.check(&p(ok), Origin::Rule(&lo)).is_ok(), "{ok}");
    }
    for bad in [
        "C:\\Program Files",
        "C:\\ProgramData",
        "C:\\ProgramData\\Microsoft\\Windows",
        "C:\\ProgramData\\Package Cache\\{GUID}\\setup.exe",
        "C:\\Windows\\OldApp",
        "C:\\Users\\testuser\\Documents\\OldApp",
        "C:\\Users\\testuser\\AppData\\Local\\Packages",
        "C:\\Users\\testuser\\AppData\\Roaming\\Microsoft\\Credentials\\x",
    ] {
        assert!(list.check(&p(bad), Origin::Rule(&lo)).is_err(), "{bad}");
    }
    // A rule that is not a leftovers rule gets none of these.
    let other = rule("temp.user");
    assert!(
        list.check(&p("C:\\Program Files\\OldApp"), Origin::Rule(&other))
            .is_err()
    );
}

#[test]
fn secrets_stay_protected_even_for_carved_out_rules_and_review() {
    let list = list();
    let lo = rule("leftovers.program-files");
    assert!(
        list.check(
            &p("C:\\Program Files\\OldApp\\.git\\config"),
            Origin::Rule(&lo)
        )
        .is_err()
    );
    assert!(
        list.check(
            &p("C:\\Program Files\\OldApp\\disk.vhdx"),
            Origin::Rule(&lo)
        )
        .is_err()
    );
    assert!(
        list.check(
            &p("C:\\Users\\testuser\\Documents\\proj\\.git\\x"),
            Origin::UserReview
        )
        .is_err()
    );
}

#[test]
fn rule_selectors_match_exactly_or_by_prefix() {
    assert!(RuleSel::Id("a.b").matches(&rule("a.b")));
    assert!(!RuleSel::Id("a.b").matches(&rule("a.bc")));
    assert!(RuleSel::Prefix("leftovers.").matches(&rule("leftovers.x")));
    assert!(!RuleSel::Prefix("leftovers.").matches(&rule("leftoversx")));
}
