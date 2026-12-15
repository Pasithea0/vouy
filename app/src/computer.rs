use serde_json::{Value, json};
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
pub fn take_linux_screenshot(path: &std::path::Path) -> Result<(), String> {
    let attempts: &[(&str, Vec<String>)] = &[
        ("spectacle", vec!["-b".into(), "-n".into(), "-f".into(), "-o".into(), path.to_string_lossy().into_owned()]),
        ("grim", vec![path.to_string_lossy().into_owned()]),
        ("gnome-screenshot", vec!["-f".into(), path.to_string_lossy().into_owned()]),
        ("import", vec!["-window".into(), "root".into(), path.to_string_lossy().into_owned()]),
    ];
    for (bin, args) in attempts {
        if let Ok(st) = Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            && st.success()
            && path.is_file()
        {
            return Ok(());
        }
    }
    Err("No Linux screenshot tool succeeded (tried spectacle, grim, gnome-screenshot, import).".into())
}

#[cfg(target_os = "linux")]
fn open_linux_app(name: &str) -> Result<(), String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("Missing app name".into());
    }
    let lower = clean.to_lowercase();
    let desktop_id = if lower.ends_with(".desktop") { lower.clone() } else { format!("{lower}.desktop") };
    if Command::new("gtk-launch")
        .arg(&desktop_id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return Ok(());
    }
    if Command::new("setsid")
        .arg(&lower)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
    {
        return Ok(());
    }
    Command::new("xdg-open")
        .arg(clean)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open {clean}: {e}"))
}

#[cfg(target_os = "linux")]
fn screen_dimensions() -> (i32, i32) {
    if let Ok(out) = Command::new("kscreen-doctor").arg("-o").output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for tok in text.split_whitespace() {
            if let Some((w, h)) = tok.split_once('x')
                && let (Ok(wi), Ok(hi)) = (w.trim_matches(|c: char| !c.is_ascii_digit()).parse::<i32>(), h.split('@').next().unwrap_or("").trim_matches(|c: char| !c.is_ascii_digit()).parse::<i32>())
                && wi >= 640
                && hi >= 480
            {
                return (wi, hi);
            }
        }
    }
    (1920, 1080)
}

#[cfg(target_os = "linux")]
pub fn exec_glide_action(act: &Value) -> Result<(), String> {
    if !crate::config::computer_use_enabled() {
        return Err("Computer use is disabled. Enable it in Glide or Settings.".into());
    }
    let op = act["op"].as_str().unwrap_or("");
    match op {
        "open_app" => open_linux_app(act["app"].as_str().unwrap_or("")),
        "open_url" => {
            let url = act["url"].as_str().unwrap_or("").trim();
            if url.is_empty() {
                return Err("Missing url".into());
            }
            Command::new("xdg-open")
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        "click" | "double_click" | "right_click" | "move" => {
            let (sw, sh) = screen_dimensions();
            let x = ((act["x"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0)) * sw as f64) as i32;
            let y = ((act["y"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0)) * sh as f64) as i32;
            let ydo = Command::new("ydotool")
                .args(["mousemove", "--absolute", "-x", &x.to_string(), "-y", &y.to_string()])
                .status()
                .is_ok_and(|s| s.success());
            if ydo {
                let code = match op {
                    "right_click" => Some("0xC1"),
                    "click" | "double_click" => Some("0xC0"),
                    _ => None,
                };
                if let Some(c) = code {
                    let _ = Command::new("ydotool").args(["click", c]).status();
                    if op == "double_click" {
                        let _ = Command::new("ydotool").args(["click", c]).status();
                    }
                }
                return Ok(());
            }
            let xdo_ok = Command::new("xdotool")
                .args(["mousemove", &x.to_string(), &y.to_string()])
                .status()
                .is_ok_and(|s| s.success());
            if xdo_ok {
                match op {
                    "click" => { let _ = Command::new("xdotool").args(["click", "1"]).status(); }
                    "double_click" => { let _ = Command::new("xdotool").args(["click", "--repeat", "2", "1"]).status(); }
                    "right_click" => { let _ = Command::new("xdotool").args(["click", "3"]).status(); }
                    _ => {}
                }
                return Ok(());
            }
            Err("Install ydotool (Wayland) or xdotool (X11) for pointer control.".into())
        }
        "type" => {
            let text = act["text"].as_str().unwrap_or("");
            if text.is_empty() {
                return Ok(());
            }
            if Command::new("wtype").arg(text).status().is_ok_and(|s| s.success()) {
                return Ok(());
            }
            if Command::new("ydotool").args(["type", "--", text]).status().is_ok_and(|s| s.success()) {
                return Ok(());
            }
            if Command::new("xdotool").args(["type", "--clearmodifiers", "--", text]).status().is_ok_and(|s| s.success()) {
                return Ok(());
            }
            Err("Install wtype, ydotool, or xdotool for typing control.".into())
        }
        "scroll" => {
            let dy = act["dy"].as_i64().unwrap_or(-300);
            let clicks = (dy.abs() / 100).max(1).to_string();
            let btn = if dy < 0 { "5" } else { "4" };
            if Command::new("xdotool").args(["click", "--repeat", &clicks, btn]).status().is_ok_and(|s| s.success()) {
                return Ok(());
            }
            Err("Install xdotool or ydotool for scroll control.".into())
        }
        "key" => {
            let combo = act["combo"].as_str().unwrap_or("").trim();
            if combo.is_empty() {
                return Ok(());
            }
            if Command::new("xdotool").args(["key", combo]).status().is_ok_and(|s| s.success()) {
                return Ok(());
            }
            Err("Install xdotool or ydotool for key combos.".into())
        }
        _ => Ok(()),
    }
}

pub fn run(action: &str, input: &Value) -> String {
    if !crate::config::computer_use_enabled() {
        return "Computer use is disabled. Enable it in Settings -> Agent & Runtime -> Computer use.".into();
    }
    #[cfg(target_os = "linux")]
    {
        match action {
            "list_apps" => {
                match Command::new("ps").args(["-eo", "comm="]).output() {
                    Ok(out) if out.status.success() => {
                        let mut apps: Vec<String> = String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                        apps.sort();
                        apps.dedup();
                        apps.truncate(80);
                        json!({"ok": true, "apps": apps}).to_string()
                    }
                    Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                    Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
                }
            }
            "screenshot" => {
                let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                let dir = crate::config::dir().join("cache/screen");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(format!("screen-{ts}.png"));
                match take_linux_screenshot(&path) {
                    Ok(()) => json!({"ok": true, "path": path.to_string_lossy()}).to_string(),
                    Err(e) => json!({"ok": false, "error": e}).to_string(),
                }
            }
            "open_app" => {
                let name = input["app"].as_str().unwrap_or("").trim();
                match open_linux_app(name) {
                    Ok(()) => json!({"ok": true, "opened": name}).to_string(),
                    Err(e) => json!({"ok": false, "error": e}).to_string(),
                }
            }
            "click" | "double_click" | "right_click" | "move" | "type" | "key" | "scroll" | "open_url" => {
                let mut act = input.clone();
                if let Some(obj) = act.as_object_mut() {
                    obj.insert("op".into(), json!(action));
                }
                match exec_glide_action(&act) {
                    Ok(()) => json!({"ok": true}).to_string(),
                    Err(e) => json!({"ok": false, "error": e}).to_string(),
                }
            }
            _ => json!({"ok": false, "error": format!("Unknown computer_use action: {action}")}).to_string(),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (action, input);
        return "Computer use is currently available on macOS and Linux.".into();
    }
    #[cfg(target_os = "macos")]
    match action {
        "list_apps" => {
            let script = r#"tell application "System Events" to get name of every application process whose background only is false"#;
            match Command::new("osascript").args(["-e", script]).output() {
                Ok(out) if out.status.success() => {
                    let apps: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap_or("").trim().split(", ").filter(|s| !s.is_empty()).collect();
                    json!({"ok": true, "apps": apps}).to_string()
                }
                Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "screenshot" => {
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let dir = crate::config::dir().join("cache/screen");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("screen-{ts}.png"));
            match Command::new("screencapture").args(["-x", "-t", "png"]).arg(&path).status() {
                Ok(st) if st.success() => json!({"ok": true, "path": path.to_string_lossy()}).to_string(),
                Ok(st) => json!({"ok": false, "error": format!("screencapture exited with {st}")}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "open_app" => {
            let name = input["app"].as_str().unwrap_or("").trim();
            if name.is_empty() {
                return json!({"ok": false, "error": "Missing app name"}).to_string();
            }
            match Command::new("open").args(["-a", name]).status() {
                Ok(st) if st.success() => json!({"ok": true, "opened": name}).to_string(),
                Ok(st) => json!({"ok": false, "error": format!("open exited with {st}")}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "applescript" => {
            let script = input["script"].as_str().unwrap_or("").trim();
            if script.is_empty() {
                return json!({"ok": false, "error": "Missing script"}).to_string();
            }
            match Command::new("osascript").args(["-e", script]).output() {
                Ok(out) if out.status.success() => json!({"ok": true, "output": String::from_utf8_lossy(&out.stdout).trim()}).to_string(),
                Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        _ => json!({"ok": false, "error": format!("Unknown computer_use action: {action}")}).to_string(),
    }
}
