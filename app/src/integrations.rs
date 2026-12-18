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
    pub hint: &'static str,
}

pub const CLIENTS: [Client; 4] = [
    Client { name: "Claude Code", binary: "claude", command: "claude auth login", hint: "Sign in with the official Claude Code CLI" },
    Client { name: "Antigravity", binary: "agy", command: "agy login", hint: "Sign in with the official Antigravity CLI" },
    Client { name: "OpenCode", binary: "opencode", command: "opencode auth login", hint: "Sign in with the official OpenCode CLI" },
    Client { name: "Muse Code", binary: "muse", command: "muse auth set", hint: "Sign in with the official Muse Code CLI" },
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
        return Err("Set VOUY_TELEGRAM_TOKEN and VOUY_TELEGRAM_OWNER (your numeric user ID). See https://vo.uy/docs/telegram".into());
    }
    let models = std::env::var("VOUY_TELEGRAM_MODELS").unwrap_or_default();
    let choices: Vec<_> = models
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let mut model = None;
    let mut offset = 0i64;
    let bot = api(&token, "getMe", json!({}))?;
    println!(
        "Listening as {} in {}. Ctrl+C stops the bridge.",
        bot["username"],
        std::env::current_dir().unwrap_or_default().display()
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
        let send = |text: &str| {
            api(
                &token,
                "sendMessage",
                json!({"chat_id":id,"text":text.chars().take(1900).collect::<String>(),"protect_content":true,"link_preview_options":{"is_disabled":true}}),
            )
        };
        let reply = if text == "/models" {
            format!(
                "Default model. Choose with /model NAME. Allowed models: {}",
                choices.join(", ")
            )
        } else if let Some(name) = text.strip_prefix("/model ") {
            if name == "default" {
                model = None;
                "Using default model".to_string()
            } else if choices.contains(&name) {
                model = Some(name.to_owned());
                format!("Using {name}")
            } else {
                "Choose a model from /models".into()
            }
        } else if let Some(prompt) = text.strip_prefix("/ask ").filter(|s| !s.trim().is_empty()) {
            send("Working in the selected desktop folder. Requests requiring approval may stop.")?;
            api(
                &token,
                "getUpdates",
                json!({"offset":offset,"limit":1,"timeout":0}),
            )?;
            let mut cmd = crate::engine::command();
            cmd.env_remove("VOUY_TELEGRAM_TOKEN").args([
                "ask",
                "--ask",
                "--no-color",
                "--timeout",
                "100",
            ]);
            if let Some(m) = &model {
                cmd.arg("--model").arg(m);
            }
            match cmd.arg("--").arg(prompt).stdin(Stdio::null()).stderr(Stdio::null()).output(){
                Ok(o) if o.status.success()&&!o.stdout.is_empty()=>String::from_utf8_lossy(&o.stdout).trim().to_string(),
                _=>"Could not complete this request. Check permissions and provider access on the desktop.".into()
            }
        } else {
            "Send /ask followed by a task, or /models to see your choices.".into()
        };
        send(&reply)?;
    }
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
