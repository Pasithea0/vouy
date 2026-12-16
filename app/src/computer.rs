//! Cross-platform computer-use engine across Linux (Wayland & X11), macOS
//! (CoreGraphics / Accessibility / AppleScript), and Windows (Win32 / PowerShell).

use serde_json::{Value, json};
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
pub fn take_linux_screenshot(path: &std::path::Path) -> Result<(), String> {
    let attempts: &[(&str, Vec<String>)] = &[
        ("spectacle", vec!["-b".into(), "-n".into(), "-f".into(), "-o".into(), path.to_string_lossy().into_owned()]),
        ("grim", vec![path.to_string_lossy().into_owned()]),
        ("gnome-screenshot", vec!["-f".into(), path.to_string_lossy().into_owned()]),
        ("scrot", vec![path.to_string_lossy().into_owned()]),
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
    Err("No Linux screenshot tool succeeded (tried spectacle, grim, gnome-screenshot, scrot, import).".into())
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
fn parse_resolution_from_text(text: &str) -> Option<(i32, i32)> {
    for tok in text.split_whitespace() {
        if let Some((w, h)) = tok.split_once('x')
            && let (Ok(wi), Ok(hi)) = (
                w.trim_matches(|c: char| !c.is_ascii_digit()).parse::<i32>(),
                h.split(['@', '+', '*']).next().unwrap_or("").trim_matches(|c: char| !c.is_ascii_digit()).parse::<i32>(),
            )
            && wi >= 640
            && hi >= 480
        {
            return Some((wi, hi));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn screen_dimensions() -> (i32, i32) {
    // Try KDE Wayland/X11, wlroots/Hyprland, and X11 xrandr in order.
    let probes: &[(&str, &[&str])] = &[
        ("kscreen-doctor", &["-o"]),
        ("wlr-randr", &[]),
        ("hyprctl", &["monitors"]),
        ("xrandr", &["--current"]),
    ];
    for (bin, args) in probes {
        if let Ok(out) = Command::new(bin).args(*args).output()
            && out.status.success()
            && let Some(dim) = parse_resolution_from_text(&String::from_utf8_lossy(&out.stdout))
        {
            return dim;
        }
    }
    (1920, 1080)
}

#[cfg(target_os = "linux")]
fn list_linux_gui_apps() -> Result<Vec<String>, String> {
    // 1. Try Hyprland window list
    if let Ok(out) = Command::new("hyprctl").args(["clients", "-j"]).output()
        && out.status.success()
        && let Ok(arr) = serde_json::from_slice::<Vec<Value>>(&out.stdout)
    {
        let mut apps: Vec<String> = arr
            .into_iter()
            .filter_map(|w| {
                let class = w["class"].as_str().unwrap_or("").trim();
                let title = w["title"].as_str().unwrap_or("").trim();
                if class.is_empty() && title.is_empty() {
                    None
                } else if title.is_empty() {
                    Some(class.to_string())
                } else {
                    Some(format!("{class}: {title}"))
                }
            })
            .collect();
        if !apps.is_empty() {
            apps.sort();
            apps.dedup();
            return Ok(apps);
        }
    }
    // 2. Try X11 / XWayland window manager list via wmctrl
    if let Ok(out) = Command::new("wmctrl").arg("-l").output()
        && out.status.success()
    {
        let mut wins: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let parts: Vec<&str> = line.splitn(4, char::is_whitespace).collect();
                parts.get(3).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
            })
            .collect();
        if !wins.is_empty() {
            wins.sort();
            wins.dedup();
            return Ok(wins);
        }
    }
    // 3. Fallback: filter user-owned non-kernel processes
    match Command::new("ps").args(["-u", &std::env::var("USER").unwrap_or_default(), "-o", "comm="]).output() {
        Ok(out) if out.status.success() => {
            let mut apps: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with("systemd") && !s.starts_with("dbus") && !s.starts_with("gvfs") && !s.starts_with("xdg-"))
                .map(str::to_string)
                .collect();
            apps.sort();
            apps.dedup();
            apps.truncate(60);
            Ok(apps)
        }
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(target_os = "linux")]
pub fn exec_glide_action(act: &Value) -> Result<(), String> {
    if !crate::config::computer_use_enabled() {
        return Err("Computer use is disabled. Enable it in Settings -> Agent & Runtime -> Computer use.".into());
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
        "drag" => {
            let (sw, sh) = screen_dimensions();
            let x1 = ((act["x"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0)) * sw as f64) as i32;
            let y1 = ((act["y"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0)) * sh as f64) as i32;
            let x2 = ((act["to_x"].as_f64().unwrap_or(0.6).clamp(0.0, 1.0)) * sw as f64) as i32;
            let y2 = ((act["to_y"].as_f64().unwrap_or(0.6).clamp(0.0, 1.0)) * sh as f64) as i32;
            if Command::new("xdotool")
                .args(["mousemove", &x1.to_string(), &y1.to_string(), "mousedown", "1", "mousemove", &x2.to_string(), &y2.to_string(), "mouseup", "1"])
                .status()
                .is_ok_and(|s| s.success())
            {
                return Ok(());
            }
            Err("Install xdotool for drag control on Linux.".into())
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
            let clicks = (dy.abs() / 100).max(1);
            let ydo_dy = if dy < 0 { -clicks } else { clicks };
            if Command::new("ydotool")
                .args(["mousemove", "-w", "--", "0", &ydo_dy.to_string()])
                .status()
                .is_ok_and(|s| s.success())
            {
                return Ok(());
            }
            let btn = if dy < 0 { "5" } else { "4" };
            if Command::new("xdotool")
                .args(["click", "--repeat", &clicks.to_string(), btn])
                .status()
                .is_ok_and(|s| s.success())
            {
                return Ok(());
            }
            Err("Install ydotool (Wayland) or xdotool (X11) for scroll control.".into())
        }
        "key" => {
            let combo = act["combo"].as_str().unwrap_or("").trim();
            if combo.is_empty() {
                return Ok(());
            }
            if Command::new("wtype").args(["-k", combo]).status().is_ok_and(|s| s.success()) {
                return Ok(());
            }
            if Command::new("xdotool").args(["key", combo]).status().is_ok_and(|s| s.success()) {
                return Ok(());
            }
            Err("Install wtype (Wayland) or xdotool (X11) for key combos.".into())
        }
        other => Err(format!("Unsupported Linux computer_use action: {other}")),
    }
}

#[cfg(target_os = "windows")]
fn run_windows(action: &str, input: &Value) -> String {
    let ps = |script: &str| {
        crate::engine::silent_cmd("powershell")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
            .output()
    };
    match action {
        "list_apps" => match ps("Get-Process | Where-Object {$_.MainWindowTitle} | Select-Object -ExpandProperty MainWindowTitle") {
            Ok(out) if out.status.success() => {
                let apps: Vec<String> = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                json!({"ok": true, "apps": apps}).to_string()
            }
            Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
            Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
        },
        "screenshot" => {
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let dir = crate::config::dir().join("cache/screen");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("screen-{ts}.png"));
            let script = format!(
                "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
                 $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; \
                 $bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height; \
                 $g=[System.Drawing.Graphics]::FromImage($bmp); \
                 $g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size); \
                 $bmp.Save('{}');",
                path.to_string_lossy().replace('\'', "''")
            );
            match ps(&script) {
                Ok(out) if out.status.success() && path.is_file() => json!({"ok": true, "path": path.to_string_lossy()}).to_string(),
                Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "open_app" => {
            let app = input["app"].as_str().unwrap_or("").trim().replace('\'', "''");
            if app.is_empty() {
                return json!({"ok": false, "error": "Missing app name"}).to_string();
            }
            match ps(&format!("Start-Process '{app}'")) {
                Ok(out) if out.status.success() => json!({"ok": true, "opened": app}).to_string(),
                Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "open_url" => {
            let url = input["url"].as_str().unwrap_or("").trim().replace('\'', "''");
            if url.is_empty() {
                return json!({"ok": false, "error": "Missing url"}).to_string();
            }
            match ps(&format!("Start-Process '{url}'")) {
                Ok(out) if out.status.success() => json!({"ok": true}).to_string(),
                Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "type" => {
            let text = input["text"].as_str().unwrap_or("").replace('\'', "''");
            let script = format!("Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('{text}')");
            match ps(&script) {
                Ok(out) if out.status.success() => json!({"ok": true}).to_string(),
                Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "click" | "double_click" | "right_click" | "move" => {
            let x = input["x"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0);
            let y = input["y"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0);
            let flags = match action {
                "right_click" => "[Win32]::mouse_event(0x0008,0,0,0,0); [Win32]::mouse_event(0x0010,0,0,0,0);",
                "click" => "[Win32]::mouse_event(0x0002,0,0,0,0); [Win32]::mouse_event(0x0004,0,0,0,0);",
                "double_click" => "[Win32]::mouse_event(0x0002,0,0,0,0); [Win32]::mouse_event(0x0004,0,0,0,0); [Win32]::mouse_event(0x0002,0,0,0,0); [Win32]::mouse_event(0x0004,0,0,0,0);",
                _ => "",
            };
            let script = format!(
                "Add-Type -AssemblyName System.Windows.Forms; \
                 Add-Type -MemberDefinition '[DllImport(\"user32.dll\")] public static extern void mouse_event(int f,int x,int y,int d,int e);' -Name Win32 -Namespace '' ; \
                 $s=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; \
                 [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point([int]($s.Width*{x}), [int]($s.Height*{y})); {flags}"
            );
            match ps(&script) {
                Ok(out) if out.status.success() => json!({"ok": true}).to_string(),
                Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        _ => json!({"ok": false, "error": format!("Unsupported Windows computer_use action: {action}")}).to_string(),
    }
}

pub fn run(action: &str, input: &Value) -> String {
    if !crate::config::computer_use_enabled() {
        return "Computer use is disabled. Enable it in Settings -> Agent & Runtime -> Computer use.".into();
    }
    #[cfg(target_os = "linux")]
    {
        match action {
            "list_apps" => match list_linux_gui_apps() {
                Ok(apps) => json!({"ok": true, "apps": apps}).to_string(),
                Err(e) => json!({"ok": false, "error": e}).to_string(),
            },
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
            "click" | "double_click" | "right_click" | "move" | "drag" | "type" | "key" | "scroll" | "open_url" => {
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
    #[cfg(target_os = "windows")]
    {
        return run_windows(action, input);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (action, input);
        return "Computer use is not supported on this platform.".into();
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
        "open_url" => {
            let url = input["url"].as_str().unwrap_or("").trim();
            if url.is_empty() {
                return json!({"ok": false, "error": "Missing url"}).to_string();
            }
            match Command::new("open").arg(url).status() {
                Ok(st) if st.success() => json!({"ok": true, "opened": url}).to_string(),
                Ok(st) => json!({"ok": false, "error": format!("open exited with {st}")}).to_string(),
                Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            }
        }
        "click" | "double_click" | "right_click" | "move" | "drag" | "type" | "key" | "scroll" => {
            let mut act = input.clone();
            if let Some(obj) = act.as_object_mut() {
                obj.insert("op".into(), json!(action));
            }
            if crate::preview::glide_exec_action(&act.to_string()) {
                json!({"ok": true}).to_string()
            } else {
                json!({"ok": false, "error": format!("macOS accessibility/CGEvent action '{action}' failed. Check Accessibility permissions in System Settings.")}).to_string()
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

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn parses_monitor_resolutions_across_compositors() {
        assert_eq!(super::parse_resolution_from_text("HDMI-1 connected 2560x1440+0+0"), Some((2560, 1440)));
        assert_eq!(super::parse_resolution_from_text("Mode: 3840x2160@60.00Hz*"), Some((3840, 2160)));
        assert_eq!(super::parse_resolution_from_text("no resolution here"), None);
    }
}
