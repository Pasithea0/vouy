use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    ClaudeCode,
    Codex,
    OpenCode,
    Antigravity,
    GeminiCli,
    Cursor,
    Aider,
    Continue,
}

impl Source {
    pub const ALL: [Source; 8] = [
        Source::ClaudeCode,
        Source::Codex,
        Source::OpenCode,
        Source::Antigravity,
        Source::GeminiCli,
        Source::Cursor,
        Source::Aider,
        Source::Continue,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Antigravity => "antigravity",
            Self::GeminiCli => "gemini",
            Self::Cursor => "cursor",
            Self::Aider => "aider",
            Self::Continue => "continue",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex CLI",
            Self::OpenCode => "OpenCode",
            Self::Antigravity => "Antigravity",
            Self::GeminiCli => "Gemini CLI",
            Self::Cursor => "Cursor",
            Self::Aider => "Aider",
            Self::Continue => "Continue",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude" | "claude-code" | "claudecode" => Some(Self::ClaudeCode),
            "codex" | "openai-codex" => Some(Self::Codex),
            "opencode" | "open-code" => Some(Self::OpenCode),
            "antigravity" | "agy" => Some(Self::Antigravity),
            "gemini" | "gemini-cli" => Some(Self::GeminiCli),
            "cursor" => Some(Self::Cursor),
            "aider" => Some(Self::Aider),
            "continue" => Some(Self::Continue),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedTurn {
    pub user: String,
    pub assistant: String,
}

#[derive(Clone, Debug)]
pub struct DiscoveredSession {
    pub source: Source,
    pub source_key: String,
    pub title: String,
    pub workspace: String,
    pub updated_ms: u64,
    pub turns: Vec<ImportedTurn>,
}

#[derive(Clone, Debug, Default)]
pub struct SourceScan {
    pub source: Option<Source>,
    pub label: String,
    pub id: String,
    pub projects: usize,
    pub sessions: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    pub imported_sessions: usize,
    pub skipped_existing: usize,
    pub imported_projects: usize,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn crc32c(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0x82F6_3B78 & mask);
        }
    }
    !crc
}

pub(crate) fn format_v2_event(body_without_closing_brace: &str) -> String {
    let crc = crc32c(body_without_closing_brace.as_bytes());
    format!("{body_without_closing_brace},\"crc\":\"{crc:08x}\"}}\n")
}

fn deterministic_session_id(source: Source, source_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(source.id().as_bytes());
    hasher.update(b":");
    hasher.update(source_key.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    format!("imp-{}-{hex}", source.id())
}

fn extract_text_from_content(val: &Value) -> String {
    if let Some(s) = val.as_str() {
        return s.trim().to_string();
    }
    if let Some(arr) = val.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                parts.push(s.trim().to_string());
            } else if let Some(t) = item["text"].as_str().or_else(|| item["content"].as_str()) {
                let kind = item["type"].as_str().unwrap_or("");
                if kind != "thinking" && !t.trim().is_empty() {
                    parts.push(t.trim().to_string());
                }
            }
        }
        return parts.join("\n");
    }
    String::new()
}

fn walk_files(root: &Path, ext: &str, max_depth: usize, out: &mut Vec<PathBuf>) {
    if max_depth == 0 || !root.is_dir() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_files(&p, ext, max_depth - 1, out);
        } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            out.push(p);
        }
    }
}

fn file_mtime_ms(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or_else(now_ms)
}

fn default_workspace() -> String {
    dirs::home_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ".".into())
}

fn clean_title(raw: &str, fallback_prompt: &str) -> String {
    let t = crate::threads::visible_prompt(raw);
    if t.len() >= 2 && t.len() <= 72 && !t.starts_with('{') {
        t.to_string()
    } else {
        crate::greet::short_title(crate::threads::visible_prompt(fallback_prompt))
    }
}

fn parse_claude_code(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let root = home.join(".claude").join("projects");
    let mut files = Vec::new();
    walk_files(&root, "jsonl", 3, &mut files);
    let mut sessions = Vec::new();
    let mut projects = Vec::new();

    for path in files.into_iter().take(200) {
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let mut cwd = String::new();
        let mut summary = String::new();
        let mut turns: Vec<ImportedTurn> = Vec::new();
        let mut pending_user: Option<String> = None;

        for line in raw.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if cwd.is_empty()
                && let Some(c) = v["cwd"].as_str().filter(|s| !s.trim().is_empty())
            {
                cwd = c.to_string();
            }
            if v["type"].as_str() == Some("summary")
                && let Some(s) = v["summary"].as_str()
            {
                summary = s.to_string();
            }
            let role = v["type"].as_str().or_else(|| v["message"]["role"].as_str()).unwrap_or("");
            let text = extract_text_from_content(&v["message"]["content"]);
            if text.is_empty() {
                continue;
            }
            if role == "user" {
                if let Some(prev) = pending_user.take() {
                    turns.push(ImportedTurn { user: prev, assistant: String::new() });
                }
                pending_user = Some(text);
            } else if role == "assistant" {
                if let Some(u) = pending_user.take() {
                    turns.push(ImportedTurn { user: u, assistant: text });
                } else if let Some(last) = turns.last_mut() {
                    if !last.assistant.is_empty() {
                        last.assistant.push_str("\n\n");
                    }
                    last.assistant.push_str(&text);
                }
            }
        }
        if let Some(u) = pending_user {
            turns.push(ImportedTurn { user: u, assistant: String::new() });
        }
        if !cwd.is_empty() && Path::new(&cwd).is_dir() {
            projects.push(cwd.clone());
        }
        if turns.is_empty() {
            continue;
        }
        let ws = if cwd.is_empty() { default_workspace() } else { cwd };
        let title = clean_title(&summary, &turns[0].user);
        sessions.push(DiscoveredSession {
            source: Source::ClaudeCode,
            source_key: path.to_string_lossy().to_string(),
            title,
            workspace: ws,
            updated_ms: file_mtime_ms(&path),
            turns,
        });
    }
    (sessions, projects)
}

fn parse_codex(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let root = home.join(".codex").join("sessions");
    let mut files = Vec::new();
    walk_files(&root, "jsonl", 5, &mut files);
    let mut sessions = Vec::new();
    let mut projects = Vec::new();

    for path in files.into_iter().take(200) {
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let mut cwd = String::new();
        let mut turns: Vec<ImportedTurn> = Vec::new();
        let mut pending_user: Option<String> = None;

        for line in raw.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let kind = v["type"].as_str().unwrap_or("");
            if kind == "session_meta"
                && let Some(c) = v["payload"]["cwd"].as_str().filter(|s| !s.trim().is_empty())
            {
                cwd = c.to_string();
            } else if kind == "response_item" {
                let role = v["payload"]["role"].as_str().unwrap_or("");
                let text = extract_text_from_content(&v["payload"]["content"]);
                if text.is_empty() {
                    continue;
                }
                if role == "user" {
                    let text = crate::threads::visible_prompt(&text).to_owned();
                    if text.is_empty() { continue; }
                    if let Some(prev) = pending_user.take() {
                        turns.push(ImportedTurn { user: prev, assistant: String::new() });
                    }
                    pending_user = Some(text);
                } else if role == "assistant" {
                    if let Some(u) = pending_user.take() {
                        turns.push(ImportedTurn { user: u, assistant: text });
                    } else if let Some(last) = turns.last_mut() {
                        if !last.assistant.is_empty() {
                            last.assistant.push_str("\n\n");
                        }
                        last.assistant.push_str(&text);
                    }
                }
            }
        }
        if let Some(u) = pending_user {
            turns.push(ImportedTurn { user: u, assistant: String::new() });
        }
        if !cwd.is_empty() && Path::new(&cwd).is_dir() {
            projects.push(cwd.clone());
        }
        if turns.is_empty() {
            continue;
        }
        let ws = if cwd.is_empty() { default_workspace() } else { cwd };
        let title = clean_title("", &turns[0].user);
        sessions.push(DiscoveredSession {
            source: Source::Codex,
            source_key: path.to_string_lossy().to_string(),
            title,
            workspace: ws,
            updated_ms: file_mtime_ms(&path),
            turns,
        });
    }
    (sessions, projects)
}

fn parse_opencode(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let candidates = [
        home.join(".local/share/opencode/storage/session"),
        home.join(".opencode/sessions"),
    ];
    let mut files = Vec::new();
    for root in candidates {
        walk_files(&root, "json", 4, &mut files);
    }
    let mut sessions = Vec::new();
    let mut projects = Vec::new();
    for path in files.into_iter().take(200) {
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else { continue };
        let cwd = v["directory"]
            .as_str()
            .or_else(|| v["cwd"].as_str())
            .or_else(|| v["path"]["cwd"].as_str())
            .unwrap_or("")
            .to_string();
        if !cwd.is_empty() && Path::new(&cwd).is_dir() {
            projects.push(cwd.clone());
        }
        let title = v["title"].as_str().unwrap_or("").to_string();
        let mut turns = Vec::new();
        if let Some(msgs) = v["messages"].as_array() {
            let mut pending: Option<String> = None;
            for m in msgs {
                let role = m["role"].as_str().unwrap_or("");
                let text = extract_text_from_content(&m["content"]);
                if text.is_empty() {
                    continue;
                }
                if role == "user" {
                    if let Some(u) = pending.take() {
                        turns.push(ImportedTurn { user: u, assistant: String::new() });
                    }
                    pending = Some(text);
                } else if role == "assistant"
                    && let Some(u) = pending.take()
                {
                    turns.push(ImportedTurn { user: u, assistant: text });
                }
            }
            if let Some(u) = pending {
                turns.push(ImportedTurn { user: u, assistant: String::new() });
            }
        }
        if turns.is_empty() && !title.is_empty() {
            turns.push(ImportedTurn {
                user: format!("Imported OpenCode session: {title}"),
                assistant: "Continue working from this imported project context.".into(),
            });
        }
        if turns.is_empty() {
            continue;
        }
        sessions.push(DiscoveredSession {
            source: Source::OpenCode,
            source_key: path.to_string_lossy().to_string(),
            title: clean_title(&title, &turns[0].user),
            workspace: if cwd.is_empty() { default_workspace() } else { cwd },
            updated_ms: file_mtime_ms(&path),
            turns,
        });
    }
    (sessions, projects)
}

fn parse_antigravity(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let roots = [
        home.join(".gemini/antigravity/brain"),
        home.join(".gemini/antigravity-cli/brain"),
    ];
    let mut sessions = Vec::new();
    let mut projects = Vec::new();
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for entry in rd.flatten().take(150) {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let transcript = dir.join(".system_generated/logs/transcript.jsonl");
            let mut turns: Vec<ImportedTurn> = Vec::new();
            let mut pending_user: Option<String> = None;
            let mut cwd = String::new();
            if let Ok(raw) = std::fs::read_to_string(&transcript) {
                for line in raw.lines() {
                    let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
                    let role = v["role"].as_str().or_else(|| v["type"].as_str()).unwrap_or("");
                    let text = v["content"]
                        .as_str()
                        .or_else(|| v["text"].as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string();
                    if cwd.is_empty()
                        && let Some(ws) = v["workspace"].as_str().or_else(|| v["cwd"].as_str())
                    {
                        cwd = ws.to_string();
                    }
                    if text.is_empty() {
                        continue;
                    }
                    if role == "user" {
                        if let Some(u) = pending_user.take() {
                            turns.push(ImportedTurn { user: u, assistant: String::new() });
                        }
                        pending_user = Some(text);
                    } else if role == "model" || role == "assistant" {
                        if let Some(u) = pending_user.take() {
                            turns.push(ImportedTurn { user: u, assistant: text });
                        }
                    }
                }
            }
            if let Some(u) = pending_user {
                turns.push(ImportedTurn { user: u, assistant: String::new() });
            }
            if turns.is_empty() {
                for name in ["task.md", "implementation_plan.md", "upgrade_plan.md"] {
                    let p = dir.join(name);
                    if let Ok(md) = std::fs::read_to_string(&p)
                        && !md.trim().is_empty()
                    {
                        let heading = md.lines().find(|l| l.starts_with('#')).unwrap_or("Antigravity session").trim_start_matches('#').trim();
                        turns.push(ImportedTurn {
                            user: format!("Continue Antigravity task: {heading}"),
                            assistant: md.chars().take(4000).collect(),
                        });
                        break;
                    }
                }
            }
            if !cwd.is_empty() && Path::new(&cwd).is_dir() {
                projects.push(cwd.clone());
            }
            if turns.is_empty() {
                continue;
            }
            sessions.push(DiscoveredSession {
                source: Source::Antigravity,
                source_key: dir.to_string_lossy().to_string(),
                title: clean_title("", &turns[0].user),
                workspace: if cwd.is_empty() { default_workspace() } else { cwd },
                updated_ms: file_mtime_ms(&dir),
                turns,
            });
        }
    }
    (sessions, projects)
}

fn parse_gemini_cli(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let root = home.join(".gemini/tmp");
    let mut files = Vec::new();
    walk_files(&root, "json", 4, &mut files);
    let mut sessions = Vec::new();
    for path in files.into_iter().filter(|p| p.to_string_lossy().contains("chats")).take(150) {
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else { continue };
        let Some(msgs) = v["messages"].as_array() else { continue };
        let mut turns = Vec::new();
        let mut pending: Option<String> = None;
        for m in msgs {
            let kind = m["type"].as_str().or_else(|| m["role"].as_str()).unwrap_or("");
            let text = extract_text_from_content(&m["content"]);
            if text.is_empty() {
                continue;
            }
            if kind == "user" {
                if let Some(u) = pending.take() {
                    turns.push(ImportedTurn { user: u, assistant: String::new() });
                }
                pending = Some(text);
            } else if kind == "gemini" || kind == "model" || kind == "assistant" {
                if let Some(u) = pending.take() {
                    turns.push(ImportedTurn { user: u, assistant: text });
                }
            }
        }
        if let Some(u) = pending {
            turns.push(ImportedTurn { user: u, assistant: String::new() });
        }
        if turns.is_empty() {
            continue;
        }
        sessions.push(DiscoveredSession {
            source: Source::GeminiCli,
            source_key: path.to_string_lossy().to_string(),
            title: clean_title("", &turns[0].user),
            workspace: default_workspace(),
            updated_ms: file_mtime_ms(&path),
            turns,
        });
    }
    (sessions, vec![])
}

fn parse_cursor(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let roots = [
        home.join(".config/Cursor/User/workspaceStorage"),
        home.join("Library/Application Support/Cursor/User/workspaceStorage"),
        home.join("AppData/Roaming/Cursor/User/workspaceStorage"),
    ];
    let mut projects = Vec::new();
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for entry in rd.flatten().take(200) {
            let ws_file = entry.path().join("workspace.json");
            let Ok(raw) = std::fs::read_to_string(&ws_file) else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&raw) else { continue };
            if let Some(folder) = v["folder"].as_str() {
                // Windows folders look like file:///c%3A/Users/me/app.
                let path = crate::markdown::local_file_path(folder).unwrap_or_else(|| folder.to_string());
                if Path::new(&path).is_dir() {
                    projects.push(path);
                }
            }
        }
    }
    (vec![], projects)
}

fn parse_aider(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let mut candidates = vec![home.join(".aider.chat.history.md")];
    for p in crate::threads::known() {
        candidates.push(PathBuf::from(p).join(".aider.chat.history.md"));
    }
    let mut sessions = Vec::new();
    let mut projects = Vec::new();
    for path in candidates {
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let mut turns = Vec::new();
        let mut cur_user = String::new();
        let mut cur_asst = String::new();
        for line in raw.lines() {
            if let Some(q) = line.strip_prefix("#### ") {
                if !cur_user.is_empty() {
                    turns.push(ImportedTurn { user: cur_user.trim().into(), assistant: cur_asst.trim().into() });
                }
                cur_user = q.to_string();
                cur_asst.clear();
            } else if !cur_user.is_empty() && !line.starts_with("# aider chat started") {
                cur_asst.push_str(line);
                cur_asst.push('\n');
            }
        }
        if !cur_user.is_empty() {
            turns.push(ImportedTurn { user: cur_user.trim().into(), assistant: cur_asst.trim().into() });
        }
        if turns.is_empty() {
            continue;
        }
        let ws = path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(default_workspace);
        if Path::new(&ws).is_dir() {
            projects.push(ws.clone());
        }
        sessions.push(DiscoveredSession {
            source: Source::Aider,
            source_key: path.to_string_lossy().to_string(),
            title: clean_title("", &turns[0].user),
            workspace: ws,
            updated_ms: file_mtime_ms(&path),
            turns,
        });
    }
    (sessions, projects)
}

fn parse_continue(home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    let root = home.join(".continue/sessions");
    let mut files = Vec::new();
    walk_files(&root, "json", 2, &mut files);
    let mut sessions = Vec::new();
    let mut projects = Vec::new();
    for path in files.into_iter().take(150) {
        let Ok(raw) = std::fs::read_to_string(&path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else { continue };
        let title = v["title"].as_str().unwrap_or("").to_string();
        let ws = v["workspaceDirectory"].as_str().unwrap_or("").to_string();
        if !ws.is_empty() && Path::new(&ws).is_dir() {
            projects.push(ws.clone());
        }
        let mut turns = Vec::new();
        let mut pending: Option<String> = None;
        if let Some(hist) = v["history"].as_array() {
            for item in hist {
                let role = item["message"]["role"].as_str().unwrap_or("");
                let text = extract_text_from_content(&item["message"]["content"]);
                if text.is_empty() {
                    continue;
                }
                if role == "user" {
                    if let Some(u) = pending.take() {
                        turns.push(ImportedTurn { user: u, assistant: String::new() });
                    }
                    pending = Some(text);
                } else if role == "assistant"
                    && let Some(u) = pending.take()
                {
                    turns.push(ImportedTurn { user: u, assistant: text });
                }
            }
        }
        if let Some(u) = pending {
            turns.push(ImportedTurn { user: u, assistant: String::new() });
        }
        if turns.is_empty() {
            continue;
        }
        sessions.push(DiscoveredSession {
            source: Source::Continue,
            source_key: path.to_string_lossy().to_string(),
            title: clean_title(&title, &turns[0].user),
            workspace: if ws.is_empty() { default_workspace() } else { ws },
            updated_ms: file_mtime_ms(&path),
            turns,
        });
    }
    (sessions, projects)
}

fn discover_for_source(source: Source, home: &Path) -> (Vec<DiscoveredSession>, Vec<String>) {
    match source {
        Source::ClaudeCode => parse_claude_code(home),
        Source::Codex => parse_codex(home),
        Source::OpenCode => parse_opencode(home),
        Source::Antigravity => parse_antigravity(home),
        Source::GeminiCli => parse_gemini_cli(home),
        Source::Cursor => parse_cursor(home),
        Source::Aider => parse_aider(home),
        Source::Continue => parse_continue(home),
    }
}

pub fn scan_all() -> Vec<SourceScan> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    Source::ALL
        .iter()
        .map(|&src| {
            let (sessions, projects) = discover_for_source(src, &home);
            let mut uniq: HashSet<String> = projects.into_iter().collect();
            for s in &sessions {
                if Path::new(&s.workspace).is_dir() {
                    uniq.insert(s.workspace.clone());
                }
            }
            SourceScan {
                source: Some(src),
                label: src.label().to_string(),
                id: src.id().to_string(),
                projects: uniq.len(),
                sessions: sessions.len(),
            }
        })
        .collect()
}

pub fn write_vouy_v2_session(sessions_root: &Path, session: &DiscoveredSession) -> Result<String, String> {
    let id = deterministic_session_id(session.source, &session.source_key);
    let dir = sessions_root.join(&id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("blobs")).map_err(|e| e.to_string())?;
    std::fs::OpenOptions::new().create(true).append(true).open(dir.join("lock")).map_err(|e| e.to_string())?;
    let log_path = dir.join("log.jsonl");

    let ts = session.updated_ms.max(1);
    let mut seq: u64 = 1;
    let mut out = String::new();

    let created = format!(
        "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"session_created\",\"id\":{},\"workspace\":{},\"role\":\"root\",\"host\":\"app\"",
        json!(id),
        json!(session.workspace)
    );
    out.push_str(&format_v2_event(&created));
    seq += 1;

    let prefs = json!({"model": "vouy-import-default", "effort": "auto", "fast_mode": false});
    let permissions = json!({"schema_version": 2, "next_generation": 1, "rules": []});
    for (key, value) in [("prefs", prefs), ("permissions", permissions), ("language", json!("und"))] {
        let event = json!({"v": 1, "seq": seq, "ts": ts, "kind": "set", "key": key, "value": value}).to_string();
        out.push_str(&format_v2_event(&event[..event.len() - 1]));
        seq += 1;
    }

    for (idx, turn) in session.turns.iter().enumerate() {
        let turn_num = idx + 1;
        out.push_str(&format_v2_event(&format!(
            "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"turn_started\",\"turn\":{turn_num}"
        )));
        seq += 1;

        let user_data = json!({"text": turn.user, "images": [], "work_id": null});
        out.push_str(&format_v2_event(&format!(
            "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"item\",\"turn\":{turn_num},\"type\":\"user\",\"data\":{user_data}"
        )));
        seq += 1;

        if !turn.assistant.trim().is_empty() {
            let asst_data = json!({"text": turn.assistant, "standalone_response": false});
            out.push_str(&format_v2_event(&format!(
                "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"item\",\"turn\":{turn_num},\"type\":\"assistant\",\"data\":{asst_data}"
            )));
            seq += 1;
        }

        let end_data = json!({"files": []});
        out.push_str(&format_v2_event(&format!(
            "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"item\",\"turn\":{turn_num},\"type\":\"turn_end\",\"data\":{end_data}"
        )));
        seq += 1;

        out.push_str(&format_v2_event(&format!(
            "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"turn_committed\",\"turn\":{turn_num}"
        )));
        seq += 1;
    }

    out.push_str(&format_v2_event(&format!(
        "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"set\",\"key\":\"title\",\"value\":{}",
        json!(session.title)
    )));
    seq += 1;

    out.push_str(&format_v2_event(&format!(
        "{{\"v\":1,\"seq\":{seq},\"ts\":{ts},\"kind\":\"closed\""
    )));

    let pending = dir.join("import.pending");
    std::fs::write(&pending, out).map_err(|e| e.to_string())?;
    std::fs::rename(pending, log_path).map_err(|e| e.to_string())?;
    Ok(id)
}

pub fn import_source(source: Source) -> Result<ImportReport, String> {
    let home = dirs::home_dir().ok_or("Could not resolve home directory")?;
    let sessions_root = home.join(".vouy/sessions/v2");
    std::fs::create_dir_all(&sessions_root).map_err(|e| e.to_string())?;

    let (sessions, projects) = discover_for_source(source, &home);
    let mut report = ImportReport::default();
    let mut seen_projects: HashSet<String> = crate::threads::known().into_iter().collect();

    for p in projects {
        if Path::new(&p).is_dir() && seen_projects.insert(p.clone()) {
            crate::threads::remember(&p);
            report.imported_projects += 1;
        }
    }

    for s in sessions {
        let target_id = deterministic_session_id(s.source, &s.source_key);
        let existing = sessions_root.join(&target_id).join("log.jsonl");
        if existing.is_file() {
            use std::io::BufRead;
            let file = std::fs::File::open(&existing).map_err(|e| e.to_string())?;
            let first = std::io::BufReader::new(file).lines().next().transpose().map_err(|e| e.to_string())?;
            let header = first.and_then(|line| serde_json::from_str::<Value>(&line).ok()).unwrap_or_default();
            if header["host"] != "import" || header["id"] != target_id {
                report.skipped_existing += 1;
                continue;
            }
            let backup = existing.with_extension("pre-repair");
            if !backup.exists() { std::fs::copy(&existing, backup).map_err(|e| e.to_string())?; }
        }
        if Path::new(&s.workspace).is_dir() && seen_projects.insert(s.workspace.clone()) {
            crate::threads::remember(&s.workspace);
            report.imported_projects += 1;
        }
        let id = write_vouy_v2_session(&sessions_root, &s)?;
        crate::threads::persist_title(&id, &s.workspace, &s.title, s.updated_ms, s.turns.len())?;
        report.imported_sessions += 1;
    }

    Ok(report)
}

pub fn import_all() -> Result<ImportReport, String> {
    let mut total = ImportReport::default();
    for &src in &Source::ALL {
        let r = import_source(src)?;
        total.imported_sessions += r.imported_sessions;
        total.skipped_existing += r.skipped_existing;
        total.imported_projects += r.imported_projects;
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_iscsi_vector_used_by_zig_session_manager() {
        assert_eq!(crc32c(b"123456789"), 0xe3069283);
    }

    #[test]
    fn writes_valid_crc_verified_vouy_v2_session_log() {
        let root = std::env::temp_dir().join(format!("vouy-import-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let session = DiscoveredSession {
            source: Source::ClaudeCode,
            source_key: "/tmp/demo/chat.jsonl".into(),
            title: "Refactor auth flow".into(),
            workspace: "/tmp/demo".into(),
            updated_ms: 1_700_000_000_000,
            turns: vec![ImportedTurn {
                user: "Fix token refresh".into(),
                assistant: "Updated OAuth refresh handler cleanly.".into(),
            }],
        };

        let id = write_vouy_v2_session(&root, &session).unwrap();
        assert!(id.starts_with("imp-claude-"));
        let log = std::fs::read_to_string(root.join(&id).join("log.jsonl")).unwrap();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 11);
        for line in lines {
            let (payload, crc_part) = line.rsplit_once(",\"crc\":\"").unwrap();
            let stored = u32::from_str_radix(&crc_part[..8], 16).unwrap();
            assert_eq!(crc32c(payload.as_bytes()), stored);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parses_all_source_aliases() {
        assert_eq!(Source::parse("claude-code"), Some(Source::ClaudeCode));
        assert_eq!(Source::parse("codex"), Some(Source::Codex));
        assert_eq!(Source::parse("opencode"), Some(Source::OpenCode));
        assert_eq!(Source::parse("antigravity"), Some(Source::Antigravity));
        assert_eq!(Source::parse("cursor"), Some(Source::Cursor));
    }
}
