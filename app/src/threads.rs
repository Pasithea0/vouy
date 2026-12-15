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

pub fn persist_title(id: &str, workspace: &str, title: &str) {
    let clean = title.trim();
    if id.is_empty() || clean.is_empty() {
        return;
    }
    let Some(home) = dirs::home_dir() else { return };
    let idx = home.join(".vouy/sessions/v2/index.jsonl");
    if let Some(parent) = idx.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let line = serde_json::json!({
        "id": id,
        "role": "root",
        "title": clean,
        "workspace": workspace,
        "updated": now,
    })
    .to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&idx) {
        use std::io::Write;
        let _ = writeln!(f, "{line}");
    }
    let mut rows = crate::db::cached_threads();
    if let Some(existing) = rows.iter_mut().find(|r| r.id == id) {
        existing.title = clean.to_string();
        existing.updated = now;
    } else {
        rows.push(crate::db::ThreadRow {
            id: id.to_string(),
            cwd: workspace.to_string(),
            title: clean.to_string(),
            updated: now,
        });
    }
    let _ = crate::db::replace_threads(rows);
}

pub fn load() -> Vec<Project> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let text = match std::fs::read_to_string(home.join(".vouy/sessions/v2/index.jsonl")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return cached(),
    };
    let mut rows: HashMap<String, Thread> = HashMap::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let id = v["id"].as_str().unwrap_or_default().to_string();
        if id.is_empty() {
            continue;
        }
        if v["op"].as_str() == Some("del") {
            rows.remove(&id);
            continue;
        }
        if v["role"].as_str().is_some_and(|r| r != "root") {
            continue;
        }
        let title = v["title"].as_str().unwrap_or_default().to_string();
        let workspace = v["workspace"].as_str().unwrap_or_default().to_string();
        if workspace.contains("/.vouy/internal")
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
    let all: Vec<Thread> = rows.into_values().collect();
    let _ = crate::db::replace_threads(all.iter().map(|t| crate::db::ThreadRow { id: t.id.clone(), cwd: t.workspace.clone(), title: t.title.clone(), updated: t.updated }).collect());
    build(all)
}

fn build(threads: Vec<Thread>) -> Vec<Project> {
    let mut by: HashMap<String, Vec<Thread>> = HashMap::new();
    for mut t in threads {
        if t.title.is_empty() {
            t.title = crate::i18n::tr("Untitled");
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
        let Ok(text) = std::fs::read_to_string(&log) else { continue };
        for line in text.lines() {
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
    f.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn ago(ms: u64) -> String {
    let now = now_ms();
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..60 => crate::i18n::tr("now"),
        60..3600 => crate::tf!("{n}m", n = s / 60),
        3600..86400 => crate::tf!("{n}h", n = s / 3600),
        _ => crate::tf!("{n}d", n = s / 86400),
    }
}
