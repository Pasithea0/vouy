use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const BASE_PORT: u16 = 11437;
const MAX_BODY: usize = 16 * 1024 * 1024;
const CACHE_TTL: Duration = Duration::from_secs(60);
static PORT: AtomicU16 = AtomicU16::new(0);

pub const CLAUDE_PROVIDER: &str = "claude-code";
pub const AGY_PROVIDER: &str = "antigravity";

static BIN_CACHE: OnceLock<Mutex<HashMap<String, (Instant, Option<PathBuf>)>>> = OnceLock::new();

#[derive(Default)]
struct AgyModelsCache {
    models: Vec<(String, String)>,
    updated_at: Option<Instant>,
    refreshing: bool,
}

static AGY_MODELS_CACHE: OnceLock<Mutex<AgyModelsCache>> = OnceLock::new();

fn cached_binary(binary: &str) -> Option<PathBuf> {
    let cache = BIN_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some((ts, path)) = guard.get(binary)
        && ts.elapsed() < CACHE_TTL
    {
        return path.clone();
    }
    let resolved = crate::integrations::resolve_binary(binary);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(binary.to_string(), (Instant::now(), resolved.clone()));
    }
    resolved
}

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
    // Warm binary & agy model caches in the background so UI/model lookups stay instant.
    std::thread::spawn(|| {
        let _ = cached_binary("claude");
        if cached_binary("agy").is_some() {
            let _ = agy_models();
        }
    });
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || handle(stream));
        }
    });
}

fn fetch_agy_models_uncached() -> Vec<(String, String)> {
    let Some(bin) = cached_binary("agy") else { return vec![] };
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

pub fn agy_models() -> Vec<(String, String)> {
    let cache = AGY_MODELS_CACHE.get_or_init(|| Mutex::new(AgyModelsCache::default()));
    let (should_sync, should_bg, snapshot) = {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        match guard.updated_at {
            Some(ts) if ts.elapsed() < CACHE_TTL => return guard.models.clone(),
            Some(_) => {
                let bg = !guard.refreshing;
                if bg {
                    guard.refreshing = true;
                }
                (false, bg, guard.models.clone())
            }
            None => {
                if guard.refreshing {
                    return guard.models.clone();
                }
                guard.refreshing = true;
                (true, false, Vec::new())
            }
        }
    };
    if should_bg {
        std::thread::spawn(move || {
            let fresh = fetch_agy_models_uncached();
            let cache = AGY_MODELS_CACHE.get_or_init(|| Mutex::new(AgyModelsCache::default()));
            let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
            if !fresh.is_empty() || guard.models.is_empty() {
                guard.models = fresh;
            }
            guard.updated_at = Some(Instant::now());
            guard.refreshing = false;
        });
        return snapshot;
    }
    if should_sync {
        let fresh = fetch_agy_models_uncached();
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.models = fresh.clone();
        guard.updated_at = Some(Instant::now());
        guard.refreshing = false;
        return fresh;
    }
    snapshot
}

pub fn claude_models() -> Vec<(String, String)> {
    vec![
        ("claude-opus-4-7".into(), "Claude Opus 4.7".into()),
        ("claude-opus-4-6".into(), "Claude Opus 4.6".into()),
        ("claude-sonnet-4-6".into(), "Claude Sonnet 4.6".into()),
        ("claude-opus-4-5".into(), "Claude Opus 4.5".into()),
        ("claude-sonnet-4-5".into(), "Claude Sonnet 4.5".into()),
        ("claude-haiku-4-5".into(), "Claude Haiku 4.5".into()),
        ("claude-opus-4-1".into(), "Claude Opus 4.1".into()),
        ("claude-opus-4-0".into(), "Claude Opus 4.0".into()),
        ("claude-sonnet-4-0".into(), "Claude Sonnet 4.0".into()),
        ("claude-3-7-sonnet-latest".into(), "Claude 3.7 Sonnet".into()),
        ("opus".into(), "Claude Opus (latest)".into()),
        ("sonnet".into(), "Claude Sonnet (latest)".into()),
        ("haiku".into(), "Claude Haiku (latest)".into()),
    ]
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line).ok()? == 0 {
            break;
        }
        let hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_size = usize::from_str_radix(hex, 16).ok()?;
        if chunk_size == 0 {
            // Consume trailing headers/CRLF after final 0-size chunk.
            loop {
                let mut trailer = String::new();
                if reader.read_line(&mut trailer).ok()? == 0 || trailer == "\r\n" || trailer == "\n" {
                    break;
                }
            }
            break;
        }
        if body.len().saturating_add(chunk_size) > MAX_BODY {
            return None;
        }
        let start = body.len();
        body.resize(start + chunk_size, 0);
        reader.read_exact(&mut body[start..]).ok()?;
        // Consume CRLF after chunk payload.
        let mut crlf = String::new();
        let _ = reader.read_line(&mut crlf);
    }
    Some(body)
}

fn read_http(stream: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut len = 0usize;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            if key.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse::<usize>().unwrap_or(0).min(MAX_BODY);
            } else if key.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
        }
    }
    let body = if chunked {
        read_chunked_body(&mut reader)?
    } else {
        let mut body = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut body).ok()?;
        }
        body
    };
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

fn resolve_cli_target<'a>(forced_provider: Option<&str>, model: &'a str) -> Result<(&'static str, &'a str), String> {
    match forced_provider {
        Some(AGY_PROVIDER) => Ok(("agy", model.strip_prefix("antigravity/").unwrap_or(model))),
        Some(CLAUDE_PROVIDER) => Ok(("claude", model.strip_prefix("claude-code/").unwrap_or(model))),
        _ => {
            if let Some(m) = model.strip_prefix("antigravity/") {
                Ok(("agy", m))
            } else if let Some(m) = model.strip_prefix("claude-code/") {
                Ok(("claude", m))
            } else {
                Err(format!("Unknown CLI provider for model: {model}"))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamChunk {
    Text(String),
    Reasoning(String),
}

fn extract_stream_event(ev: &Value, emitted_delta: &mut bool) -> Vec<StreamChunk> {
    let mut out = Vec::new();
    match ev["type"].as_str() {
        Some("message_start") => {
            *emitted_delta = false;
        }
        Some("content_block_start") => {
            let block = &ev["content_block"];
            if block["type"].as_str() == Some("tool_use") {
                let name = block["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("tool");
                *emitted_delta = true;
                out.push(StreamChunk::Reasoning(format!("\n→ Tool: {name}\n")));
            }
        }
        Some("content_block_delta") => match ev["delta"]["type"].as_str() {
            Some("text_delta") => {
                if let Some(text) = ev["delta"]["text"].as_str()
                    && !text.is_empty()
                {
                    *emitted_delta = true;
                    out.push(StreamChunk::Text(text.to_string()));
                }
            }
            Some("thinking_delta") => {
                if let Some(thinking) = ev["delta"]["thinking"].as_str()
                    && !thinking.is_empty()
                {
                    *emitted_delta = true;
                    out.push(StreamChunk::Reasoning(thinking.to_string()));
                }
            }
            _ => {}
        },
        _ => {}
    }
    out
}

fn extract_stream_chunks(v: &Value, emitted_delta: &mut bool) -> Vec<StreamChunk> {
    let mut out = Vec::new();
    let Some(kind) = v["type"].as_str() else {
        return out;
    };
    match kind {
        "stream_event" => extract_stream_event(&v["event"], emitted_delta),
        "message_start" | "content_block_start" | "content_block_delta" => extract_stream_event(v, emitted_delta),
        "assistant" if !*emitted_delta => {
            if let Some(blocks) = v["message"]["content"].as_array().or_else(|| v["content"].as_array()) {
                for b in blocks {
                    match b["type"].as_str() {
                        Some("thinking") => {
                            if let Some(t) = b["thinking"].as_str().or_else(|| b["text"].as_str())
                                && !t.is_empty()
                            {
                                out.push(StreamChunk::Reasoning(t.to_string()));
                            }
                        }
                        Some("tool_use") => {
                            let name = b["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("tool");
                            out.push(StreamChunk::Reasoning(format!("\n→ Tool: {name}\n")));
                        }
                        Some("text") => {
                            if let Some(t) = b["text"].as_str()
                                && !t.is_empty()
                            {
                                out.push(StreamChunk::Text(t.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
            } else if let Some(text) = v["content"].as_str()
                && !text.is_empty()
            {
                out.push(StreamChunk::Text(text.to_string()));
            }
            if !out.is_empty() {
                *emitted_delta = true;
            }
            out
        }
        "user" => {
            if let Some(blocks) = v["message"]["content"].as_array().or_else(|| v["content"].as_array()) {
                for b in blocks {
                    if b["type"].as_str() == Some("tool_result") {
                        let status = if b["is_error"].as_bool() == Some(true) {
                            "✗ Tool error\n".to_string()
                        } else if let Some(name) = b["name"].as_str().filter(|s| !s.is_empty()) {
                            format!("✓ {name}\n")
                        } else {
                            "✓ Done\n".to_string()
                        };
                        out.push(StreamChunk::Reasoning(status));
                    }
                }
            }
            out
        }
        "thought" | "thinking" | "reasoning" => {
            if let Some(t) = v["thinking"]
                .as_str()
                .or_else(|| v["thought"].as_str())
                .or_else(|| v["text"].as_str())
                .or_else(|| v["content"].as_str())
                .or_else(|| v["delta"].as_str())
                && !t.is_empty()
            {
                out.push(StreamChunk::Reasoning(t.to_string()));
            }
            out
        }
        "tool_call" | "tool_use" => {
            let name = v["name"]
                .as_str()
                .or_else(|| v["tool"].as_str())
                .or_else(|| v["tool_name"].as_str())
                .or_else(|| v["call"]["name"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("tool");
            out.push(StreamChunk::Reasoning(format!("\n→ Tool: {name}\n")));
            out
        }
        "tool_result" => {
            let status = if v["is_error"].as_bool() == Some(true) || v["error"].is_string() {
                "✗ Tool error\n".to_string()
            } else if let Some(name) = v["name"].as_str().or_else(|| v["tool"].as_str()).filter(|s| !s.is_empty()) {
                format!("✓ {name}\n")
            } else {
                "✓ Done\n".to_string()
            };
            out.push(StreamChunk::Reasoning(status));
            out
        }
        "text" | "message" | "delta" | "content" => {
            if let Some(t) = v["text"].as_str().or_else(|| v["content"].as_str()).or_else(|| v["delta"].as_str())
                && !t.is_empty()
            {
                *emitted_delta = true;
                out.push(StreamChunk::Text(t.to_string()));
            }
            out
        }
        "result" if !*emitted_delta => {
            if let Some(text) = v["result"].as_str().or_else(|| v["text"].as_str()).or_else(|| v["content"].as_str())
                && !text.is_empty()
            {
                *emitted_delta = true;
                out.push(StreamChunk::Text(text.to_string()));
            }
            out
        }
        _ => out,
    }
}

fn write_sse_delta(stream: &mut TcpStream, id: &str, now: u64, model: &str, first: bool, chunk: &StreamChunk) -> std::io::Result<()> {
    let delta = match (first, chunk) {
        (true, StreamChunk::Text(text)) => json!({"role": "assistant", "content": text}),
        (false, StreamChunk::Text(text)) => json!({"content": text}),
        (true, StreamChunk::Reasoning(text)) => json!({"role": "assistant", "reasoning_content": text}),
        (false, StreamChunk::Reasoning(text)) => json!({"reasoning_content": text}),
    };
    let payload = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": now,
        "model": model,
        "choices": [{"index": 0, "delta": delta, "finish_reason": null}]
    });
    stream.write_all(format!("data: {payload}\n\n").as_bytes())?;
    stream.flush()
}

struct ChildGuard(Option<std::process::Child>);

impl ChildGuard {
    fn new(child: std::process::Child) -> Self {
        Self(Some(child))
    }

    fn as_mut(&mut self) -> Option<&mut std::process::Child> {
        self.0.as_mut()
    }

    fn wait(mut self) -> std::io::Result<std::process::ExitStatus> {
        if let Some(mut c) = self.0.take() {
            c.wait()
        } else {
            Err(std::io::Error::other("child already waited"))
        }
    }

    fn kill_and_wait(mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn spawn_stderr_drain(stderr: Option<std::process::ChildStderr>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let Some(mut err) = stderr else {
            return String::new();
        };
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        const MAX_ERR: usize = 64 * 1024;
        while let Ok(n) = err.read(&mut chunk) {
            if n == 0 {
                break;
            }
            if buf.len() < MAX_ERR {
                let take = (MAX_ERR - buf.len()).min(n);
                buf.extend_from_slice(&chunk[..take]);
            }
        }
        String::from_utf8_lossy(&buf).trim().to_string()
    })
}

fn stream_cli_prompt(
    stream: &mut TcpStream,
    forced_provider: Option<&str>,
    model: &str,
    prompt: &str,
    reasoning_effort: Option<&str>,
    now: u64,
) -> Result<(), String> {
    let (binary, model_id) = resolve_cli_target(forced_provider, model)?;
    let bin = cached_binary(binary).ok_or_else(|| format!("{binary} CLI not found"))?;
    let is_claude = binary == "claude";

    let mut cmd = crate::engine::silent_cmd(bin);
    if is_claude {
        cmd.args([
            "-p",
            "--model",
            model_id,
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ])
        .stdin(Stdio::piped());
    } else {
        cmd.args(["-p", prompt, "--model", model_id, "--output-format", "stream-json"])
            .stdin(Stdio::null());
    }
    if let Some(effort) = reasoning_effort {
        cmd.args(["--effort", effort]);
    }
    let child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut guard = ChildGuard::new(child);

    if is_claude
        && let Some(mut stdin) = guard.as_mut().and_then(|c| c.stdin.take())
    {
        let payload = prompt.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(payload.as_bytes());
        });
    }

    let stderr_handle = spawn_stderr_drain(guard.as_mut().and_then(|c| c.stderr.take()));

    let Some(stdout) = guard.as_mut().and_then(|c| c.stdout.take()) else {
        guard.kill_and_wait();
        return Err(format!("{binary} produced no stdout"));
    };

    let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    if stream.write_all(hdr.as_bytes()).is_err() || stream.flush().is_err() {
        guard.kill_and_wait();
        return Ok(());
    }

    let id = format!("chatcmpl-cli-{now}");
    let mut reader = BufReader::new(stdout);
    let mut raw_line = Vec::new();
    let mut first = true;
    let mut emitted_delta = false;

    loop {
        raw_line.clear();
        match reader.read_until(b'\n', &mut raw_line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let line = String::from_utf8_lossy(&raw_line);
        let trimmed = line.trim();
        let chunks = if trimmed.is_empty() {
            Vec::new()
        } else if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            extract_stream_chunks(&v, &mut emitted_delta)
        } else {
            // Fallback if a CLI emitted plain text instead of NDJSON.
            emitted_delta = true;
            vec![StreamChunk::Text(line.into_owned())]
        };

        for chunk in chunks {
            let is_empty = match &chunk {
                StreamChunk::Text(s) | StreamChunk::Reasoning(s) => s.is_empty(),
            };
            if is_empty {
                continue;
            }
            if write_sse_delta(stream, &id, now, model, first, &chunk).is_err() {
                // Client TCP socket disconnected mid-stream: kill CLI child immediately.
                guard.kill_and_wait();
                return Ok(());
            }
            first = false;
        }
    }

    let status = guard.wait();
    let stderr_text = stderr_handle.join().unwrap_or_default();
    if first && let Ok(st) = status && !st.success() {
        let msg = if !stderr_text.is_empty() {
            stderr_text
        } else {
            format!("{binary} exited with {st}")
        };
        let _ = write_sse_delta(stream, &id, now, model, true, &StreamChunk::Text(format!("Error: {msg}")));
    }

    let done = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "created": now,
        "model": model,
        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]
    });
    let _ = stream.write_all(format!("data: {done}\n\ndata: [DONE]\n\n").as_bytes());
    let _ = stream.flush();
    Ok(())
}

fn run_cli_prompt(forced_provider: Option<&str>, model: &str, prompt: &str, reasoning_effort: Option<&str>) -> Result<String, String> {
    let (binary, model_id) = resolve_cli_target(forced_provider, model)?;
    let bin = cached_binary(binary).ok_or_else(|| format!("{binary} CLI not found"))?;
    let is_claude = binary == "claude";

    let mut cmd = crate::engine::silent_cmd(bin);
    if is_claude {
        cmd.args(["-p", "--model", model_id, "--output-format", "text"])
            .stdin(Stdio::piped());
    } else {
        cmd.args(["-p", prompt, "--model", model_id, "--output-format", "text"])
            .stdin(Stdio::null());
    }
    if let Some(effort) = reasoning_effort {
        cmd.args(["--effort", effort]);
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;

    if is_claude
        && let Some(mut stdin) = child.stdin.take()
    {
        let payload = prompt.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(payload.as_bytes());
        });
    }

    let out = child.wait_with_output().map_err(|e| e.to_string())?;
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
                let model_id = if provider.is_some() { id } else { format!("antigravity/{id}") };
                data.push(json!({"id": model_id, "object": "model", "name": label, "owned_by": AGY_PROVIDER}));
            }
        }
        if matches!(provider, None | Some(CLAUDE_PROVIDER)) && cached_binary("claude").is_some() {
            for (id, label) in claude_models() {
                let model_id = if provider.is_some() { id } else { format!("claude-code/{id}") };
                data.push(json!({"id": model_id, "object": "model", "name": label, "owned_by": CLAUDE_PROVIDER}));
            }
        }
        let payload = json!({"object": "list", "data": data}).to_string();
        respond(&mut stream, "200 OK", "application/json", payload.as_bytes());
        return;
    }
    if method == "POST" && (sub == "/v1/chat/completions" || sub == "/chat/completions") {
        let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let default_model = if provider == Some(AGY_PROVIDER) { "antigravity/gemini-4-neon-high" } else { "claude-code/claude-sonnet-4-6" };
        let model = req["model"].as_str().unwrap_or(default_model);
        let stream_mode = req["stream"].as_bool().unwrap_or(false);
        let reasoning_effort = req["reasoning_effort"]
            .as_str()
            .or_else(|| req["reasoning"]["effort"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let messages = req["messages"].as_array().map(|v| v.as_slice()).unwrap_or(&[]);
        let prompt = build_prompt(messages);
        if prompt.is_empty() {
            respond(&mut stream, "400 Bad Request", "application/json", br#"{"error":{"message":"empty prompt"}}"#);
            return;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        if stream_mode {
            if let Err(e) = stream_cli_prompt(&mut stream, provider, model, &prompt, reasoning_effort, now) {
                let err = json!({"error": {"message": e}}).to_string();
                respond(&mut stream, "502 Bad Gateway", "application/json", err.as_bytes());
            }
            return;
        }
        match run_cli_prompt(provider, model, &prompt, reasoning_effort) {
            Ok(reply) => {
                let resp = json!({
                    "id": format!("chatcmpl-cli-{now}"),
                    "object": "chat.completion",
                    "created": now,
                    "model": model,
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": reply}, "finish_reason": "stop"}]
                }).to_string();
                respond(&mut stream, "200 OK", "application/json", resp.as_bytes());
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

#[test]
fn decodes_chunked_http_body() {
    let raw = b"5\r\nHello\r\n7;ext=1\r\n, world\r\n0\r\n\r\n";
    let mut reader = BufReader::new(&raw[..]);
    let decoded = read_chunked_body(&mut reader).expect("chunked");
    assert_eq!(decoded, b"Hello, world");
}

#[test]
fn extracts_claude_stream_deltas_without_duplicating_result() {
    let mut emitted = false;
    let d1 = json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Hi "}}});
    let d2 = json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": "there"}});
    let res = json!({"type": "result", "result": "Hi there"});
    assert_eq!(extract_stream_chunks(&d1, &mut emitted), vec![StreamChunk::Text("Hi ".into())]);
    assert_eq!(extract_stream_chunks(&d2, &mut emitted), vec![StreamChunk::Text("there".into())]);
    assert!(extract_stream_chunks(&res, &mut emitted).is_empty());
}

#[test]
fn extracts_thinking_tool_use_and_multi_turn_text() {
    let mut emitted = false;
    let start1 = json!({"type": "stream_event", "event": {"type": "message_start"}});
    let think = json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": "Checking files..."}}});
    let tool = json!({"type": "stream_event", "event": {"type": "content_block_start", "content_block": {"type": "tool_use", "name": "Read"}}});
    let tool_res = json!({"type": "user", "message": {"content": [{"type": "tool_result", "is_error": false}]}});
    let start2 = json!({"type": "stream_event", "event": {"type": "message_start"}});
    let reply = json!({"type": "assistant", "message": {"content": [{"type": "thinking", "thinking": "Ready."}, {"type": "text", "text": "All set!"}]}});

    assert!(extract_stream_chunks(&start1, &mut emitted).is_empty());
    assert_eq!(extract_stream_chunks(&think, &mut emitted), vec![StreamChunk::Reasoning("Checking files...".into())]);
    assert_eq!(extract_stream_chunks(&tool, &mut emitted), vec![StreamChunk::Reasoning("\n→ Tool: Read\n".into())]);
    assert_eq!(extract_stream_chunks(&tool_res, &mut emitted), vec![StreamChunk::Reasoning("✓ Done\n".into())]);
    assert!(extract_stream_chunks(&start2, &mut emitted).is_empty());
    assert_eq!(
        extract_stream_chunks(&reply, &mut emitted),
        vec![StreamChunk::Reasoning("Ready.".into()), StreamChunk::Text("All set!".into())]
    );
}

#[test]
fn extracts_agy_thought_tool_and_result_chunks() {
    let mut emitted = false;
    let thought = json!({"type": "thought", "text": "Planning edit"});
    let tool = json!({"type": "tool_call", "name": "edit_file"});
    let res = json!({"type": "result", "result": "Done"});
    assert_eq!(extract_stream_chunks(&thought, &mut emitted), vec![StreamChunk::Reasoning("Planning edit".into())]);
    assert_eq!(extract_stream_chunks(&tool, &mut emitted), vec![StreamChunk::Reasoning("\n→ Tool: edit_file\n".into())]);
    assert_eq!(extract_stream_chunks(&res, &mut emitted), vec![StreamChunk::Text("Done".into())]);
}
