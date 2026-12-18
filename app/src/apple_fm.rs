use serde_json::{Value, json};
use std::collections::HashMap;
#[cfg(vouy_fm)]
use std::ffi::{CStr, CString, c_char, c_void};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(vouy_fm)]
use std::sync::mpsc::Sender;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MODEL: &str = "apple-on-device";
const BASE_PORT: u16 = 11436;
const MAX_BODY: usize = 32 * 1024 * 1024;
const TOOL_INPUT_PERCENT: usize = 55;
const TEXT_INPUT_PERCENT: usize = 60;
const PRIORITY: [&str; 6] = ["write_file", "edit_file", "shell", "read_file", "glob_files", "grep_files"];
const CHARS_PER_TOKEN: usize = 3;

#[cfg(vouy_fm)]
unsafe extern "C" {
    fn vouy_fm_available() -> i32;
    fn vouy_fm_context_size() -> i32;
    fn vouy_fm_generate(request: *const c_char, callback: extern "C" fn(*mut c_void, i32, *const c_char), context: *mut c_void) -> i64;
    fn vouy_fm_cancel(handle: i64);
}

enum Event {
    Delta(String),
    Done(String),
    Failed(String),
}

struct Job {
    rx: Receiver<Event>,
    #[cfg_attr(not(vouy_fm), allow(dead_code))]
    handle: i64,
}

impl Job {
    fn cancel(&self) {
        #[cfg(vouy_fm)]
        if self.handle != 0 {
            unsafe { vouy_fm_cancel(self.handle) };
        }
    }

    fn finish(&self) -> Result<String, String> {
        loop {
            match self.rx.recv() {
                Ok(Event::Delta(_)) => {}
                Ok(Event::Done(text)) => return Ok(text),
                Ok(Event::Failed(e)) => return Err(e),
                Err(_) => return Err("the on-device model stopped unexpectedly".into()),
            }
        }
    }
}

#[cfg(vouy_fm)]
extern "C" fn on_event(context: *mut c_void, kind: i32, data: *const c_char) {
    let text = if data.is_null() { String::new() } else { unsafe { CStr::from_ptr(data) }.to_string_lossy().into_owned() };
    let terminal = kind != 0;
    let tx = unsafe { &*(context as *const Sender<Event>) };
    let _ = tx.send(match kind {
        0 => Event::Delta(text),
        1 => Event::Done(text),
        _ => Event::Failed(text),
    });
    if terminal {
        drop(unsafe { Box::from_raw(context as *mut Sender<Event>) });
    }
}

#[cfg(vouy_fm)]
fn submit(request: &Value) -> Job {
    let (tx, rx) = channel();
    let Ok(body) = CString::new(request.to_string()) else {
        let _ = tx.send(Event::Failed("bad request".into()));
        return Job { rx, handle: 0 };
    };
    let context = Box::into_raw(Box::new(tx)) as *mut c_void;
    let handle = unsafe { vouy_fm_generate(body.as_ptr(), on_event, context) };
    Job { rx, handle }
}

#[cfg(not(vouy_fm))]
fn submit(_: &Value) -> Job {
    let (tx, rx) = channel::<Event>();
    let _ = tx.send(Event::Failed("Apple Intelligence is not available in this build".into()));
    Job { rx, handle: 0 }
}

#[cfg(vouy_fm)]
fn availability() -> i32 {
    unsafe { vouy_fm_available() }
}

#[cfg(not(vouy_fm))]
fn availability() -> i32 {
    4
}

#[cfg(vouy_fm)]
fn context_size() -> usize {
    unsafe { vouy_fm_context_size() }.max(0) as usize
}

#[cfg(not(vouy_fm))]
fn context_size() -> usize {
    0
}

pub fn use_available_default() -> bool {
    if !cfg!(vouy_fm) || availability() != 0 {
        return false;
    }
    let (selected, providers) = crate::config::providers();
    if selected.is_some() || providers.iter().any(|p| p.connected && p.name != "apple") {
        return false;
    }
    if !providers.iter().any(|p| p.name == "apple" && p.model.as_deref() == Some(MODEL)
        && p.base_url.as_deref().is_some_and(|url| url.starts_with("http://127.0.0.1:"))) {
        return false;
    }
    crate::config::set_default_model(&format!("apple/{MODEL}"));
    crate::config::providers().0.as_deref() == Some("apple")
}

pub fn start() {
    if !cfg!(vouy_fm) {
        return;
    }
    let _ = std::thread::Builder::new().name("apple-fm".into()).spawn(|| {
        while live_peer().is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
        let Some(listener) = bind() else { return };
        if let Ok(addr) = listener.local_addr() {
            register(addr.port());
        }
        serve(listener);
    });
}

fn live_peer() -> Option<u16> {
    use std::io::{Read, Write};
    let (_, list) = crate::config::providers();
    let url = list.iter().find(|p| p.name == "apple")?.base_url.clone()?;
    let port: u16 = url.strip_prefix("http://127.0.0.1:")?.split('/').next()?.parse().ok()?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(std::time::Duration::from_millis(800))).ok()?;
    s.write_all(b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").ok()?;
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    (buf.starts_with("HTTP/1.1 200") && buf.contains(MODEL)).then_some(port)
}

fn bind() -> Option<TcpListener> {
    for port in BASE_PORT..BASE_PORT + 20 {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", port)) {
            return Some(l);
        }
    }
    TcpListener::bind(("127.0.0.1", 0)).ok()
}

fn register(port: u16) {
    let url = format!("http://127.0.0.1:{port}/v1");
    let (_, list) = crate::config::providers();
    let current = list.iter().find(|p| p.name == "apple");
    let fresh = current.is_some_and(|p| p.base_url.as_deref() == Some(url.as_str()) && p.protocol.as_deref() == Some("openai-chat-completions") && p.model.as_deref() == Some(MODEL));
    if !fresh && crate::config::add_provider("apple", &url, "openai-chat-completions", MODEL, false).is_err() {
        return;
    }
    let window = context_size();
    if window > 0 {
        let _ = crate::config::set_model_meta("apple", MODEL, window as u64, (window / 4).min(1536) as u64);
    }
}

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        let _ = std::thread::Builder::new().name("apple-fm-conn".into()).spawn(move || {
            let _ = handle(stream);
        });
    }
}

struct Request {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> std::io::Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().split('?').next().unwrap_or_default().to_string();
    let mut length = 0usize;
    let mut chunked = false;
    let mut expect = false;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = v.parse().unwrap_or(0),
                "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                "expect" => expect = v.eq_ignore_ascii_case("100-continue"),
                _ => {}
            }
        }
    }
    if expect {
        let mut s = stream;
        s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    let mut body = Vec::new();
    if chunked {
        loop {
            let mut size = String::new();
            if reader.read_line(&mut size)? == 0 {
                break;
            }
            let n = usize::from_str_radix(size.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            if n == 0 {
                loop {
                    let mut t = String::new();
                    if reader.read_line(&mut t)? == 0 || t.trim().is_empty() {
                        break;
                    }
                }
                break;
            }
            if body.len() + n > MAX_BODY {
                return Err(std::io::Error::other("body too large"));
            }
            let start = body.len();
            body.resize(start + n, 0);
            reader.read_exact(&mut body[start..])?;
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf)?;
        }
    } else if length > 0 {
        if length > MAX_BODY {
            return Err(std::io::Error::other("body too large"));
        }
        body.resize(length, 0);
        reader.read_exact(&mut body)?;
    }
    Ok(Request { method, path, body })
}

fn respond(mut stream: &TcpStream, status: &str, body: &Value) -> std::io::Result<()> {
    let text = body.to_string();
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len())?;
    stream.flush()
}

fn error_body(message: &str, kind: &str) -> Value {
    json!({"error": {"message": message, "type": kind, "param": null, "code": null}})
}

fn handle(stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.set_nodelay(true)?;
    let request = read_request(&stream)?;
    let path = request.path.trim_end_matches('/');
    match (request.method.as_str(), path) {
        ("GET", "/v1/models") | ("GET", "/models") => respond(&stream, "200 OK", &json!({"object": "list", "data": [{"id": MODEL, "object": "model", "created": 0, "owned_by": "apple"}]})),
        ("POST", "/v1/chat/completions") | ("POST", "/chat/completions") => match serde_json::from_slice::<Value>(&request.body) {
            Ok(body) => chat(&stream, &body),
            Err(_) => respond(&stream, "400 Bad Request", &error_body("The request body is not valid JSON", "invalid_request_error")),
        },
        ("GET", "/") | ("GET", "/health") => respond(&stream, "200 OK", &json!({"status": "ok", "model": MODEL})),
        _ => respond(&stream, "404 Not Found", &error_body("Not found", "invalid_request_error")),
    }
}

struct Tool {
    name: String,
    description: String,
    parameters: Value,
}

#[derive(Clone)]
enum Choice {
    Auto,
    None,
    Required,
    Named(String),
}

enum Out {
    Text(String),
    Call { name: String, arguments: String },
}

fn parse_tools(req: &Value) -> Vec<Tool> {
    req["tools"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let f = if t["function"].is_object() { &t["function"] } else { t };
                    let name = f["name"].as_str()?.to_string();
                    Some(Tool { name, description: f["description"].as_str().unwrap_or_default().to_string(), parameters: f["parameters"].clone() })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_choice(req: &Value) -> Choice {
    match &req["tool_choice"] {
        Value::String(s) if s == "none" => Choice::None,
        Value::String(s) if s == "required" => Choice::Required,
        Value::Object(o) => match o.get("function").and_then(|f| f["name"].as_str()) {
            Some(n) => Choice::Named(n.to_string()),
            None => Choice::Auto,
        },
        _ => Choice::Auto,
    }
}

fn content_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str().or_else(|| p.as_str())).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn tokens(s: &str) -> usize {
    s.chars().count() / CHARS_PER_TOKEN + 1
}

fn clip(s: &str, max_tokens: usize) -> String {
    let max = max_tokens.max(8) * CHARS_PER_TOKEN;
    let count = s.chars().count();
    if count <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max * 6 / 10).collect();
    let tail: String = s.chars().skip(count - max * 3 / 10).collect();
    format!("{head}\n[...]\n{tail}")
}

fn clip_head(s: &str, max_tokens: usize) -> String {
    let max = max_tokens.max(8) * CHARS_PER_TOKEN;
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    if let Some(i) = out.rfind('\n')
        && i > max / 2
    {
        out.truncate(i);
    }
    out
}

fn compact_args(raw: &str) -> String {
    let v: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    let text = if v.is_null() { raw.to_string() } else { v.to_string() };
    clip(&text, 120)
}

fn history_blocks(messages: &[Value]) -> Vec<(String, String)> {
    let mut names: HashMap<String, String> = HashMap::new();
    let mut out = vec![];
    for m in messages {
        let role = m["role"].as_str().unwrap_or("user");
        match role {
            "system" | "developer" => {}
            "assistant" => {
                let mut text = content_text(&m["content"]);
                if let Some(calls) = m["tool_calls"].as_array() {
                    for c in calls {
                        let name = c["function"]["name"].as_str().unwrap_or("tool");
                        if let Some(id) = c["id"].as_str() {
                            names.insert(id.to_string(), name.to_string());
                        }
                        let args = c["function"]["arguments"].as_str().unwrap_or("{}");
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(&format!("[called tool {name} with {}]", compact_args(args)));
                    }
                }
                out.push(("Assistant".to_string(), text));
            }
            "tool" => {
                let name = m["tool_call_id"].as_str().and_then(|id| names.get(id)).cloned().unwrap_or_else(|| "tool".into());
                out.push((format!("Result of {name}"), content_text(&m["content"])));
            }
            _ => out.push(("User".to_string(), content_text(&m["content"]))),
        }
    }
    out
}

fn done_so_far(messages: &[Value]) -> String {
    let start = messages.iter().rposition(|m| m["role"].as_str() == Some("user")).map_or(0, |i| i + 1);
    let mut items: Vec<String> = vec![];
    for m in &messages[start..] {
        for c in m["tool_calls"].as_array().into_iter().flatten() {
            let name = c["function"]["name"].as_str().unwrap_or("tool");
            let args: Value = serde_json::from_str(c["function"]["arguments"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
            let key = ["path", "command", "pattern", "url"].iter().find_map(|k| args[*k].as_str()).unwrap_or_default();
            let item = format!("{name} {}", key.chars().take(60).collect::<String>()).trim().to_string();
            if !items.contains(&item) {
                items.push(item);
            }
        }
    }
    if items.is_empty() { String::new() } else { format!("Already done for this request: {}. Do not redo these. ", items.join("; ")) }
}

fn too_big(ctx: usize, what: &str) -> Failure {
    Failure::new("400 Bad Request", "context_length_exceeded", format!("{what} does not fit the on-device model's context window of {ctx} tokens. Shorten the message, start a new chat, or use a provider with a larger context"))
}

fn render_prompt(messages: &[Value], budget: usize, directive: &str, ctx: usize) -> Result<String, Failure> {
    let blocks = history_blocks(messages);
    let last_user = blocks.iter().rposition(|b| b.0 == "User");
    let request = last_user.map(|i| blocks[i].1.clone()).unwrap_or_default();
    let fixed = tokens(&request) + tokens(directive) + 24;
    if fixed > budget {
        return Err(too_big(ctx, "Your latest message together with the tools and instructions"));
    }
    let mut room = budget - fixed;
    let split = last_user.unwrap_or(0);
    let steps = if last_user.is_some() { &blocks[split + 1..] } else { &blocks[..] };
    let mut kept_steps: Vec<String> = vec![];
    let step_room = room * 6 / 10;
    let mut used = 0;
    for (label, text) in steps.iter().rev() {
        let line = format!("{label}: {}", clip(text, (step_room / 2).max(48)));
        let cost = tokens(&line) + 2;
        if used + cost > step_room && !kept_steps.is_empty() {
            break;
        }
        used += cost;
        kept_steps.push(line);
    }
    kept_steps.reverse();
    room = room.saturating_sub(used);
    let mut kept_old: Vec<String> = vec![];
    let mut spent = 0;
    if last_user.is_some() {
        for (label, text) in blocks[..split].iter().rev() {
            let line = format!("{label}: {}", clip(text, (room / 4).max(32)));
            let cost = tokens(&line) + 2;
            if spent + cost > room {
                break;
            }
            spent += cost;
            kept_old.push(line);
        }
        kept_old.reverse();
    }
    let mut out = String::new();
    if !kept_old.is_empty() {
        out.push_str("Earlier conversation:\n");
        out.push_str(&kept_old.join("\n\n"));
        out.push_str("\n\n");
    }
    if last_user.is_some() {
        out.push_str("Latest request from the user:\n");
        out.push_str(&request);
    }
    if !kept_steps.is_empty() {
        out.push_str("\n\nWhat has happened since:\n");
        out.push_str(&kept_steps.join("\n\n"));
    }
    out.push_str("\n\n");
    out.push_str(directive);
    Ok(out)
}

fn system_text(messages: &[Value]) -> String {
    messages.iter().filter(|m| matches!(m["role"].as_str(), Some("system") | Some("developer"))).map(|m| content_text(&m["content"])).filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n\n")
}

fn strip_descriptions(v: &mut Value) {
    if let Some(o) = v.as_object_mut() {
        o.remove("description");
        o.remove("title");
        o.remove("default");
        o.remove("examples");
        for child in o.values_mut() {
            strip_descriptions(child);
        }
    } else if let Some(a) = v.as_array_mut() {
        for child in a {
            strip_descriptions(child);
        }
    }
}

struct Plan<'a> {
    messages: &'a [Value],
    tools: &'a [Tool],
    choice: Choice,
    temperature: Option<f64>,
    max_tokens: Option<u64>,
    ctx: usize,
}

struct Failure {
    status: &'static str,
    code: String,
    message: String,
}

impl Failure {
    fn new(status: &'static str, code: &str, message: String) -> Failure {
        Failure { status, code: code.into(), message }
    }

    fn from_model(raw: &str) -> Failure {
        let (code, text) = raw.split_once('|').unwrap_or(("generation", raw));
        let status = match code {
            "context_exceeded" => "400 Bad Request",
            "schema" | "bad_request" => "400 Bad Request",
            "unavailable" | "language" => "503 Service Unavailable",
            "rate_limited" | "busy" => "429 Too Many Requests",
            "guardrail" | "refusal" => "422 Unprocessable Entity",
            _ => "502 Bad Gateway",
        };
        let code = if code == "context_exceeded" { "context_length_exceeded" } else { code };
        Failure::new(status, code, format!("Apple on-device model: {text}"))
    }

    fn body(&self) -> Value {
        json!({"error": {"message": self.message, "type": "api_error", "param": null, "code": self.code}})
    }
}

fn unavailable() -> Option<Failure> {
    let text = match availability() {
        0 => return None,
        1 => "Apple Intelligence is turned off. Turn it on in System Settings > Apple Intelligence & Siri",
        2 => "This Mac does not support Apple Intelligence",
        3 => "The Apple Intelligence model is still downloading or not ready yet",
        4 => "Apple Intelligence is not available in this build or needs macOS 26 or later",
        _ => "The Apple Intelligence model is unavailable for an unknown reason",
    };
    Some(Failure::new("503 Service Unavailable", "model_unavailable", text.into()))
}

fn finish(job: Job) -> Result<String, Failure> {
    job.finish().map_err(|e| Failure::from_model(&e))
}

fn ordered(tools: &[Tool]) -> Vec<&Tool> {
    let mut out: Vec<&Tool> = vec![];
    for name in PRIORITY {
        out.extend(tools.iter().filter(|t| t.name == name));
    }
    out.extend(tools.iter().filter(|t| !PRIORITY.contains(&t.name.as_str())));
    out
}

fn first_sentence(s: &str, max: usize) -> String {
    let line = s.trim().lines().next().unwrap_or_default();
    let cut = line.find(". ").map(|i| i + 1).unwrap_or(line.len());
    let sentence = &line[..cut];
    let mut out: String = sentence.chars().take(max).collect();
    if sentence.chars().count() > max {
        out.push_str("...");
    }
    out
}

fn base_instructions(plan: &Plan, agent: bool) -> String {
    let own = if agent {
        "You are Vouy, a coding agent on this Mac. You do work with tools, you do not describe it."
    } else {
        "You are Vouy, a coding assistant running on this Mac. Reply only to the user's latest message, directly and briefly, in plain Markdown. Never wrap your whole reply in a code block. Never repeat earlier answers. When tool results show the work is done, say in one or two short sentences what you did and never paste file contents."
    };
    let system = system_text(plan.messages);
    let cap = plan.ctx * 12 / 100;
    if system.trim().is_empty() { own.to_string() } else { format!("{own}\n\n{}", clip_head(&system, cap)) }
}

fn output_room(plan: &Plan, used_tokens: usize) -> Result<u64, Failure> {
    let room = plan.ctx.saturating_sub(used_tokens * 115 / 100 + 64);
    if room < 200 {
        return Err(too_big(plan.ctx, "The request, tools and instructions leave no room for an answer and"));
    }
    Ok(plan.max_tokens.map_or(room as u64, |m| m.min(room as u64)))
}

fn request_json(mode: &str, instructions: &str, prompt: &str, temperature: Option<f64>, max_tokens: Option<u64>) -> Value {
    let mut r = json!({"mode": mode, "instructions": instructions, "prompt": prompt});
    if let Some(t) = temperature {
        r["temperature"] = json!(t.clamp(0.0, 2.0));
    }
    if let Some(m) = max_tokens {
        r["max_tokens"] = json!(m);
    }
    r
}

fn choose<'a>(plan: &'a Plan, tools: &[&'a Tool]) -> Result<Option<&'a Tool>, Failure> {
    let input = plan.ctx * TOOL_INPUT_PERCENT / 100;
    let mut listing = String::new();
    for t in tools {
        listing.push_str(&format!("- {}: {}\n", t.name, first_sentence(&t.description, 90)));
    }
    let has = |n: &str| tools.iter().any(|t| t.name == n);
    let mut rules = String::from(" Use the other tools only when the user asks for what they do.");
    if has("write_file") {
        rules.push_str(" Use write_file to create a file or a website, app or script.");
    }
    if has("edit_file") {
        rules.push_str(" Use edit_file to change an existing file.");
    }
    if has("shell") {
        rules.push_str(" Use shell to run commands, install, build or test.");
    }
    let may_reply = !matches!(plan.choice, Choice::Required);
    let ending = if may_reply {
        "Choose \"reply\" only when the user just asks a question or chats, or when the tool results already show the work is finished. If the user asks you to create, write, change, run or look at anything, choose a tool. Never answer with code or file contents in text when a tool can do it."
    } else {
        "Choose the tool that does what the user asks."
    };
    let guide = format!("{}\n\nTools:\n{listing}\nChoose the next action.{rules}\n{ending}", base_instructions(plan, true));
    if tokens(&guide) > input * 7 / 10 {
        return Err(too_big(plan.ctx, "The tool list and instructions"));
    }
    let history = render_prompt(plan.messages, input - tokens(&guide), &format!("{}Which action is next? If the request still needs something that is not done yet, such as another file, choose the tool for it. If everything the request asked for is done, choose reply. Do not read, check, edit or polish files you just wrote.", done_so_far(plan.messages)), plan.ctx)?;
    let mut names: Vec<String> = tools.iter().map(|t| t.name.clone()).collect();
    if may_reply {
        names.push("reply".into());
    }
    if names.len() < 2 {
        names.push("reply".into());
    }
    let mut req = request_json("choice", &guide, &history, Some(0.1), None);
    req["choices"] = json!(names);
    let answer = finish(submit(&req))?;
    if answer == "reply" {
        return Ok(None);
    }
    match tools.iter().find(|t| t.name == answer) {
        Some(t) => Ok(Some(*t)),
        None => Err(Failure::new("502 Bad Gateway", "generation", format!("Apple on-device model: it picked an unknown action \"{answer}\""))),
    }
}

fn call_tool(plan: &Plan, picked: &Tool, emit: &mut dyn FnMut(Out) -> bool) -> Result<(), Failure> {
    let input = plan.ctx * TOOL_INPUT_PERCENT / 100;
    let mut schema = if picked.parameters.is_object() { picked.parameters.clone() } else { json!({"type": "object", "properties": {}}) };
    if tokens(&schema.to_string()) > input * 35 / 100 {
        strip_descriptions(&mut schema);
    }
    let schema_tokens = tokens(&schema.to_string());
    if schema_tokens > input * 35 / 100 {
        return Err(Failure::new("400 Bad Request", "schema_too_large", format!("The arguments schema of the tool \"{}\" is too large for the on-device model's context window of {} tokens", picked.name, plan.ctx)));
    }
    let guide = format!(
        "{}\n\nYou are calling the tool \"{}\": {}\nFill in its arguments from the conversation. Set only the fields that are needed and leave every optional field at its plain default, never turn on tty or similar switches. Use exact paths and commands the user gave, and relative paths otherwise. Write complete, real, working content for every field: never a placeholder, a stub, a summary or a TODO. A file you write must be the whole finished, substantial file: a web page needs a full document with a head, embedded CSS styling, and several real sections with realistic text.",
        base_instructions(plan, true),
        picked.name,
        first_sentence(&picked.description, 200)
    );
    let used_fixed = tokens(&guide) + schema_tokens;
    if used_fixed > input {
        return Err(too_big(plan.ctx, "The tool schema and instructions"));
    }
    let prompt = render_prompt(plan.messages, input - used_fixed, &format!("{}Give the arguments for this tool call. Do the part of the request that is still missing.", done_so_far(plan.messages)), plan.ctx)?;
    let max = output_room(plan, used_fixed + tokens(&prompt))?;
    let required: Vec<String> = schema["required"].as_array().map(|r| r.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let mut note = String::new();
    let mut attempt = 0;
    let args = loop {
        let mut req = request_json("object", &format!("{}{}", guide, note), &prompt, Some(if attempt == 0 { 0.1 } else { 0.4 }), Some(max));
        req["schema"] = schema.clone();
        let raw = finish(submit(&req))?;
        let parsed: Value = serde_json::from_str(&raw).map_err(|_| Failure::new("502 Bad Gateway", "decoding", format!("Apple on-device model: the arguments for \"{}\" were cut off or not valid JSON, the content may be too long for one call", picked.name)))?;
        if !parsed.is_object() {
            return Err(Failure::new("502 Bad Gateway", "decoding", format!("Apple on-device model: the arguments for \"{}\" are not an object", picked.name)));
        }
        let missing: Vec<&String> = required.iter().filter(|k| !parsed[k.as_str()].as_str().map(|v| !v.is_empty()).unwrap_or(!parsed[k.as_str()].is_null())).collect();
        if missing.is_empty() {
            break parsed;
        }
        attempt += 1;
        if attempt >= 3 {
            return Err(Failure::new("502 Bad Gateway", "decoding", format!("Apple on-device model could not fill the required field(s) {} for \"{}\" after 3 tries", missing.iter().map(|m| format!("\"{}\"", m)).collect::<Vec<_>>().join(", "), picked.name)));
        }
        note = format!("\n\nIMPORTANT: your previous answer was missing the required field(s): {}. Always include every required field, with a real non-empty value.", missing.iter().map(|m| m.as_str()).collect::<Vec<_>>().join(", "));
    };
    emit(Out::Call { name: picked.name.clone(), arguments: args.to_string() });
    Ok(())
}

fn produce(plan: &Plan, emit: &mut dyn FnMut(Out) -> bool) -> Result<(), Failure> {
    if plan.ctx == 0 {
        return Err(Failure::new("503 Service Unavailable", "model_unavailable", "Apple on-device model: could not read the model's context size".into()));
    }
    if !plan.tools.is_empty() && !matches!(plan.choice, Choice::None) {
        let tools = ordered(plan.tools);
        let picked = match &plan.choice {
            Choice::Named(n) => match tools.iter().find(|t| &t.name == n) {
                Some(t) => Some(*t),
                None => return Err(Failure::new("400 Bad Request", "invalid_request_error", format!("tool_choice names \"{n}\", which is not in the tools list"))),
            },
            _ => choose(plan, &tools)?,
        };
        if let Some(t) = picked {
            return call_tool(plan, t, emit);
        }
    }
    stream_text(plan, emit)
}

fn stream_text(plan: &Plan, emit: &mut dyn FnMut(Out) -> bool) -> Result<(), Failure> {
    let input = plan.ctx * TEXT_INPUT_PERCENT / 100;
    let guide = base_instructions(plan, false);
    let used_fixed = tokens(&guide);
    if used_fixed > input / 2 {
        return Err(too_big(plan.ctx, "The instructions"));
    }
    let prompt = render_prompt(plan.messages, input - used_fixed, "Reply to the user now.", plan.ctx)?;
    let max = output_room(plan, used_fixed + tokens(&prompt))?;
    let job = submit(&request_json("text", &guide, &prompt, plan.temperature, Some(max)));
    let mut fence = Fence::default();
    loop {
        match job.rx.recv() {
            Ok(Event::Delta(d)) => {
                let out = fence.push(&d);
                if !out.is_empty() && !emit(Out::Text(out)) {
                    job.cancel();
                    return Ok(());
                }
            }
            Ok(Event::Done(_)) => {
                let rest = fence.finish();
                if !rest.is_empty() {
                    emit(Out::Text(rest));
                }
                return Ok(());
            }
            Ok(Event::Failed(e)) => return Err(Failure::from_model(&e)),
            Err(_) => return Err(Failure::from_model("generation|the model stopped unexpectedly")),
        }
    }
}

#[derive(Default)]
struct Fence {
    head: String,
    decided: bool,
    fenced: bool,
    tail: String,
}

impl Fence {
    fn push(&mut self, d: &str) -> String {
        if !self.decided {
            self.head.push_str(d);
            let trimmed = self.head.trim_start();
            if trimmed.len() < 3 && "```".starts_with(trimmed) {
                return String::new();
            }
            if let Some(rest) = trimmed.strip_prefix("```") {
                let Some(nl) = rest.find('\n') else { return String::new() };
                let lang = rest[..nl].trim();
                if lang.is_empty() || ["markdown", "md", "text", "plaintext"].contains(&lang) {
                    self.fenced = true;
                    self.decided = true;
                    let body = rest[nl + 1..].to_string();
                    self.head.clear();
                    return self.hold(&body);
                }
            }
            self.decided = true;
            return std::mem::take(&mut self.head);
        }
        if self.fenced { self.hold(d) } else { d.to_string() }
    }

    fn hold(&mut self, d: &str) -> String {
        self.tail.push_str(d);
        let keep = 4.min(self.tail.len());
        let mut cut = self.tail.len() - keep;
        while !self.tail.is_char_boundary(cut) {
            cut -= 1;
        }
        let out = self.tail[..cut].to_string();
        self.tail.drain(..cut);
        out
    }

    fn finish(&mut self) -> String {
        if !self.decided {
            return std::mem::take(&mut self.head);
        }
        let t = std::mem::take(&mut self.tail);
        if self.fenced { t.trim_end().trim_end_matches("```").trim_end().to_string() } else { t }
    }
}

#[cfg(test)]
mod fence_tests {
    use super::Fence;

    fn run(parts: &[&str]) -> String {
        let mut f = Fence::default();
        let mut out = String::new();
        for p in parts {
            out.push_str(&f.push(p));
        }
        out.push_str(&f.finish());
        out
    }

    #[test]
    fn strips_markdown_fence() {
        assert_eq!(run(&["``", "`mark", "down\n## Hi\n", "text\n``", "`"]), "## Hi\ntext");
    }

    #[test]
    fn keeps_plain_and_code() {
        assert_eq!(run(&["Hello ", "there"]), "Hello there");
        assert_eq!(run(&["```rust\nfn a() {}\n```"]), "```rust\nfn a() {}\n```");
    }
}

fn run_plan(messages: &[Value], tools: &[Tool], choice: Choice, req: &Value, emit: &mut dyn FnMut(Out) -> bool) -> Result<(), Failure> {
    if let Some(f) = unavailable() {
        return Err(f);
    }
    let plan = Plan { messages, tools, choice, temperature: req["temperature"].as_f64(), max_tokens: req["max_completion_tokens"].as_u64().or_else(|| req["max_tokens"].as_u64()), ctx: context_size() };
    produce(&plan, emit)
}

static IDS: AtomicU64 = AtomicU64::new(1);

fn unique() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let mut x = nanos ^ IDS.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    format!("{:016x}{:08x}", x, (nanos >> 7) as u32)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn estimate_prompt(messages: &[Value]) -> usize {
    messages.iter().map(|m| tokens(&content_text(&m["content"]))).sum::<usize>().min(context_size())
}

fn chat(stream: &TcpStream, req: &Value) -> std::io::Result<()> {
    let Some(messages) = req["messages"].as_array() else {
        return respond(stream, "400 Bad Request", &error_body("messages is required", "invalid_request_error"));
    };
    let tools = parse_tools(req);
    let choice = parse_choice(req);
    let wants_stream = req["stream"].as_bool().unwrap_or(false);
    let usage_chunk = req["stream_options"]["include_usage"].as_bool().unwrap_or(false);
    let id = format!("chatcmpl-{}", unique());
    let created = now();
    let prompt_tokens = estimate_prompt(messages);

    if !wants_stream {
        let mut text = String::new();
        let mut calls: Vec<(String, String)> = vec![];
        let result = run_plan(messages, &tools, choice, req, &mut |o| {
            match o {
                Out::Text(t) => text.push_str(&t),
                Out::Call { name, arguments } => calls.push((name, arguments)),
            }
            true
        });
        if let Err(e) = result {
            return respond(stream, e.status, &e.body());
        }
        let completion = tokens(&text) + calls.iter().map(|c| tokens(&c.1)).sum::<usize>();
        let mut message = json!({"role": "assistant", "content": if calls.is_empty() { json!(text) } else { Value::Null }});
        if !calls.is_empty() {
            message["tool_calls"] = Value::Array(calls.iter().map(|(n, a)| json!({"id": format!("call_{}", unique()), "type": "function", "function": {"name": n, "arguments": a}})).collect());
        }
        let body = json!({
            "id": id, "object": "chat.completion", "created": created, "model": MODEL,
            "choices": [{"index": 0, "message": message, "finish_reason": if calls.is_empty() { "stop" } else { "tool_calls" }}],
            "usage": {"prompt_tokens": prompt_tokens, "completion_tokens": completion, "total_tokens": prompt_tokens + completion}
        });
        return respond(stream, "200 OK", &body);
    }

    let mut out = stream;
    let sse = |out: &mut &TcpStream, v: &Value| -> bool { write!(out, "data: {v}\n\n").and_then(|_| out.flush()).is_ok() };
    let chunk = |delta: Value, finish: Value| json!({"id": id, "object": "chat.completion.chunk", "created": created, "model": MODEL, "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
    let mut head = false;
    let mut completion_chars = 0usize;
    let mut called = false;
    let mut alive = true;
    let mut pending_error: Option<Failure> = None;

    let begin = |out: &mut &TcpStream| -> bool { write!(out, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n").and_then(|_| out.flush()).is_ok() };

    let result = run_plan(messages, &tools, choice, req, &mut |o| {
        if !alive {
            return false;
        }
        if !head {
            head = true;
            alive = begin(&mut out) && sse(&mut out, &chunk(json!({"role": "assistant", "content": ""}), Value::Null));
            if !alive {
                return false;
            }
        }
        match o {
            Out::Text(t) => {
                completion_chars += t.chars().count();
                alive = sse(&mut out, &chunk(json!({"content": t}), Value::Null));
            }
            Out::Call { name, arguments } => {
                called = true;
                completion_chars += arguments.chars().count();
                let call = json!({"index": 0, "id": format!("call_{}", unique()), "type": "function", "function": {"name": name, "arguments": ""}});
                alive = sse(&mut out, &chunk(json!({"tool_calls": [call]}), Value::Null));
                if alive {
                    alive = sse(&mut out, &chunk(json!({"tool_calls": [{"index": 0, "function": {"arguments": arguments}}]}), Value::Null));
                }
            }
        }
        alive
    });
    if let Err(e) = result {
        pending_error = Some(e);
    }
    if !alive {
        return Ok(());
    }
    if !head {
        if let Some(e) = pending_error {
            return respond(stream, e.status, &e.body());
        }
        begin(&mut out);
        sse(&mut out, &chunk(json!({"role": "assistant", "content": ""}), Value::Null));
    }
    if let Some(e) = pending_error {
        sse(&mut out, &e.body());
        return out.flush();
    }
    sse(&mut out, &chunk(json!({}), json!(if called { "tool_calls" } else { "stop" })));
    if usage_chunk {
        let completion = completion_chars / CHARS_PER_TOKEN + 1;
        sse(&mut out, &json!({"id": id, "object": "chat.completion.chunk", "created": created, "model": MODEL, "choices": [], "usage": {"prompt_tokens": prompt_tokens, "completion_tokens": completion, "total_tokens": prompt_tokens + completion}}));
    }
    let _ = out.write_all(b"data: [DONE]\n\n");
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(port: u16, path: &str, body: &Value) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        let text = body.to_string();
        write!(s, "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn get(port: u16, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn spawn_server() -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || serve(listener));
        port
    }

    fn tool_defs() -> Value {
        json!([
            {"type": "function", "function": {"name": "read_file", "description": "Read a text file from disk", "parameters": {"type": "object", "properties": {"path": {"type": "string", "description": "File path"}, "limit": {"type": "integer"}}, "required": ["path"]}}},
            {"type": "function", "function": {"name": "run_command", "description": "Run a shell command", "parameters": {"type": "object", "properties": {"command": {"type": "string"}}, "required": ["command"]}}}
        ])
    }

    #[test]
    fn trims_history_to_budget() {
        let mut messages = vec![json!({"role": "system", "content": "sys"})];
        for i in 0..200 {
            messages.push(json!({"role": "user", "content": format!("question number {i} with some padding text to make it longer")}));
            messages.push(json!({"role": "assistant", "content": format!("answer number {i} with some padding text to make it longer")}));
        }
        messages.push(json!({"role": "user", "content": "the final question"}));
        let rendered = render_prompt(&messages, 400, "go", 4096).ok().unwrap();
        assert!(tokens(&rendered) < 520);
        assert!(rendered.contains("Latest request from the user:\nthe final question"));
        assert!(!rendered.contains("question number 0 "));
    }

    #[test]
    fn rejects_oversized_latest_message() {
        let messages = vec![json!({"role": "user", "content": "x".repeat(20000)})];
        let err = render_prompt(&messages, 1000, "go", 4096).err().unwrap();
        assert_eq!(err.code, "context_length_exceeded");
        assert!(err.status.starts_with("400"));
    }

    #[test]
    fn maps_tool_history() {
        let messages = vec![
            json!({"role": "user", "content": "read a.txt"}),
            json!({"role": "assistant", "content": null, "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "read_file", "arguments": "{\"path\":\"a.txt\"}"}}]}),
            json!({"role": "tool", "tool_call_id": "call_1", "content": "hello"}),
        ];
        let rendered = render_prompt(&messages, 500, "go", 4096).ok().unwrap();
        assert!(rendered.contains("[called tool read_file with {\"path\":\"a.txt\"}]"));
        assert!(rendered.contains("Result of read_file: hello"));
    }

    #[test]
    fn serves_models() {
        let port = spawn_server();
        let r = get(port, "/v1/models");
        assert!(r.contains("apple-on-device"), "{r}");
    }

    #[test]
    fn live_completion() {
        if availability() != 0 {
            eprintln!("on-device model unavailable (status {}), skipping", availability());
            return;
        }
        let port = spawn_server();
        let plain = post(port, "/v1/chat/completions", &json!({"model": MODEL, "messages": [{"role": "user", "content": "Reply with one word: hi"}]}));
        eprintln!("--- non-stream ---\n{plain}");
        assert!(plain.contains("\"finish_reason\":\"stop\""));
        let streamed = post(port, "/v1/chat/completions", &json!({"model": MODEL, "stream": true, "stream_options": {"include_usage": true}, "messages": [{"role": "user", "content": "Reply with one word: hi"}]}));
        eprintln!("--- stream ---\n{streamed}");
        assert!(streamed.contains("data: [DONE]"));
        let tooled = post(port, "/v1/chat/completions", &json!({"model": MODEL, "tools": tool_defs(), "messages": [{"role": "user", "content": "Show me the contents of /tmp/notes.txt"}]}));
        eprintln!("--- tools ---\n{tooled}");
        assert!(tooled.contains("tool_calls"));
        let tooled_stream = post(port, "/v1/chat/completions", &json!({"model": MODEL, "stream": true, "tools": tool_defs(), "messages": [{"role": "user", "content": "Run the command ls -la"}]}));
        eprintln!("--- tools stream ---\n{tooled_stream}");
        assert!(tooled_stream.contains("tool_calls"));
        let after = post(port, "/v1/chat/completions", &json!({"model": MODEL, "tools": tool_defs(), "messages": [
            {"role": "user", "content": "Show me the contents of /tmp/notes.txt"},
            {"role": "assistant", "content": null, "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "read_file", "arguments": "{\"path\":\"/tmp/notes.txt\"}"}}]},
            {"role": "tool", "tool_call_id": "call_1", "content": "buy milk and eggs"}
        ]}));
        eprintln!("--- after tool result ---\n{after}");
        assert!(after.contains("200 OK"));
    }

    #[test]
    #[ignore]
    fn register_into_home() {
        register(11499);
        eprintln!("context {}", context_size());
    }

    #[test]
    #[ignore]
    fn serve_for_manual_checks() {
        let port: u16 = std::env::var("VOUY_FM_TEST_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(11499);
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || serve(listener));
        std::thread::sleep(Duration::from_secs(std::env::var("VOUY_FM_TEST_SECS").ok().and_then(|p| p.parse().ok()).unwrap_or(180)));
    }
}
