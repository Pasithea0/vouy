#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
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
            avatar_idx: 0,
            model: None,
            status: "Idle".into(),
            mood: "idle".into(),
            tags: vec![],
            thinking: false,
            last_message: String::new(),
            last_time: String::new(),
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
        "avatar_idx": b.avatar_idx % 8,
        "model": b.model,
        "status": b.status,
        "mood": b.mood,
        "tags": b.tags,
        "thinking": b.thinking,
        "last_message": b.last_message,
        "last_time": b.last_time,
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
        avatar_idx: (v["avatar_idx"].as_u64().unwrap_or(0) as usize) % 8,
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

pub fn load_messages(bot_id: &str) -> Vec<CrewMessage> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    load_messages_from(&crew_dir(), bot_id)
}

pub fn append_message(bot_id: &str, msg: CrewMessage) -> Result<Vec<CrewMessage>, String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    append_message_to(&crew_dir(), bot_id, msg)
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
    let sandbox = bot_sandbox_dir(&bot.id);
    if std::fs::create_dir_all(&sandbox).is_ok() {
        return Ok(sandbox);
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

fn build_bot_prompt(bot: &BotProfile, user_text: &str) -> String {
    let scope = match bot.instance_id.as_deref().filter(|s| !s.is_empty()) {
        Some(inst) => format!("You are running in hosted remote instance {inst}."),
        None => "You are running locally in the user's Vouy workspace.".to_string(),
    };
    let instant_on = crate::db::pref("instant_mode").and_then(|v| v.as_bool()).unwrap_or(false);
    let mode = if instant_on || !bot.thinking {
        "INSTANT MODE (zero long thinking, reply immediately and concisely)."
    } else {
        "Think carefully before answering."
    };
    let tags = if bot.tags.is_empty() {
        String::new()
    } else {
        format!(" Tags: {}.", bot.tags.join(", "))
    };
    format!(
        "You are {}, a human-like AI coworker on the user's team. Role: {}.{} Personality: {} {} {} \
Reply warmly, concisely, and naturally like a real teammate. Never dump raw tool logs, shell traces, or noisy command output. \
Summarize what you did or found clearly, and if another teammate should handle a follow-up step, tag them with @Name.\n\nMessage from teammate:\n{}",
        bot.name,
        bot.role,
        tags,
        bot.personality,
        scope,
        mode,
        user_text.trim()
    )
}

pub fn run_bot_turn(bot: &BotProfile, user_text: &str, _default_cwd: &str) -> Result<String, String> {
    let internal_cwd = crate::config::dir().join("internal/crew");
    let _ = std::fs::create_dir_all(&internal_cwd);
    let prompt = build_bot_prompt(bot, user_text);
    let out = crate::engine::command()
        .args(["ask", &prompt])
        .current_dir(&internal_cwd)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not start the Vouy engine: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if err.is_empty() {
            return Err(format!("{} hit a snag while working on that.", bot.name));
        }
        let first = err.lines().next().unwrap_or(&err);
        return Err(format!("{} could not finish that: {first}", bot.name));
    }
    let reply = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if reply.is_empty() {
        Ok("Done, nothing extra to report.".into())
    } else {
        Ok(reply)
    }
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
