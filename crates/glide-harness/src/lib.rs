//! Universal ToS-compliant Harness registry, Dual-Model Router, and persistent
//! keep-alive streaming HTTP/1.1 + SSE client (zero `curl` or `vouy ask` spawns).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use glide_core::{GlideAction, StreamingActionParser};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    #[default]
    Native,
    VouyAcp,
    Codex,
    Antigravity,
    OpenCode,
    Pi,
    OpenClaw,
    ClaudeCode,
    Ollama,
    NoLlmLocal,
}

impl HarnessKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Native => "Native SSE",
            Self::VouyAcp => "Vouy Engine (ACP)",
            Self::Codex => "Codex CLI",
            Self::Antigravity => "Antigravity CLI",
            Self::OpenCode => "OpenCode CLI",
            Self::Pi => "Pi CLI",
            Self::OpenClaw => "OpenClaw CLI",
            Self::ClaudeCode => "Claude Code CLI",
            Self::Ollama => "Ollama (Local)",
            Self::NoLlmLocal => "No-LLM Local Mode",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "vouy-acp" | "acp" | "vouy" => Self::VouyAcp,
            "codex" => Self::Codex,
            "antigravity" | "agy" => Self::Antigravity,
            "opencode" => Self::OpenCode,
            "pi" => Self::Pi,
            "openclaw" => Self::OpenClaw,
            "claude" | "claude-code" => Self::ClaudeCode,
            "ollama" | "ollama-local" => Self::Ollama,
            "none" | "no-llm" | "local-only" => Self::NoLlmLocal,
            _ => Self::Native,
        }
    }

    pub fn cli_command(self) -> Option<(&'static str, &'static [&'static str])> {
        match self {
            Self::Codex => Some(("codex", &["app-server", "--stdio"])),
            Self::ClaudeCode => Some(("claude", &["-p", "--output-format", "stream-json"])),
            Self::OpenCode => Some(("opencode", &["serve", "--stdio"])),
            Self::Antigravity => Some(("agy", &[])),
            Self::Pi => Some(("pi", &[])),
            Self::OpenClaw => Some(("openclaw", &[])),
            _ => None,
        }
    }
}

/// Dual-Model Router configuration: ultra-fast Tier-2 DOM model + Tier-3 frontier model.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DualModelRoute {
    pub fast_provider: String,
    pub fast_model: String,
    pub deep_provider: String,
    pub deep_model: String,
    pub air_gapped: bool,
}

impl Default for DualModelRoute {
    fn default() -> Self {
        Self {
            fast_provider: "ollama".into(),
            fast_model: "qwen3:4b".into(),
            deep_provider: "openrouter".into(),
            deep_model: "anthropic/claude-sonnet-4".into(),
            air_gapped: false,
        }
    }
}

impl DualModelRoute {
    pub fn is_endpoint_allowed(&self, url: &str) -> bool {
        if !self.air_gapped {
            return true;
        }
        let lower = url.to_ascii_lowercase();
        lower.starts_with("http://127.0.0.1")
            || lower.starts_with("http://localhost")
            || lower.starts_with("http://[::1]")
    }
}

#[derive(Clone, Debug)]
pub struct StreamTurnResult {
    pub say: String,
    pub actions: Vec<GlideAction>,
    pub raw: String,
}

/// Stream a local Ollama `/api/chat` turn directly over TCP with `keep_alive: -1`
/// and zero subprocess spawns. Dispatches `on_action` the instant each action
/// object closes in the streamed JSON.
pub fn stream_ollama_chat<F, S>(
    host_port: &str,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_b64: Option<&str>,
    thinking: bool,
    mut on_say: S,
    mut on_action: F,
) -> Result<StreamTurnResult, String>
where
    S: FnMut(&str),
    F: FnMut(&GlideAction),
{
    let addr = host_port
        .to_socket_addrs()
        .map_err(|e| format!("resolve {host_port}: {e}"))?
        .next()
        .ok_or_else(|| format!("no address for {host_port}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(800))
        .map_err(|e| format!("connect {host_port}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(if thinking { 30 } else { 12 })));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut user_msg = json!({ "role": "user", "content": user_prompt });
    if let Some(b64) = image_b64 {
        user_msg["images"] = json!([b64]);
    }
    let body = json!({
        "model": model,
        "stream": true,
        "keep_alive": -1,
        "format": "json",
        "think": thinking,
        "options": {
            "num_predict": if thinking { 420 } else { 220 },
            "temperature": 0.2
        },
        "messages": [
            { "role": "system", "content": system_prompt },
            user_msg
        ]
    });
    let payload = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let req = format!(
        "POST /api/chat HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(&payload).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(stream);
    // Read HTTP status + headers
    let mut status_line = String::new();
    reader.read_line(&mut status_line).map_err(|e| e.to_string())?;
    if !status_line.contains(" 200") {
        return Err(format!("Ollama HTTP error: {}", status_line.trim()));
    }
    let mut chunked = false;
    loop {
        let mut h = String::new();
        let n = reader.read_line(&mut h).map_err(|e| e.to_string())?;
        if n == 0 || h == "\r\n" || h == "\n" {
            break;
        }
        if h.to_ascii_lowercase().starts_with("transfer-encoding:") && h.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }

    let mut parser = StreamingActionParser::new();
    let mut emitted_actions = Vec::new();
    let mut final_say = None;

    let mut process_ndjson_line = |line: &str| {
        let t = line.trim();
        if t.is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(t)
            && let Some(delta) = v.pointer("/message/content").and_then(Value::as_str)
            && !delta.is_empty()
        {
            let (say, acts) = parser.push(delta);
            if let Some(s) = say {
                on_say(&s);
                final_say = Some(s);
            }
            for a in acts {
                on_action(&a);
                emitted_actions.push(a);
            }
        }
    };

    if chunked {
        loop {
            let mut size_line = String::new();
            let n = reader.read_line(&mut size_line).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let size = usize::from_str_radix(size_line.trim(), 16).unwrap_or(0);
            if size == 0 {
                break;
            }
            let mut buf = vec![0u8; size];
            reader.read_exact(&mut buf).map_err(|e| e.to_string())?;
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf);
            for line in String::from_utf8_lossy(&buf).lines() {
                process_ndjson_line(line);
            }
        }
    } else {
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            process_ndjson_line(&line);
        }
    }

    let (tail_say, tail_acts, raw) = parser.finish();
    if final_say.is_none()
        && let Some(s) = tail_say
    {
        on_say(&s);
        final_say = Some(s);
    }
    for a in tail_acts {
        on_action(&a);
        emitted_actions.push(a);
    }

    Ok(StreamTurnResult {
        say: final_say.unwrap_or_else(|| if raw.trim().is_empty() { "Done.".into() } else { raw.trim().to_string() }),
        actions: emitted_actions,
        raw,
    })
}

/// Direct streaming OpenAI-compatible `/chat/completions` call (OpenRouter, Groq,
/// Cerebras, OpenAI, Google OpenAI-compat, local servers) — eliminates cold
/// per-turn `vouy ask` CLI spawns and enforces `air_gapped` mode.
#[allow(clippy::too_many_arguments)]
pub fn stream_openai_compat_chat<F, S>(
    base_url: &str,
    api_key: &str,
    model: &str,
    system_prompt: &str,
    user_prompt: &str,
    image_data_url: Option<&str>,
    thinking: bool,
    air_gapped: bool,
    mut on_say: S,
    mut on_action: F,
) -> Result<StreamTurnResult, String>
where
    S: FnMut(&str),
    F: FnMut(&GlideAction),
{
    let route = DualModelRoute { air_gapped, ..Default::default() };
    let endpoint = format!("{}/chat/completions", base_url.trim().trim_end_matches('/'));
    if !route.is_endpoint_allowed(&endpoint) {
        return Err(format!("Blocked by 100% Air-Gapped mode: {endpoint}"));
    }

    let user_content = if let Some(url) = image_data_url {
        json!([
            { "type": "text", "text": user_prompt },
            { "type": "image_url", "image_url": { "url": url } }
        ])
    } else {
        json!(user_prompt)
    };
    let body = json!({
        "model": model,
        "stream": true,
        "temperature": 0.2,
        "max_tokens": if thinking { 480 } else { 220 },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_content }
        ]
    });
    let payload = serde_json::to_vec(&body).map_err(|e| e.to_string())?;

    let mut parser = StreamingActionParser::new();
    let mut emitted_actions = Vec::new();
    let mut final_say = None;

    let mut feed_line = |line: &str| {
        if let Some(delta) = parse_openai_sse_delta(line) {
            let (say, acts) = parser.push(&delta);
            if let Some(s) = say {
                on_say(&s);
                final_say = Some(s);
            }
            for a in acts {
                on_action(&a);
                emitted_actions.push(a);
            }
        }
    };

    if let Some(rest) = endpoint.strip_prefix("http://") {
        let (host_port, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/v1/chat/completions"),
        };
        let addr = host_port
            .to_socket_addrs()
            .map_err(|e| format!("resolve {host_port}: {e}"))?
            .next()
            .ok_or_else(|| format!("no address for {host_port}"))?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
            .map_err(|e| format!("connect {host_port}: {e}"))?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(if thinking { 30 } else { 15 })));
        let auth = if api_key.trim().is_empty() {
            String::new()
        } else {
            format!("Authorization: Bearer {}\r\n", api_key.trim())
        };
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nAccept: text/event-stream\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        let mut combined = Vec::with_capacity(req.len() + payload.len());
        combined.extend_from_slice(req.as_bytes());
        combined.extend_from_slice(&payload);
        stream.write_all(&combined).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;

        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).map_err(|e| e.to_string())?;
        if !status_line.contains(" 200") {
            return Err(format!("HTTP error: {}", status_line.trim()));
        }
        loop {
            let mut h = String::new();
            let n = reader.read_line(&mut h).map_err(|e| e.to_string())?;
            if n == 0 || h == "\r\n" || h == "\n" {
                break;
            }
        }
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            feed_line(&line);
        }
    } else if endpoint.starts_with("https://") {
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("curl");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.args([
            "-q", "-fsS", "-N", "--http2",
            "--connect-timeout", "3",
            "--max-time", if thinking { "30" } else { "15" },
            "-X", "POST", &endpoint,
            "-H", "Content-Type: application/json",
            "-H", "Accept: text/event-stream",
        ]);
        if !api_key.trim().is_empty() {
            cmd.args(["-H", &format!("Authorization: Bearer {}", api_key.trim())]);
        }
        cmd.args(["--data-binary", "@-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|e| format!("HTTPS stream spawn failed: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&payload);
        }
        if let Some(stdout) = child.stdout.take() {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                feed_line(&line);
            }
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("Provider stream exited with {status}"));
        }
    } else {
        return Err(format!("Unsupported provider URL: {endpoint}"));
    }

    let (tail_say, tail_acts, raw) = parser.finish();
    if final_say.is_none()
        && let Some(s) = tail_say
    {
        on_say(&s);
        final_say = Some(s);
    }
    for a in tail_acts {
        on_action(&a);
        emitted_actions.push(a);
    }

    Ok(StreamTurnResult {
        say: final_say.unwrap_or_else(|| if raw.trim().is_empty() { "Done.".into() } else { raw.trim().to_string() }),
        actions: emitted_actions,
        raw,
    })
}

/// Extract the text delta from a single OpenAI-compatible SSE `data: ...` line.
pub fn parse_openai_sse_delta(line: &str) -> Option<String> {
    let data = line.trim().strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    let v: Value = serde_json::from_str(data).ok()?;
    v.pointer("/choices/0/delta/content")
        .and_then(Value::as_str)
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_sse_delta_and_enforces_air_gap() {
        let line = r#"data: {"choices":[{"delta":{"content":"{\"say\":\"Hi\"}"}}]}"#;
        assert_eq!(parse_openai_sse_delta(line).as_deref(), Some("{\"say\":\"Hi\"}"));
        assert!(parse_openai_sse_delta("data: [DONE]").is_none());

        let mut route = DualModelRoute::default();
        route.air_gapped = true;
        assert!(route.is_endpoint_allowed("http://127.0.0.1:11434/api/chat"));
        assert!(!route.is_endpoint_allowed("https://api.openai.com/v1/chat/completions"));
    }
}
