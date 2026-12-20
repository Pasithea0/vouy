//! App-wide **Composio Connect** MCP client (`https://connect.composio.dev/mcp`,
//! 7 meta-tools, 2,000+ toolkits, 100k free calls/mo) + local zero-cloud `#`
//! context resolvers (`#window`, `#tab`, `#clipboard`, `#file`, `#screen`, `#vm`, `#cloud`).
//!
//! Shared across Vouy's `Extensions → Connectors` page, Chat, Crew, Glide, and Tides.

use std::path::Path;

use glide_core::ContextTag;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const COMPOSIO_MCP_URL: &str = "https://connect.composio.dev/mcp";
pub const COMPOSIO_META_TOOLS: &[&str] = &[
    "COMPOSIO_SEARCH_TOOLS",
    "COMPOSIO_GET_TOOL_SCHEMAS",
    "COMPOSIO_MANAGE_CONNECTIONS",
    "COMPOSIO_MULTI_EXECUTE_TOOL",
    "COMPOSIO_REMOTE_BASH_TOOL",
    "COMPOSIO_REMOTE_WORKBENCH",
    "COMPOSIO_WAIT_FOR_CONNECTIONS",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorEntry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub connected: bool,
    #[serde(default)]
    pub oauth_url: Option<String>,
}

impl ConnectorEntry {
    pub fn hashtag(&self) -> String {
        format!("#{}", self.id)
    }
}

/// Curated starter catalog shown on `Extensions → Connectors` before live search.
pub fn starter_connectors() -> Vec<ConnectorEntry> {
    let mk = |id: &str, name: &str, cat: &str, desc: &str| ConnectorEntry {
        id: id.into(),
        name: name.into(),
        category: cat.into(),
        description: desc.into(),
        connected: false,
        oauth_url: None,
    };
    vec![
        mk("gmail", "Gmail", "Communication", "Read, search, draft, and send emails via API in Ghost Mode."),
        mk("slack", "Slack", "Communication", "Triage unread channels, summarize threads, and post replies."),
        mk("github", "GitHub", "Engineering", "Issues, pull requests, diffs, workflows, and `/ship` automation."),
        mk("notion", "Notion", "Docs", "Query databases, update pages, and capture research notes."),
        mk("linear", "Linear", "Engineering", "Create, triage, and update issues and project cycles."),
        mk("calendar", "Google Calendar", "Productivity", "List events, check free slots, and schedule meetings."),
        mk("drive", "Google Drive", "Files", "Search, inspect, and organize cloud documents."),
        mk("discord", "Discord", "Communication", "Read messages, check server updates, and send replies."),
        mk("jira", "Jira", "Engineering", "Sync sprint tickets, transitions, and comments."),
        mk("figma", "Figma", "Design", "Inspect design tokens, components, and comments."),
    ]
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ComposioConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub mcp_url: String,
    #[serde(default)]
    pub connected_toolkits: Vec<String>,
}

impl ComposioConfig {
    pub fn effective_url(&self) -> &str {
        if self.mcp_url.trim().is_empty() {
            COMPOSIO_MCP_URL
        } else {
            self.mcp_url.trim()
        }
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let payload = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, payload).map_err(|e| e.to_string())
    }

    pub fn toggle_connected(&mut self, toolkit: &str) -> bool {
        let key = toolkit.trim().trim_start_matches('#').to_ascii_lowercase();
        if let Some(pos) = self.connected_toolkits.iter().position(|t| t == &key) {
            self.connected_toolkits.remove(pos);
            false
        } else {
            self.connected_toolkits.push(key);
            true
        }
    }

    pub fn is_connected(&self, toolkit: &str) -> bool {
        let key = toolkit.trim().trim_start_matches('#').to_ascii_lowercase();
        self.connected_toolkits.iter().any(|t| t == &key)
    }

    pub fn set_connected(&mut self, toolkit: &str, connected: bool) {
        let key = toolkit.trim().trim_start_matches('#').to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        if connected {
            if !self.connected_toolkits.iter().any(|t| t == &key) {
                self.connected_toolkits.push(key);
            }
        } else {
            self.connected_toolkits.retain(|t| t != &key);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitConnectResult {
    pub toolkit: String,
    pub active: bool,
    pub status: String,
    pub oauth_url: Option<String>,
    pub message: String,
}

/// Validate a Composio MCP endpoint using the same rules as Vouy's `http_config.zig`.
pub fn validate_mcp_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Enter a Composio MCP URL (e.g. https://connect.composio.dev/mcp).".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c == ' ') {
        return Err("MCP URL must not contain spaces or control characters.".into());
    }
    if trimmed.contains('#') {
        return Err("MCP URL must not contain a #fragment.".into());
    }
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("MCP URL must start with https:// (or http:// for localhost).".into());
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return Err("MCP URL has no host.".into());
    }
    if authority.contains('@') {
        return Err("MCP URL must not include embedded credentials.".into());
    }
    if !is_https {
        let host = if authority.starts_with('[') {
            authority.split(']').next().map(|h| format!("{h}]")).unwrap_or_default()
        } else {
            authority.split(':').next().unwrap_or("").to_string()
        };
        let loopback = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]";
        if !loopback {
            return Err("Plain http:// is only allowed for localhost, 127.0.0.1, or [::1]; use https://.".into());
        }
    }
    Ok(trimmed.to_string())
}

/// Register or update `"composio"` in Vouy's global MCP config (`~/.vouy/mcp.json`).
/// Preserves all other servers and writes with `0600` permissions on Unix.
pub fn upsert_global_mcp_composio(
    mcp_json_path: &Path,
    url: &str,
    api_key: &str,
    enabled: bool,
) -> Result<(), String> {
    let valid_url = validate_mcp_url(url)?;
    let key = api_key.trim();
    if key.chars().any(|c| (c < ' ' && c != '\t') || c == '\x7f') {
        return Err("Composio API key contains invalid control characters.".into());
    }
    let mut root: Value = if mcp_json_path.exists() {
        let raw = std::fs::read_to_string(mcp_json_path)
            .map_err(|e| format!("Could not read {}: {e}", mcp_json_path.display()))?;
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("Existing {} is invalid JSON: {e}", mcp_json_path.display()))?;
        if !parsed.is_object() {
            return Err(format!("Existing {} root must be a JSON object.", mcp_json_path.display()));
        }
        parsed
    } else {
        json!({})
    };

    let map_key = if root.get("mcp").is_some() || root.get("mcpServers").is_none() {
        "mcp"
    } else {
        "mcpServers"
    };
    let root_obj = root.as_object_mut().ok_or("mcp.json root must be an object")?;
    let servers = root_obj
        .entry(map_key.to_string())
        .or_insert_with(|| json!({}));
    let servers_obj = servers
        .as_object_mut()
        .ok_or_else(|| format!("\"{map_key}\" in {} must be a JSON object.", mcp_json_path.display()))?;

    let mut entry = serde_json::Map::new();
    entry.insert("type".into(), json!("http"));
    entry.insert("url".into(), json!(valid_url));
    entry.insert("enabled".into(), json!(enabled));
    if !key.is_empty() {
        entry.insert("headers".into(), json!({ "x-consumer-api-key": key }));
    }
    servers_obj.insert("composio".into(), Value::Object(entry));

    write_private_json(mcp_json_path, &root)
}

/// Remove `"composio"` from Vouy's global MCP config (`~/.vouy/mcp.json`) while keeping other servers.
pub fn remove_global_mcp_composio(mcp_json_path: &Path) -> Result<(), String> {
    if !mcp_json_path.exists() {
        return Ok(());
    }
    let raw = std::fs::read_to_string(mcp_json_path)
        .map_err(|e| format!("Could not read {}: {e}", mcp_json_path.display()))?;
    let mut root: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Existing {} is invalid JSON: {e}", mcp_json_path.display()))?;
    let mut changed = false;
    for k in ["mcp", "mcpServers"] {
        if let Some(obj) = root.get_mut(k).and_then(Value::as_object_mut)
            && obj.remove("composio").is_some()
        {
            changed = true;
        }
    }
    if changed {
        write_private_json(mcp_json_path, &root)?;
    }
    Ok(())
}

/// Check whether `"composio"` is currently registered and enabled in `~/.vouy/mcp.json`.
pub fn global_mcp_has_composio(mcp_json_path: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(mcp_json_path) else { return false };
    let Ok(root) = serde_json::from_str::<Value>(&raw) else { return false };
    for k in ["mcp", "mcpServers"] {
        if let Some(entry) = root.get(k).and_then(|v| v.get("composio"))
            && entry.get("enabled").and_then(Value::as_bool).unwrap_or(true)
            && entry.get("url").and_then(Value::as_str).is_some_and(|u| !u.trim().is_empty())
        {
            return true;
        }
    }
    false
}

fn write_private_json(path: &Path, value: &Value) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

    let parent = path.parent().ok_or("bad path")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("composio.{}.{}.tmp", std::process::id(), seq));
    let payload = serde_json::to_string_pretty(value).map_err(|e| e.to_string())? + "\n";

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp).map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(payload.as_bytes()).and_then(|_| file.sync_all()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    drop(file);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

/// Build an MCP JSON-RPC `initialize` request.
pub fn build_composio_init_request(req_id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "vouy", "version": "0.1.28" }
        }
    })
}

/// Build an MCP JSON-RPC `tools/list` request to verify connectivity and discover meta-tools.
pub fn build_composio_list_tools_request(req_id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "tools/list",
        "params": {}
    })
}

/// Build an MCP JSON-RPC `tools/call` payload for Composio Connect's 7 meta-tools.
pub fn build_composio_search_request(req_id: u64, query: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "tools/call",
        "params": {
            "name": "COMPOSIO_SEARCH_TOOLS",
            "arguments": {
                "queries": [{ "use_case": query }]
            }
        }
    })
}

pub fn build_composio_connect_request(req_id: u64, toolkit: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "tools/call",
        "params": {
            "name": "COMPOSIO_MANAGE_CONNECTIONS",
            "arguments": {
                "toolkits": [toolkit.trim().trim_start_matches('#').to_ascii_lowercase()]
            }
        }
    })
}

pub fn build_composio_exec_request(req_id: u64, tool_slug: &str, args: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "tools/call",
        "params": {
            "name": "COMPOSIO_MULTI_EXECUTE_TOOL",
            "arguments": {
                "tools": [{ "tool_slug": tool_slug, "arguments": args }]
            }
        }
    })
}

/// Resolve local zero-cloud `#` tags into compact prompt snippets.
pub fn resolve_local_file_tag(path: &str, max_bytes: usize) -> String {
    let p = Path::new(path);
    match std::fs::read(p) {
        Ok(bytes) => {
            let truncated = bytes.len() > max_bytes;
            let slice = &bytes[..bytes.len().min(max_bytes)];
            let text = String::from_utf8_lossy(slice);
            if truncated {
                format!("[#file {path} (first {max_bytes} of {} bytes)]\n{text}", bytes.len())
            } else {
                format!("[#file {path}]\n{text}")
            }
        }
        Err(e) => format!("[#file {path}: unreadable ({e})]"),
    }
}

/// Execute a real Streamable HTTP MCP JSON-RPC POST against Composio Connect
/// (`https://connect.composio.dev/mcp` or any custom `http://` mock endpoint).
pub fn call_composio_mcp(url: &str, api_key: &str, payload: &Value) -> Result<Value, String> {
    call_composio_mcp_session(url, api_key, None, payload).map(|(v, _)| v)
}

/// Execute a Streamable HTTP MCP request with optional `Mcp-Session-Id`, returning
/// `(json_body, response_session_id)`.
pub fn call_composio_mcp_session(
    url: &str,
    api_key: &str,
    session_id: Option<&str>,
    payload: &Value,
) -> Result<(Value, Option<String>), String> {
    let trimmed = validate_mcp_url(url)?;
    let body = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    if let Some(rest) = trimmed.strip_prefix("http://") {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::{TcpStream, ToSocketAddrs};
        use std::time::Duration;
        let (host_port, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let addr = host_port
            .to_socket_addrs()
            .map_err(|e| format!("resolve {host_port}: {e}"))?
            .next()
            .ok_or_else(|| format!("no address for {host_port}"))?;
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .map_err(|e| format!("connect {host_port}: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
        let auth_hdr = if api_key.trim().is_empty() {
            String::new()
        } else {
            format!("x-consumer-api-key: {}\r\n", api_key.trim())
        };
        let sid_hdr = session_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("Mcp-Session-Id: {s}\r\n"))
            .unwrap_or_default();
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{auth_hdr}{sid_hdr}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let mut buf = Vec::with_capacity(req.len() + body.len());
        buf.extend_from_slice(req.as_bytes());
        buf.extend_from_slice(&body);
        stream.write_all(&buf).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(stream);
        let mut status = String::new();
        reader.read_line(&mut status).map_err(|e| e.to_string())?;
        let ok_status = status.contains(" 200") || status.contains(" 201") || status.contains(" 202");
        let mut resp_sid = None;
        loop {
            let mut h = String::new();
            let n = reader.read_line(&mut h).map_err(|e| e.to_string())?;
            if n == 0 || h == "\r\n" || h == "\n" {
                break;
            }
            if let Some((k, v)) = h.split_once(':')
                && k.trim().eq_ignore_ascii_case("mcp-session-id")
            {
                let sv = v.trim();
                if !sv.is_empty() {
                    resp_sid = Some(sv.to_string());
                }
            }
        }
        let mut resp_bytes = Vec::new();
        reader.read_to_end(&mut resp_bytes).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&resp_bytes);
        if !ok_status {
            return Err(format!("Composio HTTP {}: {}", status.trim(), text.trim()));
        }
        let parsed = parse_mcp_json_or_sse(&text)?;
        return Ok((parsed, resp_sid));
    }
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("curl");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args([
        "-sS",
        "-i",
        "--max-time",
        "15",
        "-X",
        "POST",
        &trimmed,
        "-H",
        "Content-Type: application/json",
        "-H",
        "Accept: application/json, text/event-stream",
    ]);
    if !api_key.trim().is_empty() {
        cmd.args(["-H", &format!("x-consumer-api-key: {}", api_key.trim())]);
    }
    if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.args(["-H", &format!("Mcp-Session-Id: {sid}")]);
    }
    cmd.args(["--data-binary", "@-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("HTTPS transport unavailable: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        stdin.write_all(&body).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("Composio HTTPS error: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let full = String::from_utf8_lossy(&out.stdout);
    let (hdr_block, resp_body) = split_curl_headers_and_body(&full);
    let status_line = hdr_block.lines().next().unwrap_or("");
    let ok_status = status_line.contains(" 200") || status_line.contains(" 201") || status_line.contains(" 202");
    let resp_sid = hdr_block.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if k.trim().eq_ignore_ascii_case("mcp-session-id") {
            let sv = v.trim();
            if !sv.is_empty() { return Some(sv.to_string()); }
        }
        None
    });
    if !ok_status {
        return Err(format!("Composio HTTP {}: {}", status_line.trim(), resp_body.trim()));
    }
    let parsed = parse_mcp_json_or_sse(resp_body)?;
    Ok((parsed, resp_sid))
}

fn split_curl_headers_and_body(full: &str) -> (&str, &str) {
    // Handle redirects or 100 Continue by finding the last HTTP header block before body.
    let mut offset = 0usize;
    let mut last_hdr = "";
    let mut body = full;
    while offset < full.len() {
        let rest = &full[offset..];
        if !rest.starts_with("HTTP/") {
            body = rest;
            break;
        }
        if let Some(pos) = rest.find("\r\n\r\n") {
            last_hdr = &rest[..pos];
            offset += pos + 4;
            body = &full[offset..];
        } else if let Some(pos) = rest.find("\n\n") {
            last_hdr = &rest[..pos];
            offset += pos + 2;
            body = &full[offset..];
        } else {
            last_hdr = rest;
            body = "";
            break;
        }
    }
    (last_hdr, body)
}

fn parse_mcp_json_or_sse(text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Composio returned an empty response.".into());
    }
    serde_json::from_str::<Value>(trimmed).or_else(|_| {
        trimmed
            .lines()
            .filter_map(|l| l.trim().strip_prefix("data:"))
            .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
            .last()
            .ok_or_else(|| format!("Invalid JSON response from Composio: {trimmed}"))
    })
}

fn extract_rpc_error(resp: &Value) -> Option<String> {
    if let Some(err) = resp.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Some(msg);
    }
    if resp.get("result").and_then(|r| r.get("isError")).and_then(Value::as_bool) == Some(true) {
        let msg = resp
            .get("result")
            .and_then(|r| r.get("content"))
            .and_then(Value::as_array)
            .and_then(|arr| arr.iter().find_map(|x| x.get("text").and_then(Value::as_str)))
            .map(str::to_string)
            .unwrap_or_else(|| "Composio returned an error.".into());
        return Some(msg);
    }
    None
}

/// Extract tool names returned by an MCP `tools/list` response.
pub fn extract_composio_tool_names(resp: &Value) -> Vec<String> {
    resp.get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Perform a real connectivity test against Composio MCP (`initialize` + `tools/list`)
/// and return the discovered tool names (or a real error).
pub fn verify_composio_connection(url: &str, api_key: &str) -> Result<Vec<String>, String> {
    let valid_url = validate_mcp_url(url)?;
    let (init_resp, sid) = call_composio_mcp_session(&valid_url, api_key, None, &build_composio_init_request(1))?;
    if let Some(err) = extract_rpc_error(&init_resp) {
        return Err(err);
    }
    let (list_resp, _) = call_composio_mcp_session(
        &valid_url,
        api_key,
        sid.as_deref(),
        &build_composio_list_tools_request(2),
    )?;
    if let Some(err) = extract_rpc_error(&list_resp) {
        return Err(err);
    }
    Ok(extract_composio_tool_names(&list_resp))
}

fn find_first_http_url(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let t = s.trim();
            if t.starts_with("https://") || t.starts_with("http://") {
                Some(t.to_string())
            } else {
                None
            }
        }
        Value::Object(map) => {
            for k in ["redirect_url", "redirectUrl", "oauth_url", "auth_url", "url", "link"] {
                if let Some(val) = map.get(k)
                    && let Some(u) = find_first_http_url(val)
                {
                    return Some(u);
                }
            }
            for (_, val) in map {
                if let Some(u) = find_first_http_url(val) {
                    return Some(u);
                }
            }
            None
        }
        Value::Array(arr) => arr.iter().find_map(find_first_http_url),
        _ => None,
    }
}

fn find_toolkit_status(v: &Value, toolkit_key: &str) -> Option<String> {
    match v {
        Value::Object(map) => {
            if let Some(nested) = map.get(toolkit_key)
                && let Some(s) = find_toolkit_status(nested, toolkit_key)
            {
                return Some(s);
            }
            if let Some(st) = map.get("status").and_then(Value::as_str) {
                return Some(st.to_string());
            }
            if map.get("active").and_then(Value::as_bool) == Some(true)
                || map.get("connected").and_then(Value::as_bool) == Some(true)
            {
                return Some("ACTIVE".into());
            }
            for k in ["results", "data", "connections", "connection"] {
                if let Some(val) = map.get(k)
                    && let Some(s) = find_toolkit_status(val, toolkit_key)
                {
                    return Some(s);
                }
            }
            None
        }
        Value::Array(arr) => arr.iter().find_map(|x| find_toolkit_status(x, toolkit_key)),
        _ => None,
    }
}

/// Parse a `COMPOSIO_MANAGE_CONNECTIONS` MCP JSON-RPC response without ever falsely
/// claiming a toolkit is active before Composio confirms it.
pub fn parse_toolkit_connect_response(toolkit: &str, resp: &Value) -> Result<ToolkitConnectResult, String> {
    let key = toolkit.trim().trim_start_matches('#').to_ascii_lowercase();
    if let Some(err) = extract_rpc_error(resp) {
        return Err(err);
    }
    let result = resp.get("result").unwrap_or(resp);
    let payload: Value = result
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find_map(|item| item.get("text").and_then(Value::as_str)))
        .and_then(|txt| serde_json::from_str::<Value>(txt.trim()).ok())
        .unwrap_or_else(|| result.clone());

    let raw_status = find_toolkit_status(&payload, &key).unwrap_or_default();
    let norm_status = raw_status.trim().to_ascii_uppercase();
    let oauth_url = find_first_http_url(&payload);
    let active = matches!(norm_status.as_str(), "ACTIVE" | "CONNECTED" | "AUTHENTICATED" | "OK");

    if active {
        return Ok(ToolkitConnectResult {
            toolkit: key.clone(),
            active: true,
            status: norm_status,
            oauth_url,
            message: format!("#{key} is active and ready via Composio Connect."),
        });
    }
    if let Some(url) = oauth_url {
        let st = if norm_status.is_empty() { "PENDING".into() } else { norm_status };
        return Ok(ToolkitConnectResult {
            toolkit: key.clone(),
            active: false,
            status: st,
            oauth_url: Some(url.clone()),
            message: format!("Finish signing in to #{key} in your browser, then click Verify."),
        });
    }
    Err(if norm_status.is_empty() {
        format!("Composio did not return an active status or OAuth URL for #{key}.")
    } else {
        format!("Composio returned status {norm_status} for #{key} (no OAuth URL).")
    })
}

/// Request connection status or OAuth redirect URL for a toolkit via `COMPOSIO_MANAGE_CONNECTIONS`.
pub fn manage_composio_toolkit(url: &str, api_key: &str, toolkit: &str) -> Result<ToolkitConnectResult, String> {
    let valid_url = validate_mcp_url(url)?;
    let sid = call_composio_mcp_session(&valid_url, api_key, None, &build_composio_init_request(1))
        .ok()
        .and_then(|(_, s)| s);
    let req = build_composio_connect_request(2, toolkit);
    let (resp, _) = call_composio_mcp_session(&valid_url, api_key, sid.as_deref(), &req)?;
    parse_toolkit_connect_response(toolkit, &resp)
}

/// Format an explicit Composio MCP toolkit scope block for Crew bots and Glide prompts.
pub fn format_toolkit_scope_prompt(
    assigned_toolkits: &[String],
    mcp_configured: bool,
    connected_toolkits: &[String],
) -> String {
    let mut scoped: Vec<String> = Vec::new();
    for tk in assigned_toolkits {
        let clean = tk.trim().trim_start_matches('#').to_ascii_lowercase();
        if !clean.is_empty() && !scoped.contains(&clean) {
            scoped.push(clean);
        }
    }
    if scoped.is_empty() {
        return String::new();
    }
    let connected_norm: Vec<String> = connected_toolkits
        .iter()
        .map(|s| s.trim().trim_start_matches('#').to_ascii_lowercase())
        .collect();
    let (ready, pending): (Vec<String>, Vec<String>) = scoped
        .iter()
        .cloned()
        .partition(|tk| connected_norm.contains(tk));
    let all_list = scoped.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(", ");
    if !mcp_configured {
        return format!(
            "Assigned Composio toolkits: {all_list}. Composio MCP server is not configured yet in Extensions → Connectors; do not claim external actions ran — instruct the user to finish Composio Setup first."
        );
    }
    let mut msg = format!(
        "Assigned Composio MCP toolkit scope: {all_list}. Use ONLY these toolkits via the connected `composio` MCP meta-tools (`COMPOSIO_SEARCH_TOOLS`, `COMPOSIO_GET_TOOL_SCHEMAS`, `COMPOSIO_MULTI_EXECUTE_TOOL`, `COMPOSIO_MANAGE_CONNECTIONS`, `COMPOSIO_WAIT_FOR_CONNECTIONS`)."
    );
    if !ready.is_empty() {
        msg.push_str(&format!(
            " Verified connected: {}.",
            ready.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(", ")
        ));
    }
    if !pending.is_empty() {
        msg.push_str(&format!(
            " Not yet connected: {} (call `COMPOSIO_MANAGE_CONNECTIONS` or ask the user to connect them in Extensions → Connectors before executing).",
            pending.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(", ")
        ));
    }
    msg
}

/// Resolve all local zero-cloud `#` tags into compact context blocks for prompt injection.
pub fn resolve_local_tags(
    tags: &[ContextTag],
    active_dom: &str,
    clipboard: &str,
    active_vm: Option<&str>,
    active_cloud: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::new();
    for tag in tags {
        match tag {
            ContextTag::Window => {
                if !active_dom.trim().is_empty() {
                    out.push(format!("[#window]\n{active_dom}"));
                }
            }
            ContextTag::Tab => {
                if !active_dom.trim().is_empty() {
                    out.push(format!("[#tab (browser/active DOM)]\n{active_dom}"));
                }
            }
            ContextTag::Clipboard => {
                let clipped: String = clipboard.chars().take(4000).collect();
                out.push(format!("[#clipboard]\n{clipped}"));
            }
            ContextTag::File(path) => {
                out.push(resolve_local_file_tag(path, 8192));
            }
            ContextTag::Vm => {
                let label = active_vm.unwrap_or("none configured");
                out.push(format!("[#vm] active={label}"));
            }
            ContextTag::Cloud => {
                let label = active_cloud.unwrap_or("none configured");
                out.push(format!("[#cloud] active={label}"));
            }
            ContextTag::Screen => {
                out.push("[#screen] vision frame attached".into());
            }
            ContextTag::Toolkit(k) => {
                out.push(format!("[#{k}] route via Composio Connect MCP when connected"));
            }
        }
    }
    out
}

pub fn format_tag_label(tag: &ContextTag) -> String {
    match tag {
        ContextTag::Window => "#window".into(),
        ContextTag::Tab => "#tab".into(),
        ContextTag::Clipboard => "#clipboard".into(),
        ContextTag::File(p) => format!("#file {p}"),
        ContextTag::Screen => "#screen".into(),
        ContextTag::Vm => "#vm".into(),
        ContextTag::Cloud => "#cloud".into(),
        ContextTag::Toolkit(k) => format!("#{k}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composio_catalog_and_meta_tools_match_spec() {
        assert_eq!(COMPOSIO_META_TOOLS.len(), 7);
        assert_eq!(COMPOSIO_MCP_URL, "https://connect.composio.dev/mcp");
        let list = starter_connectors();
        assert!(list.iter().any(|c| c.id == "gmail"));
        assert!(list.iter().any(|c| c.id == "github"));
        let req = build_composio_exec_request(7, "GITHUB_CREATE_PULL_REQUEST", json!({"title": "Ship"}));
        assert_eq!(req["params"]["name"], "COMPOSIO_MULTI_EXECUTE_TOOL");
    }

    #[test]
    fn composio_config_toggles_connected_toolkits() {
        let mut cfg = ComposioConfig::default();
        assert!(cfg.toggle_connected("#Gmail"));
        assert!(cfg.is_connected("gmail"));
        assert!(!cfg.toggle_connected("gmail"));
        assert!(!cfg.is_connected("gmail"));
    }

    #[test]
    fn resolves_local_tags_and_calls_local_http_mcp_endpoint() {
        let blocks = resolve_local_tags(
            &[ContextTag::Window, ContextTag::Clipboard, ContextTag::Vm, ContextTag::Toolkit("github".into())],
            "[e1] Button \"Run\"",
            "hello clip",
            Some("omarchy"),
            None,
        );
        assert_eq!(blocks.len(), 4);
        assert!(blocks[0].contains("[e1] Button"));
        assert!(blocks[1].contains("hello clip"));
        assert!(blocks[2].contains("omarchy"));
        assert!(blocks[3].contains("#github"));

        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let body = r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();
            let _ = sock.shutdown(std::net::Shutdown::Write);
            let _ = sock.read(&mut buf);
        });
        let res = call_composio_mcp(&format!("http://{addr}/mcp"), "test-key", &json!({"jsonrpc":"2.0","id":1})).unwrap();
        srv.join().unwrap();
        assert_eq!(res["result"]["ok"], true);
    }

    #[test]
    fn validates_mcp_url_and_registers_global_mcp_json() {
        assert!(validate_mcp_url(COMPOSIO_MCP_URL).is_ok());
        assert!(validate_mcp_url("http://127.0.0.1:8080/mcp").is_ok());
        assert!(validate_mcp_url("http://example.com/mcp").is_err());
        assert!(validate_mcp_url("https://user@example.com/mcp").is_err());
        assert!(validate_mcp_url("https://example.com/mcp#frag").is_err());

        let dir = std::env::temp_dir().join(format!("vouy-composio-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("mcp.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, r#"{"mcp":{"existing":{"command":"echo"}}}"#).unwrap();

        upsert_global_mcp_composio(&path, COMPOSIO_MCP_URL, "ck_secret_123", true).unwrap();
        assert!(global_mcp_has_composio(&path));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v["mcp"]["existing"].is_object());
        assert_eq!(v["mcp"]["composio"]["type"], "http");
        assert_eq!(v["mcp"]["composio"]["url"], COMPOSIO_MCP_URL);
        assert_eq!(v["mcp"]["composio"]["headers"]["x-consumer-api-key"], "ck_secret_123");

        remove_global_mcp_composio(&path).unwrap();
        assert!(!global_mcp_has_composio(&path));
        let v2: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v2["mcp"]["existing"].is_object());
        assert!(v2["mcp"].get("composio").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_manage_connections_oauth_and_active_responses() {
        let oauth_resp = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "content": [{
                    "type": "text",
                    "text": r#"{"results":{"github":{"status":"INITIATED","redirect_url":"https://connect.composio.dev/link/ln_abc"}}}"#
                }]
            }
        });
        let r = parse_toolkit_connect_response("github", &oauth_resp).unwrap();
        assert!(!r.active);
        assert_eq!(r.oauth_url.as_deref(), Some("https://connect.composio.dev/link/ln_abc"));

        let active_resp = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "results": { "gmail": { "status": "ACTIVE" } }
            }
        });
        let r2 = parse_toolkit_connect_response("gmail", &active_resp).unwrap();
        assert!(r2.active);
        assert_eq!(r2.status, "ACTIVE");

        let err_resp = json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -32001, "message": "Invalid API key" } });
        assert!(parse_toolkit_connect_response("gmail", &err_resp).unwrap_err().contains("Invalid API key"));
    }

    #[test]
    fn formats_toolkit_scope_prompt_honestly() {
        let unconf = format_toolkit_scope_prompt(&["github".into()], false, &[]);
        assert!(unconf.contains("not configured"));
        let partial = format_toolkit_scope_prompt(&["github".into(), "linear".into()], true, &["github".into()]);
        assert!(partial.contains("#github"));
        assert!(partial.contains("Verified connected: #github"));
        assert!(partial.contains("Not yet connected: #linear"));
        assert!(partial.contains("COMPOSIO_MANAGE_CONNECTIONS"));
    }
}
