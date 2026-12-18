use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub updated: u64,
}

pub struct Project {
    pub path: String,
    pub name: String,
    pub threads: Vec<Thread>,
}

pub fn known() -> Vec<String> {
    crate::db::pref("known_projects").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

pub fn remember(path: &str) {
    if path.is_empty() || path == "/" {
        return;
    }
    let mut list = known();
    if !list.iter().any(|p| p == path) {
        list.insert(0, path.to_string());
        let _ = crate::db::set_pref("known_projects", serde_json::json!(list));
    }
    let _ = crate::db::set_pref("last_cwd", serde_json::json!(path));
}

pub fn last_cwd() -> Option<String> {
    crate::db::pref("last_cwd").and_then(|v| v.as_str().map(str::to_string)).filter(|p| std::path::Path::new(p).is_dir() && !hidden().contains(p))
}

pub fn display_name(path: &str) -> String {
    crate::db::pref("project_names")
        .and_then(|v| v[path].as_str().map(str::to_string))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string()))
}

pub fn set_display_name(path: &str, name: &str) {
    let mut all = crate::db::pref("project_names").filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    if name.trim().is_empty() {
        if let Some(o) = all.as_object_mut() {
            o.remove(path);
        }
    } else {
        all[path] = serde_json::json!(name.trim());
    }
    let _ = crate::db::set_pref("project_names", all);
}

pub fn cached() -> Vec<Project> {
    build(crate::db::cached_threads().into_iter().map(|r| Thread { id: r.id, title: r.title, workspace: r.cwd, updated: r.updated }).collect())
}

pub fn persist_title(id: &str, workspace: &str, title: &str, updated: u64, turns: usize) -> Result<(), String> {
    use std::io::Write;
    let root = dirs::home_dir().ok_or("Missing home directory")?.join(".vouy/sessions/v2");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let line = serde_json::json!({
        "op": "put", "id": id, "role": "root", "host": "app", "title": title,
        "workspace": workspace, "origin": workspace, "created": updated,
        "updated": updated, "turns": turns, "opened": [0,0,0,0,0]
    }).to_string();
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(root.join("index.jsonl")).map_err(|e| e.to_string())?;
    file.write_all(crate::import::format_v2_event(&line[..line.len()-1]).as_bytes()).map_err(|e| e.to_string())
}

pub fn load() -> Vec<Project> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let text = match std::fs::read_to_string(home.join(".vouy/sessions/v2/index.jsonl")) {
        Ok(t) if !t.trim().is_empty() => t,
        _ => return cached(),
    };
    let mut rows: HashMap<String, Thread> = HashMap::new();
    let mut has_deletions = false;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let id = v["id"].as_str().unwrap_or_default().to_string();
        if id.is_empty() {
            continue;
        }
        if v["op"].as_str() == Some("del") {
            has_deletions = true;
            rows.remove(&id);
            continue;
        }
        if v["op"] == "opened" { continue; }
        if v["role"].as_str().is_some_and(|r| r != "root") {
            continue;
        }
        let title = v["title"].as_str().unwrap_or_default().to_string();
        let workspace = v["workspace"].as_str().unwrap_or_default().to_string();
        if workspace.replace('\\', "/").contains("/.vouy/internal")
            || title.starts_with("INSTANT ")
            || title.starts_with("You are Glide")
            || title.starts_with("You are ")
        {
            continue;
        }
        rows.insert(
            id.clone(),
            Thread {
                id,
                title,
                workspace,
                updated: v["updated"].as_u64().unwrap_or(0),
            },
        );
    }
    if rows.is_empty() && !has_deletions { return cached(); }
    let all: Vec<Thread> = rows.into_values().collect();
    let _ = crate::db::replace_threads(all.iter().map(|t| crate::db::ThreadRow { id: t.id.clone(), cwd: t.workspace.clone(), title: t.title.clone(), updated: t.updated }).collect());
    build(all)
}

fn timestamp_ms(raw: u64) -> u64 {
    match raw {
        0..=999_999_999 => 0,
        1_000_000_000..=9_999_999_999 => raw * 1000,
        1_000_000_000_000_000_000.. => raw / 1_000_000,
        1_000_000_000_000_000.. => raw / 1000,
        _ => raw,
    }
}

pub fn visible_prompt(raw: &str) -> &str {
    let mut text = raw.trim();
    loop {
        let Some(tag) = ["environment_context", "environmentcontext", "pasted_content", "pastedcontent", "ide_opened_file", "system-reminder", "user_instructions"]
            .into_iter().find(|tag| text.strip_prefix('<').and_then(|s| s.strip_prefix(tag)).is_some_and(|tail| tail.starts_with(['>', ' ', '\n']))) else { break };
        let Some((_, rest)) = text.split_once(&format!("</{tag}>")) else { return "" };
        text = rest.trim();
    }
    if let Some((_,tail))=text.split_once("## My request:"){return tail.trim();}
    if text.starts_with("# AGENTS.md instructions") || text.starts_with("AGENTS.md instructions") {return "";}
    text
}

pub fn placeholder(title: &str) -> bool {
    let text = title.trim();
    text.is_empty() || text.starts_with('<') || ["new task", "new chat", "untitled", "untitled session", "untitled chat", "untitled task", "untitled conversation"]
        .iter().any(|label| text.eq_ignore_ascii_case(label))
}

fn recovered_title(id: &str, updated: u64) -> String {
    use std::io::{BufRead,BufReader,Read};
    use std::sync::{Mutex,LazyLock};
    static CACHE: LazyLock<Mutex<HashMap<String,(u64,String)>>> = LazyLock::new(Default::default);
    if let Ok(cache)=CACHE.lock() && let Some((stamp,title))=cache.get(id) && *stamp==updated {
        return title.clone();
    }
    let mut title=None;
    if !id.is_empty() && id.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'))
        && let Ok(file)=std::fs::File::open(crate::config::dir().join("sessions/v2").join(id).join("log.jsonl")) {
        for line in BufReader::new(file.take(96*1024)).lines().map_while(Result::ok){
            let Ok(msg)=serde_json::from_str::<serde_json::Value>(&line) else{continue};
            if msg["type"]!="user"{continue;}
            let prompt=visible_prompt(msg["data"]["text"].as_str().unwrap_or_default());
            if prompt.is_empty()||prompt.starts_with('<')||crate::memory::contains_secret(prompt){continue;}
            let short=crate::greet::short_title(prompt);
            if !placeholder(&short) && short != crate::i18n::tr("New task") {
                let greeting = short == crate::i18n::tr("Quick chat") || short == "Quick chat";
                title = Some(short);
                if !greeting { break; }
            }
        }
    }
    let name=title.unwrap_or_else(||format!("Session · {}",id.chars().rev().take(5).collect::<String>().chars().rev().collect::<String>()));
    if let Ok(mut cache)=CACHE.lock(){
        if cache.len()>=4096{cache.clear();}
        cache.insert(id.to_owned(),(updated,name.clone()));
    }
    name
}

fn build(threads: Vec<Thread>) -> Vec<Project> {
    let mut by: HashMap<String, Vec<Thread>> = HashMap::new();
    for mut t in threads {
        t.updated = timestamp_ms(t.updated);
        t.title = visible_prompt(&t.title).to_owned();
        if placeholder(&t.title) || t.title == crate::i18n::tr("New task") {
            t.title = recovered_title(&t.id,t.updated);
        }
        by.entry(t.workspace.clone()).or_default().push(t);
    }
    let mut projects: Vec<Project> = by
        .into_iter()
        .map(|(path, mut threads)| {
            threads.sort_by(|a, b| b.updated.cmp(&a.updated));
            let name = display_name(&path);
            Project { path, name, threads }
        })
        .filter(|p: &Project| !hidden().contains(&p.path))
        .collect();
    let hide = hidden();
    for path in known() {
        if !hide.contains(&path) && !projects.iter().any(|p| p.path == path) && std::path::Path::new(&path).is_dir() {
            let name = display_name(&path);
            projects.push(Project { path, name, threads: vec![] });
        }
    }
    projects.sort_by(|a, b| {
        let pa = crate::db::project_pinned(&a.path);
        let pb = crate::db::project_pinned(&b.path);
        pb.cmp(&pa).then(b.threads.first().map(|t| t.updated).cmp(&a.threads.first().map(|t| t.updated)))
    });
    projects
}

pub fn archived() -> std::collections::HashSet<String> {
    crate::db::pref("archived_threads").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

pub fn set_archived(id: &str, archive: bool) {
    let mut set = archived();
    if archive {
        set.insert(id.to_string());
    } else {
        set.remove(id);
    }
    let _ = crate::db::set_pref("archived_threads", serde_json::json!(set));
}

pub fn search_content(query: &str) -> std::collections::HashSet<String> {
    let mut hits = std::collections::HashSet::new();
    let q = query.to_lowercase();
    let Some(home) = dirs::home_dir() else { return hits };
    let Ok(rd) = std::fs::read_dir(home.join(".vouy/sessions/v2")) else { return hits };
    for e in rd.flatten() {
        let log = e.path().join("log.jsonl");
        use std::io::BufRead;
        let Ok(file) = std::fs::File::open(&log) else { continue };
        for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
            if !(line.contains("\"type\":\"user\"") || line.contains("\"type\":\"assistant\"")) {
                continue;
            }
            if line.to_lowercase().contains(&q) {
                hits.insert(e.file_name().to_string_lossy().to_string());
                break;
            }
        }
    }
    hits
}

pub fn hidden() -> Vec<String> {
    crate::db::pref("hidden_projects").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

pub fn set_hidden(path: &str, hide: bool) {
    if hide {
        let mut k = known();
        k.retain(|p| p != path);
        let _ = crate::db::set_pref("known_projects", serde_json::json!(k));
    }
    let mut list = hidden();
    list.retain(|p| p != path);
    if hide {
        list.push(path.to_string());
    }
    let _ = crate::db::set_pref("hidden_projects", serde_json::json!(list));
}

pub fn delete(id: &str) -> Result<(), String> {
    use std::io::Write;
    let home = dirs::home_dir().ok_or("no home folder")?;
    let line = serde_json::json!({"op": "del", "id": id, "ts": now_ms()}).to_string();
    let mut f = std::fs::OpenOptions::new().append(true).open(home.join(".vouy/sessions/v2/index.jsonl")).map_err(|e| e.to_string())?;
    f.write_all(crate::import::format_v2_event(&line[..line.len()-1]).as_bytes()).map_err(|e| e.to_string())
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn ago(ms: u64) -> String {
    let ms = timestamp_ms(ms);
    if ms == 0 { return String::new(); }
    let now = now_ms();
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..60 => crate::i18n::tr("now"),
        60..3600 => crate::tf!("{n}m", n = s / 60),
        3600..86400 => crate::tf!("{n}h", n = s / 3600),
        86400..2592000 => crate::tf!("{n}d", n = s / 86400),
        2592000..31536000 => format!("{}mo", s / 2592000),
        _ => format!("{}y", s / 31536000),
    }
}
