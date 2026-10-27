//! Embeds the Windows manifest (asInvoker, long paths, UTF-8 code page) and the version resource
//! into `leanwin.exe`. The version numbers come from Cargo.toml so there is one source of truth.

use std::process::ExitCode;

fn main() -> ExitCode {
    let macros = [
        format!("VER_MAJOR={}", env!("CARGO_PKG_VERSION_MAJOR")),
        format!("VER_MINOR={}", env!("CARGO_PKG_VERSION_MINOR")),
        format!("VER_PATCH={}", env!("CARGO_PKG_VERSION_PATCH")),
        format!("VER_STR=\"{}\"", env!("CARGO_PKG_VERSION")),
    ];
    match embed_resource::compile("resources/leanwin.rc", macros).manifest_required() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: could not embed the Windows resources: {e}");
            ExitCode::FAILURE
        }
    }
}
