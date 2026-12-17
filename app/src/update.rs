use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const SITE: &str = "https://vo.uy/agents";

fn trusted(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:")
}

pub fn site() -> String {
    std::env::var("VOUY_SITE").ok().filter(|s| trusted(s)).unwrap_or_else(|| SITE.to_string()).trim_end_matches('/').to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub notes: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Latest,
    Available(Release),
    Installing,
    Failed(String),
}

pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn parts(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split(['.', '-', '+']).map_while(|p| p.parse().ok()).collect()
}

pub fn newer(candidate: &str, than: &str) -> bool {
    let (a, b) = (parts(candidate), parts(than));
    if a.is_empty() {
        return false;
    }
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

pub fn pick(manifest: &Value, platform: &str, current: &str) -> Option<Release> {
    let version = manifest["version"].as_str()?;
    if !newer(version, current) {
        return None;
    }
    let file = &manifest["files"][platform];
    let url = file["url"].as_str()?;
    let sha256 = file["sha256"].as_str()?;
    if !trusted(url) || sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(Release { version: version.into(), url: url.into(), sha256: sha256.to_ascii_lowercase(), notes: manifest["notes"].as_str().unwrap_or_default().into() })
}

pub fn auto() -> bool {
    crate::db::pref("auto_update").and_then(|v| v.as_bool()).unwrap_or(true)
}

pub fn check() -> Result<Option<Release>, String> {
    let out = crate::engine::silent_cmd("curl").args(["-fsSL", "--max-time", "20", &format!("{}/latest.json", site())]).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|_| "Could not check for updates".to_string())?;
    if !out.status.success() {
        return Err("Could not check for updates".into());
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Could not check for updates".to_string())?;
    Ok(pick(&v, &platform(), current()))
}

fn sha256_file(path: &Path) -> Option<String> {
    use sha2_legacy::{Digest, Sha256};
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).ok()?;
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn download(r: &Release) -> Result<PathBuf, String> {
    let dir = crate::config::dir().join("updates");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = r.url.rsplit('/').next().filter(|n| !n.is_empty() && !n.contains("..")).unwrap_or("update");
    let file = dir.join(name);
    let ok = crate::engine::silent_cmd("curl").args(["-fsSL", "--max-time", "900", "-o"]).arg(&file).arg(&r.url).stdin(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        return Err("Could not download the update".into());
    }
    if sha256_file(&file).as_deref() != Some(r.sha256.as_str()) {
        let _ = std::fs::remove_file(&file);
        return Err("The update did not match its checksum, so it was not installed".into());
    }
    Ok(file)
}

fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension().is_some_and(|e| e == "app")).then(|| app.to_path_buf())
}

pub fn install(r: &Release) -> Result<(), String> {
    let file = download(r)?;
    let pid = std::process::id().to_string();
    match std::env::consts::OS {
        "macos" => {
            let target = bundle().ok_or("Install the update from vo.uy/agents, this copy is not an app bundle")?;
            let dir = file.parent().unwrap_or(Path::new(".")).join("unpacked");
            let ok = Command::new("ditto").args(["-x", "-k"]).arg(&file).arg(&dir).status().map(|s| s.success()).unwrap_or(false);
            let fresh = dir.join("Vouy.app");
            if !ok || !fresh.is_dir() {
                return Err("Could not unpack the update".into());
            }
            Command::new("sh")
                .args(["-c", "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; rm -rf \"$2.old\" && mv \"$2\" \"$2.old\" && ditto \"$3\" \"$2\" && rm -rf \"$2.old\"; open \"$2\"", "sh", &pid])
                .arg(&target)
                .arg(&fresh)
                .stdin(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        "linux" => {
            let target = std::env::var_os("APPIMAGE").map(PathBuf::from).ok_or("Run the install command from vo.uy/agents again to update")?;
            Command::new("sh")
                .args(["-c", "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; chmod +x \"$3\" && mv -f \"$3\" \"$2\"; setsid \"$2\" >/dev/null 2>&1 &", "sh", &pid])
                .arg(&target)
                .arg(&file)
                .stdin(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        "windows" => {
            let target = std::env::current_exe().map_err(|e| e.to_string())?;
            let apply = file.parent().unwrap_or(Path::new(".")).join("apply-update.ps1");
            std::fs::write(
                &apply,
                "$processId = [int]$args[0]\n$source = $args[1]\n$target = $args[2]\nwhile (Get-Process -Id $processId -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 200 }\n$new = \"$target.new\"\nCopy-Item -LiteralPath $source -Destination $new -Force\nMove-Item -LiteralPath $new -Destination $target -Force\nStart-Process -FilePath $target\n",
            )
            .map_err(|e| e.to_string())?;
            crate::engine::silent_cmd("powershell.exe")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(apply)
                .arg(pid)
                .arg(file)
                .arg(target)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
        }
        _ => return Err("Updates are not available on this system".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("v1.0", "0.9.9"));
        assert!(newer("0.1.10", "0.1.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0-beta", "0.1.0"));
        assert!(!newer("junk", "0.1.0"));
    }

    #[test]
    fn picks_this_platform() {
        let sha = "a".repeat(64);
        let m = serde_json::json!({"version": "0.2.0", "notes": "n", "files": {"macos-aarch64": {"url": "https://vo.uy/agents/files/0.2.0/Vouy-macos-aarch64.zip", "sha256": sha}, "linux-x86_64": {"url": "http://bad", "sha256": sha}}});
        assert_eq!(pick(&m, "macos-aarch64", "0.1.0").map(|r| r.version), Some("0.2.0".into()));
        assert_eq!(pick(&m, "macos-aarch64", "0.2.0"), None);
        assert_eq!(pick(&m, "linux-x86_64", "0.1.0"), None);
        assert_eq!(pick(&m, "windows-x86_64", "0.1.0"), None);
    }

    #[test]
    #[ignore]
    fn reads_a_live_feed() {
        let r = check().expect("feed").expect("an update");
        assert!(newer(&r.version, current()));
        let file = download(&r).expect("download");
        assert!(file.is_file());
    }
}
