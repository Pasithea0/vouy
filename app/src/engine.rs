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
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>,
    next: AtomicU64,
    stderr: Arc<Mutex<String>>,
}

static KEYS: AtomicU64 = AtomicU64::new(1);

pub fn binary() -> PathBuf {
    if let Ok(p) = std::env::var("VOUY_BIN") {
        return PathBuf::from(p);
    }
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vouy-app"))
}

/// Spawns an external helper command without popping up a flashing console
/// window on Windows (`CREATE_NO_WINDOW`).
pub fn silent_cmd<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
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
    cmd
}

pub fn version() -> Option<String> {
    let out = command().arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn read_json(path: PathBuf) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

fn environment() -> Vec<(String, String)> {
    let home = dirs::home_dir().unwrap_or_default();
    let dir = home.join(".vouy");
    let mut env = vec![];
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
        let path = std::env::var("PATH").unwrap_or_default();
        let local_bin = home.join(".local").join("bin");
        let prog_bin = dirs::data_local_dir().unwrap_or_else(|| home.clone()).join("Programs").join("vouy").join("bin");
        env.push(("PATH".into(), format!("{};{};{path}", prog_bin.display(), local_bin.display())));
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

impl Engine {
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
        let engine = Arc::new(Self { key, stdin: Mutex::new(stdin), child: Mutex::new(child), pending: pending.clone(), next: AtomicU64::new(1), stderr: stderr.clone() });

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
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                let method = msg["method"].as_str().map(str::to_string);
                let id = msg.get("id").cloned().unwrap_or(Value::Null);
                match (method, id.is_null()) {
                    (Some(method), false) => {
                        let _ = tx.unbounded_send((key, Incoming::Request { id, method, params: msg["params"].clone() }));
                    }
                    (Some(method), true) => {
                        let _ = tx.unbounded_send((key, Incoming::Notification { method, params: msg["params"].clone() }));
                    }
                    (None, false) => {
                        if let Some(n) = id.as_u64()
                            && let Some(done) = pending.lock().unwrap().remove(&n)
                        {
                            let res = if msg["error"].is_null() {
                                Ok(msg["result"].clone())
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

    fn send(&self, msg: Value) {
        let mut line = serde_json::to_vec(&msg).unwrap_or_default();
        line.push(b'\n');
        let mut stdin = self.stdin.lock().unwrap();
        let _ = stdin.write_all(&line);
        let _ = stdin.flush();
    }

    pub fn call(&self, method: &str, params: Value) -> oneshot::Receiver<Result<Value, String>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (done, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, done);
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        rx
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.call(method, params).await.unwrap_or_else(|_| Err("Session disconnected. Send again to reconnect.".into()))
    }

    pub fn request_detached(&self, method: &str, params: Value) {
        let rx = self.call(method, params);
        std::thread::spawn(move || {
            let _ = futures::executor::block_on(rx);
        });
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn respond(&self, id: Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    pub fn respond_error(&self, id: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}));
    }

    pub async fn initialize(&self) -> Result<Value, String> {
        let mut tools = vec![
            todo_tool(),
            bg_task_tool(),
            browser_inspect_tool(),
            browser_screenshot_tool(),
            folio_tool(),
            team_ask_tool(),
            crew_delegate_tool(),
            memory_manage_tool(),
            media_generate_tool(),
            document_create_tool(),
            computer_use_tool(),
        ];
        if crate::ios_sim::available() {
            tools.push(ios_simulator_tool());
        }
        if cfg!(target_os = "macos") {
            tools.push(imessage_send_tool());
            tools.push(email_send_tool());
            tools.push(voice_call_tool());
        }
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false, "session": {"notices": {}}, "_meta": {"vouy": {"configOptionUpdates": true}}, "libvouy": {"tools": tools, "instructions": format!("{HOST_INSTRUCTIONS}{}{}", if crate::config::persistent_mode_enabled() { PERSISTENT_INSTRUCTIONS } else { "" }, crate::greet::instructions())}},
                "clientInfo": {"name": "vouy-app", "title": "Vouy", "version": env!("CARGO_PKG_VERSION")}
            }),
        )
        .await
    }

    pub fn stop(&self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn bg_task_tool() -> Value {
    json!({
        "name": "bg_task",
        "description": "Run a long-running shell command in the background so you can do other tasks concurrently, then check status or wait for it to finish. Actions: start (command, optional cwd), status (task_id), wait (task_id, optional timeout_secs), stop (task_id), list.",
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

fn todo_tool() -> Value {
    json!({
        "name": "todo",
        "description": "Keep a short visible checklist for multi-step work. Call it at the start of any task with three or more steps, and again whenever an item starts or finishes. Send the whole list each time. Exactly one item is in_progress while working.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "content": {"type": "string"},
                            "status": {"type": "string", "enum": ["pending", "in_progress", "completed"]}
                        },
                        "required": ["content", "status"]
                    }
                }
            },
            "required": ["items"]
        }
    })
}

fn browser_inspect_tool() -> Value {
    json!({
        "name": "browser_inspect",
        "description": "Inspect the app's built-in Browser preview. Returns the current URL, page title, headings, visible text summary, and captured browser console logs and JavaScript errors.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "url": {"type": "string", "description": "Optional URL to load in the built-in browser before inspecting."}
            }
        }
    })
}

fn browser_screenshot_tool() -> Value {
    json!({
        "name": "browser_screenshot",
        "description": "Capture a PNG screenshot of the app's built-in Browser preview and return the saved file path along with the current URL and console error count.",
        "inputSchema": {
            "type": "object",
            "properties": {}
        }
    })
}

fn folio_tool() -> Value {
    json!({
        "name": "folio",
        "description": "Create, update, list, or delete a Folio (a rich interactive side-panel document, MDX page, HTML app, chart, table/spreadsheet, presentation deck, diagram, code diff, 3D model, media preview, or terminal output) beside the chat.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["create", "update", "list", "delete"]},
                "id": {"type": "string"},
                "title": {"type": "string"},
                "kind": {"type": "string", "enum": ["markdown", "mdx", "code", "html", "chart", "table", "spreadsheet", "presentation", "diagram", "diff", "3d", "media", "terminal"]},
                "content": {"type": "string"}
            },
            "required": ["action"]
        }
    })
}

fn crew_delegate_tool() -> Value {
    json!({
        "name": "crew_delegate",
        "description": "Delegate a focused subtask to one or more specialized Crew AI agents in parallel (or automatically select the best-matching Crew agent by role and specialty). Actions: list, delegate.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "delegate"]},
                "agent": {"type": "string", "description": "Optional specific Crew agent name or id."},
                "agents": {"type": "array", "items": {"type": "string"}, "description": "Optional list of Crew agents to run concurrently in parallel."},
                "task": {"type": "string", "description": "Clear, self-contained subtask prompt with expected deliverable."}
            },
            "required": ["action"]
        }
    })
}

fn memory_manage_tool() -> Value {
    json!({
        "name": "memory_manage",
        "description": "Inspect, search, store, update, enable/disable, or delete persistent global and project-scoped memories across sessions. Never store API keys, tokens, or secrets.",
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
        "description": "Generate images, audio/speech, or video via configured multimodal providers (routes automatically when the active chat model lacks native support; reports honestly if unconfigured).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "modality": {"type": "string", "enum": ["image", "audio", "video"]},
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
        "description": "Create real structured documents, interactive HTML presentations/slides, CSV spreadsheets, SVG charts, or 3D OBJ models on disk.",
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
        "description": "Consult up to three configured AI models in parallel on a focused question (architecture tradeoff, bug diagnosis, review) and return their answers for synthesis.",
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
        "description": "Lightning-fast full-computer control across Linux, Windows, and macOS (all desktop apps, windows, Firefox, Chrome, Chromium, Brave, Edge, Safari, terminals, editors). Shows a clean bright-blue & light-sky-blue screen-edge glow, rounded blue cursor, and optional Sky-style floating pill/callout overlay while active. Start with action='inspect_state' (ultra-fast, low-token desktop snapshot of active window, open windows, and clickable UI elements) before taking screenshots. Chain multi-step human workflows into ONE action='batch' call so execution runs at lightning speed. Actions: batch (actions[]), inspect_state (active window + windows + focused UI elements in <100ms, low tokens), list_windows, list_apps, focus_window, window_action (window_op: focus|maximize|minimize|close|move_resize), read_ui / read_screen, click_text (find & click visible button/link/label by text), screenshot (fast 1280px JPEG path — call read_file on path only when visual layout matters), open_app, open_url, browser (browser_action: open_url|new_tab|close_tab|next_tab|prev_tab|address_bar|navigate|back|forward|refresh|find|history (Firefox on Linux)|scroll_down|scroll_up|devtools|list_tabs), click, double_click, right_click, middle_click, move, drag, type, key (e.g. 'ctrl+l', 'alt+tab', 'return'), scroll (dy, optional dx), clipboard_get, clipboard_set, pill (show a clean Sky-style floating status pill on screen), callout / highlight / point (circle or box an area on screen with a floating pill label to show the user something), wait (ms), hide_overlay, applescript (macOS). Coordinates x/y/w/h accept normalized 0..1 or screen pixels.",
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
                        "clipboard_get", "clipboard_set", "pill", "callout", "highlight", "point",
                        "wait", "hide_overlay", "applescript"
                    ]
                },
                "continue_on_error": {"type": "boolean"},
                "app": {"type": "string", "description": "App or window name/class (e.g. 'firefox', 'chrome', 'konsole', 'files')."},
                "title": {"type": "string", "description": "Window title substring to match."},
                "window_op": {"type": "string", "enum": ["focus", "activate", "maximize", "minimize", "close", "move_resize"]},
                "bounds": {
                    "type": "object",
                    "properties": {
                        "x": {"type": "integer"},
                        "y": {"type": "integer"},
                        "width": {"type": "integer"},
                        "height": {"type": "integer"}
                    }
                },
                "browser": {"type": "string", "description": "Target browser ('firefox', 'chrome', 'chromium', 'brave', 'edge', 'safari')."},
                "browser_action": {
                    "type": "string",
                    "enum": ["open_url", "new_tab", "close_tab", "next_tab", "prev_tab", "address_bar", "navigate", "back", "forward", "refresh", "reload", "find", "history", "scroll_down", "scroll_up", "zoom_in", "zoom_out", "devtools", "list_tabs"]
                },
                "url": {"type": "string"},
                "x": {"type": "number", "description": "Normalized 0..1 or screen pixel X coordinate."},
                "y": {"type": "number", "description": "Normalized 0..1 or screen pixel Y coordinate."},
                "w": {"type": "number", "description": "Optional highlight box width (0..1 or pixels) for callout/highlight."},
                "h": {"type": "number", "description": "Optional highlight box height (0..1 or pixels) for callout/highlight."},
                "to_x": {"type": "number"},
                "to_y": {"type": "number"},
                "text": {"type": "string", "description": "Text to type, search, copy, match in click_text, or show in pill/callout."},
                "combo": {"type": "string", "description": "Key or shortcut combo like 'return', 'ctrl+l', 'ctrl+t', 'alt+left', 'super'."},
                "dx": {"type": "integer"},
                "dy": {"type": "integer"},
                "ms": {"type": "integer", "description": "Wait duration in milliseconds (10..10000)."},
                "ttl": {"type": "number", "description": "Duration in seconds for pill/callout visibility (default 5.5)."},
                "max_width": {"type": "integer", "description": "Optional max JPEG width for screenshot (default 1280)."},
                "max_items": {"type": "integer", "description": "Max UI elements. Use a small value for a quick check; increase it when a control is missing. On Linux inspect_state accepts 0 for windows only."},
                "script": {"type": "string"}
            },
            "required": ["action"]
        }
    });
    let mut step = tool["inputSchema"].clone();
    let actions = step["properties"]["action"]["enum"].as_array_mut().unwrap();
    actions.retain(|action| action != "batch");
    step["properties"].as_object_mut().unwrap().remove("continue_on_error");
    tool["inputSchema"]["properties"]["actions"] = json!({
        "type": "array",
        "description": "Ordered steps, each with an action and its arguments, e.g. [{\"action\":\"wait\",\"ms\":500}].",
        "maxItems": 32,
        "items": step
    });
    tool
}

fn imessage_send_tool() -> Value {
    json!({
        "name": "imessage_send",
        "description": "Send a short, natural, human-like iMessage (and optional image or screenshot attachment) to the user's configured Mac Messages contact.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "message": {"type": "string", "description": "Short conversational text message phrased like a human teammate."},
                "image_path": {"type": "string", "description": "Optional absolute path to an image or screenshot file to attach."}
            },
            "required": ["message"]
        }
    })
}

fn email_send_tool() -> Value {
    json!({
        "name": "email_send",
        "description": "Send a short, natural email through Apple Mail to the user's configured email addresses.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "subject": {"type": "string"},
                "message": {"type": "string", "description": "Short conversational body written like a human teammate."}
            },
            "required": ["message"]
        }
    })
}

fn voice_call_tool() -> Value {
    json!({
        "name": "voice_call",
        "description": "Start a macOS FaceTime Audio call to the user, speak a short message locally on the Mac, or check local voice and iMessage bridge status.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["call", "speak", "status"]},
                "message": {"type": "string", "description": "Optional short text to speak locally."}
            },
            "required": ["action"]
        }
    })
}

fn ios_simulator_tool() -> Value {
    json!({
        "name": "ios_simulator",
        "description": "Control Xcode iOS Simulators on macOS and show the live iPhone preview in Vouy's sidebar. Actions: list, boot, shutdown, screenshot (returns PNG path), open_url, install (app_path), launch (bundle_id).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "boot", "shutdown", "screenshot", "open_url", "install", "launch"]},
                "udid": {"type": "string"},
                "device": {"type": "string", "description": "Optional device name substring, e.g. 'iPhone 17 Pro'"},
                "url": {"type": "string"},
                "app_path": {"type": "string"},
                "bundle_id": {"type": "string"}
            },
            "required": ["action"]
        }
    })
}

pub const FOLLOWUP_TAG: &str = "[[followups:";

const PERSISTENT_INSTRUCTIONS: &str = " Persistent mode is ON: work autonomously end-to-end without stopping for routine check-ins, diagnose and fix build or test failures yourself, and only stop when the task is verified complete or truly blocked on user input.";

const HOST_INSTRUCTIONS: &str = "Execute fast with minimum LLM round trips and minimal token burn: keep thinking short and decisive (1-3 sentences for routine steps), emit all independent file writes, edits, reads, and searches together in ONE turn rather than one file per turn, skip slow interactive scaffolders when writing minimal starter files directly in one batch is faster, never re-read files you just wrote, and verify once with one focused command. When operating the user's computer with computer_use (instant mode): work like a sharp, lightning-fast human operator with minimal tokens. Start with action='inspect_state' (fast low-token snapshot of active window, open windows, and clickable UI elements) before taking screenshots; only take screenshot + read_file when visual pixels or layout matter. Request the smallest UI sample that answers the question; inspect once after a batch unless the screen changes unexpectedly. Chain multi-step UI sequences into ONE action='batch' call (e.g. focus_window -> click_text/browser/type/key -> wait -> inspect_state) instead of burning separate turns. Use action='browser' for Firefox/Chrome/Chromium/Brave/Edge/Safari, action='pill' or action='callout' to visually highlight or explain something on screen to the user (Sky-style), and ask_user_question before sensitive or irreversible actions (payments, deleting data, sending external messages, account logins). Use bg_task to start slow builds, servers, or tests in the background while doing other work concurrently, then call bg_task wait when you need their result. Lead with the direct answer, then concise structured details; never narrate obvious steps. Use folios for long specs, plans, or documents. Use browser_inspect and browser_screenshot when verifying web apps in the built-in browser. Use team_ask (Currents) when a second opinion from multiple models helps. When you finish a reply that ends your turn, add one final line exactly in the form [[followups: first | second | third]] with two or three short next messages the user is likely to send, each under eight words, written as the user. Leave that line out for greetings or one-line answers. To ask the user a question with choices, use ask_user_question. The app renders GitHub Markdown: headings, tables, task lists, footnotes, callouts (> [!NOTE], > [!TIP], > [!WARNING]), inline math ($...$), display math ($$...$$), link cards (URL alone on a line), and clickable file chips (path alone on a line in backticks).";
