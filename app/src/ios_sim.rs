use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimDevice {
    pub udid: String,
    pub name: String,
    pub os: String,
    pub booted: bool,
}

static AVAILABLE: OnceLock<bool> = OnceLock::new();

pub fn available() -> bool {
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
    #[cfg(target_os = "macos")]
    {
        *AVAILABLE.get_or_init(|| !list_devices().is_empty())
    }
}

pub fn list_devices() -> Vec<SimDevice> {
    #[cfg(not(target_os = "macos"))]
    {
        vec![]
    }
    #[cfg(target_os = "macos")]
    {
        let Ok(out) = std::process::Command::new("xcrun").args(["simctl", "list", "devices", "available", "-j"]).output() else {
            return vec![];
        };
        if !out.status.success() {
            return vec![];
        }
        parse_devices(&String::from_utf8_lossy(&out.stdout))
    }
}

pub fn parse_devices(raw: &str) -> Vec<SimDevice> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else { return vec![] };
    let Some(map) = v["devices"].as_object() else { return vec![] };
    let mut out = Vec::new();
    for (runtime, list) in map {
        if !runtime.contains("iOS") {
            continue;
        }
        let os = runtime.rsplit('.').next().unwrap_or("iOS").replace("iOS-", "iOS ").replace('-', ".");
        for dev in list.as_array().into_iter().flatten() {
            if !dev["isAvailable"].as_bool().unwrap_or(false) {
                continue;
            }
            let Some(udid) = dev["udid"].as_str() else { continue };
            let Some(name) = dev["name"].as_str() else { continue };
            let booted = dev["state"].as_str() == Some("Booted");
            out.push(SimDevice { udid: udid.to_string(), name: name.to_string(), os: os.clone(), booted });
        }
    }
    out.sort_by(|a, b| {
        b.booted
            .cmp(&a.booted)
            .then_with(|| b.name.starts_with("iPhone").cmp(&a.name.starts_with("iPhone")))
            .then_with(|| b.os.cmp(&a.os))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

pub fn boot(udid: &str) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = udid;
        return Err("iOS Simulator is only available on macOS.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("xcrun").args(["simctl", "boot", udid]).output().map_err(|e| e.to_string())?;
        let ok = out.status.success() || {
            let err = String::from_utf8_lossy(&out.stderr);
            err.contains("Booted") || err.contains("current state: Booted")
        };
        if !ok {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() { "Could not boot simulator".into() } else { err });
        }
        let _ = std::process::Command::new("xcrun").args(["simctl", "bootstatus", udid, "-b"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        Ok(())
    }
}

pub fn shutdown(udid: &str) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = udid;
        return Err("iOS Simulator is only available on macOS.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("xcrun").args(["simctl", "shutdown", udid]).output().map_err(|e| e.to_string())?;
        let _ = std::process::Command::new("pkill").args(["-x", "Simulator"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if err.contains("Shutdown") { Ok(()) } else { Err(err) }
        }
    }
}

pub fn screenshot(udid: &str, dest: &Path) -> Result<PathBuf, String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, dest);
        return Err("iOS Simulator is only available on macOS.".into());
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(p) = dest.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let out = std::process::Command::new("xcrun")
            .args(["simctl", "io", udid, "screenshot", "--type=png", "--mask=ignored"])
            .arg(dest)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() && dest.exists() {
            Ok(dest.to_path_buf())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

pub fn live_frame_bytes(udid: &str) -> Result<Vec<u8>, String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = udid;
        return Err("iOS Simulator is only available on macOS.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let dir = crate::config::dir().join("cache/sim");
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join(format!("live-{}.jpg", std::process::id()));
        let out = std::process::Command::new("xcrun")
            .args(["simctl", "io", udid, "screenshot", "--type=jpeg", "--mask=ignored"])
            .arg(&dest)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() && dest.exists() {
            let _ = std::process::Command::new("sips").args(["-Z", "760"]).arg(&dest).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
            let bytes = std::fs::read(&dest).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&dest);
            Ok(bytes)
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

pub fn open_url(udid: &str, url: &str) -> Result<(), String> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, url);
        return Err("iOS Simulator is only available on macOS.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("xcrun").args(["simctl", "openurl", udid, url]).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    }
}

pub fn open_simulator_app(udid: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").args(["-a", "Simulator", "--args", "-CurrentDeviceUDID", udid]).spawn();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = udid;
}

fn map_tap_points(x_ratio: f32, y_ratio: f32) -> (i32, i32) {
    let xr = if x_ratio.is_finite() { x_ratio.clamp(0.0, 1.0) } else { 0.0 };
    let yr = if y_ratio.is_finite() { y_ratio.clamp(0.0, 1.0) } else { 0.0 };
    ((xr * 393.0).round() as i32, (yr * 852.0).round() as i32)
}

#[cfg(target_os = "macos")]
fn find_idb() -> Option<PathBuf> {
    let mut dirs_to_check: Vec<PathBuf> = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(home) = dirs::home_dir() {
        dirs_to_check.push(home.join(".local/bin"));
    }
    if let Ok(path_var) = std::env::var("PATH") {
        dirs_to_check.extend(std::env::split_paths(&path_var));
    }
    for dir in dirs_to_check {
        let candidate = dir.join("idb");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn tap(udid: &str, x_ratio: f32, y_ratio: f32) -> Result<(), String> {
    let (x, y) = map_tap_points(x_ratio, y_ratio);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (udid, x, y);
        return Err("iOS Simulator is only available on macOS.".into());
    }
    #[cfg(target_os = "macos")]
    {
        let Some(idb) = find_idb() else {
            return Err("Install idb-companion and fb-idb for in-pane touch, or click the open button to interact in Simulator.".into());
        };
        let out = std::process::Command::new(idb)
            .args(["ui", "tap", "--udid", udid, &x.to_string(), &y.to_string()])
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() { "Could not send tap to simulator.".into() } else { err })
        }
    }
}

pub fn run_tool(action: &str, input: &Value) -> (String, Option<String>) {
    if !available() {
        return ("No iOS Simulator is installed on this machine.".into(), None);
    }
    let devices = list_devices();
    let pick_udid = || -> Option<String> {
        if let Some(u) = input["udid"].as_str().filter(|s| !s.trim().is_empty()) {
            return Some(u.to_string());
        }
        if let Some(name) = input["device"].as_str().filter(|s| !s.trim().is_empty()) {
            let q = name.to_ascii_lowercase();
            if let Some(d) = devices.iter().find(|d| d.name.to_ascii_lowercase().contains(&q)) {
                return Some(d.udid.clone());
            }
        }
        devices.iter().find(|d| d.booted).or_else(|| devices.first()).map(|d| d.udid.clone())
    };
    match action {
        "list" => {
            let rows: Vec<Value> = devices.iter().take(15).map(|d| json!({"udid": d.udid, "name": d.name, "os": d.os, "booted": d.booted})).collect();
            let booted = devices.iter().find(|d| d.booted).map(|d| d.udid.clone());
            (json!({"devices": rows}).to_string(), booted)
        }
        "boot" => {
            let Some(udid) = pick_udid() else { return ("No iOS simulator device found.".into(), None) };
            match boot(&udid) {
                Ok(()) => (json!({"ok": true, "udid": udid, "state": "Booted"}).to_string(), Some(udid)),
                Err(e) => (json!({"ok": false, "error": e}).to_string(), None),
            }
        }
        "shutdown" => {
            let Some(udid) = pick_udid() else { return ("No iOS simulator device found.".into(), None) };
            match shutdown(&udid) {
                Ok(()) => (json!({"ok": true, "udid": udid, "state": "Shutdown"}).to_string(), Some(udid)),
                Err(e) => (json!({"ok": false, "error": e}).to_string(), None),
            }
        }
        "screenshot" => {
            let Some(udid) = pick_udid() else { return ("No iOS simulator device found.".into(), None) };
            let _ = boot(&udid);
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let path = crate::config::dir().join("cache/sim").join(format!("sim-{ts}.png"));
            match screenshot(&udid, &path) {
                Ok(p) => (json!({"ok": true, "udid": udid, "path": p.to_string_lossy()}).to_string(), Some(udid)),
                Err(e) => (json!({"ok": false, "error": e}).to_string(), Some(udid)),
            }
        }
        "open_url" => {
            let Some(udid) = pick_udid() else { return ("No iOS simulator device found.".into(), None) };
            let url = input["url"].as_str().unwrap_or("").trim();
            if url.is_empty() {
                return (json!({"ok": false, "error": "Missing url"}).to_string(), None);
            }
            let _ = boot(&udid);
            match open_url(&udid, url) {
                Ok(()) => (json!({"ok": true, "udid": udid, "url": url}).to_string(), Some(udid)),
                Err(e) => (json!({"ok": false, "error": e}).to_string(), Some(udid)),
            }
        }
        "install" => {
            let Some(udid) = pick_udid() else { return ("No iOS simulator device found.".into(), None) };
            let app = input["app_path"].as_str().unwrap_or("").trim();
            if app.is_empty() {
                return (json!({"ok": false, "error": "Missing app_path"}).to_string(), None);
            }
            let _ = boot(&udid);
            #[cfg(target_os = "macos")]
            {
                let res = std::process::Command::new("xcrun").args(["simctl", "install", &udid, app]).output();
                match res {
                    Ok(o) if o.status.success() => (json!({"ok": true, "udid": udid, "installed": app}).to_string(), Some(udid)),
                    Ok(o) => (json!({"ok": false, "error": String::from_utf8_lossy(&o.stderr).trim()}).to_string(), Some(udid)),
                    Err(e) => (json!({"ok": false, "error": e.to_string()}).to_string(), Some(udid)),
                }
            }
            #[cfg(not(target_os = "macos"))]
            ("iOS Simulator is only available on macOS.".into(), None)
        }
        "launch" => {
            let Some(udid) = pick_udid() else { return ("No iOS simulator device found.".into(), None) };
            let bundle = input["bundle_id"].as_str().unwrap_or("").trim();
            if bundle.is_empty() {
                return (json!({"ok": false, "error": "Missing bundle_id"}).to_string(), None);
            }
            let _ = boot(&udid);
            #[cfg(target_os = "macos")]
            {
                let res = std::process::Command::new("xcrun").args(["simctl", "launch", &udid, bundle]).output();
                match res {
                    Ok(o) if o.status.success() => (json!({"ok": true, "udid": udid, "launched": bundle}).to_string(), Some(udid)),
                    Ok(o) => (json!({"ok": false, "error": String::from_utf8_lossy(&o.stderr).trim()}).to_string(), Some(udid)),
                    Err(e) => (json!({"ok": false, "error": e.to_string()}).to_string(), Some(udid)),
                }
            }
            #[cfg(not(target_os = "macos"))]
            ("iOS Simulator is only available on macOS.".into(), None)
        }
        _ => (json!({"ok": false, "error": format!("Unknown ios_simulator action: {action}")}).to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simctl_devices_iphone_and_booted_first() {
        let sample = r#"{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-26-0":[{"udid":"1","name":"iPad Air","state":"Shutdown","isAvailable":true},{"udid":"2","name":"iPhone 17 Pro","state":"Booted","isAvailable":true},{"udid":"3","name":"iPhone 17e","state":"Shutdown","isAvailable":false}]}}"#;
        let devs = parse_devices(sample);
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].name, "iPhone 17 Pro");
        assert!(devs[0].booted);
        assert_eq!(devs[0].os, "iOS 26.0");
    }

    #[test]
    fn maps_tap_ratios_to_iphone_logical_points() {
        assert_eq!(map_tap_points(0.0, 0.0), (0, 0));
        assert_eq!(map_tap_points(1.0, 1.0), (393, 852));
        assert_eq!(map_tap_points(0.5, 0.5), (197, 426));
        assert_eq!(map_tap_points(-0.25, 1.5), (0, 852));
        assert_eq!(map_tap_points(f32::NAN, f32::INFINITY), (0, 0));
    }
}
