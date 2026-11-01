//! `cargo xtask fixtures`: builds a throw-away NTFS test volume and proves the MFT reader on it.
//!
//! Why it exists: the MFT reader can only be trusted if it agrees with Windows on a real NTFS
//! volume full of awkward cases (hard links, junctions, alternate data streams, sparse and
//! compressed files, hidden and system files, very long paths, unicode names, a fragmented
//! file, many tiny files that live inside the table). This command creates a virtual disk
//! (VHDX) **under `target/fixtures/`**, formats and fills it, runs the cross-validation test
//! (`crates/lw-scan/tests/mft_real.rs`: MFT result against the folder walker, folder by folder),
//! and detaches the disk again. It never touches any real drive: diskpart is only ever pointed at
//! the VHDX file it just created (`select vdisk file=...`, never `select disk`).
//!
//! Needs an elevated terminal (raw volume access and diskpart). `--big` fills 300,000 files.

// Test data values are small and bounded by construction.
#![allow(clippy::cast_possible_truncation)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};

const LABEL: &str = "LWMFT";
const SIZE_MB: u32 = 2048;

pub fn run(root: &Path, args: &[String]) -> Result<ExitCode> {
    let big = args.iter().any(|a| a == "--big");
    if !is_elevated() {
        println!(
            "This needs an elevated terminal (Run as administrator): it creates a virtual disk and\n\
             reads its file table. Open PowerShell as administrator in this folder and run\n\
             `cargo xtask fixtures` again. Nothing was changed."
        );
        return Ok(ExitCode::from(2));
    }
    let dir = root.join("target").join("fixtures");
    fs::create_dir_all(&dir)?;
    let vhdx = dir.join("mft-test.vhdx");
    detach(&vhdx); // a leftover from an interrupted run
    if vhdx.exists() {
        fs::remove_file(&vhdx).context("could not remove the old test disk")?;
    }

    println!(
        "== creating a {SIZE_MB} MB virtual disk at {} ==",
        vhdx.display()
    );
    diskpart(
        &dir,
        &format!(
            "create vdisk file=\"{v}\" maximum={SIZE_MB} type=expandable\n\
             select vdisk file=\"{v}\"\nattach vdisk\ncreate partition primary\n\
             format fs=ntfs quick label={LABEL}\nassign\n",
            v = vhdx.display()
        ),
    )?;
    let outcome = (|| -> Result<bool> {
        let letter = find_letter()?;
        println!("== the test volume is {letter}: ==");
        println!(
            "== filling it ({} files) ==",
            if big { "300,000" } else { "about 25,000" }
        );
        populate(&PathBuf::from(format!("{letter}:\\")), big)?;
        println!("== comparing the file table with the folder walker ==");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let status = Command::new(cargo)
            .args([
                "test",
                "-p",
                "lw-scan",
                "--test",
                "mft_real",
                "--release",
                "--",
                "--ignored",
                "--nocapture",
            ])
            .env("LEANWIN_MFT_DRIVE", letter.to_string())
            .env("LEANWIN_MFT_FIXTURE", "1")
            .current_dir(root)
            .status()
            .context("could not start cargo")?;
        Ok(status.success())
    })();
    detach(&vhdx);
    match outcome {
        Ok(true) => {
            println!("\nPASSED: the MFT reader agrees with the folder walker on every folder.");
            Ok(ExitCode::SUCCESS)
        }
        Ok(false) => {
            println!("\nFAILED: see the differences above.");
            Ok(ExitCode::from(1))
        }
        Err(e) => Err(e),
    }
}

fn is_elevated() -> bool {
    Command::new("net")
        .arg("session")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn diskpart(dir: &Path, script: &str) -> Result<()> {
    let file = dir.join("diskpart.txt");
    fs::write(&file, script)?;
    let out = Command::new("diskpart").arg("/s").arg(&file).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || text.contains("DiskPart has encountered an error") {
        bail!("diskpart failed:\n{text}");
    }
    Ok(())
}

/// Detaches the test disk; quiet when it is not attached.
fn detach(vhdx: &Path) {
    if !vhdx.exists() {
        return;
    }
    let dir = vhdx.parent().unwrap_or(Path::new("."));
    let _ = diskpart(
        dir,
        &format!(
            "select vdisk file=\"{v}\"\ndetach vdisk\n",
            v = vhdx.display()
        ),
    );
}

fn find_letter() -> Result<char> {
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Volume -FileSystemLabel {LABEL}).DriveLetter"),
        ])
        .output()?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .context("the test volume did not get a drive letter")
}

fn tool(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program).args(args).output()?;
    if !out.status.success() {
        bail!(
            "{program} {args:?} failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

/// Fills the volume with the awkward cases.
// A flat list of independent cases reads better than ten tiny functions.
#[allow(clippy::too_many_lines)]
fn populate(base: &Path, big: bool) -> Result<()> {
    let sizes: [usize; 9] = [0, 1, 300, 700, 1500, 4096, 5000, 70_000, 1_000_000];

    // Plain tree, mixing sizes that live inside the record (resident) and outside.
    let (dirs, per_dir) = if big { (3000, 100) } else { (250, 100) };
    for d in 0..dirs {
        let dir = base.join("tree").join(format!("d{d:04}"));
        fs::create_dir_all(&dir)?;
        for f in 0..per_dir {
            let size = sizes[(d + f) % sizes.len()];
            // Large ones only in a few folders, to keep the fill quick.
            let size = if size > 5000 && f % 20 != 0 {
                700
            } else {
                size
            };
            fs::write(
                dir.join(format!("f{f:03}.dat")),
                vec![(f % 251) as u8; size],
            )?;
        }
    }

    // Unicode names, an empty folder, an empty file.
    let uni = base.join("unicode-ünï-文件-😀");
    fs::create_dir_all(uni.join("empty-folder"))?;
    fs::write(uni.join("naïve café 文件.txt"), b"unicode")?;
    fs::write(uni.join("zero.bin"), b"")?;

    // A path longer than 260 characters.
    let mut deep = PathBuf::from(format!("\\\\?\\{}deep", base.display()));
    for i in 0..30 {
        deep.push(format!("level-{i:02}-with-a-longish-name"));
    }
    fs::create_dir_all(&deep)?;
    fs::write(deep.join("bottom.txt"), b"deep")?;

    // Hard links: one file under four names in four folders.
    let hl = base.join("hardlinks");
    for d in ["a", "b", "c", "d"] {
        fs::create_dir_all(hl.join(d))?;
    }
    fs::write(hl.join("a").join("original.bin"), vec![7u8; 300_000])?;
    for d in ["b", "c", "d"] {
        fs::hard_link(
            hl.join("a").join("original.bin"),
            hl.join(d).join(format!("link-{d}.bin")),
        )?;
    }

    // Links that must not be followed.
    let links = base.join("links");
    fs::create_dir_all(&links)?;
    let target = base.join("tree").join("d0000");
    tool(
        "cmd",
        &[
            "/C",
            "mklink",
            "/J",
            &links.join("junction").to_string_lossy(),
            &target.to_string_lossy(),
        ],
    )?;
    tool(
        "cmd",
        &[
            "/C",
            "mklink",
            "/D",
            &links.join("dirlink").to_string_lossy(),
            &target.to_string_lossy(),
        ],
    )?;
    tool(
        "cmd",
        &[
            "/C",
            "mklink",
            &links.join("filelink").to_string_lossy(),
            &target.join("f001.dat").to_string_lossy(),
        ],
    )?;

    // Alternate data streams (the walker and the MFT both count the main stream only).
    let ads = base.join("streams");
    fs::create_dir_all(&ads)?;
    let main = ads.join("file.txt");
    fs::write(&main, b"main stream")?;
    fs::write(format!("{}:hidden", main.display()), vec![1u8; 50_000])?;

    // A sparse file: 1 MB written, then 99 MB left unallocated.
    let sparse = base.join("sparse");
    fs::create_dir_all(&sparse)?;
    let sp = sparse.join("s.bin");
    fs::write(&sp, vec![9u8; 1_000_000])?;
    let sp_text = sp.to_string_lossy().into_owned();
    tool("fsutil", &["sparse", "setflag", &sp_text])?;
    tool("fsutil", &["file", "seteof", &sp_text, "104857600"])?;

    // Compressed files.
    let comp = base.join("compressed");
    fs::create_dir_all(&comp)?;
    for i in 0..20 {
        fs::write(
            comp.join(format!("c{i}.txt")),
            "compress me ".repeat(20_000),
        )?;
    }
    tool("compact", &["/c", &format!("/s:{}", comp.display()), "/q"])?;

    // Hidden, system and read-only files.
    let attrs = base.join("attributes");
    fs::create_dir_all(&attrs)?;
    for (name, flags) in [
        ("hidden.txt", "+h"),
        ("system.dat", "+s"),
        ("readonly.txt", "+r"),
    ] {
        let p = attrs.join(name);
        fs::write(&p, vec![3u8; 3000])?;
        tool("attrib", &[flags, &p.to_string_lossy()])?;
    }

    // A fragmented file: two files grown in turns so their clusters interleave.
    let frag = base.join("fragmented");
    fs::create_dir_all(&frag)?;
    {
        use std::io::Write;
        let mut a = fs::File::create(frag.join("a.bin"))?;
        let mut b = fs::File::create(frag.join("b.bin"))?;
        for i in 0..600u32 {
            a.write_all(&vec![(i % 200) as u8; 8192])?;
            b.write_all(&vec![(i % 100) as u8; 8192])?;
            a.flush()?;
            b.flush()?;
        }
    }
    Ok(())
}
