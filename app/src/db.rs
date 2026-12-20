#![allow(dead_code)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock};

use rusqlite::{Connection, params};
use serde_json::Value;

const LATEST: i64 = 7;

#[derive(Clone, PartialEq, Debug)]
pub struct GlideTaskRow {
    pub id: String,
    pub title: String,
    pub notes: String,
    pub status: String,
    pub driver: String,
    pub created_ms: u64,
    pub updated_ms: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct GlideActivityRow {
    pub id: i64,
    pub task_id: String,
    pub kind: String,
    pub summary: String,
    pub latency_ms: u64,
    pub ok: bool,
    pub ts_ms: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct MemoryRow {
    pub id: i64,
    pub scope: String,
    pub project_path: String,
    pub category: String,
    pub content: String,
    pub tags: String,
    pub enabled: bool,
    pub created_ms: u64,
    pub updated_ms: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ThreadRow {
    pub id: String,
    pub cwd: String,
    pub title: String,
    pub updated: u64,
}

#[derive(Clone, Default)]
struct ProjectRow {
    icon: Option<String>,
    color: u32,
    pinned: bool,
    last_used: u64,
}

#[derive(Default)]
struct Cache {
    prefs: HashMap<String, Value>,
    projects: HashMap<String, ProjectRow>,
    threads: Vec<ThreadRow>,
    drafts: HashMap<String, String>,
}

pub struct Store {
    conn: Mutex<Connection>,
    cache: RwLock<Cache>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn migrate(conn: &Connection, legacy: Option<&Path>) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_version(version INTEGER NOT NULL)")?;
    let mut version: i64 = conn.query_row("SELECT COALESCE(MAX(version), 0) FROM schema_version", [], |r| r.get(0))?;
    while version < LATEST {
        let tx = conn.unchecked_transaction()?;
        match version + 1 {
            1 => tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS prefs(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE IF NOT EXISTS projects(path TEXT PRIMARY KEY, icon TEXT, color INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0, last_used INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE IF NOT EXISTS threads(id TEXT PRIMARY KEY, cwd TEXT NOT NULL, title TEXT NOT NULL, updated INTEGER NOT NULL DEFAULT 0);
                 CREATE INDEX IF NOT EXISTS threads_cwd ON threads(cwd);
                 CREATE TABLE IF NOT EXISTS drafts(cwd TEXT PRIMARY KEY, text TEXT NOT NULL, updated INTEGER NOT NULL DEFAULT 0);",
            )?,
            2 => {
                if let Some(path) = legacy {
                    import_legacy(&tx, path)?;
                }
            }
            3 => tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS memories(
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    scope TEXT NOT NULL DEFAULT 'global',
                    project_path TEXT NOT NULL DEFAULT '',
                    category TEXT NOT NULL DEFAULT 'note',
                    content TEXT NOT NULL,
                    tags TEXT NOT NULL DEFAULT '',
                    enabled INTEGER NOT NULL DEFAULT 1,
                    created_ms INTEGER NOT NULL DEFAULT 0,
                    updated_ms INTEGER NOT NULL DEFAULT 0
                );
                CREATE INDEX IF NOT EXISTS memories_scope_project ON memories(scope, project_path);",
            )?,
            4 => tx.execute_batch(
                "CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(content, tags, content='memories', content_rowid='id');
                 CREATE TABLE IF NOT EXISTS memory_embeddings(memory_id INTEGER PRIMARY KEY, model TEXT NOT NULL, dim INTEGER NOT NULL, vec BLOB NOT NULL);
                 CREATE TABLE IF NOT EXISTS app_playbooks(id INTEGER PRIMARY KEY AUTOINCREMENT, app_id TEXT NOT NULL, quirk TEXT NOT NULL, confidence REAL NOT NULL DEFAULT 1.0, updated_ms INTEGER NOT NULL);
                 CREATE TABLE IF NOT EXISTS compiled_macros(id TEXT PRIMARY KEY, trigger_phrase TEXT NOT NULL, app_scope TEXT NOT NULL DEFAULT '', steps_json TEXT NOT NULL, run_count INTEGER NOT NULL DEFAULT 0, avg_ms INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL);
                 CREATE TABLE IF NOT EXISTS action_log(id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, space TEXT NOT NULL, step_json TEXT NOT NULL, before_dom_hash TEXT NOT NULL, undo_json TEXT, ts_ms INTEGER NOT NULL);",
            )?,
            5 => tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS spaces(id TEXT PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL, config_json TEXT NOT NULL, last_used_ms INTEGER NOT NULL DEFAULT 0);",
            )?,
            6 => tx.execute_batch(crate::attention::SCHEMA_SQL)?,
            7 => tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS glide_tasks(
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    notes TEXT NOT NULL DEFAULT '',
                    status TEXT NOT NULL DEFAULT 'idle',
                    driver TEXT NOT NULL DEFAULT 'hybrid',
                    created_ms INTEGER NOT NULL DEFAULT 0,
                    updated_ms INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS glide_task_activity(
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    task_id TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    summary TEXT NOT NULL,
                    latency_ms INTEGER NOT NULL DEFAULT 0,
                    ok INTEGER NOT NULL DEFAULT 1,
                    ts_ms INTEGER NOT NULL DEFAULT 0
                );
                CREATE INDEX IF NOT EXISTS glide_activity_task_ts ON glide_task_activity(task_id, ts_ms DESC);
                CREATE TABLE IF NOT EXISTS glide_feedback(
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    task_id TEXT NOT NULL,
                    positive INTEGER NOT NULL,
                    note TEXT NOT NULL DEFAULT '',
                    ts_ms INTEGER NOT NULL DEFAULT 0
                );",
            )?,
            _ => {}
        }
        tx.execute("DELETE FROM schema_version", [])?;
        tx.execute("INSERT INTO schema_version(version) VALUES(?1)", [version + 1])?;
        tx.commit()?;
        version += 1;
    }
    Ok(())
}

fn import_legacy(conn: &Connection, path: &Path) -> rusqlite::Result<()> {
    let Some(v) = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return Ok(()) };
    let Some(map) = v.as_object() else { return Ok(()) };
    for key in ["onboarded", "notifications", "language"] {
        if let Some(value) = map.get(key) {
            conn.execute("INSERT OR IGNORE INTO prefs(key, value) VALUES(?1, ?2)", params![key, value.to_string()])?;
        }
    }
    if let Some(projects) = map.get("projects").and_then(Value::as_object) {
        for (p, style) in projects {
            let icon = style["icon"].as_str();
            let color = style["color"].as_u64().unwrap_or(0) as i64;
            conn.execute("INSERT OR IGNORE INTO projects(path, icon, color, pinned, last_used) VALUES(?1, ?2, ?3, 0, 0)", params![p, icon, color])?;
        }
    }
    Ok(())
}

fn load_cache(conn: &Connection) -> rusqlite::Result<Cache> {
    let mut cache = Cache::default();
    let mut st = conn.prepare("SELECT key, value FROM prefs")?;
    for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (k, v) = row?;
        if let Ok(v) = serde_json::from_str(&v) {
            cache.prefs.insert(k, v);
        }
    }
    let mut st = conn.prepare("SELECT path, icon, color, pinned, last_used FROM projects")?;
    for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, ProjectRow { icon: r.get(1)?, color: r.get::<_, i64>(2)? as u32, pinned: r.get::<_, i64>(3)? != 0, last_used: r.get::<_, i64>(4)? as u64 })))? {
        let (p, row) = row?;
        cache.projects.insert(p, row);
    }
    let mut st = conn.prepare("SELECT id, cwd, title, updated FROM threads ORDER BY updated DESC")?;
    for row in st.query_map([], |r| Ok(ThreadRow { id: r.get(0)?, cwd: r.get(1)?, title: r.get(2)?, updated: r.get::<_, i64>(3)? as u64 }))? {
        cache.threads.push(row?);
    }
    let mut st = conn.prepare("SELECT cwd, text FROM drafts")?;
    for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (k, v) = row?;
        cache.drafts.insert(k, v);
    }
    Ok(cache)
}

impl Store {
    pub fn open(path: &Path, legacy: Option<&Path>) -> rusqlite::Result<Store> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Store::with_connection(Connection::open(path)?, legacy)
    }

    pub fn memory() -> rusqlite::Result<Store> {
        Store::with_connection(Connection::open_in_memory()?, None)
    }

    fn with_connection(conn: Connection, legacy: Option<&Path>) -> rusqlite::Result<Store> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        conn.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
        migrate(&conn, legacy)?;
        let cache = load_cache(&conn)?;
        Ok(Store { conn: Mutex::new(conn), cache: RwLock::new(cache) })
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Cache> {
        self.cache.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Cache> {
        self.cache.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn pref(&self, key: &str) -> Option<Value> {
        self.read().prefs.get(key).cloned()
    }

    pub fn set_pref(&self, key: &str, value: Value) -> Result<(), String> {
        lock(&self.conn).execute("INSERT INTO prefs(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value.to_string()]).map_err(|e| e.to_string())?;
        self.write().prefs.insert(key.to_string(), value);
        Ok(())
    }

    pub fn project_style(&self, path: &str) -> (Option<String>, u32) {
        self.read().projects.get(path).map(|p| (p.icon.clone(), p.color)).unwrap_or((None, 0))
    }

    pub fn set_project_style(&self, path: &str, icon: Option<&str>, color: Option<u32>) -> Result<(), String> {
        let mut row = self.read().projects.get(path).cloned().unwrap_or_default();
        if let Some(i) = icon {
            row.icon = Some(i.to_string());
        }
        if let Some(c) = color {
            row.color = c;
        }
        lock(&self.conn)
            .execute(
                "INSERT INTO projects(path, icon, color, pinned, last_used) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(path) DO UPDATE SET icon=excluded.icon, color=excluded.color",
                params![path, row.icon, row.color as i64, row.pinned as i64, row.last_used as i64],
            )
            .map_err(|e| e.to_string())?;
        self.write().projects.insert(path.to_string(), row);
        Ok(())
    }

    pub fn project_pinned(&self, path: &str) -> bool {
        self.read().projects.get(path).is_some_and(|p| p.pinned)
    }

    pub fn set_project_pinned(&self, path: &str, pinned: bool) -> Result<(), String> {
        let mut row = self.read().projects.get(path).cloned().unwrap_or_default();
        row.pinned = pinned;
        lock(&self.conn)
            .execute(
                "INSERT INTO projects(path, icon, color, pinned, last_used) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(path) DO UPDATE SET pinned=excluded.pinned",
                params![path, row.icon, row.color as i64, row.pinned as i64, row.last_used as i64],
            )
            .map_err(|e| e.to_string())?;
        self.write().projects.insert(path.to_string(), row);
        Ok(())
    }

    pub fn cached_threads(&self) -> Vec<ThreadRow> {
        self.read().threads.clone()
    }

    pub fn replace_threads(&self, mut rows: Vec<ThreadRow>) -> Result<(), String> {
        rows.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
        if self.read().threads == rows {
            return Ok(());
        }
        {
            let conn = lock(&self.conn);
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM threads", []).map_err(|e| e.to_string())?;
            {
                let mut st = tx.prepare("INSERT OR REPLACE INTO threads(id, cwd, title, updated) VALUES(?1, ?2, ?3, ?4)").map_err(|e| e.to_string())?;
                for r in &rows {
                    st.execute(params![r.id, r.cwd, r.title, r.updated as i64]).map_err(|e| e.to_string())?;
                }
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        self.write().threads = rows;
        Ok(())
    }

    pub fn delete_thread(&self, id: &str) -> Result<(), String> {
        lock(&self.conn)
            .execute("DELETE FROM threads WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        self.write().threads.retain(|r| r.id != id);
        Ok(())
    }

    pub fn draft(&self, cwd: &str) -> Option<String> {
        self.read().drafts.get(cwd).cloned()
    }

    pub fn set_draft(&self, cwd: &str, text: &str) -> Result<(), String> {
        if self.read().drafts.get(cwd).map(String::as_str) == Some(text) || (text.is_empty() && !self.read().drafts.contains_key(cwd)) {
            return Ok(());
        }
        if text.is_empty() {
            lock(&self.conn).execute("DELETE FROM drafts WHERE cwd=?1", [cwd]).map_err(|e| e.to_string())?;
            self.write().drafts.remove(cwd);
        } else {
            lock(&self.conn)
                .execute("INSERT INTO drafts(cwd, text, updated) VALUES(?1, ?2, ?3) ON CONFLICT(cwd) DO UPDATE SET text=excluded.text, updated=excluded.updated", params![cwd, text, now_ms() as i64])
                .map_err(|e| e.to_string())?;
            self.write().drafts.insert(cwd.to_string(), text.to_string());
        }
        Ok(())
    }

    pub fn list_memories(&self) -> Vec<MemoryRow> {
        let conn = lock(&self.conn);
        let Ok(mut st) = conn.prepare(
            "SELECT id, scope, project_path, category, content, tags, enabled, created_ms, updated_ms FROM memories ORDER BY updated_ms DESC, id DESC",
        ) else {
            return vec![];
        };
        st.query_map([], |r| {
            Ok(MemoryRow {
                id: r.get(0)?,
                scope: r.get(1)?,
                project_path: r.get(2)?,
                category: r.get(3)?,
                content: r.get(4)?,
                tags: r.get(5)?,
                enabled: r.get::<_, i64>(6)? != 0,
                created_ms: r.get::<_, i64>(7)? as u64,
                updated_ms: r.get::<_, i64>(8)? as u64,
            })
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    pub fn add_memory(&self, scope: &str, project_path: &str, category: &str, content: &str, tags: &str) -> Result<MemoryRow, String> {
        let now = now_ms();
        let conn = lock(&self.conn);
        conn.execute(
            "INSERT INTO memories(scope, project_path, category, content, tags, enabled, created_ms, updated_ms) VALUES(?1, ?2, ?3, ?4, ?5, 1, ?6, ?7)",
            params![scope, project_path, category, content, tags, now as i64, now as i64],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        Ok(MemoryRow {
            id,
            scope: scope.to_string(),
            project_path: project_path.to_string(),
            category: category.to_string(),
            content: content.to_string(),
            tags: tags.to_string(),
            enabled: true,
            created_ms: now,
            updated_ms: now,
        })
    }

    pub fn update_memory(&self, id: i64, content: &str, category: Option<&str>, tags: Option<&str>) -> Result<(), String> {
        let now = now_ms();
        let conn = lock(&self.conn);
        match (category, tags) {
            (Some(c), Some(t)) => conn.execute(
                "UPDATE memories SET content=?1, category=?2, tags=?3, updated_ms=?4 WHERE id=?5",
                params![content, c, t, now as i64, id],
            ),
            (Some(c), None) => conn.execute(
                "UPDATE memories SET content=?1, category=?2, updated_ms=?3 WHERE id=?4",
                params![content, c, now as i64, id],
            ),
            (None, Some(t)) => conn.execute(
                "UPDATE memories SET content=?1, tags=?2, updated_ms=?3 WHERE id=?4",
                params![content, t, now as i64, id],
            ),
            (None, None) => conn.execute(
                "UPDATE memories SET content=?1, updated_ms=?2 WHERE id=?3",
                params![content, now as i64, id],
            ),
        }
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_memory_enabled(&self, id: i64, enabled: bool) -> Result<(), String> {
        lock(&self.conn)
            .execute(
                "UPDATE memories SET enabled=?1, updated_ms=?2 WHERE id=?3",
                params![enabled as i64, now_ms() as i64, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_memory(&self, id: i64) -> Result<(), String> {
        lock(&self.conn)
            .execute("DELETE FROM memories WHERE id=?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

static STORE: OnceLock<Store> = OnceLock::new();

fn store() -> &'static Store {
    STORE.get_or_init(|| {
        let dir = crate::config::dir();
        Store::open(&dir.join("vouy.db"), Some(&dir.join("app.json"))).or_else(|_| Store::memory()).expect("in-memory database")
    })
}

pub fn init() {
    store();
}

pub fn pref(key: &str) -> Option<Value> {
    store().pref(key)
}

pub fn set_pref(key: &str, value: Value) -> Result<(), String> {
    store().set_pref(key, value)
}

pub fn project_style(path: &str) -> (Option<String>, u32) {
    store().project_style(path)
}

pub fn set_project_style(path: &str, icon: Option<&str>, color: Option<u32>) -> Result<(), String> {
    store().set_project_style(path, icon, color)
}

pub fn project_pinned(path: &str) -> bool {
    store().project_pinned(path)
}

pub fn set_project_pinned(path: &str, pinned: bool) -> Result<(), String> {
    store().set_project_pinned(path, pinned)
}

pub fn cached_threads() -> Vec<ThreadRow> {
    store().cached_threads()
}

pub fn replace_threads(rows: Vec<ThreadRow>) -> Result<(), String> {
    store().replace_threads(rows)
}

pub fn delete_thread(id: &str) {
    let _ = store().delete_thread(id);
}

pub fn draft(cwd: &str) -> Option<String> {
    store().draft(cwd)
}

pub fn set_draft(cwd: &str, text: &str) -> Result<(), String> {
    store().set_draft(cwd, text)
}

pub fn list_memories() -> Vec<MemoryRow> {
    store().list_memories()
}

pub fn add_memory(scope: &str, project_path: &str, category: &str, content: &str, tags: &str) -> Result<MemoryRow, String> {
    store().add_memory(scope, project_path, category, content, tags)
}

pub fn update_memory(id: i64, content: &str, category: Option<&str>, tags: Option<&str>) -> Result<(), String> {
    store().update_memory(id, content, category, tags)
}

pub fn set_memory_enabled(id: i64, enabled: bool) -> Result<(), String> {
    store().set_memory_enabled(id, enabled)
}

pub fn delete_memory(id: i64) -> Result<(), String> {
    store().delete_memory(id)
}

pub fn list_spaces() -> Vec<(String, String, String, String)> {
    let conn = lock(&store().conn);
    let Ok(mut stmt) = conn.prepare("SELECT id, kind, name, config_json FROM spaces ORDER BY last_used_ms DESC") else {
        return Vec::new();
    };
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .ok()
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

pub fn upsert_space(id: &str, kind: &str, name: &str, config_json: &str) -> rusqlite::Result<()> {
    let conn = lock(&store().conn);
    conn.execute(
        "INSERT INTO spaces(id, kind, name, config_json, last_used_ms) VALUES(?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET kind=excluded.kind, name=excluded.name, config_json=excluded.config_json, last_used_ms=excluded.last_used_ms",
        params![id, kind, name, config_json, now_ms()],
    )?;
    Ok(())
}

pub fn save_compiled_macro(id: &str, trigger: &str, app_scope: &str, steps_json: &str, avg_ms: u64) -> rusqlite::Result<()> {
    let conn = lock(&store().conn);
    conn.execute(
        "INSERT INTO compiled_macros(id, trigger_phrase, app_scope, steps_json, run_count, avg_ms, created_ms)
         VALUES(?1, ?2, ?3, ?4, 1, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET steps_json=excluded.steps_json, run_count=run_count+1, avg_ms=excluded.avg_ms",
        params![id, trigger, app_scope, steps_json, avg_ms, now_ms()],
    )?;
    Ok(())
}

pub fn log_action(session_id: &str, space: &str, step_json: &str, before_dom_hash: &str, undo_json: Option<&str>) -> rusqlite::Result<()> {
    let conn = lock(&store().conn);
    conn.execute(
        "INSERT INTO action_log(session_id, space, step_json, before_dom_hash, undo_json, ts_ms) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        params![session_id, space, step_json, before_dom_hash, undo_json, now_ms()],
    )?;
    Ok(())
}

fn scrub_secret_text(input: &str) -> String {
    if crate::memory::contains_secret(input) {
        "[redacted sensitive content]".into()
    } else {
        input.chars().take(512).collect()
    }
}

impl Store {
    pub fn glide_upsert_task(&self, id: &str, title: &str, notes: &str, status: &str, driver: &str) -> rusqlite::Result<()> {
        let safe_title = scrub_secret_text(title);
        let safe_notes = scrub_secret_text(notes);
        let ts = now_ms() as i64;
        let conn = lock(&self.conn);
        conn.execute(
            "INSERT INTO glide_tasks(id, title, notes, status, driver, created_ms, updated_ms)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT(id) DO UPDATE SET title=excluded.title, notes=excluded.notes, status=excluded.status, driver=excluded.driver, updated_ms=excluded.updated_ms",
            params![id, safe_title, safe_notes, status, driver, ts],
        )?;
        Ok(())
    }

    pub fn glide_latest_task(&self) -> Option<GlideTaskRow> {
        let conn = lock(&self.conn);
        conn.query_row(
            "SELECT id, title, notes, status, driver, created_ms, updated_ms FROM glide_tasks ORDER BY updated_ms DESC LIMIT 1",
            [],
            |r| {
                Ok(GlideTaskRow {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    notes: r.get(2)?,
                    status: r.get(3)?,
                    driver: r.get(4)?,
                    created_ms: r.get::<_, i64>(5)? as u64,
                    updated_ms: r.get::<_, i64>(6)? as u64,
                })
            },
        )
        .ok()
    }

    pub fn glide_log_activity(&self, task_id: &str, kind: &str, summary: &str, latency_ms: u64, ok: bool) -> rusqlite::Result<()> {
        let safe_summary = scrub_secret_text(summary);
        let conn = lock(&self.conn);
        conn.execute(
            "INSERT INTO glide_task_activity(task_id, kind, summary, latency_ms, ok, ts_ms) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![task_id, kind, safe_summary, latency_ms as i64, i64::from(ok), now_ms() as i64],
        )?;
        Ok(())
    }

    pub fn glide_recent_activity(&self, task_id: &str, limit: usize) -> Vec<GlideActivityRow> {
        let conn = lock(&self.conn);
        let Ok(mut stmt) = conn.prepare(
            "SELECT id, task_id, kind, summary, latency_ms, ok, ts_ms FROM glide_task_activity WHERE task_id=?1 ORDER BY id DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let mut rows: Vec<GlideActivityRow> = stmt
            .query_map(params![task_id, limit.clamp(1, 50) as i64], |r| {
                Ok(GlideActivityRow {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    kind: r.get(2)?,
                    summary: r.get(3)?,
                    latency_ms: r.get::<_, i64>(4)? as u64,
                    ok: r.get::<_, i64>(5)? != 0,
                    ts_ms: r.get::<_, i64>(6)? as u64,
                })
            })
            .ok()
            .map(|it| it.filter_map(Result::ok).collect())
            .unwrap_or_default();
        rows.reverse();
        rows
    }

    pub fn glide_record_feedback(&self, task_id: &str, positive: bool, note: &str) -> rusqlite::Result<()> {
        let safe_note = scrub_secret_text(note);
        let conn = lock(&self.conn);
        conn.execute(
            "INSERT INTO glide_feedback(task_id, positive, note, ts_ms) VALUES(?1, ?2, ?3, ?4)",
            params![task_id, i64::from(positive), safe_note, now_ms() as i64],
        )?;
        Ok(())
    }
}

pub fn glide_upsert_task(id: &str, title: &str, notes: &str, status: &str, driver: &str) {
    let _ = store().glide_upsert_task(id, title, notes, status, driver);
}

pub fn glide_latest_task() -> Option<GlideTaskRow> {
    store().glide_latest_task()
}

pub fn glide_log_activity(task_id: &str, kind: &str, summary: &str, latency_ms: u64, ok: bool) {
    let _ = store().glide_log_activity(task_id, kind, summary, latency_ms, ok);
}

pub fn glide_recent_activity(task_id: &str, limit: usize) -> Vec<GlideActivityRow> {
    store().glide_recent_activity(task_id, limit)
}

pub fn glide_record_feedback(task_id: &str, positive: bool, note: &str) {
    let _ = store().glide_record_feedback(task_id, positive, note);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vouy-db-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prefs_persist_across_reopen() {
        let dir = temp("prefs");
        let path = dir.join("v.db");
        {
            let s = Store::open(&path, None).unwrap();
            assert_eq!(s.pref("onboarded"), None);
            s.set_pref("onboarded", json!(true)).unwrap();
            s.set_pref("language", json!("fr")).unwrap();
            s.set_pref("language", json!("de")).unwrap();
        }
        let s = Store::open(&path, None).unwrap();
        assert_eq!(s.pref("onboarded"), Some(json!(true)));
        assert_eq!(s.pref("language"), Some(json!("de")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn imports_legacy_app_json_once() {
        let dir = temp("legacy");
        let legacy = dir.join("app.json");
        std::fs::write(&legacy, r#"{"onboarded":true,"notifications":false,"language":"es","projects":{"/a":{"icon":"bolt","color":16730412},"/b":{"color":5}}}"#).unwrap();
        let path = dir.join("v.db");
        {
            let s = Store::open(&path, Some(&legacy)).unwrap();
            assert_eq!(s.pref("notifications"), Some(json!(false)));
            assert_eq!(s.pref("language"), Some(json!("es")));
            assert_eq!(s.project_style("/a"), (Some("bolt".to_string()), 16730412));
            assert_eq!(s.project_style("/b"), (None, 5));
            s.set_pref("notifications", json!(true)).unwrap();
        }
        std::fs::write(&legacy, r#"{"notifications":false}"#).unwrap();
        let s = Store::open(&path, Some(&legacy)).unwrap();
        assert_eq!(s.pref("notifications"), Some(json!(true)));
        assert!(legacy.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn project_style_updates_partially() {
        let dir = temp("style");
        let path = dir.join("v.db");
        {
            let s = Store::open(&path, None).unwrap();
            assert_eq!(s.project_style("/x"), (None, 0));
            s.set_project_style("/x", Some("cube"), None).unwrap();
            s.set_project_style("/x", None, Some(7)).unwrap();
            s.set_project_pinned("/x", true).unwrap();
            assert_eq!(s.project_style("/x"), (Some("cube".to_string()), 7));
        }
        let s = Store::open(&path, None).unwrap();
        assert_eq!(s.project_style("/x"), (Some("cube".to_string()), 7));
        assert!(s.project_pinned("/x"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn threads_cache_replaces_and_reloads() {
        let dir = temp("threads");
        let path = dir.join("v.db");
        let row = |id: &str, title: &str, updated: u64| ThreadRow { id: id.into(), cwd: "/w".into(), title: title.into(), updated };
        {
            let s = Store::open(&path, None).unwrap();
            s.replace_threads(vec![row("a", "One", 1), row("b", "Two", 2)]).unwrap();
            s.replace_threads(vec![row("a", "Renamed", 3), row("c", "Three", 1)]).unwrap();
            let got = s.cached_threads();
            assert_eq!(got.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        }
        let s = Store::open(&path, None).unwrap();
        let got = s.cached_threads();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].title, "Renamed");
        s.replace_threads(vec![]).unwrap();
        assert!(s.cached_threads().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn drafts_set_read_and_clear() {
        let dir = temp("drafts");
        let path = dir.join("v.db");
        {
            let s = Store::open(&path, None).unwrap();
            assert_eq!(s.draft("/w"), None);
            s.set_draft("/w", "hello").unwrap();
            assert_eq!(s.draft("/w").as_deref(), Some("hello"));
        }
        let s = Store::open(&path, None).unwrap();
        assert_eq!(s.draft("/w").as_deref(), Some("hello"));
        s.set_draft("/w", "").unwrap();
        assert_eq!(s.draft("/w"), None);
        let s = Store::open(&path, None).unwrap();
        assert_eq!(s.draft("/w"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn glide_tasks_activity_and_secret_scrubbing_persist() {
        let dir = temp("glide-tasks");
        let path = dir.join("v.db");
        {
            let s = Store::open(&path, None).unwrap();
            s.glide_upsert_task("t1", "Open Calculator", "Check 125% DPI", "running", "hybrid").unwrap();
            s.glide_log_activity("t1", "action", "Clicked 7", 14, true).unwrap();
            // Secret tokens must be scrubbed before persisting
            s.glide_log_activity("t1", "note", "sk-ant-api03-secretvalue1234567890", 0, true).unwrap();
            s.glide_record_feedback("t1", true, "fast").unwrap();
        }
        let s = Store::open(&path, None).unwrap();
        let task = s.glide_latest_task().expect("task persisted");
        assert_eq!(task.id, "t1");
        assert_eq!(task.title, "Open Calculator");
        let acts = s.glide_recent_activity("t1", 10);
        assert_eq!(acts.len(), 2);
        assert_eq!(acts[0].summary, "Clicked 7");
        assert_eq!(acts[1].summary, "[redacted sensitive content]");
        let _ = std::fs::remove_dir_all(dir);
    }
}
