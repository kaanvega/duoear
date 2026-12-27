//! On the windows-gnu target the GUI exe imports `WebView2Loader.dll`
//! dynamically (MSVC links the loader statically), and cargo does not put the
//! DLL beside the exe. This copies the x64 DLL of the `webview2-com-sys`
//! version named in Cargo.lock from the cargo registry sources into the
//! profile directory (next to the exe) and into `deps` (where `cargo test`
//! runs the unit-test binaries). Best effort: a missing DLL is only a warning.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.lock");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "gnu" {
        return;
    }
    if let Err(e) = copy_loader() {
        println!("cargo:warning=WebView2Loader.dll not copied ({e}); the GUI will not start without it beside the exe");
    }
}

fn copy_loader() -> Result<(), String> {
    let lock = std::fs::read_to_string("Cargo.lock").map_err(|e| format!("Cargo.lock: {e}"))?;
    let version = locked_version(&lock, "webview2-com-sys").ok_or("webview2-com-sys is not in Cargo.lock")?;

    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
            Some(PathBuf::from(home).join(".cargo"))
        })
        .ok_or("cannot find the cargo home")?;
    let registry = cargo_home.join("registry").join("src");
    let crate_dir = format!("webview2-com-sys-{version}");
    let arch_dir = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };
    let dll = std::fs::read_dir(&registry)
        .map_err(|e| format!("{}: {e}", registry.display()))?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().join(&crate_dir).join(arch_dir).join("WebView2Loader.dll"))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{crate_dir}/{arch_dir}/WebView2Loader.dll not found under {}", registry.display()))?;

    // OUT_DIR is target/<profile>/build/<package>-<hash>/out (older cargo) or
    // target/<profile>/build/<package>/<hash>/out (newer): the profile
    // directory is the parent of the `build` directory either way.
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let profile_dir = out_dir
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .ok_or("unexpected OUT_DIR layout")?;
    for dir in [profile_dir.to_path_buf(), profile_dir.join("deps")] {
        copy_into(&dll, &dir)?;
    }
    Ok(())
}

fn copy_into(dll: &Path, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let dest = dir.join("WebView2Loader.dll");
    // Skip identical copies so a running exe's DLL is not rewritten for nothing.
    if let (Ok(a), Ok(b)) = (std::fs::read(dll), std::fs::read(&dest)) {
        if a == b {
            return Ok(());
        }
    }
    std::fs::copy(dll, &dest).map(|_| ()).map_err(|e| format!("{}: {e}", dest.display()))
}

/// Version of package `name` from Cargo.lock text (first entry if several).
fn locked_version(lock: &str, name: &str) -> Option<String> {
    let header = format!("name = \"{name}\"");
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line.trim() == header {
            let v = lines.next()?.trim().strip_prefix("version = \"")?;
            return Some(v.trim_end_matches('"').to_string());
        }
    }
    None
}
