use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub struct Client {
    pub name: &'static str,
    pub binary: &'static str,
    pub command: &'static str,
    pub install_url: &'static str,
    pub hint: &'static str,
}

pub const CLIENTS: [Client; 4] = [
    Client { name: "Claude Code", binary: "claude", command: "claude auth login", install_url: "https://docs.anthropic.com/en/docs/claude-code", hint: "Sign in with the official Claude Code CLI" },
    Client { name: "Antigravity", binary: "agy", command: "agy login", install_url: "https://antigravity.google", hint: "Install and sign in with the official Antigravity CLI" },
    Client { name: "OpenCode", binary: "opencode", command: "opencode auth login", install_url: "https://opencode.ai/docs", hint: "Sign in with the official OpenCode CLI" },
    Client { name: "Muse Code", binary: "muse", command: "muse auth set", install_url: "https://dev.meta.ai", hint: "Sign in with the official Muse Code CLI" },
];

pub fn resolve_binary(binary: &str) -> Option<std::path::PathBuf> {
    let candidates = [binary.to_string(), format!("{binary}.exe")];
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        for rel in [
            ".local/bin",
            ".antigravity/antigravity/bin",
            ".antigravity/bin",
            ".npm-global/bin",
            ".opencode/bin",
            ".muse/bin",
        ] {
            dirs.push(home.join(rel));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(std::path::PathBuf::from("/opt/homebrew/bin"));
        dirs.push(std::path::PathBuf::from("/usr/local/bin"));
    }
    for dir in dirs {
        for name in &candidates {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn is_installed(binary: &str) -> bool {
    resolve_binary(binary).is_some()
}

pub fn check_status(binary: &str) -> (bool, String) {
    let Some(bin) = resolve_binary(binary) else {
        return (false, String::new());
    };
    match binary {
        "claude" => {
            if let Ok(out) = crate::engine::silent_cmd(bin).args(["auth", "status"]).stdin(Stdio::null()).stderr(Stdio::null()).output()
                && let Ok(v) = serde_json::from_slice::<Value>(&out.stdout)
                && v["loggedIn"] == true
            {
                let sub = v["subscriptionType"].as_str().unwrap_or("");
                let detail = if sub.is_empty() { "Connected".to_string() } else { format!("Connected · {sub}") };
                return (true, detail);
            }
            (false, "CLI ready".into())
        }
        "agy" => {
            let models = crate::cli_bridge::agy_models();
            if !models.is_empty() {
                (true, format!("Connected · {} models", models.len()))
            } else {
                (false, "CLI ready".into())
            }
        }
        _ => (false, "CLI ready".into()),
    }
}

pub fn launch(command: &str) -> std::io::Result<()> {
    if !CLIENTS.iter().any(|c| c.command == command) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    #[cfg(target_os = "macos")]
    let child = Command::new("osascript")
        .args([
            "-e",
            &format!(r#"tell application "Terminal" to do script "{command}""#),
            "-e",
            r#"tell application "Terminal" to activate"#,
        ])
        .spawn()?;
    #[cfg(windows)]
    let child = {
        use std::os::windows::process::CommandExt;
        Command::new("cmd.exe")
            .creation_flags(0x10)
            .args(["/d", "/k", command])
            .spawn()?
    };
    #[cfg(target_os = "linux")]
    let child = Command::new("x-terminal-emulator")
        .arg("-e")
        .args(command.split_whitespace())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = {
            let mut c = child;
            c.wait()
        };
    });
    Ok(())
}

fn api(token: &str, method: &str, data: Value) -> Result<Value, String> {
    let mut child = crate::engine::silent_cmd("curl")
        .args(["-q", "-fsS", "--max-time", "40", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Install curl first")?;
    let payload = serde_json::to_string(&data.to_string()).unwrap();
    writeln!(child.stdin.take().unwrap(),"url = \"https://api.telegram.org/bot{token}/{method}\"\nheader = \"Content-Type: application/json\"\ndata = {payload}").map_err(|_|"Telegram request failed")?;
    let out = child
        .wait_with_output()
        .map_err(|_| "Telegram unavailable")?;
    let result: Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| "Check bot token, network and webhook settings")?;
    if result["ok"] != true {
        return Err("Telegram rejected the request".into());
    }
    Ok(result["result"].clone())
}

fn incoming(m: &Value, id: i64, now: u64) -> Option<&str> {
    if m["chat"]["type"] != "private"
        || m["chat"]["id"] != id
        || m["from"]["id"] != id
        || m["from"]["is_bot"] != false
        || m.get("forward_origin").is_some()
        || now.abs_diff(m["date"].as_u64()?) > 120
    {
        return None;
    }
    m["text"].as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn known_projects() -> Vec<(String, std::path::PathBuf)> {
    let mut out = Vec::new();
    let app_json = crate::config::dir().join("app.json");
    if let Ok(raw) = std::fs::read_to_string(app_json)
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
        && let Some(arr) = v["known_projects"].as_array()
    {
        for item in arr {
            let Some(p_str) = item.as_str() else { continue };
            let p = std::path::PathBuf::from(p_str);
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or(p_str).to_string();
                if !out.iter().any(|(_, existing)| existing == &p) {
                    out.push((name, p));
                }
            }
        }
    }
    out
}

fn find_project<'a>(projects: &'a [(String, std::path::PathBuf)], query: &str) -> Option<&'a (String, std::path::PathBuf)> {
    let q = query.trim().trim_start_matches('@').to_lowercase();
    if q.is_empty() {
        return None;
    }
    projects.iter().find(|(name, _)| name.to_lowercase() == q)
        .or_else(|| projects.iter().find(|(name, _)| name.to_lowercase().contains(&q)))
}

fn extract_at_project(text: &str, projects: &[(String, std::path::PathBuf)]) -> (Option<std::path::PathBuf>, String) {
    let mut picked: Option<std::path::PathBuf> = None;
    let mut kept: Vec<&str> = Vec::new();
    for tok in text.split_whitespace() {
        if picked.is_none()
            && let Some(tag) = tok.strip_prefix('@')
            && let Some((_, path)) = find_project(projects, tag)
        {
            picked = Some(path.clone());
            continue;
        }
        kept.push(tok);
    }
    (picked, kept.join(" "))
}

pub fn telegram() -> Result<(), String> {
    let token = std::env::var("VOUY_TELEGRAM_TOKEN").unwrap_or_default();
    let id = std::env::var("VOUY_TELEGRAM_OWNER")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    if id <= 0
        || !token.contains(':')
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b":-_".contains(&c))
    {
        return Err("Set VOUY_TELEGRAM_TOKEN and VOUY_TELEGRAM_OWNER (your numeric user ID).".into());
    }
    let models = std::env::var("VOUY_TELEGRAM_MODELS").unwrap_or_default();
    let choices: Vec<String> = models
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let allow_all = std::env::var("VOUY_TELEGRAM_ALLOW_ALL").as_deref() == Ok("1");
    let app_url = std::env::var("VOUY_TELEGRAM_APP_URL").ok().filter(|s| s.starts_with("https://"));
    let mut model: Option<String> = None;
    let mut active_cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    if let Some((_, first)) = known_projects().first() {
        active_cwd = first.clone();
    }
    let mut offset = 0i64;
    let bot = api(&token, "getMe", json!({}))?;
    let _ = api(
        &token,
        "setMyCommands",
        json!({"commands":[
            {"command":"projects","description":"List your projects"},
            {"command":"use","description":"Switch active project"},
            {"command":"models","description":"Show available models"},
            {"command":"model","description":"Switch model"},
            {"command":"status","description":"Show current project and model"},
            {"command":"app","description":"Open the Vouy mini app"},
            {"command":"help","description":"Show quick tips"}
        ]}),
    );
    println!(
        "Listening as {} in {}. Ctrl+C stops the bridge.",
        bot["username"],
        active_cwd.display()
    );
    loop {
        let updates = match api(
            &token,
            "getUpdates",
            json!({"timeout":25,"limit":1,"offset":offset,"allowed_updates":["message"]}),
        ) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("{e}");
                std::thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        let Some(update) = updates.get(0) else {
            continue;
        };
        offset = update["update_id"]
            .as_i64()
            .ok_or("Missing Telegram update ID")?
            + 1;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let Some(text) = incoming(&update["message"], id, now) else {
            continue;
        };
        let send = |msg: &str| {
            let mut payload = json!({
                "chat_id": id,
                "text": msg.chars().take(3800).collect::<String>(),
                "protect_content": true,
                "link_preview_options": {"is_disabled": true}
            });
            if let Some(url) = &app_url {
                payload["reply_markup"] = json!({
                    "inline_keyboard": [[{
                        "text": "Open Vouy App",
                        "web_app": {"url": url}
                    }]]
                });
            }
            api(&token, "sendMessage", payload)
        };
        let projects = known_projects();
        let active_name = active_cwd.file_name().and_then(|n| n.to_str()).unwrap_or("home").to_string();

        let reply = if text == "/help" || text == "/start" {
            "Just text me normally like your agent.\n\nTag a project anytime with @name (for example: @vouy run tests).\n\nCommands:\n/projects  List projects\n/use NAME  Switch active project\n/models    Available models\n/model ID  Switch model\n/status    Current project & model\n/app       Open Vouy mini app".into()
        } else if text == "/status" {
            let m = model.as_deref().unwrap_or("default");
            let perm = if allow_all { "allow all actions" } else { "ask before sensitive actions" };
            format!("Project: {active_name}\nModel: {m}\nPermissions: {perm}")
        } else if text == "/app" {
            match &app_url {
                Some(_) => "Tap below to open the Vouy mini app.".into(),
                None => "Set VOUY_TELEGRAM_APP_URL to an HTTPS URL hosting dev/mobile to launch the mini app.".into(),
            }
        } else if text == "/projects" {
            if projects.is_empty() {
                format!("Active: {active_name}\nNo projects saved yet in Vouy.")
            } else {
                let mut lines = vec!["Your projects (use @name or /use name):".to_string()];
                for (name, path) in &projects {
                    let mark = if path == &active_cwd { " (active)" } else { "" };
                    lines.push(format!("- {name}{mark}"));
                }
                lines.join("\n")
            }
        } else if let Some(target) = text.strip_prefix("/use ") {
            match find_project(&projects, target) {
                Some((name, path)) => {
                    active_cwd = path.clone();
                    format!("Switched to {name}")
                }
                None => "Project not found. Send /projects to see your list.".into(),
            }
        } else if text == "/models" {
            if choices.is_empty() {
                "All connected models are enabled. Send /model ID to pick one, or /model default to reset.".into()
            } else {
                format!("Current: {}\nAllowed: {}", model.as_deref().unwrap_or("default"), choices.join(", "))
            }
        } else if let Some(name) = text.strip_prefix("/model ") {
            let name = name.trim();
            if name == "default" {
                model = None;
                "Using default model".to_string()
            } else if choices.is_empty() || choices.iter().any(|c| c == name) {
                model = Some(name.to_owned());
                format!("Using {name}")
            } else {
                "Choose a model from /models".into()
            }
        } else {
            let raw = text.strip_prefix("/ask ").unwrap_or(text);
            let (tagged_dir, prompt) = extract_at_project(raw, &projects);
            if let Some(dir) = tagged_dir {
                active_cwd = dir;
                if prompt.is_empty() {
                    let name = active_cwd.file_name().and_then(|n| n.to_str()).unwrap_or("project");
                    send(&format!("Switched to {name}. What should we work on?"))?;
                    continue;
                }
            }
            let prompt = prompt.trim();
            if prompt.is_empty() {
                continue;
            }
            let _ = api(&token, "sendChatAction", json!({"chat_id": id, "action": "typing"}));
            let _ = api(&token, "getUpdates", json!({"offset": offset, "limit": 1, "timeout": 0}));
            let mut cmd = crate::engine::command();
            cmd.current_dir(&active_cwd)
                .env_remove("VOUY_TELEGRAM_TOKEN")
                .args([
                    "ask",
                    if allow_all { "--allow-all" } else { "--ask" },
                    "--no-color",
                    "--timeout",
                    "100",
                ]);
            if let Some(m) = &model {
                cmd.arg("--model").arg(m);
            }
            match cmd.arg("--").arg(prompt).stdin(Stdio::null()).stderr(Stdio::null()).output() {
                Ok(o) if o.status.success() && !o.stdout.is_empty() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                Ok(o) if !o.stdout.is_empty() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                _ => "Could not complete that. Check provider connection and permissions in Vouy.".into(),
            }
        };
        send(&reply)?;
    }
}

#[test]
fn parses_at_project_mentions() {
    let projects = vec![
        ("vouy".into(), std::path::PathBuf::from("/tmp/vouy")),
        ("shiopa-app".into(), std::path::PathBuf::from("/tmp/shiopa-app")),
    ];
    let (dir, rest) = extract_at_project("@shiopa-app fix the crash", &projects);
    assert_eq!(dir, Some(std::path::PathBuf::from("/tmp/shiopa-app")));
    assert_eq!(rest, "fix the crash");
    let (dir2, rest2) = extract_at_project("hi there", &projects);
    assert_eq!(dir2, None);
    assert_eq!(rest2, "hi there");
}
#[test]
fn telegram_owner_only() {
    let mut m = json!({"chat":{"type":"private","id":45},"from":{"id":45,"is_bot":false},"date":10,"text":"/ask hello"});
    assert_eq!(incoming(&m, 45, 10), Some("/ask hello"));
    assert!(incoming(&m, 46, 10).is_none());
    assert!(incoming(&m, 45, 300).is_none());
    m["chat"]["type"] = json!("group");
    assert!(incoming(&m, 45, 10).is_none());
}

#[test]
fn connect_clients_exclude_duplicates() {
    let names: Vec<&str> = CLIENTS.iter().map(|c| c.name).collect();
    assert_eq!(names, vec!["Claude Code", "Antigravity", "OpenCode", "Muse Code"]);
    assert!(!names.contains(&"Codex CLI"));
    assert!(!names.contains(&"Grok Build"));
}

#[test]
fn launch_rejects_unknown_command() {
    assert!(launch("rm -rf /").is_err());
}

#[test]
fn resolve_binary_missing_returns_none() {
    assert!(resolve_binary("__vouy_nonexistent_cli_binary__").is_none());
}
