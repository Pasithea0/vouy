use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_zig() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("ZIG_EXE") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    if Command::new("zig").arg("version").output().is_ok_and(|o| o.status.success()) {
        return Some(PathBuf::from("zig"));
    }
    // Check common user-local Zig installations on Windows/Unix
    if let Ok(home) = env::var("USERPROFILE").or_else(|_| env::var("HOME")) {
        let bin_dir = Path::new(&home).join("bin");
        if let Ok(entries) = std::fs::read_dir(&bin_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let candidate = if cfg!(windows) { p.join("zig.exe") } else { p.join("zig") };
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(glide_zig_linked)");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let zig_dir = manifest_dir.join("../../native/glide-zig");

    for rel in [
        "build.zig",
        "include/glide_native_abi.h",
        "src/ffi.zig",
        "src/pixel.zig",
        "src/capture.zig",
        "src/input.zig",
    ] {
        println!("cargo:rerun-if-changed={}", zig_dir.join(rel).display());
    }
    println!("cargo:rerun-if-env-changed=ZIG_EXE");
    println!("cargo:rerun-if-env-changed=GLIDE_DISABLE_ZIG");

    if env::var("GLIDE_DISABLE_ZIG").is_ok() {
        println!("cargo:warning=glide-native: GLIDE_DISABLE_ZIG set, using pure-Rust fallback");
        return;
    }

    let Some(zig_bin) = find_zig() else {
        println!("cargo:warning=glide-native: zig compiler not found; compiling with pure-Rust ABI fallback");
        return;
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let zig_prefix = out_dir.join("zig-out");
    let zig_cache = out_dir.join("zig-cache");
    let rust_target = env::var("TARGET").unwrap_or_default();
    let zig_target = match rust_target.as_str() {
        "x86_64-pc-windows-msvc" => Some("x86_64-windows-msvc"),
        "aarch64-pc-windows-msvc" => Some("aarch64-windows-msvc"),
        "x86_64-pc-windows-gnu" => Some("x86_64-windows-gnu"),
        _ => None,
    };

    let mut cmd = Command::new(&zig_bin);
    cmd.current_dir(&zig_dir).args([
        "build",
        "-Doptimize=ReleaseFast",
        "--prefix",
        &zig_prefix.to_string_lossy(),
        "--cache-dir",
        &zig_cache.to_string_lossy(),
    ]);
    if let Some(zt) = zig_target {
        cmd.arg(format!("-Dtarget={zt}"));
    }
    let status = cmd.status();

    match status {
        Ok(s) if s.success() => {
            let lib_dir = zig_prefix.join("lib");
            println!("cargo:rustc-link-search=native={}", lib_dir.display());
            println!("cargo:rustc-link-lib=static=glide_native");
            #[cfg(target_os = "windows")]
            {
                println!("cargo:rustc-link-lib=user32");
                println!("cargo:rustc-link-lib=gdi32");
                println!("cargo:rustc-link-lib=shcore");
                println!("cargo:rustc-link-lib=kernel32");
            }
            println!("cargo:rustc-cfg=glide_zig_linked");
        }
        Ok(s) => {
            println!("cargo:warning=glide-native: zig build exited with {s}; using pure-Rust fallback");
        }
        Err(e) => {
            println!("cargo:warning=glide-native: failed to spawn zig ({e}); using pure-Rust fallback");
        }
    }
}
