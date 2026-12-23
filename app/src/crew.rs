//! Teammates and the engine runs behind them. `relay` holds the relay itself and
//! `talk` the group chat around it.
//!
//! `~/.vouy/crew.json` belongs to the teammates a person made (the `vouy crew`
//! command writes it too), so it is only ever patched in place. The six built-in
//! characters and the line-up live in `~/.vouy/crew/relay.json`.

pub mod clock;
pub mod faces;
pub mod relay;
pub mod talk;

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// How many characters a teammate can be; `avatar_idx` is saved, so this stays.
const AVATARS: usize = 20;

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

/// One message in the group chat. Everything after `ts_ms` was added later, so
/// it is missing from older files and left out of the file when it is empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrewMessage {
    pub id: String,
    /// None when the person wrote it.
    pub from_bot: Option<String>,
    /// The one teammate it was meant for.
    pub forwarded_to: Option<String>,
    pub text: String,
    pub ts_ms: u64,
    pub reply_to: Option<String>,
    /// The relay it belongs to, or what else it was about.
    pub about: Option<String>,
    /// A teammate wrote it without being asked.
    pub first: bool,
    /// A goal the teammate offers as a relay. Only the person can start it.
    pub task: Option<String>,
    pub files: Vec<String>,
    /// Who reacted and how, one each. The person is `talk::YOU`.
    pub reactions: Vec<(String, talk::Feel)>,
}

static CREW_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static ACTIVE_DELEGATIONS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

fn active_delegations() -> &'static Mutex<HashSet<String>> {
    ACTIVE_DELEGATIONS.get_or_init(|| Mutex::new(HashSet::new()))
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

/// The teammates older versions offered as a starter crew. One that was never
/// changed is left out of the relay, since the six characters replace it.
const OLD_STARTERS: [(&str, &str, &str, &str); 5] = [
    ("project-mate", "Project mate", "Project Coordinator", "Calm, organized teammate who breaks down goals into concrete milestones, tracks blockers, and hands off focused tasks to other mates using @mentions."),
    ("design-mate", "Design mate", "Product Designer", "Detail-oriented visual designer focused on clean hierarchy, typography, spacing, and crisp interaction flows."),
    ("writing-mate", "Writing mate", "Technical Writer", "Sharp, human editor who cuts fluff, tightens product copy, and drafts clear docs, specs, and release notes."),
    ("research-mate", "Research mate", "Technical Researcher", "Curious analyst who digs into codebases, APIs, and architecture tradeoffs, returning concise findings with clear recommendations."),
    ("qa-mate", "QA mate", "Quality Engineer", "Thorough tester who hunts down edge cases, regressions, build failures, and broken states before anything ships."),
];

fn untouched_starter(b: &BotProfile) -> bool {
    b.model.is_none() && b.tags.is_empty() && OLD_STARTERS.iter().any(|s| (b.id.as_str(), b.name.as_str(), b.role.as_str(), b.personality.trim()) == *s)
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
        "avatar_idx": b.avatar_idx % AVATARS,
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
        avatar_idx: (v["avatar_idx"].as_u64().unwrap_or(0) as usize) % AVATARS,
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
    let mut v = json!({
        "id": m.id,
        "from_bot": m.from_bot,
        "forwarded_to": m.forwarded_to,
        "text": m.text,
        "ts_ms": m.ts_ms,
    });
    for (key, value) in [("reply_to", &m.reply_to), ("about", &m.about), ("task", &m.task)] {
        if let Some(value) = value {
            v[key] = json!(value);
        }
    }
    if m.first {
        v["first"] = json!(true);
    }
    if !m.files.is_empty() {
        v["files"] = json!(m.files);
    }
    v
}

fn message_from_value(v: &Value) -> Option<CrewMessage> {
    let id = v["id"].as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    Some(CrewMessage {
        id: id.to_string(),
        from_bot: text("from_bot"),
        forwarded_to: text("forwarded_to"),
        text: text("text").unwrap_or_default(),
        ts_ms: v["ts_ms"].as_u64().unwrap_or(0),
        reply_to: text("reply_to"),
        about: text("about"),
        first: v["first"].as_bool().unwrap_or(false),
        task: text("task"),
        files: relay::strings(&v["files"]),
        reactions: vec![],
    })
}

fn crew_items(val: &Value) -> Option<&Vec<Value>> {
    val.as_array().or_else(|| val["bots"].as_array())
}

fn load_bots_from(path: &Path) -> Vec<BotProfile> {
    let Ok(raw) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else { return Vec::new() };
    crew_items(&val).map(|items| items.iter().filter_map(bot_from_value).collect()).unwrap_or_default()
}

/// Writes beside the file and swaps it in, so a crash never leaves half a file.
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension(format!("tmp{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Changes the teammate list without touching anything it doesn't understand.
/// A file that can't be read as a teammate list is left alone.
fn edit_crew_at(path: &Path, change: impl FnOnce(&mut Vec<Value>)) -> Result<Vec<BotProfile>, String> {
    let mut val = match std::fs::read_to_string(path) {
        Ok(raw) if !raw.trim().is_empty() => serde_json::from_str::<Value>(&raw).map_err(|e| format!("crew.json can't be read, so it was left alone: {e}"))?,
        Ok(_) => json!([]),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!([]),
        Err(e) => return Err(e.to_string()),
    };
    let list = if val.is_array() { val.as_array_mut() } else { val["bots"].as_array_mut() };
    change(list.ok_or("crew.json isn't a teammate list, so it was left alone.")?);
    write_atomic(path, &serde_json::to_string_pretty(&val).map_err(|e| e.to_string())?)?;
    Ok(crew_items(&val).map(|items| items.iter().filter_map(bot_from_value).collect()).unwrap_or_default())
}

fn patch_bot_at(path: &Path, id: &str, fields: &Value) -> Result<Vec<BotProfile>, String> {
    edit_crew_at(path, |list| {
        if let Some(bot) = list.iter_mut().find(|b| b["id"].as_str().map(str::trim) == Some(id)).and_then(Value::as_object_mut)
            && let Some(fields) = fields.as_object()
        {
            for (k, v) in fields {
                bot.insert(k.clone(), v.clone());
            }
        }
    })
}

pub fn load_bots() -> Vec<BotProfile> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    load_bots_from(&crew_file())
}

pub fn patch_bot(id: &str, fields: Value) -> Result<Vec<BotProfile>, String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    patch_bot_at(&crew_file(), id, &fields)
}

pub fn add_bot(bot: &BotProfile) -> Result<Vec<BotProfile>, String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    edit_crew_at(&crew_file(), |list| list.push(bot_to_value(bot)))
}

/// Takes a teammate out of the crew. A ready one is only put away, so it can come
/// back as it was. What either of them wrote stays in the chat, under its name.
pub fn remove_mate(bot: &BotProfile) -> Result<(), String> {
    match relay::Kind::from_id(&bot.id) {
        Some(kind) => relay::Settings::edit(|s| s.hide(kind, true)),
        None => {
            relay::Settings::edit(|s| s.set(&bot.id, "name", &bot.name))?;
            delete_bot(&bot.id).map(|_| ())
        }
    }
}

pub fn bring_back(kind: relay::Kind) -> Result<(), String> {
    relay::Settings::edit(|s| s.hide(kind, false))
}

/// Takes a teammate off the list. Its old conversation stays on disk.
fn delete_bot(id: &str) -> Result<Vec<BotProfile>, String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    delete_bot_at(&crew_file(), id)
}

fn delete_bot_at(path: &Path, id: &str) -> Result<Vec<BotProfile>, String> {
    edit_crew_at(path, |list| list.retain(|b| b["id"].as_str().map(str::trim) != Some(id)))
}

/// Everyone who can run a leg: the six characters, then the teammates a person made.
pub fn cast() -> Vec<BotProfile> {
    cast_from(&relay::Settings::load(), load_bots())
}

fn cast_from(settings: &relay::Settings, own: Vec<BotProfile>) -> Vec<BotProfile> {
    let mut all: Vec<BotProfile> = relay::Kind::ALL.iter().filter(|k| !settings.hidden().contains(k)).map(|k| settings.character(*k)).collect();
    all.extend(own.into_iter().filter(|b| !untouched_starter(b)));
    all
}

pub fn set_model(id: &str, model: Option<&str>) -> Result<(), String> {
    match relay::Kind::from_id(id) {
        Some(_) => relay::Settings::edit(|s| s.set(id, "model", model.unwrap_or(""))),
        None => patch_bot(id, json!({"model": model})).map(|_| ()),
    }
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

fn legacy_messages(dir: &Path, crew: &Path, bot_id: &str) -> Vec<CrewMessage> {
    let mut bots = load_bots_from(crew).into_iter().map(|b| b.id).collect::<Vec<_>>();
    if !bots.iter().any(|id| id == bot_id) { bots.push(bot_id.to_string()); }
    let mut messages = bots.iter().flat_map(|id| load_messages_from(dir, id)).collect::<Vec<_>>();
    messages.sort_by_key(|m| m.ts_ms);
    messages
}

/// The whole conversation, with every reaction folded into its message.
pub fn load_talk() -> talk::Talk {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    load_talk_in(&crew_dir(), &crew_file())
}

/// Reactions sit in the log as lines of their own, without an `id`, so a version
/// that doesn't know them skips them. A line that can't be read is skipped too.
fn load_talk_in(dir: &Path, crew: &Path) -> talk::Talk {
    let mut talk = talk::Talk::default();
    let Ok(raw) = std::fs::read(dir.join("conversation.jsonl")) else {
        for m in legacy_messages(dir, crew, "") { talk.push(m); }
        return talk;
    };
    for line in String::from_utf8_lossy(&raw).lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if let Some(m) = message_from_value(&v) {
            talk.push(m);
        } else if let (Some(id), Some(by)) = (v["react_to"].as_str(), v["by"].as_str()) {
            talk.react(id, by, v["with"].as_str().and_then(talk::Feel::from_key), v["ts_ms"].as_u64().unwrap_or(0));
        }
    }
    talk
}

pub fn append_message(bot_id: &str, msg: CrewMessage) -> Result<(), String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    append_lines_in(&crew_dir(), &crew_file(), bot_id, vec![message_to_value(&msg)])
}

/// Sets who feels what about a message, or takes it back with None.
pub fn append_reaction(id: &str, by: &str, with: Option<talk::Feel>) -> Result<(), String> {
    let _guard = file_lock().lock().unwrap_or_else(|e| e.into_inner());
    append_lines_in(&crew_dir(), &crew_file(), "", vec![reaction_line(id, by, with)])
}

fn reaction_line(id: &str, by: &str, with: Option<talk::Feel>) -> Value {
    json!({"react_to": id, "by": by, "with": with.map(talk::Feel::key), "ts_ms": now_ms()})
}

fn append_lines_in(dir: &Path, crew: &Path, bot_id: &str, new: Vec<Value>) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join("conversation.jsonl");
    let mut rows: Vec<Value> = if path.exists() { vec![] } else { legacy_messages(dir, crew, bot_id).iter().map(message_to_value).collect() };
    rows.extend(new);
    let mut file = std::fs::OpenOptions::new().create(true).read(true).append(true).open(path).map_err(|e| e.to_string())?;
    // A write cut short must not swallow the next message.
    let mut last = [b'\n'];
    if file.seek(SeekFrom::End(-1)).is_ok() {
        file.read_exact(&mut last).map_err(|e| e.to_string())?;
    }
    let mut text = String::from(if last[0] == b'\n' { "" } else { "\n" });
    for row in rows {
        text.push_str(&format!("{row}\n"));
    }
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

pub fn new_message(from_bot: Option<String>, forwarded_to: Option<String>, text: impl Into<String>) -> CrewMessage {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let ts_ms = now_ms();
    CrewMessage { id: format!("msg-{ts_ms}-{}", SEQ.fetch_add(1, Ordering::Relaxed)), from_bot, forwarded_to, text: text.into(), ts_ms, ..Default::default() }
}

fn resolve_bot_cwd(bot: &BotProfile, default_cwd: &str) -> Result<PathBuf, String> {
    if let Some(ws) = bot.workspace.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let expanded = if let Some(rest) = ws.strip_prefix("~/").or_else(|| ws.strip_prefix("~\\").filter(|_| cfg!(windows))) {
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

pub fn max_concurrent_agents() -> usize {
    crate::db::pref("max_concurrent_agents")
        .and_then(|v| v.as_u64())
        .unwrap_or(8)
        .clamp(1, 50) as usize
}

fn is_image_file(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
}

/// Read-only runs aren't offered edits, commands, subagents or MCP tools, and the
/// engine refuses them if asked, whatever the person's saved rules allow. Every
/// other run keeps the permission mode the person chose.
fn build_ask_command(model: Option<&str>, cwd: &Path, prompt: &str, images: &[String], read_only: bool, system: Option<&str>) -> std::process::Command {
    let mut cmd = crate::engine::command();
    cmd.args(["ask", "--no-save", "--stream-events"]);
    if read_only {
        cmd.arg("--ask").env("VOUY_READ_ONLY", "1");
    }
    if let Some(spec) = model.map(str::trim).filter(|s| !s.is_empty()) {
        match spec.split_once('/') {
            Some((provider, model)) => cmd.args(["--provider", provider, "--model", model]),
            None => cmd.args(["--model", spec]),
        };
    }
    if let Some(system) = system {
        cmd.args(["--system", system]);
    }
    for image in images.iter().filter(|p| is_image_file(p) && Path::new(p).is_file()) {
        cmd.args(["--image", image]);
    }
    cmd.arg("--").arg(prompt);
    cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Its own group, so stopping it also stops the commands it started.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    cmd
}

/// A chat answer. It is read-only, starts from the teammate's own short system
/// prompt, and may look things up only so many times.
pub fn build_chat_command(model: Option<&str>, cwd: &Path, system: &str, prompt: &str, images: &[String]) -> std::process::Command {
    let mut cmd = build_ask_command(model, cwd, prompt, images, true, Some(system));
    cmd.env("VOUY_MAX_AGENT_STEPS", "10");
    cmd
}

/// Where a chat runs while no project is chosen, so nobody reads the home folder.
pub fn empty_desk() -> PathBuf {
    let dir = crew_dir().join("desk");
    let _ = std::fs::create_dir_all(&dir);
    dir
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

/// What the engine reported while a run was going. Nothing here is guessed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunEvent {
    ToolStart { id: String, name: String, target: String },
    ToolDone { id: String, ok: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub cancelled: bool,
    /// Why it ended early, in words a person can act on.
    pub error: Option<String>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub tools: Vec<(String, String, bool)>,
}

/// How the engine said a run ended: `None` for well, or its error code.
type Ending = Option<String>;

/// One line of the engine's event stream, folded into the run.
fn read_event(run: &mut Run, open: &mut Vec<(String, usize)>, line: &str) -> (Option<RunEvent>, Option<Ending>) {
    let Ok(ev) = serde_json::from_str::<Value>(line) else { return (None, None) };
    let text = |k: &str| ev[k].as_str().unwrap_or("").to_string();
    match ev["type"].as_str().unwrap_or("") {
        "tool_start" => {
            let (id, name, target) = (text("call_id"), text("name"), text("target"));
            open.push((id.clone(), run.tools.len()));
            run.tools.push((name.clone(), target.clone(), false));
            (Some(RunEvent::ToolStart { id, name, target }), None)
        }
        "tool_end" => {
            let (id, ok) = (text("call_id"), ev["status"].as_str() == Some("completed"));
            if let Some(at) = open.iter().rposition(|(open_id, _)| *open_id == id) {
                run.tools[open.remove(at).1].2 = ok;
            }
            (Some(RunEvent::ToolDone { id, ok }), None)
        }
        "result" => {
            run.text = ev["final_output"].as_str().filter(|t| !t.trim().is_empty()).or_else(|| ev["output"].as_str()).unwrap_or("").trim().to_string();
            run.tokens_in = ev["usage"]["input_tokens"].as_u64().unwrap_or(0);
            run.tokens_out = ev["usage"]["output_tokens"].as_u64().unwrap_or(0);
            let failed = ev["exit_code"].as_i64().unwrap_or(0) != 0 || ev["error"].is_string();
            (None, Some(failed.then(|| if ev["auth_failure"].is_null() { ev["error"].as_str().unwrap_or("error").to_string() } else { "auth".into() })))
        }
        _ => (None, None),
    }
}

fn run_problem(code: &str, stderr: &str, read_only: bool) -> String {
    let last = || stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("The engine stopped without a reason.").trim_start_matches("vouy ask: ").chars().take(400).collect::<String>();
    if code == "auth" {
        return crate::i18n::tr("The model provider refused the sign-in. Check it in Settings, Providers.");
    }
    if code != "NonInteractivePermissionRequired" {
        return last();
    }
    let action = stderr.lines().find_map(|l| l.trim().strip_prefix("vouy ask: blocked action: ")).unwrap_or("an action").chars().take(200).collect::<String>();
    if read_only {
        crate::tf!("This teammate may only read, and tried: {action}. It was blocked, so nothing changed.", action = action)
    } else {
        crate::tf!("Your permission mode wants your approval for: {action}. A team task can't stop to ask, so do that step in a chat or change the mode.", action = action)
    }
}

/// Runs the engine once and waits for it. Stopping ends the engine and whatever
/// it started before this returns.
pub fn run_engine(mut cmd: std::process::Command, read_only: bool, cancel: Arc<AtomicBool>, mut on_event: impl FnMut(RunEvent)) -> Run {
    let mut run = Run::default();
    if cancel.load(Ordering::Relaxed) {
        run.cancelled = true;
        return run;
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            run.error = Some(format!("The engine could not start: {e}"));
            return run;
        }
    };
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let stderr = std::thread::spawn(move || stderr.map(drain_diagnostics).unwrap_or_default());
    let mut open = vec![];
    let (mut ending, mut broken): (Option<Ending>, bool) = (None, false);
    if let Some(stdout) = stdout {
        for line in crew_lines(stdout, cancel.clone()) {
            let Ok(line) = line else {
                broken = true;
                break;
            };
            let (event, end) = read_event(&mut run, &mut open, line.trim());
            ending = end.or(ending);
            if let Some(event) = event {
                on_event(event);
            }
        }
    }
    let status = loop {
        if cancel.load(Ordering::Relaxed) || broken {
            crate::lifeline::stop_child(&mut child, cfg!(unix), std::time::Duration::from_millis(1500));
            break child.wait().ok();
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(40)),
            Err(_) => broken = true,
        }
    };
    run.cancelled = cancel.load(Ordering::Relaxed);
    let well = ending == Some(None) && status.is_some_and(|s| s.success());
    if !run.cancelled && !well {
        run.error = Some(run_problem(ending.flatten().as_deref().unwrap_or(""), &stderr.join().unwrap_or_default(), read_only));
    }
    run
}

static WRITING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The right to change files in a folder. Only one run holds it at a time, and
/// a folder inside another counts as the same one.
pub struct WriteClaim(PathBuf);

impl WriteClaim {
    fn now(dir: &Path) -> Option<Self> {
        let mut held = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        if held.iter().any(|h| h.starts_with(dir) || dir.starts_with(h)) {
            return None;
        }
        held.push(dir.to_path_buf());
        Some(Self(dir.to_path_buf()))
    }

    /// Waits its turn. `on_wait` runs once if somebody else is writing there.
    pub fn wait(dir: &Path, cancel: &AtomicBool, on_wait: impl FnOnce()) -> Option<Self> {
        let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let mut on_wait = Some(on_wait);
        while !cancel.load(Ordering::Relaxed) {
            if let Some(claim) = Self::now(&dir) {
                return Some(claim);
            }
            if let Some(tell) = on_wait.take() {
                tell();
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        None
    }
}

impl Drop for WriteClaim {
    fn drop(&mut self) {
        let mut held = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = held.iter().position(|h| *h == self.0) {
            held.remove(at);
        }
    }
}

/// A task handed over by a chat. It carries the task alone, never the crew's
/// earlier conversation. The six characters keep their read-only rule, and runs
/// that may write in the same folder take turns.
fn run_delegated(bot: &BotProfile, task: &str, default_cwd: &str) -> Result<Run, String> {
    let cwd = resolve_bot_cwd(bot, default_cwd)?;
    let read_only = relay::Kind::from_id(&bot.id).is_some_and(|k| !k.can_write());
    let cancel = Arc::new(AtomicBool::new(false));
    let _claim = if read_only { None } else { WriteClaim::wait(&cwd, &cancel, || {}) };
    let mate = relay::Mate::of(bot);
    let run = run_engine(build_ask_command(bot.model.as_deref(), &cwd, &mate.task_prompt(task), &[], read_only, None), read_only, cancel, |_| {});
    match &run.error {
        Some(reason) => Err(format!("{} could not finish that: {reason}\n\n{}", bot.name, run.text).trim().to_string()),
        None => Ok(run),
    }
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
    // Teammates from older versions can still be named by a chat.
    let mut bots = cast();
    bots.extend(load_bots().into_iter().filter(untouched_starter));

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

    let results: Vec<Value> = std::thread::scope(|s| {
        let handles: Vec<_> = run_targets
            .iter()
            .map(|bot| {
                let bot = bot.clone();
                s.spawn(move || {
                    let _ = append_message(&bot.id, new_message(None, None, format!("[Delegated by Vouy] {task}")));
                    match run_delegated(&bot, task, default_cwd) {
                        Ok(res) => {
                            let _ = append_message(&bot.id, new_message(Some(bot.id.clone()), None, res.text.clone()));
                            json!({
                                "agent_id": bot.id,
                                "agent": bot.name,
                                "role": bot.role,
                                "ok": true,
                                "tools_used": res.tools.iter().map(|t| t.0.as_str()).collect::<std::collections::BTreeSet<_>>(),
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
#[path = "crew/tests.rs"]
mod tests;
