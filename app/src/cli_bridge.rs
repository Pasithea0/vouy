use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Stdio;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const BASE_PORT: u16 = 11437;
const MAX_BODY: usize = 16 * 1024 * 1024;
static PORT: AtomicU16 = AtomicU16::new(0);

pub const CLAUDE_PROVIDER: &str = "claude-code";
pub const AGY_PROVIDER: &str = "antigravity";

pub fn port() -> u16 {
    PORT.load(Ordering::Relaxed)
}

pub fn base_url_for(provider: &str) -> Option<String> {
    let p = port();
    if p > 0 { Some(format!("http://127.0.0.1:{p}/{provider}/v1")) } else { None }
}

pub fn start() {
    if port() > 0 {
        return;
    }
    let mut listener = None;
    for offset in 0..8u16 {
        let p = BASE_PORT + offset;
        if let Ok(l) = TcpListener::bind(("127.0.0.1", p)) {
            PORT.store(p, Ordering::Relaxed);
            listener = Some(l);
            break;
        }
    }
    let Some(listener) = listener else { return };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || handle(stream));
        }
    });
}

pub fn agy_models() -> Vec<(String, String)> {
    let Some(bin) = crate::integrations::resolve_binary("agy") else { return vec![] };
    let Ok(out) = crate::engine::silent_cmd(bin).arg("models").stdin(Stdio::null()).stderr(Stdio::null()).output() else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with("Fetching") {
                return None;
            }
            let (id, label) = line.split_once('\t').unwrap_or((line, line));
            let id = id.trim();
            if id.is_empty() || id.contains(' ') {
                return None;
            }
            Some((id.to_string(), label.trim().to_string()))
        })
        .collect()
}

pub fn claude_models() -> Vec<(String, String)> {
    vec![
        ("claude-sonnet-4-5".into(), "Claude Sonnet 4.5".into()),
        ("claude-opus-4-5".into(), "Claude Opus 4.5".into()),
        ("claude-haiku-4-5".into(), "Claude Haiku 4.5".into()),
    ]
}

fn read_http(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse::<usize>().unwrap_or(0).min(MAX_BODY);
        }
    }
    let mut body = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut body).ok()?;
    }
    Some((method, path, body))
}

fn respond(stream: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn build_prompt(messages: &[Value]) -> String {
    let mut out = String::new();
    for m in messages {
        let role = m["role"].as_str().unwrap_or("user");
        let text = if let Some(s) = m["content"].as_str() {
            s.to_string()
        } else if let Some(arr) = m["content"].as_array() {
            arr.iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            String::new()
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        match role {
            "system" => out.push_str(&format!("[System]\n{text}\n\n")),
            "assistant" => out.push_str(&format!("[Assistant]\n{text}\n\n")),
            _ => out.push_str(&format!("{text}\n\n")),
        }
    }
    out.trim().to_string()
}

fn run_cli_prompt(forced_provider: Option<&str>, model: &str, prompt: &str) -> Result<String, String> {
    let (binary, model_id) = match forced_provider {
        Some(AGY_PROVIDER) => ("agy", model.strip_prefix("antigravity/").unwrap_or(model)),
        Some(CLAUDE_PROVIDER) => ("claude", model.strip_prefix("claude-code/").unwrap_or(model)),
        _ => {
            if let Some(m) = model.strip_prefix("antigravity/") {
                ("agy", m)
            } else if let Some(m) = model.strip_prefix("claude-code/") {
                ("claude", m)
            } else {
                return Err(format!("Unknown CLI provider for model: {model}"));
            }
        }
    };
    let args = ["-p", prompt, "--model", model_id, "--output-format", "text"];
    let bin = crate::integrations::resolve_binary(binary).ok_or_else(|| format!("{binary} CLI not found"))?;
    let out = crate::engine::silent_cmd(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Err(if !err.is_empty() { err } else if !stdout.is_empty() { stdout } else { format!("{binary} exited with {}", out.status) });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn parse_route(path: &str) -> (Option<&'static str>, &str) {
    let p = path.split('?').next().unwrap_or(path);
    if let Some(rest) = p.strip_prefix("/antigravity") {
        (Some(AGY_PROVIDER), rest)
    } else if let Some(rest) = p.strip_prefix("/claude-code") {
        (Some(CLAUDE_PROVIDER), rest)
    } else {
        (None, p)
    }
}

fn handle(mut stream: TcpStream) {
    let Some((method, path, body)) = read_http(&mut stream) else { return };
    let (provider, sub) = parse_route(&path);
    if method == "GET" && (sub == "/v1/models" || sub == "/models") {
        let mut data = Vec::new();
        if matches!(provider, None | Some(AGY_PROVIDER)) {
            for (id, label) in agy_models() {
                data.push(json!({"id": format!("antigravity/{id}"), "object": "model", "name": label, "owned_by": AGY_PROVIDER}));
            }
        }
        if matches!(provider, None | Some(CLAUDE_PROVIDER)) && crate::integrations::resolve_binary("claude").is_some() {
            for (id, label) in claude_models() {
                data.push(json!({"id": format!("claude-code/{id}"), "object": "model", "name": label, "owned_by": CLAUDE_PROVIDER}));
            }
        }
        let payload = json!({"object": "list", "data": data}).to_string();
        respond(&mut stream, "200 OK", "application/json", payload.as_bytes());
        return;
    }
    if method == "POST" && (sub == "/v1/chat/completions" || sub == "/chat/completions") {
        let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let default_model = if provider == Some(AGY_PROVIDER) { "antigravity/gemini-4-neon-high" } else { "claude-code/claude-sonnet-4-5" };
        let model = req["model"].as_str().unwrap_or(default_model);
        let stream_mode = req["stream"].as_bool().unwrap_or(false);
        let messages = req["messages"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
        let prompt = build_prompt(messages);
        if prompt.is_empty() {
            respond(&mut stream, "400 Bad Request", "application/json", br#"{"error":{"message":"empty prompt"}}"#);
            return;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        match run_cli_prompt(provider, model, &prompt) {
            Ok(reply) => {
                if stream_mode {
                    let chunk = json!({
                        "id": format!("chatcmpl-cli-{now}"),
                        "object": "chat.completion.chunk",
                        "created": now,
                        "model": model,
                        "choices": [{"index": 0, "delta": {"role": "assistant", "content": reply}, "finish_reason": null}]
                    });
                    let done = json!({
                        "id": format!("chatcmpl-cli-{now}"),
                        "object": "chat.completion.chunk",
                        "created": now,
                        "model": model,
                        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]
                    });
                    let sse = format!("data: {chunk}\n\ndata: {done}\n\ndata: [DONE]\n\n");
                    respond(&mut stream, "200 OK", "text/event-stream", sse.as_bytes());
                } else {
                    let resp = json!({
                        "id": format!("chatcmpl-cli-{now}"),
                        "object": "chat.completion",
                        "created": now,
                        "model": model,
                        "choices": [{"index": 0, "message": {"role": "assistant", "content": reply}, "finish_reason": "stop"}]
                    }).to_string();
                    respond(&mut stream, "200 OK", "application/json", resp.as_bytes());
                }
            }
            Err(e) => {
                let err = json!({"error": {"message": e}}).to_string();
                respond(&mut stream, "502 Bad Gateway", "application/json", err.as_bytes());
            }
        }
        return;
    }
    respond(&mut stream, "404 Not Found", "application/json", br#"{"error":{"message":"not found"}}"#);
}

#[test]
fn builds_prompt_from_messages() {
    let msgs = vec![
        json!({"role": "system", "content": "Be brief."}),
        json!({"role": "user", "content": "Hello"}),
    ];
    let p = build_prompt(&msgs);
    assert!(p.contains("[System]"));
    assert!(p.contains("Hello"));
}

#[test]
fn isolates_provider_routes() {
    assert_eq!(parse_route("/antigravity/v1/models"), (Some(AGY_PROVIDER), "/v1/models"));
    assert_eq!(parse_route("/claude-code/v1/chat/completions"), (Some(CLAUDE_PROVIDER), "/v1/chat/completions"));
    assert_eq!(parse_route("/v1/models"), (None, "/v1/models"));
}
