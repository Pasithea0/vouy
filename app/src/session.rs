use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;

use crate::engine::Engine;

#[derive(Clone)]
pub struct Choice {
    pub value: String,
    pub name: String,
    pub group: Option<String>,
    pub efforts: Option<Vec<(String, String)>>,
}

#[derive(Clone)]
pub struct ConfigOption {
    pub id: String,
    pub name: String,
    pub category: String,
    pub current: String,
    pub options: Vec<Choice>,
}

fn efforts_of(o: &Value) -> Option<Vec<(String, String)>> {
    let list = o["_meta"]["vouy"]["efforts"].as_array()?;
    Some(list.iter().filter_map(|e| Some((e["value"].as_str()?.to_string(), e["name"].as_str()?.to_string()))).collect())
}

impl ConfigOption {
    pub fn parse(v: &Value) -> Self {
        let mut options = vec![];
        for o in v["options"].as_array().into_iter().flatten() {
            if let Some(group) = o["options"].as_array() {
                let label = o["name"].as_str().or(o["group"].as_str()).map(str::to_string);
                for g in group {
                    let value = s(&g["value"]);
                    let name = g["name"].as_str().map(str::to_string).unwrap_or_else(|| value.clone());
                    options.push(Choice { value, name, group: label.clone(), efforts: efforts_of(g) });
                }
            } else {
                let value = s(&o["value"]);
                let name = o["name"].as_str().map(str::to_string).unwrap_or_else(|| value.clone());
                options.push(Choice { value, name, group: o["group"].as_str().map(str::to_string), efforts: efforts_of(o) });
            }
        }
        Self { id: s(&v["id"]), name: s(&v["name"]), category: s(&v["category"]), current: s(&v["currentValue"]), options }
    }

    pub fn current_name(&self) -> String {
        self.options.iter().find(|o| o.value == self.current).map(|o| o.name.clone()).unwrap_or_else(|| self.current.clone())
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

#[derive(Clone)]
pub struct Diff {
    pub path: String,
    pub old: Option<String>,
    pub new: String,
}

#[derive(Clone)]
pub struct EditedFile {
    pub path: String,
    pub adds: usize,
    pub dels: usize,
    pub running: bool,
    pub failed: bool,
    pub deleted: bool,
    pub diffs: Vec<Diff>,
}

/// The changed lines, in order. Moved and repeated lines count as changes.
pub fn diff_lines(d: &Diff) -> Vec<(char, String)> {
    let old: Vec<&str> = d.old.as_deref().unwrap_or("").lines().collect();
    let new: Vec<&str> = d.new.lines().collect();
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let (n, m) = (old.len(), new.len());
    let mut out = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0, 0);
    // Longest common subsequence of what is left. A rewrite too large for the
    // table is shown as all removed, then all added.
    if n.saturating_mul(m) <= 1_000_000 {
        let w = m + 1;
        let mut best = vec![0u32; (n + 1) * w];
        for a in (0..n).rev() {
            for b in (0..m).rev() {
                best[a * w + b] = if old[a] == new[b] { best[(a + 1) * w + b + 1] + 1 } else { best[(a + 1) * w + b].max(best[a * w + b + 1]) };
            }
        }
        while i < n && j < m {
            if old[i] == new[j] {
                i += 1;
                j += 1;
            } else if best[(i + 1) * w + j] >= best[i * w + j + 1] {
                out.push(('-', old[i].to_string()));
                i += 1;
            } else {
                out.push(('+', new[j].to_string()));
                j += 1;
            }
        }
    }
    out.extend(old[i..].iter().map(|l| ('-', l.to_string())));
    out.extend(new[j..].iter().map(|l| ('+', l.to_string())));
    out
}

#[cfg(test)]
mod diff_tests {
    use super::{Diff, diff_lines};

    fn shown(old: &str, new: &str) -> String {
        diff_lines(&Diff { path: String::new(), old: Some(old.into()), new: new.into() }).into_iter().map(|(s, l)| format!("{s}{l} ")).collect()
    }

    #[test]
    fn shows_repeated_and_moved_lines() {
        assert_eq!(shown("a\nb\n", "a\nb\n"), "");
        assert_eq!(shown("a\nb\nc", "a\nx\nc"), "-b +x ");
        assert_eq!(shown("}\n", "}\n}\n"), "+} ");
        assert_eq!(shown("a\nb\nc\n", "b\nc\na\n"), "-a +a ");
        assert_eq!(shown("", "a\nb"), "+a +b ");
    }
}

#[derive(Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub input: Value,
    pub output: String,
    pub diffs: Vec<Diff>,
    pub locations: Vec<String>,
}

impl ToolCall {
    pub fn running(&self) -> bool {
        self.status == "pending" || self.status == "in_progress"
    }

    pub fn command(&self) -> Option<String> {
        self.input["command"].as_str().map(str::to_string).or_else(|| {
            self.input["command"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" "))
        })
    }

    pub fn subject(&self) -> String {
        if let Some(c) = self.command() {
            return c;
        }
        if let Some(p) = self.input["path"].as_str().or(self.input["file_path"].as_str()).or(self.locations.first().map(String::as_str)) {
            return p.to_string();
        }
        for k in ["pattern", "query", "url"] {
            if let Some(q) = self.input[k].as_str() {
                return q.to_string();
            }
        }
        String::new()
    }
}

#[derive(Clone)]
pub struct PlanEntry {
    pub content: String,
    pub status: String,
}

#[derive(Clone)]
pub enum Item {
    User { text: String, mid: Option<String> },
    Agent { text: String, mid: Option<String> },
    Thought { text: String, done: bool, started: Instant, secs: u64 },
    Tool(ToolCall),
    Plan(Vec<PlanEntry>),
    Notice { severity: String, title: String, detail: Option<String> },
    Error(String),
}

pub struct Permission {
    pub rpc_id: Value,
    pub engine: Arc<Engine>,
    pub title: String,
    pub kind: String,
    pub subject: String,
    pub options: Vec<(String, String, String)>,
    pub question: bool,
}

pub struct Session {
    pub id: String,
    pub cwd: String,
    pub title: Option<String>,
    pub items: Vec<Item>,
    pub running: bool,
    pub loaded: bool,
    pub config: Vec<ConfigOption>,
    pub usage: Option<(u64, u64)>,
    pub engine: Arc<Engine>,
    pub permission: Option<Permission>,
    pub started: Option<Instant>,
    pub draft: bool,
    pub commands: Vec<(String, String)>,
    pub recovery: Option<String>,
    pub queue: std::collections::VecDeque<(String, serde_json::Value)>,
    pub route_tried: Vec<String>,
    pub plan: Vec<PlanEntry>,
    pub turn_user: usize,
    pub turn_secs: std::collections::HashMap<usize, u64>,
    pub preview_url: Option<String>,
}

fn text_of(c: &Value) -> String {
    if let Some(t) = c["text"].as_str() {
        return t.to_string();
    }
    if c["type"].as_str() == Some("resource_link") {
        return s(&c["uri"]);
    }
    String::new()
}

fn tool_text(content: &Value) -> String {
    content.as_array().into_iter().flatten().filter(|c| c["type"].as_str() == Some("content")).map(|c| text_of(&c["content"])).collect()
}

fn tool_diffs(content: &Value) -> Vec<Diff> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"].as_str() == Some("diff"))
        .map(|c| Diff { path: s(&c["path"]), old: c["oldText"].as_str().map(str::to_string), new: s(&c["newText"]) })
        .collect()
}

impl Session {
    pub fn set_plan(&mut self, entries: Vec<PlanEntry>) {
        self.plan = entries.clone();
        if let Some(slot) = self.items.iter_mut().rev().take_while(|i| !matches!(i, Item::User { .. })).find(|i| matches!(i, Item::Plan(_))) {
            *slot = Item::Plan(entries);
        } else {
            self.close_thoughts();
            self.items.push(Item::Plan(entries));
        }
    }

    pub fn new(id: String, cwd: String, title: Option<String>, engine: Arc<Engine>) -> Self {
        Self { id, cwd, title, items: vec![], running: false, loaded: false, config: vec![], usage: None, engine, permission: None, started: None, draft: false, commands: vec![], plan: vec![], turn_user: 0, turn_secs: Default::default(), preview_url: None, recovery: None, queue: Default::default(), route_tried: vec![] }
    }

    pub fn edited_files(&self) -> Vec<EditedFile> {
        let mut out: Vec<EditedFile> = vec![];
        for it in &self.items {
            let Item::Tool(c) = it else { continue };
            let is_edit = matches!(c.kind.as_str(), "edit" | "delete" | "move") || !c.diffs.is_empty();
            if !is_edit {
                continue;
            }
            let path = c.diffs.first().map(|d| d.path.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| c.subject());
            if path.is_empty() {
                continue;
            }
            let mut adds = 0usize;
            let mut dels = 0usize;
            if !c.diffs.is_empty() {
                for d in &c.diffs {
                    if let Some((a, r)) = crate::engine_ffi::diff_counts(d.old.as_deref().unwrap_or(""), &d.new) {
                        adds += a;
                        dels += r;
                    }
                }
            } else if let Some(content) = c.input["content"].as_str() {
                adds = content.lines().count();
            }
            let running = c.running() && c.status != "failed";
            let failed = c.status == "failed";
            let deleted = c.kind == "delete";
            if let Some(existing) = out.iter_mut().find(|f| f.path == path) {
                existing.adds += adds;
                existing.dels += dels;
                existing.running = running;
                existing.failed = failed;
                existing.deleted = deleted;
                existing.diffs.extend(c.diffs.clone());
            } else {
                out.push(EditedFile { path, adds, dels, running, failed, deleted, diffs: c.diffs.clone() });
            }
        }
        out
    }

    pub fn edit_stats(&self) -> (usize, usize, usize, Option<String>) {
        let files = self.edited_files();
        let adds = files.iter().map(|f| f.adds).sum();
        let dels = files.iter().map(|f| f.dels).sum();
        let active = files.iter().rev().find(|f| f.running).map(|f| f.path.clone());
        (files.len(), adds, dels, active)
    }

    pub fn detect_preview_url(&self) -> Option<String> {
        if let Some(u) = &self.preview_url {
            return Some(u.clone());
        }
        let base = std::path::Path::new(&self.cwd);
        for rel in ["index.html", "dist/index.html", "public/index.html", "out/index.html"] {
            let p = base.join(rel);
            if p.is_file() {
                return Some(crate::app::local_file_uri(&p));
            }
        }
        None
    }

    fn scan_preview_url(&mut self, text: &str) {
        if let Some(u) = crate::preview::detect_url(text) {
            self.preview_url = Some(u);
        }
    }

    pub fn close_thoughts(&mut self) {
        for it in &mut self.items {
            if let Item::Thought { done, started, secs, .. } = it
                && !*done
            {
                *done = true;
                *secs = started.elapsed().as_secs();
            }
        }
    }

    fn append(&mut self, kind: &str, text: String, mid: Option<String>) {
        match (kind, self.items.last_mut()) {
            ("agent", Some(Item::Agent { text: t, mid: m })) if mid.is_none() || m.is_none() || *m == mid => {
                t.push_str(&text);
                if m.is_none() {
                    *m = mid;
                }
                return;
            }
            ("thought", Some(Item::Thought { text: t, done: false, .. })) => {
                t.push_str(&text);
                return;
            }
            ("user", Some(Item::User { text: t, mid: m })) if mid.is_none() || m.is_none() || *m == mid => {
                t.push_str(&text);
                return;
            }
            _ => {}
        }
        if (kind == "agent" || kind == "thought") && text.trim().is_empty() {
            return;
        }
        if kind != "thought" {
            self.close_thoughts();
        }
        self.items.push(match kind {
            "agent" => Item::Agent { text, mid },
            "thought" => Item::Thought { text, done: false, started: Instant::now(), secs: 0 },
            _ => Item::User { text, mid },
        });
    }

    pub fn add_user(&mut self, text: String) {
        self.close_thoughts();
        self.items.push(Item::User { text, mid: None });
    }

    pub fn apply(&mut self, u: &Value) {
        match u["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                let text = text_of(&u["content"]);
                self.append("agent", text, u["messageId"].as_str().map(str::to_string));
                if let Some(Item::Agent { text, .. }) = self.items.last() {
                    let t = text.clone();
                    self.scan_preview_url(&t);
                }
            }
            "agent_thought_chunk" => self.append("thought", text_of(&u["content"]), None),
            "user_message_chunk" => {
                let text = crate::checkpoints::without_note(&text_of(&u["content"])).to_string();
                if self.running
                    && u["_meta"]["vouy"]["steering"].is_null()
                    && self.items.iter().rev().find_map(|i| if let Item::User { text, .. } = i { Some(text) } else { None }) == Some(&text)
                {
                    return;
                }
                self.append("user", text, u["messageId"].as_str().map(str::to_string));
            }
            "tool_call" => {
                self.close_thoughts();
                let id = u["toolCallId"].as_str().map(str::to_string).unwrap_or_else(|| format!("tool-{}", self.items.len()));
                let call = ToolCall {
                    id: id.clone(),
                    name: u["name"].as_str().unwrap_or_default().into(),
                    title: u["title"].as_str().or(u["name"].as_str()).unwrap_or("Tool").to_string(),
                    kind: u["kind"].as_str().unwrap_or("other").to_string(),
                    status: u["status"].as_str().unwrap_or("pending").to_string(),
                    input: u["rawInput"].clone(),
                    output: tool_text(&u["content"]),
                    diffs: tool_diffs(&u["content"]),
                    locations: u["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str().map(str::to_string)).collect(),
                };
                if let Some(slot) = self.items.iter_mut().find(|i| matches!(i, Item::Tool(t) if t.id == id)) {
                    *slot = Item::Tool(call);
                } else {
                    self.items.push(Item::Tool(call));
                }
            }
            "tool_call_update" => {
                let Some(id) = u["toolCallId"].as_str() else { return };
                let Some(Item::Tool(t)) = self.items.iter_mut().find(|i| matches!(i, Item::Tool(t) if t.id == id)) else { return };
                if let Some(x) = u["title"].as_str() {
                    t.title = x.into();
                }
                if let Some(x) = u["status"].as_str() {
                    t.status = x.into();
                }
                if !u["rawInput"].is_null() {
                    t.input = u["rawInput"].clone();
                }
                if !u["content"].is_null() {
                    let text = tool_text(&u["content"]);
                    let fin = t.status == "completed" || t.status == "failed";
                    if fin && !text.is_empty() {
                        t.output = text;
                    } else {
                        t.output.push_str(&text);
                    }
                    let d = tool_diffs(&u["content"]);
                    if !d.is_empty() {
                        t.diffs = d;
                    }
                }
                let out_scan = t.output.clone();
                if let Some(l) = u["locations"].as_array() {
                    t.locations = l.iter().filter_map(|l| l["path"].as_str().map(str::to_string)).collect();
                }
                self.scan_preview_url(&out_scan);
            }
            "plan" => {
                let entries: Vec<PlanEntry> = u["entries"].as_array().into_iter().flatten().map(|e| PlanEntry { content: s(&e["content"]), status: e["status"].as_str().unwrap_or("pending").into() }).collect();
                self.set_plan(entries);
            }
            "available_commands_update" => {
                self.commands = u["availableCommands"].as_array().into_iter().flatten().map(|c| (s(&c["name"]), s(&c["description"]))).filter(|c| !c.0.is_empty()).collect();
            }
            "config_option_update" => {
                if let Some(list) = u["configOptions"].as_array().filter(|l| !l.is_empty()) {
                    self.config = list.iter().map(ConfigOption::parse).collect();
                }
            }
            "session_info_update" => {
                if let Some(t) = u["title"].as_str().filter(|t| !t.is_empty()) {
                    let visible = crate::threads::visible_prompt(t);
                    if !visible.is_empty() {
                        let clean = crate::greet::short_title(visible);
                        let incoming_weak = crate::greet::is_weak_title(&clean);
                        let current_strong = self.title.as_deref().is_some_and(|cur| !crate::greet::is_weak_title(cur));
                        if !clean.is_empty() && !(current_strong && incoming_weak) {
                            self.title = Some(clean);
                        }
                    }
                }
                let rec = &u["_meta"]["vouy"]["modelResponseRecovery"];
                if rec.is_object() {
                    self.recovery = match rec["state"].as_str() {
                        Some("waiting") | Some("retrying") => rec["message"].as_str().map(str::to_string),
                        _ => None,
                    };
                }
            }
            "usage_update" => {
                if let (Some(a), Some(b)) = (u["used"].as_u64(), u["size"].as_u64()) {
                    self.usage = Some((a, b));
                }
            }
            "notice" => self.items.push(Item::Notice { severity: u["severity"].as_str().unwrap_or("info").into(), title: s(&u["title"]), detail: u["detail"].as_str().map(str::to_string) }),
            "current_mode_update" => {
                if let Some(m) = u["currentModeId"].as_str()
                    && let Some(c) = self.config.iter_mut().find(|c| c.category == "mode")
                {
                    c.current = m.into();
                }
            }
            _ => {}
        }
    }
}

pub fn save_turn_secs(sid: &str, ord: usize, secs: u64) {
    let key = format!("turns:{sid}");
    let mut map = crate::db::pref(&key).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    map.insert(ord.to_string(), serde_json::json!(secs));
    let _ = crate::db::set_pref(&key, serde_json::Value::Object(map));
}

pub fn saved_turns(sid: &str) -> Value {
    crate::db::pref(&format!("turns:{sid}")).unwrap_or_default()
}

pub fn recover_text(id: &str) -> Vec<Item> {
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_')) {
        return Vec::new();
    }
    let path = crate::config::dir().join("sessions/v2").join(id).join("log.jsonl");
    let Ok(mut file) = std::fs::File::open(path) else { return Vec::new() };
    const LIMIT: u64 = 2 * 1024 * 1024;
    let start = file.metadata().map(|m| m.len().saturating_sub(LIMIT)).unwrap_or(0);
    if file.seek(SeekFrom::Start(start)).is_err() { return Vec::new(); }
    let mut items = std::collections::VecDeque::new();
    for line in BufReader::new(file.take(LIMIT)).lines().map_while(Result::ok) {
        let Ok(record) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(text) = record["data"]["text"].as_str() else { continue };
        let item = match record["type"].as_str() {
            Some("user") => Item::User { text: crate::threads::visible_prompt(text).to_string(), mid: None },
            Some("assistant") => Item::Agent { text: text.to_string(), mid: None },
            _ => continue,
        };
        if items.len() == 80 { items.pop_front(); }
        items.push_back(item);
    }
    items.into()
}
