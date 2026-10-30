# LeanWin

A terminal app that keeps Windows lean: a WizTree-style space analyzer plus a cleaner that knows
exactly what's safe to remove, asks before anything risky, and keeps an undo copy.

> This repo starts as a **spec for Claude Code** to build. You (the owner) don't need to read
> anything below "Setup" unless you want to. Claude Code reads `CLAUDE.md` and `docs/`.

## What's in here

| File                   | For         | What it is                                                        |
| ---------------------- | ----------- | ----------------------------------------------------------------- |
| `CLAUDE.md`            | Claude Code | Rules of the project, workflow, commands                          |
| `docs/SAFETY.md`       | both        | The promises: what LeanWin can never do. The most important file  |
| `docs/PRODUCT.md`      | both        | Every screen and feature                                          |
| `docs/CATALOG.md`      | Claude Code | Everything it knows how to clean, and how                         |
| `docs/ARCHITECTURE.md` | Claude Code | How the code is organized                                         |
| `docs/TESTING.md`      | Claude Code | How it proves things work (Windows Sandbox, etc.)                 |
| `docs/ROADMAP.md`      | both        | Milestones M0–M9, each with "done when"                           |
| `docs/DECISIONS.md`    | both        | What we decided and why                                           |
| `.claude/`             | Claude Code | Permissions + a hook that blocks cleanup commands on your real PC |

---

## Setup (once, ~20 minutes)

Run these in **PowerShell** (normal, not admin, unless noted).

1. **Install the build tools**

    ```powershell
    winget install Git.Git
    winget install Rustlang.Rustup
    winget install Microsoft.VisualStudio.2022.BuildTools --override "--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --passive --wait"
    ```

    (A newer Build Tools version is fine too. What matters is the "Desktop development with C++" /
    VCTools workload.) Then close and reopen PowerShell and run:

    ```powershell
    rustup default stable-x86_64-pc-windows-msvc
    cargo --version
    ```

2. **Check Windows Sandbox works.** You already enabled it. Open Start → _Windows Sandbox_, and a
   clean Windows desktop should appear. Close it. Then check the command-line tool:

    ```powershell
    wsb --help
    ```

    If `wsb` isn't found, that's OK. Claude Code falls back to the older method.

3. **Put the project somewhere permanent** (not Downloads), e.g. `C:\dev\leanwin`, then:

    ```powershell
    cd C:\dev\leanwin
    git init -b main
    git add .
    git commit -m "docs: initial LeanWin spec"
    ```

    Optional: create an empty **private** GitHub repo (`leanwin`) and push to it, so CI can run.
    Make it public when you're ready to share (M9).

4. **Start Claude Code in that folder** and paste the kickoff prompt below.

---

## Running LeanWin

Build the release version once, then run it from a Windows Terminal window (the screens need a
terminal; run just `leanwin`):

```powershell
cargo build --release
.\target\release\leanwin.exe
```

To type `leanwin` from any folder, put the folder that holds `leanwin.exe` on your PATH (this
changes only your own user, no admin needed). Open a **new** terminal window afterwards:

```powershell
$dir = (Resolve-Path .\target\release).Path
[Environment]::SetEnvironmentVariable("Path", "$([Environment]::GetEnvironmentVariable('Path','User'));$dir", "User")
```

A normal `cargo run` or debug build is a development build: it can look at everything but changes
nothing real. Only the release build cleans for real, so try it on a few safe items first, with the
undo store (History, then Undo store) as your safety net.

---

## Kickoff prompt (first session)

```
Read CLAUDE.md and every file in docs/ fully before doing anything.
Then: (1) tell me in plain words, in under 15 lines, what you understood we're building and
what you will never do on this PC; (2) list any questions or contradictions you found in the
docs; (3) start milestone M0. Stop at the end of M0 with the report and acceptance checklist.
```

## Prompts for later sessions

- Continue: `Read CLAUDE.md and docs/reports/PROGRESS.md, then continue.`
- After you've accepted a milestone: `M1 accepted. Start M2.`
- If something in acceptance didn't match: describe what you saw, in your own words. Claude
  turns it into a test and fixes it.
- Ask for a check-up any time: `Run cargo xtask check and cargo xtask sandbox and tell me the results in plain words.`

## What you'll be asked to do

Only three kinds of things:

1. **Answer product questions** when the docs don't cover something.
2. **Run an admin command** now and then (read-only reports like DISM's component-store analysis),
   because Claude Code itself runs without admin.
3. **Acceptance checklist** at the end of each milestone: a few minutes of using the app.

## Expect

The full plan is large (analyzer with an NTFS MFT reader, safety core, dozens of rules, leftovers,
duplicates, system cleanup). Plan for many sessions spread over weeks. Each milestone leaves you
with something working, and M3 is the first one you'll actually _use_ in the TUI.
