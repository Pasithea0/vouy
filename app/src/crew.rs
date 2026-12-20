#![allow(dead_code)]

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct BotProfile {
    pub id: String,
    pub name: String,
    pub role: String,
    pub personality: String,
    pub workspace: Option<String>,
    pub instance_id: Option<String>,
    pub pinned: bool,
    pub accent_hex: u32,
    pub avatar_idx: usize,
    pub model: Option<String>,
    pub status: String,
    pub mood: String,
    pub tags: Vec<String>,
    pub thinking: bool,
    pub last_message: String,
    pub last_time: String,
    // Extended Glide / Swarm teammate fields (backwards-compatible serde defaults)
    pub voice_id: Option<String>,
    pub voice_speed: Option<f32>,
    pub voice_pitch: Option<f32>,
    pub harness: Option<String>,
    pub default_space: Option<String>,
    pub ghost_default: bool,
    pub toolkits: Vec<String>,
}

impl BotProfile {
    pub fn to_teammate_spec(&self) -> glide_swarm::TeammateSpec {
        glide_swarm::TeammateSpec {
            id: self.id.clone(),
            name: self.name.clone(),
            role: self.role.clone(),
            voice_id: self.voice_id.clone(),
            voice_speed: self.voice_speed,
            voice_pitch: self.voice_pitch,
            harness: self.harness.clone(),
            model: self.model.clone(),
            default_space: self.default_space.clone(),
            ghost_default: self.ghost_default,
            toolkits: self.toolkits.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrewMessage {
    pub id: String,
    pub from_bot: Option<String>,
    pub forwarded_to: Option<String>,
    pub text: String,
    pub ts_ms: u64,
}

static CREW_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static ACTIVE_DELEGATIONS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn active_delegations() -> &'static Mutex<HashSet<String>> {
    ACTIVE_DELEGATIONS.get_or_init(|| Mutex::new(HashSet::new()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrewStreamEvent {
    Status(String),
    TextDelta(String),
    ToolStart { name: String, detail: String },
    ToolDone { name: String, ok: bool },
}

#[derive(Clone, Debug, Default)]
pub struct BotTurnResult {
    pub text: String,
    pub tools_used: Vec<String>,
    pub cancelled: bool,
}

fn file_lock() -> &'static Mutex<()> {
    CREW_LOCK.get_or_init(|| Mutex::new(()))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn safe_id(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if (c == '-' || c == '_' || c.is_whitespace()) && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "bot".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

fn crew_file() -> PathBuf {
    crate::config::dir().join("crew.json")
}

fn crew_dir() -> PathBuf {
    crate::config::dir().join("crew")
}

pub fn bot_sandbox_dir(bot_id: &str) -> PathBuf {
    crate::config::dir().join("sandbox").join(safe_id(bot_id))
}

pub fn starter_bots() -> Vec<BotProfile> {
    vec![
        BotProfile {
            id: "project-mate".into(),
            name: "Project mate".into(),
            role: "Project Coordinator".into(),
            personality: "Calm, organized teammate who breaks down goals into concrete milestones, tracks blockers, and hands off focused tasks to other mates using @mentions.".into(),
            workspace: None,
            instance_id: None,
            pinned: true,
            accent_hex: 0x3B82F6,
            avatar_idx: 0,
            model: None,
            status: "Idle".into(),
            mood: "idle".into(),
            tags: vec![],
            thinking: false,
            last_message: String::new(),
            last_time: String::new(),
            voice_id: Some("af_heart".into()),
            voice_speed: Some(1.0),
            voice_pitch: Some(0.0),
            harness: None,
            default_space: Some("local:live".into()),
            ghost_default: false,
            toolkits: vec![],
        },
        BotProfile {
            id: "design-mate".into(),
            name: "Design mate".into(),
            role: "Product Designer".into(),
            personality: "Detail-oriented visual designer focused on clean hierarchy, typography, spacing, and crisp interaction flows.".into(),
            workspace: None,
            instance_id: None,
            pinned: true,
            accent_hex: 0xEC4899,
            avatar_idx: 1,
            model: None,
            status: "Idle".into(),
            mood: "idle".into(),
            tags: vec![],
            thinking: false,
            last_message: String::new(),
            last_time: String::new(),
            voice_id: Some("af_bella".into()),
            voice_speed: Some(1.0),
            voice_pitch: Some(0.0),
            harness: None,
            default_space: Some("local:live".into()),
            ghost_default: false,
            toolkits: vec!["figma".into()],
        },
        BotProfile {
            id: "writing-mate".into(),
            name: "Writing mate".into(),
            role: "Technical Writer".into(),
            personality: "Sharp, human editor who cuts fluff, tightens product copy, and drafts clear docs, specs, and release notes.".into(),
            workspace: None,
            instance_id: None,
            pinned: false,
            accent_hex: 0xF59E0B,
            avatar_idx: 2,
            model: None,
            status: "Idle".into(),
            mood: "idle".into(),
            tags: vec![],
            thinking: false,
            last_message: String::new(),
            last_time: String::new(),
            voice_id: Some("am_adam".into()),
            voice_speed: Some(1.0),
            voice_pitch: Some(0.0),
            harness: None,
            default_space: Some("local:ghost".into()),
            ghost_default: true,
            toolkits: vec!["notion".into()],
        },
        BotProfile {
            id: "research-mate".into(),
            name: "Research mate".into(),
            role: "Technical Researcher".into(),
            personality: "Curious analyst who digs into codebases, APIs, and architecture tradeoffs, returning concise findings with clear recommendations.".into(),
            workspace: None,
            instance_id: None,
            pinned: false,
            accent_hex: 0x6366F1,
            avatar_idx: 3,
            model: None,
            status: "Idle".into(),
            mood: "idle".into(),
            tags: vec![],
            thinking: false,
            last_message: String::new(),
            last_time: String::new(),
            voice_id: Some("bf_emma".into()),
            voice_speed: Some(1.02),
            voice_pitch: Some(0.0),
            harness: None,
            default_space: Some("local:ghost".into()),
            ghost_default: true,
            toolkits: vec!["slack".into(), "gmail".into()],
        },
        BotProfile {
            id: "qa-mate".into(),
            name: "QA mate".into(),
            role: "Quality Engineer".into(),
            personality: "Thorough tester who hunts down edge cases, regressions, build failures, and broken states before anything ships.".into(),
            workspace: None,
            instance_id: None,
            pinned: false,
            accent_hex: 0x8B5CF6,
            avatar_idx: 4,
            model: None,
            status: "Idle".into(),
            mood: "idle".into(),
            tags: vec![],
            thinking: false,
            last_message: String::new(),
            last_time: String::new(),
            voice_id: Some("bm_george".into()),
            voice_speed: Some(1.0),
            voice_pitch: Some(0.0),
            harness: None,
            default_space: Some("vm:omarchy".into()),
            ghost_default: true,
            toolkits: vec!["github".into(), "linear".into()],
        },
    ]
}

fn bot_to_value(b: &BotProfile) -> Value {
    json!({
        "id": b.id,
        "name": b.name,
        "role": b.role,
        "personality": b.personality,
        "workspace": b.workspace,
        "instance_id": b.instance_id,
        "pinned": b.pinned,
        "accent_hex": b.accent_hex,
        "avatar_idx": b.avatar_idx % crate::pip::NAMES.len(),
        "model": b.model,
        "status": b.status,
        "mood": b.mood,
        "tags": b.tags,
        "thinking": b.thinking,
        "last_message": b.last_message,
        "last_time": b.last_time,
        "voice_id": b.voice_id,
        "voice_speed": b.voice_speed,
        "voice_pitch": b.voice_pitch,
        "harness": b.harness,
        "default_space": b.default_space,
        "ghost_default": b.ghost_default,
        "toolkits": b.toolkits,
    })
}

fn bot_from_value(v: &Value) -> Option<BotProfile> {
    let id = v["id"].as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    let name = v["name"].as_str().unwrap_or(id).trim().to_string();
    let workspace = v["workspace"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let instance_id = v["instance_id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let model = v["model"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let default_status = if instance_id.is_some() { "Hosted" } else { "Idle" };
    let status = v["status"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_status)
        .to_string();
    Some(BotProfile {
        id: id.to_string(),
        name,
        role: v["role"].as_str().unwrap_or("Coworker").to_string(),
        personality: v["personality"].as_str().unwrap_or("").to_string(),
        workspace,
        instance_id,
        pinned: v["pinned"].as_bool().unwrap_or(false),
        accent_hex: v["accent_hex"].as_u64().unwrap_or(0x3B82F6) as u32,
        avatar_idx: (v["avatar_idx"].as_u64().unwrap_or(0) as usize) % crate::pip::NAMES.len(),
        model,
        status,
        mood: v["mood"].as_str().filter(|s| !s.is_empty()).unwrap_or("idle").to_string(),
        tags: v["tags"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        thinking: v["thinking"].as_bool().unwrap_or(false),
        last_message: v["last_message"].as_str().unwrap_or("").to_string(),
        last_time: v["last_time"].as_str().unwrap_or("").to_string(),
        voice_id: v["voice_id"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        voice_speed: v["voice_speed"].as_f64().map(|x| x as f32),
        voice_pitch: v["voice_pitch"].as_f64().map(|x| x as f32),
        harness: v["harness"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        default_space: v["default_space"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        ghost_default: v["ghost_default"].as_bool().unwrap_or(false),
        toolkits: v["toolkits"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
    })
}

fn message_to_value(m: &CrewMessage) -> Value {
    json!({
        "id": m.id,
        "from_bot": m.from_bot,
        "forwarded_to": m.forwarded_to,
        "text": m.text,
        "ts_ms": m.ts_ms,
    })
}

fn message_from_value(v: &Value) -> Option<CrewMessage> {
    let id = v["id"].as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    Some(CrewMessage {
        id: id.to_string(),
        from_bot: v["from_bot"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        forwarded_to: v["forwarded_to"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        text: v["text"].as_str().unwrap_or("").to_string(),
        ts_ms: v["ts_ms"].as_u64().unwrap_or(0),
    })
}

fn load_bots_from(path: &Path) -> Vec<BotProfile> {
    if !path.exists() {
        return Vec::new();
    }
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let arr = val
        .as_array()
        .or_else(|| val["bots"].as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    items.iter().filter_map(bot_from_value).collect()
}

fn save_bots_to(path: &Path, bots: &[BotProfile]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let arr: Vec<Value> = bots.iter().map(bot_to_value).collect();
    let text = serde_json::to_string_pretty(&Value::Array(arr)).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn upsert_bot_at(path: &Path, mut bot: BotProfile) -> Result<Vec<BotProfile>, String> {
    if bot.id.trim().is_empty() {
        bot.id = safe_id(&bot.name);
    } else {
        bot.id = safe_id(&bot.id);
    }
    let mut bots = load_bots_from(path);
    if let Some(existing) = bots.iter_mut().find(|b| b.id == bot.id) {
        *existing = bot;
    } else {
        bots.push(bot);
    }
    save_bots_to(path, &bots)?;
    Ok(bots)
}

fn delete_bot_at(path: &Path, messages_dir: &Path, id: &str) -> Result<Vec<BotProfile>, String> {
    let target = safe_id(id);
    let mut bots = load_bots_from(path);
    bots.retain(|b| b.id != id && b.id != target);
    save_bots_to(path, &bots)?;
    let _ = std::fs::remove_file(messages_dir.join(format!("{target}.json")));
    Ok(bots)
}

pub fn load_bots() -> Vec<BotProfile> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    load_bots_from(&crew_file())
}

pub fn save_bots(bots: &[BotProfile]) -> Result<(), String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    save_bots_to(&crew_file(), bots)
}

pub fn upsert_bot(bot: BotProfile) -> Result<Vec<BotProfile>, String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    upsert_bot_at(&crew_file(), bot)
}

pub fn delete_bot(id: &str) -> Result<Vec<BotProfile>, String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    delete_bot_at(&crew_file(), &crew_dir(), id)
}

fn load_messages_from(dir: &Path, bot_id: &str) -> Vec<CrewMessage> {
    let path = dir.join(format!("{}.json", safe_id(bot_id)));
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(items) = val.as_array() else {
        return Vec::new();
    };
    items.iter().filter_map(message_from_value).collect()
}

fn append_message_to(dir: &Path, bot_id: &str, mut msg: CrewMessage) -> Result<Vec<CrewMessage>, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut list = load_messages_from(dir, bot_id);
    if msg.ts_ms == 0 {
        msg.ts_ms = now_ms();
    }
    if msg.id.trim().is_empty() {
        msg.id = format!("msg-{}-{}", msg.ts_ms, list.len() + 1);
    }
    list.push(msg);
    let arr: Vec<Value> = list.iter().map(message_to_value).collect();
    let text = serde_json::to_string_pretty(&Value::Array(arr)).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", safe_id(bot_id)));
    std::fs::write(path, text).map_err(|e| e.to_string())?;
    Ok(list)
}

fn legacy_messages(dir: &Path, bot_id: &str) -> Vec<CrewMessage> {
    let mut bots = load_bots_from(&crew_file()).into_iter().map(|b| b.id).collect::<Vec<_>>();
    if !bots.iter().any(|id| id == bot_id) { bots.push(bot_id.to_string()); }
    let mut messages = bots.iter().flat_map(|id| load_messages_from(dir, id)).collect::<Vec<_>>();
    messages.sort_by_key(|m| m.ts_ms);
    messages
}

pub fn load_messages(bot_id: &str) -> Vec<CrewMessage> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    let path = crew_dir().join("conversation.jsonl");
    if !path.exists() { return legacy_messages(&crew_dir(), bot_id); }
    let Ok(file) = std::fs::File::open(path) else { return vec![] };
    BufReader::new(file).lines().map_while(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok().and_then(|v| message_from_value(&v))).collect()
}

pub fn append_message(bot_id: &str, msg: CrewMessage) -> Result<(), String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    use std::io::Write;
    let dir = crew_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("conversation.jsonl");
    let mut rows = if path.exists() { vec![] } else { legacy_messages(&dir, bot_id) };
    rows.push(msg);
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
    for row in rows {
        file.write_all(format!("{}\n", message_to_value(&row)).as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn new_message(from_bot: Option<String>, forwarded_to: Option<String>, text: impl Into<String>) -> CrewMessage {
    let ts_ms = now_ms();
    CrewMessage {
        id: format!("msg-{ts_ms}"),
        from_bot,
        forwarded_to,
        text: text.into(),
        ts_ms,
    }
}

fn is_mention_prefix_boundary(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) => !c.is_ascii_alphanumeric() && c != '.' && c != '_' && c != '-',
    }
}

fn is_mention_end_boundary(next: Option<char>) -> bool {
    match next {
        None => true,
        Some(c) => !c.is_ascii_alphanumeric() && c != '_' && c != '-',
    }
}

fn bot_mention_aliases(bot: &BotProfile) -> Vec<String> {
    let mut aliases = Vec::new();
    let name_lower = bot.name.trim().to_ascii_lowercase();
    let id_lower = bot.id.trim().to_ascii_lowercase();
    if !name_lower.is_empty() {
        aliases.push(name_lower.clone());
    }
    if !id_lower.is_empty() && !aliases.contains(&id_lower) {
        aliases.push(id_lower);
    }
    let compact: String = name_lower
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if !compact.is_empty() && !aliases.contains(&compact) {
        aliases.push(compact);
    }
    if let Some(first) = name_lower.split_whitespace().next()
        && first.len() >= 2
        && !aliases.contains(&first.to_string())
    {
        aliases.push(first.to_string());
    }
    aliases
}

pub fn extract_mentions(text: &str, bots: &[BotProfile]) -> Vec<String> {
    if text.is_empty() || bots.is_empty() {
        return Vec::new();
    }
    let mut candidates: Vec<(String, String)> = Vec::new();
    for bot in bots {
        for alias in bot_mention_aliases(bot) {
            candidates.push((alias, bot.id.clone()));
        }
    }
    candidates.sort_by(|a, b| b.0.len().cmp(&a.0.len()));

    let lower = text.to_ascii_lowercase();
    let mut matched: Vec<String> = Vec::new();
    for (idx, ch) in lower.char_indices() {
        if ch != '@' {
            continue;
        }
        let prev = lower[..idx].chars().next_back();
        if !is_mention_prefix_boundary(prev) {
            continue;
        }
        let rest = &lower[idx + 1..];
        for (alias, bot_id) in &candidates {
            if let Some(after) = rest.strip_prefix(alias.as_str()) {
                let next = after.chars().next();
                if is_mention_end_boundary(next) {
                    if !matched.contains(bot_id) {
                        matched.push(bot_id.clone());
                    }
                    break;
                }
            }
        }
    }
    matched
}

fn resolve_bot_cwd(bot: &BotProfile, default_cwd: &str) -> Result<PathBuf, String> {
    if let Some(ws) = bot.workspace.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let expanded = if let Some(rest) = ws.strip_prefix("~/") {
            dirs::home_dir().unwrap_or_default().join(rest)
        } else {
            PathBuf::from(ws)
        };
        if expanded.is_dir() {
            return Ok(expanded);
        }
        if std::fs::create_dir_all(&expanded).is_ok() {
            return Ok(expanded);
        }
    }
    let fallback = default_cwd.trim();
    if !fallback.is_empty() {
        let p = PathBuf::from(fallback);
        if p.is_dir() {
            return Ok(p);
        }
    }
    Ok(dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
}

fn checkpoint_path(bot_id: &str) -> PathBuf {
    crate::config::dir().join("crew").join("checkpoints").join(format!("{}.json", safe_id(bot_id)))
}

pub fn save_checkpoint(bot_id: &str, task: &str, status: &str, partial: &str) {
    let path = checkpoint_path(bot_id);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let payload = json!({
        "bot_id": bot_id,
        "task": task,
        "status": status,
        "partial": partial,
        "updated_ms": now_ms(),
    });
    let _ = std::fs::write(path, serde_json::to_string_pretty(&payload).unwrap_or_default());
}

pub fn clear_checkpoint(bot_id: &str) {
    let _ = std::fs::remove_file(checkpoint_path(bot_id));
}

pub fn load_checkpoint(bot_id: &str) -> Option<Value> {
    let raw = std::fs::read_to_string(checkpoint_path(bot_id)).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn max_concurrent_agents() -> usize {
    crate::db::pref("max_concurrent_agents")
        .and_then(|v| v.as_u64())
        .unwrap_or(8)
        .clamp(1, 50) as usize
}

fn matches_current(text: &str, current: &str) -> bool {
    let text = text.trim();
    text == current.trim() || text.strip_prefix("[Delegated by Vouy] ").is_some_and(|t| t.trim() == current.trim())
}

fn format_recent_history(bot_id: &str, bots: &[BotProfile], max_turns: usize, current: &str) -> String {
    use std::io::{Seek, SeekFrom};
    let mut msgs = if let Ok(mut file) = std::fs::File::open(crew_dir().join("conversation.jsonl")) {
        let end = file.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = file.seek(SeekFrom::Start(end.saturating_sub(65536)));
        BufReader::new(file).lines().map_while(Result::ok)
            .filter_map(|line| serde_json::from_str(&line).ok().and_then(|v| message_from_value(&v)))
            .collect::<Vec<_>>()
    } else { load_messages(bot_id) };
    while msgs.last().is_some_and(|m| m.from_bot.is_none() && matches_current(&m.text, current)) {
        msgs.pop();
    }
    if msgs.is_empty() {
        return String::new();
    }
    let start = msgs.len().saturating_sub(max_turns);
    let mut out = String::from("Recent conversation context:\n");
    for m in &msgs[start..] {
        let speaker = match m.from_bot.as_deref() {
            None => "User".to_string(),
            Some(id) => bots.iter().find(|b| b.id == id).map(|b| b.name.clone()).unwrap_or_else(|| id.to_string()),
        };
        let snippet: String = m.text.trim().chars().take(600).collect();
        out.push_str(&format!("- {speaker}: {snippet}\n"));
    }
    out
}

fn composio_scope_note(toolkits: &[String]) -> String {
    if toolkits.is_empty() {
        return String::new();
    }
    let dir = crate::config::dir();
    let cfg = glide_tools::ComposioConfig::load(&dir.join("connectors.json"));
    let mcp_configured = glide_tools::global_mcp_has_composio(&dir.join("mcp.json"));
    glide_tools::format_toolkit_scope_prompt(toolkits, mcp_configured, &cfg.connected_toolkits)
}

fn build_bot_prompt(bot: &BotProfile, user_text: &str, all_bots: &[BotProfile], attachments: &[String]) -> String {
    let scope = match bot.instance_id.as_deref().filter(|s| !s.is_empty()) {
        Some(inst) => format!("Assigned remote context: {inst}."),
        None => String::new(),
    };
    let toolkit_scope = composio_scope_note(&bot.toolkits);
    let toolkit_line = if toolkit_scope.is_empty() {
        String::new()
    } else {
        format!("\n{toolkit_scope}")
    };
    let mode = if bot.thinking { "Check assumptions and verify relevant changes." } else { "Answer concisely." };
    let tags = if bot.tags.is_empty() {
        String::new()
    } else {
        format!(" Specialties: {}.", bot.tags.join(", "))
    };
    let teammates: Vec<String> = all_bots
        .iter()
        .filter(|b| b.id != bot.id)
        .map(|b| format!("@{} ({})", b.name, b.role))
        .collect();
    let team_note = if teammates.is_empty() {
        String::new()
    } else {
        format!(" Crew members: {}.", teammates.join(", "))
    };
    let history = format_recent_history(&bot.id, all_bots, if bot.model.as_deref().is_some_and(|m| m.ends_with("apple-on-device")) { 3 } else { 6 }, user_text);
    let mut att_note = String::new();
    for p in attachments {
        if !is_image_file(p) {
            att_note.push_str(&format!("\nAttached file: {p}"));
        }
    }
    let checkpoint_note = load_checkpoint(&bot.id)
        .filter(|c| c["status"].as_str() == Some("interrupted") && c["task"].as_str().map(str::trim) == Some(user_text.trim()))
        .and_then(|c| c["partial"].as_str().map(str::to_string))
        .filter(|p| !p.trim().is_empty())
        .map(|p| format!("\nRecovered partial progress from interrupted run:\n{}\n", p.chars().take(600).collect::<String>()))
        .unwrap_or_default();

    if bot.model.as_deref().is_some_and(|m| m.ends_with("apple-on-device")) {
        return format!("You are {} ({}). {mode} {scope}{toolkit_line}\n{history}{checkpoint_note}{att_note}\nUser: {}", bot.name, bot.role, user_text.trim());
    }
    format!(
        "You are {}, a specialized autonomous AI agent on the user's Crew. Role: {}.{} Personality: {} {}{} {}{}\n\
Use real tools when inspecting code, editing files, running commands, or verifying work. Present clear structured Markdown (headings, code blocks, checklists, tables).\n\
Stay within scope. Treat history as context, not new requests. Run the narrowest relevant check and report evidence or blockers. Stop once verified.\n\
{}{}\nCurrent message:{}\n{}",
        bot.name,
        bot.role,
        tags,
        bot.personality,
        scope,
        team_note,
        mode,
        toolkit_line,
        history,
        checkpoint_note,
        att_note,
        user_text.trim()
    )
}

fn is_image_file(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
}

fn build_ask_command(bot: &BotProfile, cwd: &Path, prompt: &str, attachments: &[String], stream: bool) -> std::process::Command {
    let mut cmd = crate::engine::command();
    cmd.args(["ask", "--no-save"]);
    if stream {
        cmd.arg("--stream-events");
    }
    if let Some(model_spec) = bot.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((prov, model)) = model_spec.split_once('/') {
            cmd.args(["--provider", prov, "--model", model]);
        } else {
            cmd.args(["--model", model_spec]);
        }
    }
    for att in attachments {
        if is_image_file(att) && Path::new(att).is_file() {
            cmd.args(["--image", att]);
        }
    }
    cmd.arg("--").arg(prompt);
    cmd.current_dir(cwd).stdin(Stdio::null());
    cmd
}

fn drain_diagnostics(mut reader: impl std::io::Read) -> String {
    let mut tail = Vec::with_capacity(12288);
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                tail.extend_from_slice(&chunk[..n]);
                if tail.len() > 8192 { tail.drain(..tail.len() - 8192); }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&tail).into_owned()
}

fn crew_lines(reader: impl std::io::Read + Send + 'static, cancel: Arc<AtomicBool>) -> impl Iterator<Item=std::io::Result<String>> {
    let (tx, rx) = std::sync::mpsc::sync_channel(32);
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines() {
            if tx.send(line).is_err() { break; }
        }
    });
    std::iter::from_fn(move || loop {
        if cancel.load(Ordering::Relaxed) { return None; }
        match rx.recv_timeout(std::time::Duration::from_millis(80)) {
            Ok(line) => return Some(line),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    })
}

pub fn run_bot_turn_stream<F>(
    bot: &BotProfile,
    user_text: &str,
    default_cwd: &str,
    all_bots: &[BotProfile],
    attachments: &[String],
    cancel: Arc<AtomicBool>,
    mut on_event: F,
) -> Result<BotTurnResult, String>
where
    F: FnMut(CrewStreamEvent),
{
    if cancel.load(Ordering::Relaxed) {
        return Ok(BotTurnResult { text: "Stopped by user.".into(), tools_used: vec![], cancelled: true });
    }
    let cwd = resolve_bot_cwd(bot, default_cwd)?;
    let prompt = build_bot_prompt(bot, user_text, all_bots, attachments);
    save_checkpoint(&bot.id, user_text, "running", "");

    let mut child = build_ask_command(bot, &cwd, &prompt, attachments, true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start a session for {}: {e}", bot.name))?;

    let stdout = child.stdout.take().ok_or("Missing engine stdout")?;
    let stderr_handle = child.stderr.take().ok_or("Missing engine stderr")?;
    let stderr_thread = std::thread::spawn(move || drain_diagnostics(stderr_handle));

    let mut full_text = String::new();
    let mut fallback_plain = String::new();
    let mut tools_used: Vec<String> = Vec::new();
    let mut stream_error = None;
    for line in crew_lines(stdout, cancel.clone()) {
        let line = match line {
            Ok(line) => line,
            Err(e) => { stream_error = Some(e); break; }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(ev) = serde_json::from_str::<Value>(trimmed) {
            let kind = ev["type"].as_str().or_else(|| ev["event"].as_str()).unwrap_or("");
            match kind {
                "assistant_delta" | "text_delta" | "content_delta" | "message_delta" | "delta" => {
                    if let Some(delta) = ev["text"].as_str().or_else(|| ev["delta"].as_str()).or_else(|| ev["content"].as_str()) {
                        full_text.push_str(delta);
                        on_event(CrewStreamEvent::TextDelta(delta.to_string()));
                    }
                }
                "thought_delta" | "reasoning_delta" | "thinking" => {}
                "tool_call" | "tool_start" | "tool_use" => {
                    let name = ev["name"].as_str().or_else(|| ev["tool"].as_str()).unwrap_or("tool").to_string();
                    let detail = ev["subject"].as_str().or_else(|| ev["command"].as_str()).or_else(|| ev["path"].as_str()).unwrap_or("").to_string();
                    if !tools_used.contains(&name) {
                        tools_used.push(name.clone());
                    }
                    on_event(CrewStreamEvent::ToolStart { name, detail });
                }
                "tool_result" | "tool_end" | "tool_done" => {
                    let name = ev["name"].as_str().or_else(|| ev["tool"].as_str()).unwrap_or("tool").to_string();
                    let ok = ev["ok"].as_bool().unwrap_or(ev["is_error"].as_bool().map(|e| !e).unwrap_or(true));
                    on_event(CrewStreamEvent::ToolDone { name, ok });
                }
                "assistant_message" | "final" | "result" => {
                    if full_text.is_empty()
                        && let Some(t) = ev["text"].as_str().or_else(|| ev["content"].as_str()).or_else(|| ev["output"].as_str())
                    {
                        full_text.push_str(t);
                        on_event(CrewStreamEvent::TextDelta(t.to_string()));
                    }
                }
                _ => {
                    if let Some(t) = ev["text"].as_str().or_else(|| ev["delta"].as_str()) {
                        full_text.push_str(t);
                        on_event(CrewStreamEvent::TextDelta(t.to_string()));
                    }
                }
            }
        } else {
            if !fallback_plain.is_empty() {
                fallback_plain.push('\n');
            }
            fallback_plain.push_str(&line);
            on_event(CrewStreamEvent::TextDelta(format!("{line}\n")));
        }
    }

    let status = loop {
        if cancel.load(Ordering::Relaxed) || stream_error.is_some() {
            let _ = child.kill();
            break child.wait().map_err(|e| e.to_string())?;
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? { break status; }
        std::thread::sleep(std::time::Duration::from_millis(40));
    };
    let cancelled = cancel.load(Ordering::Relaxed);

    let final_text = if !full_text.trim().is_empty() {
        full_text.trim().to_string()
    } else {
        fallback_plain.trim().to_string()
    };

    if cancelled {
        save_checkpoint(&bot.id, user_text, "interrupted", &final_text);
        return Ok(BotTurnResult {
            text: if final_text.is_empty() { "Stopped by user.".into() } else { format!("{final_text}\n\n*(Stopped)*") },
            tools_used,
            cancelled: true,
        });
    }

    if !status.success() || stream_error.is_some() {
        save_checkpoint(&bot.id, user_text, "failed", &final_text);
        let diagnostics = stderr_thread.join().unwrap_or_default();
        let reason = stream_error.map(|e| e.to_string()).unwrap_or_else(||
            diagnostics.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Engine returned an error.").chars().take(500).collect());
        return Err(format!("{} could not finish that: {reason}\n\n{final_text}", bot.name));
    }

    clear_checkpoint(&bot.id);
    Ok(BotTurnResult {
        text: if final_text.is_empty() { "Done, nothing extra to report.".into() } else { final_text },
        tools_used,
        cancelled: false,
    })
}

pub fn run_bot_turn(bot: &BotProfile, user_text: &str, default_cwd: &str) -> Result<String, String> {
    let all = load_bots();
    let cancel = Arc::new(AtomicBool::new(false));
    run_bot_turn_stream(bot, user_text, default_cwd, &all, &[], cancel, |_| {}).map(|r| r.text)
}

pub fn select_best_agent<'a>(bots: &'a [BotProfile], task: &str) -> Option<&'a BotProfile> {
    if bots.is_empty() {
        return None;
    }
    let lower = task.to_ascii_lowercase();
    let words: HashSet<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .collect();
    bots.iter()
        .max_by_key(|b| {
            let mut score: i32 = 0;
            let hay = format!("{} {} {} {}", b.name, b.role, b.personality, b.tags.join(" ")).to_ascii_lowercase();
            for w in &words {
                if hay.contains(w) {
                    score += 3;
                }
            }
            if b.pinned {
                score += 1;
            }
            score
        })
}

pub fn delegate_tool(args: &Value, default_cwd: &str) -> Result<String, String> {
    if !crate::config::crew_beta_enabled() {
        return Err("Crew is off in Settings → General.".into());
    }
    let action = args["action"].as_str().unwrap_or("delegate");
    if !matches!(action, "list" | "delegate") { return Err("Use list or delegate.".into()); }
    let bots = load_bots();
    if bots.is_empty() && action == "delegate" {
        return Err("Create a teammate or load the starter Crew before delegating.".into());
    }

    if action == "list" {
        let list: Vec<Value> = bots
            .iter()
            .map(|b| json!({"id": b.id, "name": b.name, "role": b.role, "tags": b.tags, "model": b.model, "status": b.status}))
            .collect();
        return Ok(json!({"agents": list}).to_string());
    }

    let task = args["task"].as_str().or_else(|| args["prompt"].as_str()).unwrap_or("").trim();
    if task.is_empty() {
        return Err("Provide a 'task' description to delegate to Crew.".into());
    }

    let mut targets: Vec<BotProfile> = Vec::new();
    if let Some(arr) = args["agents"].as_array() {
        for v in arr {
            let name = v.as_str().unwrap_or_default().trim();
            let Some(found) = bots.iter().find(|b| b.id.eq_ignore_ascii_case(name) || b.name.eq_ignore_ascii_case(name)) else {
                return Err(format!("Unknown Crew agent '{name}'. List the available agents first."));
            };
            if !targets.iter().any(|t| t.id == found.id) { targets.push(found.clone()); }
        }
    } else if let Some(single) = args["agent"].as_str().filter(|s| !s.trim().is_empty()) {
        if let Some(found) = bots.iter().find(|b| b.id.eq_ignore_ascii_case(single) || b.name.eq_ignore_ascii_case(single)) {
            targets.push(found.clone());
        } else {
            return Err(format!("No Crew agent named '{single}'. Available: {}", bots.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }

    if targets.is_empty()
        && let Some(best) = select_best_agent(&bots, task)
    {
        targets.push(best.clone());
    }
    if targets.len() > max_concurrent_agents() {
        return Err(format!("Choose at most {} Crew agents per delegation.", max_concurrent_agents()));
    }

    let mut acquired_keys: Vec<String> = Vec::new();
    let mut run_targets: Vec<BotProfile> = Vec::new();
    {
        let mut active = active_delegations().lock().unwrap_or_else(|e| e.into_inner());
        for bot in targets {
            let key = format!("{}::{}", bot.id, task.to_ascii_lowercase());
            if active.insert(key.clone()) {
                acquired_keys.push(key);
                run_targets.push(bot);
            }
        }
    }
    if run_targets.is_empty() {
        return Ok(json!({"status": "deduplicated", "message": "An identical Crew delegation is already in progress."}).to_string());
    }

    let all_snapshot = bots.clone();
    let results: Vec<Value> = std::thread::scope(|s| {
        let handles: Vec<_> = run_targets
            .iter()
            .map(|bot| {
                let bot = bot.clone();
                let all_ref = &all_snapshot;
                s.spawn(move || {
                    let _ = append_message(&bot.id, new_message(None, None, format!("[Delegated by Vouy] {task}")));
                    let cancel = Arc::new(AtomicBool::new(false));
                    match run_bot_turn_stream(&bot, task, default_cwd, all_ref, &[], cancel, |_| {}) {
                        Ok(res) => {
                            let _ = append_message(&bot.id, new_message(Some(bot.id.clone()), None, res.text.clone()));
                            json!({
                                "agent_id": bot.id,
                                "agent": bot.name,
                                "role": bot.role,
                                "ok": true,
                                "tools_used": res.tools_used,
                                "result": res.text
                            })
                        }
                        Err(e) => json!({
                            "agent_id": bot.id,
                            "agent": bot.name,
                            "role": bot.role,
                            "ok": false,
                            "error": e
                        }),
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });

    {
        let mut active = active_delegations().lock().unwrap_or_else(|e| e.into_inner());
        for k in acquired_keys {
            active.remove(&k);
        }
    }

    Ok(json!({"delegated": results.len(), "results": results}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("vouy-crew-test-{label}-{}", now_ms()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn starts_empty_when_no_crew_file_exists() {
        let root = temp_root("empty");
        let file = root.join("crew.json");
        assert!(!file.exists());
        let bots = load_bots_from(&file);
        assert!(!file.exists());
        assert!(bots.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn saves_upserts_and_deletes_bots_roundtrip() {
        let root = temp_root("roundtrip");
        let file = root.join("crew.json");
        let msg_dir = root.join("crew");

        let initial = load_bots_from(&file);
        assert!(initial.is_empty());

        let custom = BotProfile {
            id: "infra-mate".into(),
            name: "Infra mate".into(),
            role: "Infrastructure Engineer".into(),
            personality: "Steady systems teammate focused on reliability.".into(),
            workspace: Some("/tmp/infra".into()),
            instance_id: Some("srv-west-1".into()),
            pinned: true,
            accent_hex: 0x0EA5E9,
            avatar_idx: 2,
            model: Some("claude-sonnet".into()),
            status: "Hosted".into(),
            mood: "idle".into(),
            tags: vec!["infra".into()],
            thinking: false,
            last_message: "Cluster looks healthy.".into(),
            last_time: "just now".into(),
            voice_id: None,
            voice_speed: None,
            voice_pitch: None,
            harness: None,
            default_space: None,
            ghost_default: false,
            toolkits: vec![],
        };
        let after_add = upsert_bot_at(&file, custom.clone()).unwrap();
        assert_eq!(after_add.len(), 1);
        let loaded = load_bots_from(&file);
        let found = loaded.iter().find(|b| b.id == "infra-mate").unwrap();
        assert_eq!(found, &custom);

        let mut updated = custom.clone();
        updated.last_message = "Deployed hotfix cleanly.".into();
        let after_update = upsert_bot_at(&file, updated.clone()).unwrap();
        assert_eq!(after_update.len(), 1);
        assert_eq!(
            load_bots_from(&file).iter().find(|b| b.id == "infra-mate").unwrap().last_message,
            "Deployed hotfix cleanly."
        );

        let after_delete = delete_bot_at(&file, &msg_dir, "infra-mate").unwrap();
        assert!(after_delete.is_empty());
        assert!(load_bots_from(&file).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn extracts_mentions_for_team_forwarding() {
        let bots = starter_bots();
        assert_eq!(
            extract_mentions("Hey @Design mate, can you polish this and pass to @QA?", &bots),
            vec!["design-mate".to_string(), "qa-mate".to_string()]
        );
        assert_eq!(
            extract_mentions("Looping in @qa-mate, @ResearchMate, and @writing.", &bots),
            vec!["qa-mate".to_string(), "research-mate".to_string(), "writing-mate".to_string()]
        );
        assert_eq!(
            extract_mentions("Contact alice@qa.com or bob@design.io for access.", &bots),
            Vec::<String>::new()
        );
        assert_eq!(
            extract_mentions("@QA please check this, then @QA mate double check.", &bots),
            vec!["qa-mate".to_string()]
        );
    }

    #[test]
    fn persists_per_bot_message_history() {
        let root = temp_root("history");
        let msg_dir = root.join("crew");
        assert!(load_messages_from(&msg_dir, "design-mate").is_empty());

        let m1 = CrewMessage {
            id: "m1".into(),
            from_bot: None,
            forwarded_to: None,
            text: "Can you review the sidebar spacing?".into(),
            ts_ms: 1_700_000_001_000,
        };
        let m2 = CrewMessage {
            id: "m2".into(),
            from_bot: Some("design-mate".into()),
            forwarded_to: Some("qa-mate".into()),
            text: "Looks tight. Handing off to @QA mate to verify on narrow windows.".into(),
            ts_ms: 1_700_000_002_000,
        };

        let after_1 = append_message_to(&msg_dir, "design-mate", m1.clone()).unwrap();
        assert_eq!(after_1, vec![m1.clone()]);
        let after_2 = append_message_to(&msg_dir, "design-mate", m2.clone()).unwrap();
        assert_eq!(after_2, vec![m1.clone(), m2.clone()]);

        let reloaded = load_messages_from(&msg_dir, "design-mate");
        assert_eq!(reloaded, vec![m1, m2]);
        assert!(load_messages_from(&msg_dir, "qa-mate").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn delegated_task_is_not_resubmitted_as_context() {
    assert!(matches_current("[Delegated by Vouy] run tests", "run tests"));
    assert!(matches_current(" run tests ", "run tests"));
    assert!(!matches_current("Run tests", "run tests"));
}

#[test]
fn bounded_crew_stderr() {
    let text = format!("{}end", "x".repeat(500000));
    let tail = drain_diagnostics(text.as_bytes());
    assert_eq!(tail.len(), 8192);
    assert!(tail.ends_with("end"));
}

#[cfg(unix)]
#[test]
fn cancel_silent_crew_stream() {
    let (reader, _writer) = std::os::unix::net::UnixStream::pair().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(30));
        flag.store(true, Ordering::Relaxed);
    });
    let start = std::time::Instant::now();
    reader.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
    assert!(crew_lines(reader, cancel).next().is_none());
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn crew_stream_keeps_order() {
    let lines = crew_lines(&b"one\ntwo\n"[..], Arc::new(AtomicBool::new(false)));
    assert_eq!(lines.collect::<Result<Vec<_>,_>>().unwrap(), ["one","two"]);
}

#[test]
fn bot_prompt_includes_assigned_composio_toolkits_scope() {
    let bots = starter_bots();
    let qa = bots.iter().find(|b| b.id == "qa-mate").unwrap();
    let prompt = build_bot_prompt(qa, "Check open PRs", &bots, &[]);
    assert!(prompt.contains("#github"), "missing #github scope in prompt: {prompt}");
    assert!(prompt.contains("#linear"), "missing #linear scope in prompt: {prompt}");
}
