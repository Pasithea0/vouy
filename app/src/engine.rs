use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use futures::channel::{mpsc, oneshot};
use serde_json::{Value, json};

pub enum Incoming {
    Notification { method: String, params: Value },
    Request { id: Value, method: String, params: Value },
    Exited(String),
}

pub struct Engine {
    pub key: u64,
    /// Lines for the engine's input. A thread of their own writes them: the pipe
    /// is full while the engine is busy, and the window must not wait for it.
    lines: Mutex<Option<std::sync::mpsc::Sender<Vec<u8>>>>,
    child: Mutex<Child>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>,
    next: AtomicU64,
    stderr: Arc<Mutex<String>>,
    /// The folder and memory text this engine was given.
    memory: Mutex<(String, String)>,
}

static KEYS: AtomicU64 = AtomicU64::new(1);

/// The backend that answers `acp`. Vouy's own engine is built in; a fork may ship a different
/// backend beside the app instead, which is what the Hermes build does.
pub fn binary() -> PathBuf {
    if let Ok(p) = std::env::var("VOUY_BIN") {
        return PathBuf::from(p);
    }
    if let Some(companion) = companion_backend() {
        return companion;
    }
    // Nothing to run. Hand back the bare name rather than this executable: a window that spawns
    // itself as its own backend fails in a way nobody can read.
    PathBuf::from(if cfg!(windows) { "vouy-hermes.exe" } else { "vouy-hermes" })
}

/// `vouy-hermes` beside this executable, then in the `hermes/bin` of any folder above it (a checkout
/// build sits at `app/target/debug`), then on `PATH`. A bundle ships it beside the app; a checkout
/// finds it in its own hermes folder without anyone setting `VOUY_BIN`.
fn companion_backend() -> Option<PathBuf> {
    let name = if cfg!(windows) { "vouy-hermes.exe" } else { "vouy-hermes" };
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|dir| dir.to_path_buf());
        while let Some(current) = dir {
            for candidate in [current.join(name), current.join("hermes").join("bin").join(name)] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            dir = current.parent().map(|parent| parent.to_path_buf());
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|candidate| candidate.is_file())
}

pub fn silent_cmd<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub fn command() -> Command {
    let mut cmd = silent_cmd(binary());
    cmd.envs(environment());
    crate::lifeline::tie(&mut cmd);
    cmd
}

/// One question, one answer. `status`, `discover`, `probe` and `servers` each print a single
/// JSON document, so the window can ask about the backend without opening an ACP session.
///
/// It goes through `command()`, exactly as the ACP child does, so both see the same environment
/// and therefore the same saved server: `servers use` writes the backend's own config file, and
/// nothing here keeps a second copy of the address or the credential.
pub fn ask(args: &[&str]) -> Result<Value, String> {
    let mut cmd = command();
    cmd.args(args).arg("--json").stdin(Stdio::null());
    if let Some(home) = dirs::home_dir() {
        cmd.current_dir(home);
    }
    let out = cmd.output().map_err(|e| format!("Couldn't run {}: {e}", binary().display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    // A document that came whole, first; then the last line of a noisy stdout.
    if let Ok(doc) = serde_json::from_str::<Value>(text.trim()) {
        return Ok(doc);
    }
    if let Some(doc) = text.lines().rev().filter(|l| !l.trim().is_empty()).find_map(|l| serde_json::from_str::<Value>(l.trim()).ok()) {
        return Ok(doc);
    }
    let err = String::from_utf8_lossy(&out.stderr).lines().filter(|l| !l.trim().is_empty()).last().unwrap_or_default().trim().to_string();
    Err(if err.is_empty() {
        format!("{} answered nothing for `{}`.", binary().display(), args.join(" "))
    } else {
        err
    })
}

fn read_json(path: PathBuf) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

fn environment() -> Vec<(String, String)> {
    let home = dirs::home_dir().unwrap_or_default();
    let dir = home.join(".vouy");
    let mut env = vec![];
    let (steps,tokens)=match crate::db::pref("run_budget").as_ref().and_then(Value::as_str) {
        Some("quick") => ("6","32000"),
        Some("focused") => ("16","128000"),
        _ => ("0","0"),
    };
    if std::env::var_os("VOUY_TURN_INPUT_LIMIT").is_none() && tokens!="0" {
        env.push(("VOUY_TURN_INPUT_LIMIT".into(),tokens.into()));
    }
    if std::env::var_os("VOUY_MAX_AGENT_STEPS").is_none() {
        env.push(("VOUY_MAX_AGENT_STEPS".into(), steps.into()));
    }
    if let Some(lang) = crate::i18n::engine_lang() {
        env.push(("VOUY_LANG".into(), lang));
    }
    #[cfg(not(windows))]
    {
        let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
        env.push(("PATH".into(), format!("/opt/homebrew/bin:/usr/local/bin:{}:{path}", home.join(".local/bin").display())));
    }
    #[cfg(windows)]
    {
        // The engine keeps its settings and keys under $HOME/.vouy, and the app
        // reads them from the user profile. Git Bash, MSYS and Cygwin often set
        // HOME elsewhere, which split them into two folders: providers looked
        // unset and every send failed. Give the engine the app's home.
        if !home.as_os_str().is_empty() {
            env.push(("HOME".into(), home.to_string_lossy().into_owned()));
        }
        let path = std::env::var("PATH").unwrap_or_default();
        let local_bin = home.join(".local").join("bin");
        let prog_bin = dirs::data_local_dir().unwrap_or_else(|| home.clone()).join("Programs").join("vouy").join("bin");
        let mut full_path = format!("{};{};{path}", prog_bin.display(), local_bin.display());
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            let npm_bin = PathBuf::from(appdata).join("npm");
            full_path.push(';');
            full_path.push_str(&npm_bin.to_string_lossy());
        }
        env.push(("PATH".into(), full_path));
    }
    let settings = read_json(dir.join("settings.json"));
    let keys = read_json(dir.join("keys.json"));
    if let Some(providers) = settings["providers"].as_object() {
        for (name, p) in providers {
            if let (Some(var), Some(key)) = (p["auth"]["env"].as_str(), keys[name].as_str()) {
                env.push((var.into(), key.into()));
            }
        }
    }
    let proxy = &read_json(dir.join("desktop.json"))["proxy"];
    if let Some(url) = proxy["url"].as_str().filter(|u| !u.is_empty()) {
        for n in ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY"] {
            env.push((n.into(), url.into()));
        }
    }
    if let Some(np) = proxy["noProxy"].as_str().filter(|u| !u.is_empty()) {
        env.push(("no_proxy".into(), np.into()));
        env.push(("NO_PROXY".into(), np.into()));
    }
    env.push((
        "VOUY_TRIVIAL_FAST_PATH".into(),
        if crate::config::trivial_fast_path_enabled() { "1".into() } else { "0".into() },
    ));
    env.push((
        "VOUY_PROMPT_CACHING".into(),
        if crate::config::prompt_caching_enabled() { "1".into() } else { "0".into() },
    ));
    env.push((
        "VOUY_CACHE_WARMING".into(),
        if crate::config::cache_warming_enabled() { "1".into() } else { "0".into() },
    ));
    env.push((
        "VOUY_AUTO_COMPACT_PERCENT".into(),
        crate::config::auto_compact_percent().to_string(),
    ));
    env
}

/// Writes what it is sent, in order, and closes the input once nobody sends.
fn writer(mut stdin: ChildStdin) -> std::sync::mpsc::Sender<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        for line in rx {
            if stdin.write_all(&line).and_then(|()| stdin.flush()).is_err() {
                break;
            }
        }
    });
    tx
}

impl Engine {
    /// An engine that answers nothing.
    #[cfg(all(test, unix))]
    pub fn mute() -> Arc<Self> {
        let mut child = std::process::Command::new("sleep").arg("20").stdin(Stdio::piped()).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        Arc::new(Self { key: 0, lines: Mutex::new(Some(writer(stdin))), child: Mutex::new(child), pending: Arc::default(), next: AtomicU64::new(1), stderr: Arc::default(), memory: Mutex::default() })
    }

    pub fn spawn(tx: mpsc::UnboundedSender<(u64, Incoming)>) -> Result<Arc<Self>, String> {
        let mut child = command()
            .arg("acp")
            .current_dir(dirs::home_dir().unwrap_or_default())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start a session: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut err = child.stderr.take().ok_or("no stderr")?;
        let key = KEYS.fetch_add(1, Ordering::Relaxed);
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>> = Arc::default();
        let stderr = Arc::new(Mutex::new(String::new()));
        let engine = Arc::new(Self { key, lines: Mutex::new(Some(writer(stdin))), child: Mutex::new(child), pending: pending.clone(), next: AtomicU64::new(1), stderr: stderr.clone(), memory: Mutex::default() });
        {
            let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
            live.retain(|e| e.strong_count() > 0);
            live.push(Arc::downgrade(&engine));
        }

        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut s = stderr.lock().unwrap();
                s.push_str(&String::from_utf8_lossy(&buf[..n]));
                if s.len() > 8000 {
                    let cut = s.len() - 4000;
                    let cut = (cut..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(cut);
                    s.drain(..cut);
                }
            }
        });

        let stderr_tail = engine.stderr.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line=String::with_capacity(8192);
            loop {
                line.clear();
                if line.capacity()>512*1024 {line=String::with_capacity(8192);}
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {},
                    Err(e) if e.kind()==std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(Value::Object(mut msg)) = serde_json::from_str::<Value>(&line) else { continue };
                let method = match msg.remove("method") { Some(Value::String(name)) => Some(name), _ => None };
                let id = msg.remove("id").unwrap_or(Value::Null);
                match (method, id.is_null()) {
                    (Some(method), false) => {
                        let _ = tx.unbounded_send((key, Incoming::Request { id, method, params: msg.remove("params").unwrap_or_default() }));
                    }
                    (Some(method), true) => {
                        let _ = tx.unbounded_send((key, Incoming::Notification { method, params: msg.remove("params").unwrap_or_default() }));
                    }
                    (None, false) => {
                        if let Some(n) = id.as_u64()
                            && let Some(done) = pending.lock().unwrap().remove(&n)
                        {
                            let res = if msg.get("error").is_none_or(Value::is_null) {
                                Ok(msg.remove("result").unwrap_or_default())
                            } else {
                                Err(msg["error"]["message"].as_str().unwrap_or("Request failed").to_string())
                            };
                            let _ = done.send(res);
                        }
                    }
                    _ => {}
                }
            }
            for (_, done) in pending.lock().unwrap().drain() {
                let _ = done.send(Err("Session disconnected. Send again to reconnect.".into()));
            }
            let tail = stderr_tail.lock().unwrap().lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string();
            let _ = tx.unbounded_send((key, Incoming::Exited(tail)));
        });
        Ok(engine)
    }

    fn send(&self, msg: Value) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(&msg)?;
        line.push(b'\n');
        let lines = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        lines.as_ref().and_then(|l| l.send(line).ok()).ok_or(std::io::ErrorKind::BrokenPipe.into())
    }

    pub fn call(&self, method: &str, params: Value) -> oneshot::Receiver<Result<Value, String>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (done, rx) = oneshot::channel();
        {
            let mut pending=self.pending.lock().unwrap();
            pending.retain(|_,tx|!tx.is_canceled());
            pending.insert(id,done);
        }
        if self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).is_err()
            && let Some(tx)=self.pending.lock().unwrap().remove(&id) {
            let _=tx.send(Err("Engine disconnected before the request was sent.".into()));
        }
        rx
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.call(method, params).await.unwrap_or_else(|_| Err("Session disconnected. Send again to reconnect.".into()))
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn respond(&self, id: Value, result: Value) {
        let _ = self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    pub fn respond_error(&self, id: Value) {
        let _ = self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}));
    }

    /// `cwd` picks which project's memories the model gets. They are fixed for
    /// the engine's life, so it keeps what it sent (see `memory_stale`).
    pub async fn initialize(&self, cwd: &str) -> Result<Value, String> {
        let memory = crate::memory::host_instructions(cwd);
        *self.memory.lock().unwrap() = (cwd.to_string(), memory.clone());
        let (tell, told) = oneshot::channel();
        let folder = cwd.to_string();
        std::thread::spawn(move || tell.send(crate::toolkit::icloud_note(&folder)));
        let cloud = told.await.unwrap_or_default();
        let tools = tools();
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false, "session": {"notices": {}}, "_meta": {"vouy": {"configOptionUpdates": true}}, "libvouy": {"tools": tools, "instructions": format!("{HOST_INSTRUCTIONS}{}{}{cloud}{}{memory}", telegram_note(), if crate::config::persistent_mode_enabled() { PERSISTENT_INSTRUCTIONS } else { "" }, crate::toolkit::menu(cwd))}},
                "clientInfo": {"name": "vouy-app", "title": "Vouy", "version": env!("CARGO_PKG_VERSION")}
            }),
        )
        .await
    }

    /// Whether the saved memories have changed since this engine got them.
    pub fn memory_stale(&self) -> bool {
        let (cwd, sent) = self.memory.lock().unwrap().clone();
        crate::memory::host_instructions(&cwd) != sent
    }

    pub fn stop(&self) {
        // Closing its input lets the engine save and end the commands it is
        // running. Killed outright, it left them behind.
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Ok(mut child) = self.child.lock() {
            crate::lifeline::close_child(&mut child, std::time::Duration::from_millis(1500));
        }
    }
}

static LIVE: Mutex<Vec<std::sync::Weak<Engine>>> = Mutex::new(Vec::new());

/// Stops every engine at once, so quitting waits for the slowest and not the sum.
pub fn stop_all() {
    let live: Vec<_> = std::mem::take(&mut *LIVE.lock().unwrap_or_else(|e| e.into_inner())).iter().filter_map(std::sync::Weak::upgrade).collect();
    std::thread::scope(|s| {
        for engine in &live {
            s.spawn(|| engine.stop());
        }
    });
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Vouy's own tools, sent with every request, so each word here costs again and again.
fn tools() -> Vec<Value> {
    let mut tools = vec![
        bg_task_tool(),
        browser_inspect_tool(),
        browser_screenshot_tool(),
        memory_manage_tool(),
        media_generate_tool(),
        document_create_tool(),
        tides_tool(),
        crate::toolkit::tool(),
    ];
    if crate::config::agent_team_enabled() { tools.push(team_ask_tool()); }
    if crate::config::crew_beta_enabled() { tools.push(crew_delegate_tool()); }
    if crate::config::computer_use_enabled() { tools.push(computer_use_tool()); }
    if cfg!(target_os = "macos") {
        tools.push(imessage_send_tool());
        tools.push(email_send_tool());
        tools.push(voice_call_tool());
    }
    tools
}

fn bg_task_tool() -> Value {
    json!({
        "name": "bg_task",
        "description": "Run a server, watcher or build of over a minute in the background. start (command, cwd), status, wait (timeout_secs), stop (task_id), list.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["start", "status", "wait", "stop", "list"]},
                "command": {"type": "string"},
                "cwd": {"type": "string"},
                "task_id": {"type": "string"},
                "timeout_secs": {"type": "integer"}
            },
            "required": ["action"]
        }
    })
}

fn browser_inspect_tool() -> Value {
    json!({
        "name": "browser_inspect",
        "description": "Page title, headings, text, console logs and errors of the built-in browser.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "url": {"type": "string", "description": "Load this first."}
            }
        }
    })
}

fn browser_screenshot_tool() -> Value {
    json!({
        "name": "browser_screenshot",
        "description": "Save a PNG of the built-in browser and return its path.",
        "inputSchema": {
            "type": "object",
            "properties": {}
        }
    })
}

fn crew_delegate_tool() -> Value {
    json!({
        "name": "crew_delegate",
        "description": "Give an independent subtask to Crew teammates, picked by role when no agent is named. Give each a separate scope and a way to check it. Actions: list, delegate.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "delegate"]},
                "agent": {"type": "string"},
                "agents": {"type": "array", "items": {"type": "string"}, "description": "Several at once."},
                "task": {"type": "string", "description": "A self-contained brief with the expected result."}
            },
            "required": ["action"]
        }
    })
}

fn memory_manage_tool() -> Value {
    json!({
        "name": "memory_manage",
        "description": "List, search, add, update, toggle or delete what Vouy remembers across chats, for this project or everywhere. Never store keys or secrets.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "search", "add", "update", "toggle", "delete"]},
                "scope": {"type": "string", "enum": ["global", "project", "all"]},
                "category": {"type": "string"},
                "content": {"type": "string"},
                "tags": {"type": "string"},
                "query": {"type": "string"},
                "id": {"type": "integer"},
                "enabled": {"type": "boolean"},
                "limit": {"type": "integer"}
            },
            "required": ["action"]
        }
    })
}

fn media_generate_tool() -> Value {
    json!({
        "name": "media_generate",
        "description": "image_search finds existing pictures on Wikimedia Commons. image, audio (speech) and video are generated with the user's provider.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "modality": {"type": "string", "enum": ["image", "image_search", "audio", "video"]},
                "prompt": {"type": "string"},
                "model": {"type": "string"},
                "size": {"type": "string"},
                "voice": {"type": "string"}
            },
            "required": ["modality", "prompt"]
        }
    })
}

fn document_create_tool() -> Value {
    json!({
        "name": "document_create",
        "description": "Write a document, HTML slides, CSV, SVG chart or OBJ model to disk.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "format": {"type": "string", "enum": ["markdown", "html", "presentation", "spreadsheet", "csv", "chart", "svg", "3d", "obj", "json"]},
                "title": {"type": "string"},
                "content": {"type": "string"},
                "output_path": {"type": "string"},
                "slides": {"type": "array", "items": {"type": "object"}},
                "data": {"type": "array", "items": {"type": "object"}}
            },
            "required": ["format", "title"]
        }
    })
}

fn team_ask_tool() -> Value {
    json!({
        "name": "team_ask",
        "description": "Ask up to 12 models at once for a second opinion on a hard decision or review. Send only the evidence they need.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": {"type": "string"},
                "models": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["prompt"]
        }
    })
}

fn computer_use_tool() -> Value {
    let mut tool = json!({
        "name": "computer_use",
        "description": "Control the desktop. Start with inspect_state (windows and clickable elements), which is far cheaper than a screenshot. Put a known sequence in one batch (actions). click_text clicks a visible label. screenshot returns a path; open it only when layout matters. callout, highlight, point and pill show the user something. applescript is macOS only. x, y are 0..1 or pixels.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "batch", "inspect_state", "list_windows", "list_apps", "focus_window", "window_action",
                        "read_ui", "read_screen", "click_text", "screenshot",
                        "open_app", "open_url", "browser",
                        "click", "double_click", "right_click", "middle_click",
                        "move", "drag", "type", "key", "scroll",
                        "clipboard_get", "clipboard_set", "pill", "callout", "highlight", "point", "circle",
                        "wait", "hide_overlay", "applescript"
                    ]
                },
                "continue_on_error": {"type": "boolean"},
                "app": {"type": "string"},
                "title": {"type": "string"},
                "window_op": {"type": "string", "enum": ["focus", "activate", "maximize", "minimize", "close", "move_resize"]},
                "bounds": {"type": "object", "description": "x, y, width, height"},
                "browser": {"type": "string"},
                "browser_action": {
                    "type": "string",
                    "enum": ["open_url", "new_tab", "close_tab", "next_tab", "prev_tab", "address_bar", "navigate", "back", "forward", "refresh", "reload", "find", "history", "scroll_down", "scroll_up", "zoom_in", "zoom_out", "devtools", "list_tabs"]
                },
                "url": {"type": "string"},
                "x": {"type": "number"},
                "y": {"type": "number"},
                "w": {"type": "number"},
                "h": {"type": "number"},
                "to_x": {"type": "number"},
                "to_y": {"type": "number"},
                "text": {"type": "string"},
                "combo": {"type": "string", "description": "'return', 'ctrl+l'"},
                "dx": {"type": "integer"},
                "dy": {"type": "integer"},
                "ms": {"type": "integer"},
                "ttl": {"type": "number"},
                "max_width": {"type": "integer"},
                "max_items": {"type": "integer", "description": "UI elements to list; raise it when a control is missing."},
                "script": {"type": "string"}
            },
            "required": ["action"]
        }
    });
    tool["inputSchema"]["properties"]["actions"] = json!({
        "type": "array",
        "description": "Steps for batch, each with action and its arguments.",
        "maxItems": 32,
        "items": {"type": "object", "required": ["action"]}
    });
    tool
}

fn imessage_send_tool() -> Value {
    json!({
        "name": "imessage_send",
        "description": "Send the user a short, natural iMessage, with an optional image.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "message": {"type": "string"},
                "image_path": {"type": "string"}
            },
            "required": ["message"]
        }
    })
}

fn email_send_tool() -> Value {
    json!({
        "name": "email_send",
        "description": "Email the user's own addresses through Apple Mail. Keep it short and natural.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "subject": {"type": "string"},
                "message": {"type": "string"}
            },
            "required": ["message"]
        }
    })
}

fn voice_call_tool() -> Value {
    json!({
        "name": "voice_call",
        "description": "Call the user on FaceTime Audio, speak on this Mac, or check that calling is set up.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["call", "speak", "status"]},
                "message": {"type": "string"}
            },
            "required": ["action"]
        }
    })
}

fn tides_tool() -> Value {
    json!({
        "name": "tides",
        "description": "Scheduled automations. create needs name and prompt; run, pause, resume, delete and set_access take an id or name.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "create", "run", "pause", "resume", "delete", "set_access"]},
                "id": {"type": "string"},
                "name": {"type": "string"},
                "prompt": {"type": "string"},
                "schedule": {"type": "string", "description": "'daily 09:00', 'every 2h', 'weekdays 08:30' or cron."},
                "cwd": {"type": "string"},
                "access": {"type": "string", "enum": ["workspace", "full", "readonly"]},
                "model": {"type": "string"}
            },
            "required": ["action"]
        }
    })
}

pub const FOLLOWUP_TAG: &str = "[[followups:";

const PERSISTENT_INSTRUCTIONS: &str = " Persistent mode is ON: work autonomously end-to-end without stopping for routine check-ins, diagnose and fix build or test failures yourself, and only stop when the task is verified complete or truly blocked on user input.";

const HOST_INSTRUCTIONS: &str = "Work fast and spend few steps. Before acting, know the shortest path to done: read the project's own scripts and use them. For a failing test or a named file, go straight there. To build, deploy or find your way in an unknown project, call app_tools project_info once instead of listing and reading files. Batch independent reads, edits and checks in one step, chain dependent commands with &&, and print only what you need (tail, grep, --quiet). For small work skip plans, scaffolding and installs; a standalone page is plain HTML and CSS.\n\nTo deploy: find the deploy script or config, build, deploy with that one command, open the live address once in the same command, report the link. Do not explore first, retry a login, or try other hosts.\n\nWhen a command is quiet or slow, look once at what it is doing. If the same thing fails or stalls twice, stop guessing: name the cause you can prove, take a different route, or tell the user exactly what blocks you and what to run. Never repeat a wait, never test theories one by one with throwaway commands. Leave servers and long builds running with bg_task and say so.\n\nUse subagents only for independent parts that are each worth several steps, with a separate scope for each and a cheap, fast model for searching and simple edits. Ask before purchases, deleting, signing in, or messaging anyone. Stop as soon as the result is checked. Use concise Markdown.";

/// Only for people who linked Telegram.
fn telegram_note() -> &'static str {
    if dirs::home_dir().is_some_and(|h| h.join(".vouy/telegram.json").is_file()) {
        " To reach the user on Telegram run `vouy telegram-send '<message>'`, with `--file <path>` for a file."
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_every_request_carries_stays_small() {
        let sent = json!({"tools": tools(), "instructions": format!("{HOST_INSTRUCTIONS}{}", crate::toolkit::menu("/"))});
        if let Some(path) = std::env::var_os("TOOLS_OUT") {
            std::fs::write(path, sent.to_string()).unwrap();
        }
        let size = sent.to_string().len();
        assert!(size < 12_500, "{size} bytes");
        let names: Vec<_> = sent["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        for own in ["bg_task", crate::toolkit::GATEWAY] {
            assert!(names.contains(&own), "{own}");
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn a_busy_engine_never_holds_up_the_window() {
    let e = Engine::mute();
    let t = std::time::Instant::now();
    // More than any pipe holds, and nobody reads it.
    e.notify("x", json!({"text": "a".repeat(2_000_000)}));
    e.notify("y", Value::Null);
    e.stop();
    assert!(t.elapsed() < std::time::Duration::from_secs(4));
    assert!(e.send(Value::Null).is_err());
}
