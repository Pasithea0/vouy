use serde_json::{Value, json};
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
mod linux_runtime {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use std::sync::{Mutex, OnceLock};

    const OVERLAY_PY: &str = include_str!("cu_overlay.py");
    const DAEMON_PY: &str = include_str!("cu_linux_daemon.py");

    struct OverlayProc {
        child: Child,
        stdin: ChildStdin,
    }

    struct DaemonProc {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    }

    static OVERLAY: OnceLock<Mutex<Option<OverlayProc>>> = OnceLock::new();
    static DAEMON: OnceLock<Mutex<Option<DaemonProc>>> = OnceLock::new();

    fn ensure_script(name: &str, content: &str) -> Result<PathBuf, String> {
        let dir = crate::config::dir().join("cache");
        std::fs::create_dir_all(&dir).map_err(|e| format!("create cache dir: {e}"))?;
        let path = dir.join(name);
        let needs_write = match std::fs::read_to_string(&path) {
            Ok(existing) => existing != content,
            Err(_) => true,
        };
        if needs_write {
            std::fs::write(&path, content).map_err(|e| format!("write {name}: {e}"))?;
        }
        Ok(path)
    }

    fn spawn_overlay() -> Option<OverlayProc> {
        let script = ensure_script("cu_overlay.py", OVERLAY_PY).ok()?;
        let mut child = Command::new("python3")
            .arg(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        Some(OverlayProc { child, stdin })
    }

    pub fn send_overlay(cmd: &Value) {
        let lock = OVERLAY.get_or_init(|| Mutex::new(None));
        let Ok(mut guard) = lock.lock() else { return };
        let mut line = match serde_json::to_vec(cmd) {
            Ok(b) => b,
            Err(_) => return,
        };
        line.push(b'\n');

        for attempt in 0..2 {
            if let Some(proc) = guard.as_mut() {
                if proc.stdin.write_all(&line).is_ok() && proc.stdin.flush().is_ok() {
                    return;
                }
                let _ = proc.child.kill();
                let _ = proc.child.wait();
                *guard = None;
            }
            if attempt == 0 {
                let op = cmd["op"].as_str().unwrap_or("");
                if op == "hide" || op == "quit" {
                    return;
                }
                *guard = spawn_overlay();
            }
        }
    }

    pub fn hide_overlay() {
        send_overlay(&json!({"op": "hide"}));
    }

    pub fn shutdown_overlay() {
        let lock = OVERLAY.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = lock.lock()
            && let Some(mut proc) = guard.take()
        {
            let _ = proc.stdin.write_all(b"{\"op\":\"quit\"}\n");
            let _ = proc.stdin.flush();
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        }
    }

    fn spawn_daemon() -> Result<DaemonProc, String> {
        let script = ensure_script("cu_linux_daemon.py", DAEMON_PY)?;
        let mut child = Command::new("python3")
            .arg(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to start Linux computer-use daemon: {e}"))?;
        let stdin = child.stdin.take().ok_or("daemon missing stdin")?;
        let stdout = child.stdout.take().ok_or("daemon missing stdout")?;
        Ok(DaemonProc { child, stdin, stdout: BufReader::new(stdout) })
    }

    pub fn call_daemon(req: &Value) -> Result<Value, String> {
        let lock = DAEMON.get_or_init(|| Mutex::new(None));
        let mut guard = lock.lock().map_err(|_| "daemon lock poisoned".to_string())?;
        let mut payload = serde_json::to_vec(req).map_err(|e| e.to_string())?;
        payload.push(b'\n');

        let mut last_err = String::from("Linux computer-use daemon did not respond");
        for _attempt in 0..2 {
            if guard.is_none() {
                *guard = Some(spawn_daemon()?);
            }
            if let Some(proc) = guard.as_mut() {
                if proc.stdin.write_all(&payload).is_ok() && proc.stdin.flush().is_ok() {
                    let mut line = String::new();
                    match proc.stdout.read_line(&mut line) {
                        Ok(n) if n > 0 => {
                            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                                return Ok(v);
                            }
                            last_err = format!("Invalid JSON from daemon: {}", line.trim());
                        }
                        Ok(_) => {
                            last_err = "Linux computer-use daemon exited unexpectedly".into();
                        }
                        Err(e) => {
                            last_err = format!("Daemon read error: {e}");
                        }
                    }
                } else {
                    last_err = "Daemon write failed".into();
                }
                let _ = proc.child.kill();
                let _ = proc.child.wait();
                *guard = None;
            }
        }
        Err(last_err)
    }

    pub fn shutdown_daemon() {
        let lock = DAEMON.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = lock.lock()
            && let Some(mut proc) = guard.take()
        {
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        }
    }

    pub fn overlay_payload_for(action: &str, input: &Value) -> Option<Value> {
        let mut cmd = match action {
            "hide_overlay" => return Some(json!({"op": "hide"})),
            "pill" => {
                let text = input["text"].as_str().unwrap_or("Working...");
                let mut v = json!({"op": "pill", "text": text, "status": "Vouy"});
                if let Some(ttl) = input["ttl"].as_f64() {
                    v["ttl"] = json!(ttl);
                }
                return Some(v);
            }
            "callout" | "highlight" | "point" => {
                let text = input["text"].as_str().unwrap_or("Look here");
                let mut v = json!({"op": action, "text": text, "status": "Showing"});
                if let (Some(x), Some(y)) = (input["x"].as_f64(), input["y"].as_f64()) {
                    v["x"] = json!(x);
                    v["y"] = json!(y);
                }
                if let Some(w) = input["w"].as_f64().or_else(|| input["width"].as_f64()) {
                    v["w"] = json!(w);
                }
                if let Some(h) = input["h"].as_f64().or_else(|| input["height"].as_f64()) {
                    v["h"] = json!(h);
                }
                if let Some(ttl) = input["ttl"].as_f64() {
                    v["ttl"] = json!(ttl);
                }
                return Some(v);
            }
            "click" => json!({"op": "click", "status": "Clicking"}),
            "double_click" => json!({"op": "double_click", "status": "Double-click"}),
            "right_click" => json!({"op": "right_click", "status": "Right-click"}),
            "middle_click" => json!({"op": "middle_click", "status": "Middle-click"}),
            "move" => json!({"op": "move", "status": "Moving"}),
            "drag" => {
                let mut v = json!({"op": "drag", "status": "Dragging"});
                if let (Some(tx), Some(ty)) = (input["to_x"].as_f64(), input["to_y"].as_f64()) {
                    v["to_x"] = json!(tx);
                    v["to_y"] = json!(ty);
                }
                v
            }
            "type" => json!({"op": "type", "status": "Typing"}),
            "key" => {
                let combo = input["combo"].as_str().or_else(|| input["text"].as_str()).unwrap_or("Key");
                let short: String = combo.chars().take(16).collect();
                json!({"op": "key", "status": format!("Key {short}")})
            }
            "scroll" => json!({"op": "scroll", "status": "Scrolling"}),
            "screenshot" => json!({"op": "screenshot", "status": "Looking"}),
            "inspect_state" | "state" | "desktop_state" => json!({"op": "read", "status": "Inspecting"}),
            "read_ui" | "read_screen" => json!({"op": "read", "status": "Reading UI"}),
            "click_text" => {
                let txt = input["text"].as_str().unwrap_or("element");
                let short: String = txt.chars().take(16).collect();
                json!({"op": "read", "status": format!("Click {short}")})
            }
            "list_windows" | "list_apps" => json!({"op": "read", "status": "Scanning apps"}),
            "focus_window" | "window_action" => {
                let target = input["app"].as_str().or_else(|| input["title"].as_str()).unwrap_or("window");
                let short: String = target.chars().take(16).collect();
                json!({"op": "focus", "status": format!("Focus {short}")})
            }
            "open_app" => {
                let app = input["app"].as_str().unwrap_or("app");
                let short: String = app.chars().take(16).collect();
                json!({"op": "open_app", "status": format!("Open {short}")})
            }
            "open_url" => json!({"op": "browser", "status": "Opening URL"}),
            "browser" => {
                let b = input["browser"].as_str().filter(|s| !s.is_empty()).unwrap_or("Browser");
                let act = input["browser_action"].as_str().unwrap_or("control");
                let short: String = format!("{b} {act}").chars().take(20).collect();
                json!({"op": "browser", "status": short})
            }
            "clipboard_get" | "clipboard_set" => json!({"op": "show", "status": "Clipboard"}),
            "wait" => json!({"op": "show", "status": "Waiting"}),
            _ => json!({"op": "show", "status": "Vouy"}),
        };
        if let Some(obj) = cmd.as_object_mut() {
            if let (Some(x), Some(y)) = (input["x"].as_f64(), input["y"].as_f64()) {
                obj.insert("x".into(), json!(x));
                obj.insert("y".into(), json!(y));
            }
            obj.insert("timeout".into(), json!(12.0));
        }
        Some(cmd)
    }
}

#[cfg(target_os = "windows")]
mod windows_runtime {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::path::PathBuf;
    use std::process::{Child, ChildStdin, ChildStdout, Stdio};
    use std::sync::{Mutex, OnceLock};

    const DAEMON_PS1: &str = include_str!("cu_windows_daemon.ps1");

    struct WinDaemonProc {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    }

    static WIN_DAEMON: OnceLock<Mutex<Option<WinDaemonProc>>> = OnceLock::new();

    fn ensure_script() -> Result<PathBuf, String> {
        let dir = crate::config::dir().join("cache");
        std::fs::create_dir_all(&dir).map_err(|e| format!("create cache dir: {e}"))?;
        let path = dir.join("cu_windows_daemon.ps1");
        let needs_write = match std::fs::read_to_string(&path) {
            Ok(existing) => existing != DAEMON_PS1,
            Err(_) => true,
        };
        if needs_write {
            std::fs::write(&path, DAEMON_PS1).map_err(|e| format!("write cu_windows_daemon.ps1: {e}"))?;
        }
        Ok(path)
    }

    fn spawn_daemon() -> Result<WinDaemonProc, String> {
        let script = ensure_script()?;
        let mut child = crate::engine::silent_cmd("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script.to_string_lossy(),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to start Windows computer-use daemon: {e}"))?;
        let stdin = child.stdin.take().ok_or("windows daemon missing stdin")?;
        let stdout = child.stdout.take().ok_or("windows daemon missing stdout")?;
        Ok(WinDaemonProc { child, stdin, stdout: BufReader::new(stdout) })
    }

    pub fn call_daemon(req: &Value) -> Result<Value, String> {
        let lock = WIN_DAEMON.get_or_init(|| Mutex::new(None));
        let mut guard = lock.lock().map_err(|_| "windows daemon lock poisoned".to_string())?;
        let mut payload = serde_json::to_vec(req).map_err(|e| e.to_string())?;
        payload.push(b'\n');

        let mut last_err = String::from("Windows computer-use daemon did not respond");
        for _attempt in 0..2 {
            if guard.is_none() {
                *guard = Some(spawn_daemon()?);
            }
            if let Some(proc) = guard.as_mut() {
                if proc.stdin.write_all(&payload).is_ok() && proc.stdin.flush().is_ok() {
                    let mut line = String::new();
                    match proc.stdout.read_line(&mut line) {
                        Ok(n) if n > 0 => {
                            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                                return Ok(v);
                            }
                            last_err = format!("Invalid JSON from Windows daemon: {}", line.trim());
                        }
                        Ok(_) => last_err = "Windows computer-use daemon exited unexpectedly".into(),
                        Err(e) => last_err = format!("Windows daemon read error: {e}"),
                    }
                } else {
                    last_err = "Windows daemon write failed".into();
                }
                let _ = proc.child.kill();
                let _ = proc.child.wait();
                *guard = None;
            }
        }
        Err(last_err)
    }

    pub fn hide_overlay() {
        let lock = WIN_DAEMON.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = lock.lock()
            && guard.is_none()
        {
            return;
        }
        let _ = call_daemon(&json!({"action": "hide_overlay"}));
    }

    pub fn shutdown_daemon() {
        let lock = WIN_DAEMON.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = lock.lock()
            && let Some(mut proc) = guard.take()
        {
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        }
    }
}

pub fn hide_overlay() {
    #[cfg(target_os = "linux")]
    linux_runtime::hide_overlay();
    #[cfg(target_os = "windows")]
    windows_runtime::hide_overlay();
    #[cfg(target_os = "macos")]
    {
        crate::preview::glide_clear_annotations();
        crate::preview::glide_hud_hide();
    }
}

/// Emergency stop: immediately release every held mouse button and keyboard virtual key
/// across the Zig C ABI v1 native input layer so no input can remain stuck.
pub fn emergency_stop_and_release() {
    let _ = glide_native::input_release_all();
    hide_overlay();
}

pub fn shutdown() {
    let _ = glide_native::input_release_all();
    #[cfg(target_os = "linux")]
    {
        linux_runtime::shutdown_overlay();
        linux_runtime::shutdown_daemon();
    }
    #[cfg(target_os = "windows")]
    windows_runtime::shutdown_daemon();
    #[cfg(target_os = "macos")]
    {
        crate::preview::glide_clear_annotations();
        crate::preview::glide_hud_hide();
    }
}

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
fn list_linux_gui_apps_fallback() -> Result<Vec<String>, String> {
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
    let mut req = act.clone();
    if let Some(obj) = req.as_object_mut() {
        obj.insert("action".into(), json!(op));
    }
    if let Some(ov) = linux_runtime::overlay_payload_for(op, &req) {
        linux_runtime::send_overlay(&ov);
    }
    match linux_runtime::call_daemon(&req) {
        Ok(res) if res["ok"].as_bool() == Some(true) => Ok(()),
        Ok(res) => Err(res["error"].as_str().unwrap_or("Linux action failed").to_string()),
        Err(e) => Err(e),
    }
}

#[cfg(target_os = "linux")]
fn run_linux_single(action: &str, input: &Value) -> Value {
    if action == "hide_overlay" {
        linux_runtime::hide_overlay();
        return json!({"ok": true});
    }

    if let Some(ov) = linux_runtime::overlay_payload_for(action, input) {
        linux_runtime::send_overlay(&ov);
    }

    if matches!(action, "pill" | "callout" | "highlight" | "point") {
        return json!({"ok": true, "shown": action});
    }

    let mut req = input.clone();
    if !req.is_object() {
        req = json!({});
    }
    if let Some(obj) = req.as_object_mut() {
        obj.insert("action".into(), json!(action));
    }

    match linux_runtime::call_daemon(&req) {
        Ok(res) => {
            if res["ok"].as_bool() == Some(true) {
                if action == "click_text"
                    && let (Some(x), Some(y)) = (res["x"].as_f64(), res["y"].as_f64())
                {
                    let label = res["clicked"]["name"].as_str().unwrap_or("Clicked");
                    let short: String = label.chars().take(18).collect();
                    linux_runtime::send_overlay(&json!({
                        "op": "click",
                        "x": x,
                        "y": y,
                        "status": short,
                        "timeout": 12.0,
                    }));
                } else if action == "drag"
                    && let (Some(tx), Some(ty)) = (input["to_x"].as_f64(), input["to_y"].as_f64())
                {
                    linux_runtime::send_overlay(&json!({
                        "op": "move",
                        "x": tx,
                        "y": ty,
                        "status": "Dropped",
                        "timeout": 12.0,
                    }));
                }
            }
            res
        }
        Err(daemon_err) => match action {
            "list_apps" | "list_windows" | "inspect_state" | "state" | "desktop_state" => match list_linux_gui_apps_fallback() {
                Ok(apps) => json!({"ok": true, "apps": apps, "note": daemon_err}),
                Err(e) => json!({"ok": false, "error": e}),
            },
            "screenshot" => {
                let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                let dir = crate::config::dir().join("cache/screen");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(format!("screen-{ts}.png"));
                match take_linux_screenshot(&path) {
                    Ok(()) => json!({"ok": true, "path": path.to_string_lossy()}),
                    Err(e) => json!({"ok": false, "error": e}),
                }
            }
            "open_app" => {
                let name = input["app"].as_str().unwrap_or("").trim();
                match open_linux_app(name) {
                    Ok(()) => json!({"ok": true, "opened": name}),
                    Err(e) => json!({"ok": false, "error": e}),
                }
            }
            _ => json!({"ok": false, "error": daemon_err}),
        },
    }
}

#[cfg(target_os = "windows")]
fn run_windows_single(action: &str, input: &Value) -> Value {
    // Animate the 60 FPS live cursor follower & short action text pill on EVERY Windows action
    if action == "hide_overlay" {
        crate::windows_hud::overlay_clear();
    } else {
        let short = match action {
            "inspect_state" | "state" | "desktop_state" => "Inspecting desktop".to_string(),
            "read_ui" | "read_screen" => "Reading UI tree".to_string(),
            "click_text" => format!("Click {}", input["text"].as_str().unwrap_or("element").chars().take(18).collect::<String>()),
            "open_app" => format!("Opening {}", input["app"].as_str().unwrap_or("app").chars().take(18).collect::<String>()),
            "open_url" => "Opening URL".to_string(),
            "screenshot" => "Capturing screen".to_string(),
            "callout" | "highlight" | "point" => input["text"].as_str().unwrap_or("Look here").to_string(),
            other => format!("Glide · {other}"),
        };
        crate::windows_hud::overlay_action(
            input["x"].as_f64(),
            input["y"].as_f64(),
            input["w"].as_f64().or_else(|| input["width"].as_f64()),
            input["h"].as_f64().or_else(|| input["height"].as_f64()),
            &short,
            action == "point",
        );
    }
    // Fast native Rust paths bypass PowerShell daemon startup/IPC overhead
    match action {
        "callout" | "highlight" | "point" | "pill" => {
            return json!({ "ok": true, "shown": action });
        }
        "hide_overlay" => {
            return json!({ "ok": true });
        }
        "inspect_state" | "state" | "desktop_state" | "read_ui" | "read_screen" => {
            let mask = glide_perception::SensitiveWindowMask::default();
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            let snap = glide_perception::snapshot_active_window(1, ts, glide_core::SpaceId::default(), glide_core::ControlMode::Live, &mask);
            return json!({
                "ok": true,
                "active_window": { "app": snap.app_name, "title": snap.window_title, "active": true },
                "sensitive_masked": snap.sensitive_masked,
                "count": snap.nodes.len(),
                "dom": snap.format_prompt(),
                "elements": snap.nodes,
            });
        }
        "click_text" => {
            if let Some(msg) = glide_control::PrivilegeGuard::check_foreground().user_message() {
                crate::windows_hud::show_notice(&msg, true);
                return json!({ "ok": false, "error": msg, "privilege_blocked": true });
            }
            let needle = input["text"].as_str().unwrap_or("").trim();
            if !needle.is_empty() {
                let mask = glide_perception::SensitiveWindowMask::default();
                let snap = glide_perception::snapshot_active_window(1, 0, glide_core::SpaceId::default(), glide_core::ControlMode::Live, &mask);
                if let Some(node) = glide_perception::find_best_node(&snap, needle) {
                    let (cx, cy) = node.bounds.center();
                    if glide_control::windows_click_px(cx, cy, false, false).is_ok() {
                        return json!({ "ok": true, "clicked": node, "x": cx, "y": cy, "tier": 1 });
                    }
                }
            }
        }
        "screenshot" => {
            let max_w = input["max_width"].as_u64().unwrap_or(1280) as u32;
            if let Ok(mut sess) = glide_capture::ReusableCaptureSession::new()
                && let Ok(obs) = sess.grab(0, max_w, true, None)
                && let Some(bgra) = obs.frame
                && let Ok(frame) = glide_capture::encode_bgra_as_bmp24(&bgra.bytes, bgra.width, bgra.height, bgra.dhash)
            {
                let ts = obs.meta.captured_ms;
                let dir = crate::config::dir().join("cache/screen");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(format!("screen-{ts}.bmp"));
                if std::fs::write(&path, &frame.bytes).is_ok() {
                    return json!({
                        "ok": true,
                        "path": path.to_string_lossy(),
                        "dhash": frame.dhash,
                        "width": frame.width,
                        "height": frame.height,
                        "display_id": obs.meta.display.display_id,
                        "dpi_x": obs.meta.display.dpi_x,
                        "dpi_y": obs.meta.display.dpi_y,
                        "origin_x": obs.meta.display.origin_x,
                        "origin_y": obs.meta.display.origin_y,
                        "active_hwnd": obs.meta.active_hwnd,
                        "backend": obs.meta.backend,
                    });
                }
            }
            if let Ok(frame) = glide_capture::capture_primary_windows_bmp(max_w) {
                let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                let dir = crate::config::dir().join("cache/screen");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join(format!("screen-{ts}.bmp"));
                if std::fs::write(&path, &frame.bytes).is_ok() {
                    return json!({ "ok": true, "path": path.to_string_lossy(), "dhash": frame.dhash, "width": frame.width, "height": frame.height });
                }
            }
        }
        "click" | "double_click" | "right_click" | "middle_click" | "move" | "drag" | "type" | "key" | "scroll" => {
            if let Some(msg) = glide_control::PrivilegeGuard::check_foreground().user_message() {
                crate::windows_hud::show_notice(&msg, true);
                return json!({ "ok": false, "error": msg, "privilege_blocked": true });
            }
            let _held_guard = glide_control::HeldInputGuard::new();
            let mut req = input.clone();
            if !req.is_object() {
                req = json!({});
            }
            if let Some(obj) = req.as_object_mut() {
                obj.insert("action".into(), json!(action));
            }
            return match windows_runtime::call_daemon(&req) {
                Ok(res) => res,
                Err(e) => json!({"ok": false, "error": e}),
            };
        }
        _ => {}
    }
    let mut req = input.clone();
    if !req.is_object() {
        req = json!({});
    }
    if let Some(obj) = req.as_object_mut() {
        obj.insert("action".into(), json!(action));
    }
    match windows_runtime::call_daemon(&req) {
        Ok(res) => res,
        Err(e) => json!({"ok": false, "error": e}),
    }
}

#[cfg(target_os = "macos")]
fn run_macos_osascript(script: &str) -> Result<String, String> {
    match Command::new("osascript").args(["-e", script]).output() {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(target_os = "macos")]
fn macos_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
fn run_macos_single(action: &str, input: &Value) -> Value {
    match action {
        "hide_overlay" => {
            hide_overlay();
            json!({"ok": true})
        }
        "pill" => {
            let text = input["text"].as_str().unwrap_or("Vouy is working...");
            crate::preview::glide_hud_show(text, "working");
            json!({"ok": true, "shown": "pill"})
        }
        "callout" | "highlight" | "point" => {
            let x = input["x"].as_f64().unwrap_or(0.5);
            let y = input["y"].as_f64().unwrap_or(0.5);
            let w = input["w"].as_f64().or_else(|| input["width"].as_f64()).unwrap_or(0.0);
            let h = input["h"].as_f64().or_else(|| input["height"].as_f64()).unwrap_or(0.0);
            let label = input["text"].as_str().unwrap_or("Look here");
            let kind = if w > 0.0 && h > 0.0 { "box" } else { "circle" };
            let ann = json!({"op": "annotate", "kind": kind, "x": x, "y": y, "w": w, "h": h, "text": label});
            let ok = crate::preview::glide_exec_action(&ann.to_string());
            json!({"ok": ok, "shown": action})
        }
        "wait" => {
            let ms = input["ms"].as_u64().unwrap_or(300).clamp(10, 10000);
            std::thread::sleep(std::time::Duration::from_millis(ms));
            json!({"ok": true, "waited_ms": ms})
        }
        "inspect_state" | "state" | "desktop_state" => {
            let script = r#"
tell application "System Events"
  set frontApp to name of first application process whose frontmost is true
  set frontWin to ""
  try
    set frontWin to name of front window of first application process whose frontmost is true
  end try
  set appNames to name of every application process whose background only is false
  return frontApp & "|||" & frontWin & "|||" & (appNames as string)
end tell"#;
            match run_macos_osascript(script) {
                Ok(out) => {
                    let parts: Vec<&str> = out.splitn(3, "|||").collect();
                    let active_app = parts.first().copied().unwrap_or("");
                    let active_title = parts.get(1).copied().unwrap_or("");
                    let apps: Vec<&str> = parts.get(2).copied().unwrap_or("").split(", ").filter(|s| !s.is_empty()).collect();
                    json!({
                        "ok": true,
                        "active_window": {"app": active_app, "title": active_title, "active": true},
                        "apps": apps
                    })
                }
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        "list_apps" | "list_windows" => {
            let script = r#"tell application "System Events" to get name of every application process whose background only is false"#;
            match run_macos_osascript(script) {
                Ok(out) => {
                    let apps: Vec<&str> = out.split(", ").filter(|s| !s.is_empty()).collect();
                    json!({"ok": true, "apps": apps})
                }
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        "focus_window" | "window_action" => {
            let target = input["app"].as_str().or_else(|| input["title"].as_str()).unwrap_or("").trim();
            if target.is_empty() {
                return json!({"ok": false, "error": "Missing app/title"});
            }
            let esc = macos_escape(target);
            let op = input["window_op"].as_str().unwrap_or("focus");
            let script = match op {
                "close" => format!(r#"tell application "{esc}" to close front window"#),
                "minimize" => format!(r#"tell application "{esc}" to set miniaturized of front window to true"#),
                _ => format!(r#"tell application "{esc}" to activate"#),
            };
            match run_macos_osascript(&script) {
                Ok(_) => json!({"ok": true, "app": target, "window_op": op}),
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        "read_ui" | "read_screen" => {
            let script = r#"
tell application "System Events"
  set p to first application process whose frontmost is true
  set outList to {}
  try
    set uiElems to entire contents of front window of p
    set lim to count of uiElems
    if lim > 60 then set lim to 60
    repeat with i from 1 to lim
      set e to item i of uiElems
      try
        set nm to name of e
        if nm is not missing value and nm is not "" then
          set pos to position of e
          set sz to size of e
          set end of outList to (role of e) & "|" & nm & "|" & ((item 1 of pos) + ((item 1 of sz) / 2)) & "|" & ((item 2 of pos) + ((item 2 of sz) / 2))
        end if
      end try
    end repeat
  end try
  set AppleScript's text item delimiters to "\n"
  return outList as string
end tell"#;
            match run_macos_osascript(script) {
                Ok(out) => {
                    let elements: Vec<Value> = out
                        .lines()
                        .filter_map(|line| {
                            let p: Vec<&str> = line.splitn(4, '|').collect();
                            if p.len() == 4 {
                                Some(json!({
                                    "role": p[0],
                                    "name": p[1],
                                    "cx": p[2].parse::<f64>().unwrap_or(0.0).round() as i64,
                                    "cy": p[3].parse::<f64>().unwrap_or(0.0).round() as i64
                                }))
                            } else {
                                None
                            }
                        })
                        .collect();
                    json!({"ok": true, "count": elements.len(), "elements": elements})
                }
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        "click_text" => {
            let needle = input["text"].as_str().unwrap_or("").trim().to_lowercase();
            if needle.is_empty() {
                return json!({"ok": false, "error": "Missing text to click"});
            }
            let ui = run_macos_single("read_ui", input);
            if let Some(arr) = ui["elements"].as_array() {
                for el in arr {
                    if el["name"].as_str().unwrap_or("").to_lowercase().contains(&needle) {
                        let cx = el["cx"].as_f64().unwrap_or(0.0);
                        let cy = el["cy"].as_f64().unwrap_or(0.0);
                        let act = json!({"op": "click", "x": cx, "y": cy});
                        if crate::preview::glide_exec_action(&act.to_string()) {
                            return json!({"ok": true, "clicked": el, "x": cx, "y": cy});
                        }
                    }
                }
            }
            json!({"ok": false, "error": format!("Could not find UI element matching '{needle}'")})
        }
        "screenshot" => {
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let dir = crate::config::dir().join("cache/screen");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("screen-{ts}.jpg"));
            let max_w = input["max_width"].as_u64().unwrap_or(1280).clamp(640, 2560);
            match Command::new("screencapture").args(["-x", "-t", "jpg"]).arg(&path).status() {
                Ok(st) if st.success() => {
                    let _ = Command::new("sips").args(["--resampleWidth", &max_w.to_string()]).arg(&path).stdout(Stdio::null()).stderr(Stdio::null()).status();
                    json!({"ok": true, "path": path.to_string_lossy()})
                }
                Ok(st) => json!({"ok": false, "error": format!("screencapture exited with {st}")}),
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            }
        }
        "open_app" => {
            let name = input["app"].as_str().unwrap_or("").trim();
            if name.is_empty() {
                return json!({"ok": false, "error": "Missing app name"});
            }
            match Command::new("open").args(["-a", name]).status() {
                Ok(st) if st.success() => json!({"ok": true, "opened": name}),
                Ok(st) => json!({"ok": false, "error": format!("open exited with {st}")}),
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            }
        }
        "open_url" => {
            let url = input["url"].as_str().unwrap_or("").trim();
            if url.is_empty() || url.chars().any(char::is_whitespace) || !(url.starts_with("http://") || url.starts_with("https://")) {
                return json!({"ok": false, "error": "URL must start with http:// or https://"});
            }
            match Command::new("open").arg(url).status() {
                Ok(st) if st.success() => json!({"ok": true, "opened": url}),
                Ok(st) => json!({"ok": false, "error": format!("open exited with {st}")}),
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            }
        }
        "browser" => {
            let browser = input["browser"].as_str().unwrap_or("").trim();
            let bop = input["browser_action"].as_str().unwrap_or("open_url");
            if !browser.is_empty() {
                let _ = run_macos_single("focus_window", &json!({"app": browser}));
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            match bop {
                "open_url" => {
                    let url = input["url"].as_str().unwrap_or("").trim();
                    if url.is_empty() || url.chars().any(char::is_whitespace) || !(url.starts_with("http://") || url.starts_with("https://")) {
                        return json!({"ok": false, "error": "URL must start with http:// or https://"});
                    }
                    if !browser.is_empty() {
                        let _ = Command::new("open").args(["-a", browser, url]).status();
                        json!({"ok": true, "url": url, "browser": browser})
                    } else {
                        run_macos_single("open_url", &json!({"url": url}))
                    }
                }
                "new_tab" => run_macos_single("key", &json!({"combo": "cmd+t"})),
                "close_tab" => run_macos_single("key", &json!({"combo": "cmd+w"})),
                "next_tab" => run_macos_single("key", &json!({"combo": "ctrl+tab"})),
                "prev_tab" => run_macos_single("key", &json!({"combo": "ctrl+shift+tab"})),
                "back" => run_macos_single("key", &json!({"combo": "cmd+["})),
                "forward" => run_macos_single("key", &json!({"combo": "cmd+]"})),
                "refresh" | "reload" => run_macos_single("key", &json!({"combo": "cmd+r"})),
                "address_bar" | "navigate" => {
                    let _ = run_macos_single("key", &json!({"combo": "cmd+l"}));
                    if let Some(url) = input["url"].as_str().filter(|u| !u.is_empty()) {
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        let _ = run_macos_single("type", &json!({"text": url}));
                        let _ = run_macos_single("key", &json!({"combo": "return"}));
                    }
                    json!({"ok": true, "browser_action": bop})
                }
                "find" => {
                    let _ = run_macos_single("key", &json!({"combo": "cmd+f"}));
                    if let Some(q) = input["text"].as_str().filter(|s| !s.is_empty()) {
                        std::thread::sleep(std::time::Duration::from_millis(60));
                        let _ = run_macos_single("type", &json!({"text": q}));
                        let _ = run_macos_single("key", &json!({"combo": "return"}));
                    }
                    json!({"ok": true})
                }
                "scroll_down" => run_macos_single("scroll", &json!({"dy": -420})),
                "scroll_up" => run_macos_single("scroll", &json!({"dy": 420})),
                _ => json!({"ok": false, "error": format!("Unknown browser_action: {bop}")}),
            }
        }
        "clipboard_get" => match Command::new("pbpaste").output() {
            Ok(out) if out.status.success() => json!({"ok": true, "text": String::from_utf8_lossy(&out.stdout)}),
            Ok(out) => json!({"ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}),
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        },
        "clipboard_set" => {
            let txt = input["text"].as_str().unwrap_or("");
            match Command::new("pbcopy").stdin(Stdio::piped()).spawn() {
                Ok(mut child) => {
                    if let Some(mut stdin) = child.stdin.take() {
                        use std::io::Write;
                        let _ = stdin.write_all(txt.as_bytes());
                    }
                    let _ = child.wait();
                    json!({"ok": true})
                }
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            }
        }
        "click" | "double_click" | "right_click" | "middle_click" | "move" | "drag" | "type" | "key" | "scroll" => {
            let mut act = input.clone();
            if let Some(obj) = act.as_object_mut() {
                obj.insert("op".into(), json!(action));
            }
            if crate::preview::glide_exec_action(&act.to_string()) {
                json!({"ok": true})
            } else {
                json!({"ok": false, "error": format!("macOS accessibility/CGEvent action '{action}' failed. Check Accessibility permissions in System Settings.")})
            }
        }
        "applescript" => {
            let script = input["script"].as_str().unwrap_or("").trim();
            if script.is_empty() {
                return json!({"ok": false, "error": "Missing script"});
            }
            match run_macos_osascript(script) {
                Ok(out) => json!({"ok": true, "output": out}),
                Err(e) => json!({"ok": false, "error": e}),
            }
        }
        _ => json!({"ok": false, "error": format!("Unknown computer_use action: {action}")}),
    }
}

fn run_single(action: &str, input: &Value) -> Value {
    if action == "circle" {
        let mut target = input.clone();
        for key in ["w", "h", "width", "height"] { target[key] = json!(0); }
        return run_single("point", &target);
    }
    if action == "wait" {
        let ms = input["ms"].as_i64().unwrap_or(300).clamp(10, 10_000) as u64;
        std::thread::sleep(std::time::Duration::from_millis(ms));
        return json!({"ok": true, "waited_ms": ms});
    }
    #[cfg(target_os = "linux")]
    {
        run_linux_single(action, input)
    }
    #[cfg(target_os = "windows")]
    {
        run_windows_single(action, input)
    }
    #[cfg(target_os = "macos")]
    {
        if action != "hide_overlay" {
            crate::preview::glide_exec_action(r#"{"op":"activity"}"#);
        }
        run_macos_single(action, input)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (action, input);
        json!({"ok": false, "error": "Computer use is not supported on this platform."})
    }
}

fn run_batch(input: &Value) -> Value {
    let Some(steps) = input["actions"].as_array() else {
        return json!({"ok": false, "error": "batch requires an 'actions' array of step objects"});
    };
    if steps.is_empty() {
        return json!({"ok": true, "count": 0, "results": []});
    }
    let continue_on_error = input["continue_on_error"].as_bool().unwrap_or(false);
    let mut results = Vec::with_capacity(steps.len().min(32));
    let mut all_ok = true;
    for (idx, step) in steps.iter().take(32).enumerate() {
        let act = step["action"].as_str().or_else(|| step["op"].as_str()).unwrap_or("");
        if act.is_empty() || act == "batch" {
            all_ok = false;
            results.push(json!({"step": idx, "action": act, "ok": false, "error": "Expected a step object with a non-batch action, e.g. {\"action\":\"wait\",\"ms\":500}"}));
            if !continue_on_error {
                break;
            }
            continue;
        }
        let res = run_single(act, step);
        let ok = res["ok"].as_bool().unwrap_or(false);
        results.push(json!({"step": idx, "action": act, "result": res}));
        if !ok {
            all_ok = false;
            if !continue_on_error {
                break;
            }
        }
    }
    json!({"ok": all_ok, "count": results.len(), "results": results})
}

pub fn run(action: &str, input: &Value) -> Value {
    if !crate::config::computer_use_enabled() {
        return json!({"ok": false, "error": "Computer use is disabled. Enable it in Settings -> Agent & Runtime -> Computer use."});
    }
    if action == "batch" { run_batch(input) } else { run_single(action, input) }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_monitor_resolutions_across_compositors() {
        assert_eq!(super::parse_resolution_from_text("HDMI-1 connected 2560x1440+0+0"), Some((2560, 1440)));
        assert_eq!(super::parse_resolution_from_text("Mode: 3840x2160@60.00Hz*"), Some((3840, 2160)));
        assert_eq!(super::parse_resolution_from_text("no resolution here"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn overlay_payload_maps_coordinates_sky_pill_and_callout() {
        let click = super::linux_runtime::overlay_payload_for("click", &json!({"x": 0.4, "y": 0.6})).unwrap();
        assert_eq!(click["op"], "click");
        assert_eq!(click["x"], 0.4);
        assert_eq!(click["y"], 0.6);

        let pill = super::linux_runtime::overlay_payload_for("pill", &json!({"text": "Opening Firefox"})).unwrap();
        assert_eq!(pill["op"], "pill");
        assert_eq!(pill["text"], "Opening Firefox");

        let callout = super::linux_runtime::overlay_payload_for(
            "callout",
            &json!({"x": 0.3, "y": 0.4, "w": 0.2, "h": 0.1, "text": "Click Save here"}),
        )
        .unwrap();
        assert_eq!(callout["op"], "callout");
        assert_eq!(callout["w"], 0.2);
        assert_eq!(callout["text"], "Click Save here");

        let hide = super::linux_runtime::overlay_payload_for("hide_overlay", &json!({})).unwrap();
        assert_eq!(hide["op"], "hide");
    }

    #[test]
    fn batch_runs_wait_steps_without_a_desktop_daemon() {
        let res = super::run_batch(&json!({"actions": [{"action": "wait", "ms": 10}, {"action": "wait", "ms": 0}]}));
        assert_eq!(res["ok"], true);
        assert_eq!(res["count"], 2);
        assert_eq!(res["results"][1]["result"]["waited_ms"], 10);
    }

    #[test]
    fn batch_rejects_missing_actions_array() {
        let res = super::run_batch(&json!({}));
        assert_eq!(res["ok"], false);
    }
}
