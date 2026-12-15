use serde_json::{Value, json};
use std::process::Command;

pub fn run(action: &str, input: &Value) -> String {
    if !crate::config::computer_use_enabled() {
        return "Computer use is disabled. Enable it in Settings -> Agent & Runtime -> Computer use.".into();
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (action, input);
        return "Computer use is currently available on macOS only.".into();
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
