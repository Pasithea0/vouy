#[cfg(test)]
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use rusqlite::{Connection, params};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttentionPage {
    pub id: i64,
    pub title: String,
    pub icon: String,
    pub parent_id: Option<i64>,
    pub content_md: String,
    pub pinned: bool,
    pub updated_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttentionTask {
    pub id: i64,
    pub title: String,
    pub status: String,   // "todo" | "in_progress" | "done"
    pub priority: String, // "low" | "medium" | "high" | "urgent"
    pub page_id: Option<i64>,
    pub due_date: String,
    pub tags: String,
    pub notes: String,
    pub created_by: String, // "user" | "agent"
    pub updated_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttentionDb {
    pub id: i64,
    pub name: String,
    pub columns_json: String,
    pub view_mode: String, // "table" | "board"
}

impl AttentionDb {
    pub fn columns(&self) -> Vec<String> {
        serde_json::from_str::<Vec<String>>(&self.columns_json)
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec!["Item".into(), "Owner".into(), "Status".into()])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttentionRow {
    pub id: i64,
    pub db_id: i64,
    pub cells_json: String,
    pub status: String,
    pub updated_ms: u64,
}

impl AttentionRow {
    pub fn cells(&self) -> Vec<String> {
        serde_json::from_str::<Vec<String>>(&self.cells_json).unwrap_or_default()
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS attention_pages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    icon TEXT NOT NULL DEFAULT 'file',
    parent_id INTEGER,
    content_md TEXT NOT NULL DEFAULT '',
    pinned INTEGER NOT NULL DEFAULT 0,
    updated_ms INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS attention_tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'todo',
    priority TEXT NOT NULL DEFAULT 'medium',
    page_id INTEGER,
    due_date TEXT NOT NULL DEFAULT '',
    tags TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    created_by TEXT NOT NULL DEFAULT 'user',
    updated_ms INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS attention_databases (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    columns_json TEXT NOT NULL DEFAULT '[\"Item\",\"Owner\",\"Status\"]',
    view_mode TEXT NOT NULL DEFAULT 'table'
);
CREATE TABLE IF NOT EXISTS attention_rows (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    db_id INTEGER NOT NULL,
    cells_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'Todo',
    updated_ms INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS attention_rows_db ON attention_rows(db_id);
";

fn init_conn(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(Duration::from_secs(3))?;
    conn.execute_batch("PRAGMA journal_mode=WAL;")?;
    conn.execute_batch(SCHEMA_SQL)?;
    // Clean up any legacy auto-seeded sample rows so an empty workspace stays genuinely empty
    let _ = conn.execute(
        "DELETE FROM attention_tasks WHERE title IN ('Review today''s top priorities', 'Organize project notes into a page')",
        [],
    );
    let _ = conn.execute(
        "DELETE FROM attention_pages WHERE title = 'Welcome to My Attention'",
        [],
    );
    let _ = conn.execute(
        "DELETE FROM attention_databases WHERE name = 'Project Tracker'",
        [],
    );
    Ok(())
}

static CONN: OnceLock<Mutex<Connection>> = OnceLock::new();

fn open_default() -> Connection {
    let dir = crate::config::dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("vouy.db");
    let conn = Connection::open(&path)
        .or_else(|_| Connection::open_in_memory())
        .expect("attention sqlite");
    let _ = init_conn(&conn);
    conn
}

fn with_conn<T>(f: impl FnOnce(&Connection) -> T) -> T {
    let m = CONN.get_or_init(|| Mutex::new(open_default()));
    let guard = m.lock().unwrap_or_else(|e| e.into_inner());
    f(&guard)
}

#[cfg(test)]
fn open_at(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("open test attention db");
    init_conn(&conn).expect("init test attention db");
    conn
}

// ---------------------------------------------------------------------------
// Tasks CRUD
// ---------------------------------------------------------------------------

pub fn list_tasks() -> Vec<AttentionTask> {
    with_conn(list_tasks_in)
}

fn list_tasks_in(conn: &Connection) -> Vec<AttentionTask> {
    let Ok(mut st) = conn.prepare(
        "SELECT id, title, status, priority, page_id, due_date, tags, notes, created_by, updated_ms \
         FROM attention_tasks \
         ORDER BY CASE status WHEN 'in_progress' THEN 0 WHEN 'todo' THEN 1 ELSE 2 END, \
                  CASE priority WHEN 'urgent' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, \
                  updated_ms DESC",
    ) else {
        return vec![];
    };
    st.query_map([], |r| {
        Ok(AttentionTask {
            id: r.get(0)?,
            title: r.get(1)?,
            status: r.get(2)?,
            priority: r.get(3)?,
            page_id: r.get(4)?,
            due_date: r.get(5)?,
            tags: r.get(6)?,
            notes: r.get(7)?,
            created_by: r.get(8)?,
            updated_ms: r.get::<_, i64>(9)?.max(0) as u64,
        })
    })
    .ok()
    .map(|iter| iter.flatten().collect())
    .unwrap_or_default()
}

pub fn add_task(
    title: &str,
    priority: &str,
    due_date: &str,
    tags: &str,
    notes: &str,
    page_id: Option<i64>,
    created_by: &str,
) -> Result<AttentionTask, String> {
    with_conn(|c| add_task_in(c, title, priority, due_date, tags, notes, page_id, created_by))
}

fn norm_priority(p: &str) -> &'static str {
    match p.trim().to_ascii_lowercase().as_str() {
        "urgent" => "urgent",
        "high" => "high",
        "low" => "low",
        _ => "medium",
    }
}

fn norm_status(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "in_progress" | "in progress" | "doing" => "in_progress",
        "done" | "completed" | "complete" => "done",
        _ => "todo",
    }
}

fn add_task_in(
    conn: &Connection,
    title: &str,
    priority: &str,
    due_date: &str,
    tags: &str,
    notes: &str,
    page_id: Option<i64>,
    created_by: &str,
) -> Result<AttentionTask, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("Task title is required".into());
    }
    let prio = norm_priority(priority);
    let creator = if created_by == "agent" { "agent" } else { "user" };
    let ts = now_ms();
    conn.execute(
        "INSERT INTO attention_tasks(title, status, priority, page_id, due_date, tags, notes, created_by, updated_ms) \
         VALUES(?1, 'todo', ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![title, prio, page_id, due_date.trim(), tags.trim(), notes.trim(), creator, ts as i64],
    )
    .map_err(|e| e.to_string())?;
    let id = conn.last_insert_rowid();
    Ok(AttentionTask {
        id,
        title: title.to_string(),
        status: "todo".into(),
        priority: prio.into(),
        page_id,
        due_date: due_date.trim().to_string(),
        tags: tags.trim().to_string(),
        notes: notes.trim().to_string(),
        created_by: creator.into(),
        updated_ms: ts,
    })
}

#[allow(dead_code)]
pub fn update_task(
    id: i64,
    title: Option<&str>,
    status: Option<&str>,
    priority: Option<&str>,
    due_date: Option<&str>,
    tags: Option<&str>,
    notes: Option<&str>,
) -> Result<(), String> {
    with_conn(|c| update_task_in(c, id, title, status, priority, due_date, tags, notes))
}

fn update_task_in(
    conn: &Connection,
    id: i64,
    title: Option<&str>,
    status: Option<&str>,
    priority: Option<&str>,
    due_date: Option<&str>,
    tags: Option<&str>,
    notes: Option<&str>,
) -> Result<(), String> {
    let ts = now_ms() as i64;
    if let Some(t) = title {
        let trimmed = t.trim();
        if trimmed.is_empty() {
            return Err("Task title cannot be empty".into());
        }
        conn.execute("UPDATE attention_tasks SET title = ?1, updated_ms = ?2 WHERE id = ?3", params![trimmed, ts, id])
            .map_err(|e| e.to_string())?;
    }
    if let Some(s) = status {
        conn.execute("UPDATE attention_tasks SET status = ?1, updated_ms = ?2 WHERE id = ?3", params![norm_status(s), ts, id])
            .map_err(|e| e.to_string())?;
    }
    if let Some(p) = priority {
        conn.execute("UPDATE attention_tasks SET priority = ?1, updated_ms = ?2 WHERE id = ?3", params![norm_priority(p), ts, id])
            .map_err(|e| e.to_string())?;
    }
    if let Some(d) = due_date {
        conn.execute("UPDATE attention_tasks SET due_date = ?1, updated_ms = ?2 WHERE id = ?3", params![d.trim(), ts, id])
            .map_err(|e| e.to_string())?;
    }
    if let Some(tg) = tags {
        conn.execute("UPDATE attention_tasks SET tags = ?1, updated_ms = ?2 WHERE id = ?3", params![tg.trim(), ts, id])
            .map_err(|e| e.to_string())?;
    }
    if let Some(n) = notes {
        conn.execute("UPDATE attention_tasks SET notes = ?1, updated_ms = ?2 WHERE id = ?3", params![n.trim(), ts, id])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn cycle_task_status(id: i64) -> Result<String, String> {
    with_conn(|c| cycle_task_status_in(c, id))
}

fn cycle_task_status_in(conn: &Connection, id: i64) -> Result<String, String> {
    let cur: String = conn
        .query_row("SELECT status FROM attention_tasks WHERE id = ?1", [id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let next = match cur.as_str() {
        "todo" => "in_progress",
        "in_progress" => "done",
        _ => "todo",
    };
    conn.execute(
        "UPDATE attention_tasks SET status = ?1, updated_ms = ?2 WHERE id = ?3",
        params![next, now_ms() as i64, id],
    )
    .map_err(|e| e.to_string())?;
    Ok(next.to_string())
}

pub fn toggle_task_done(id: i64) -> Result<String, String> {
    with_conn(|c| toggle_task_done_in(c, id))
}

fn toggle_task_done_in(conn: &Connection, id: i64) -> Result<String, String> {
    let cur: String = conn
        .query_row("SELECT status FROM attention_tasks WHERE id = ?1", [id], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let next = if cur == "done" { "todo" } else { "done" };
    conn.execute(
        "UPDATE attention_tasks SET status = ?1, updated_ms = ?2 WHERE id = ?3",
        params![next, now_ms() as i64, id],
    )
    .map_err(|e| e.to_string())?;
    Ok(next.to_string())
}

pub fn delete_task(id: i64) -> Result<(), String> {
    with_conn(|c| {
        c.execute("DELETE FROM attention_tasks WHERE id = ?1", [id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

// ---------------------------------------------------------------------------
// Pages CRUD
// ---------------------------------------------------------------------------

pub fn list_pages() -> Vec<AttentionPage> {
    with_conn(list_pages_in)
}

fn list_pages_in(conn: &Connection) -> Vec<AttentionPage> {
    let Ok(mut st) = conn.prepare(
        "SELECT id, title, icon, parent_id, content_md, pinned, updated_ms \
         FROM attention_pages ORDER BY pinned DESC, updated_ms DESC",
    ) else {
        return vec![];
    };
    st.query_map([], |r| {
        Ok(AttentionPage {
            id: r.get(0)?,
            title: r.get(1)?,
            icon: r.get(2)?,
            parent_id: r.get(3)?,
            content_md: r.get(4)?,
            pinned: r.get::<_, i64>(5)? != 0,
            updated_ms: r.get::<_, i64>(6)?.max(0) as u64,
        })
    })
    .ok()
    .map(|iter| iter.flatten().collect())
    .unwrap_or_default()
}

pub fn create_page(title: &str, icon: &str, content_md: &str, parent_id: Option<i64>) -> Result<AttentionPage, String> {
    with_conn(|c| create_page_in(c, title, icon, content_md, parent_id))
}

fn create_page_in(
    conn: &Connection,
    title: &str,
    icon: &str,
    content_md: &str,
    parent_id: Option<i64>,
) -> Result<AttentionPage, String> {
    let title = if title.trim().is_empty() { "Untitled" } else { title.trim() };
    let icon = if icon.trim().is_empty() { "file" } else { icon.trim() };
    let ts = now_ms();
    conn.execute(
        "INSERT INTO attention_pages(title, icon, parent_id, content_md, pinned, updated_ms) VALUES(?1, ?2, ?3, ?4, 0, ?5)",
        params![title, icon, parent_id, content_md, ts as i64],
    )
    .map_err(|e| e.to_string())?;
    let id = conn.last_insert_rowid();
    Ok(AttentionPage {
        id,
        title: title.to_string(),
        icon: icon.to_string(),
        parent_id,
        content_md: content_md.to_string(),
        pinned: false,
        updated_ms: ts,
    })
}

pub fn update_page(id: i64, title: Option<&str>, content_md: Option<&str>, pinned: Option<bool>) -> Result<(), String> {
    with_conn(|c| update_page_in(c, id, title, content_md, pinned))
}

fn update_page_in(
    conn: &Connection,
    id: i64,
    title: Option<&str>,
    content_md: Option<&str>,
    pinned: Option<bool>,
) -> Result<(), String> {
    let ts = now_ms() as i64;
    if let Some(t) = title {
        let trimmed = t.trim();
        if trimmed.is_empty() {
            return Err("Page title cannot be empty".into());
        }
        conn.execute("UPDATE attention_pages SET title = ?1, updated_ms = ?2 WHERE id = ?3", params![trimmed, ts, id])
            .map_err(|e| e.to_string())?;
    }
    if let Some(md) = content_md {
        conn.execute("UPDATE attention_pages SET content_md = ?1, updated_ms = ?2 WHERE id = ?3", params![md, ts, id])
            .map_err(|e| e.to_string())?;
    }
    if let Some(pin) = pinned {
        conn.execute("UPDATE attention_pages SET pinned = ?1, updated_ms = ?2 WHERE id = ?3", params![i64::from(pin), ts, id])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn delete_page(id: i64) -> Result<(), String> {
    with_conn(|c| {
        c.execute("DELETE FROM attention_pages WHERE id = ?1", [id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

// ---------------------------------------------------------------------------
// Databases & Rows CRUD
// ---------------------------------------------------------------------------

pub fn list_dbs() -> Vec<AttentionDb> {
    with_conn(list_dbs_in)
}

fn list_dbs_in(conn: &Connection) -> Vec<AttentionDb> {
    let Ok(mut st) = conn.prepare("SELECT id, name, columns_json, view_mode FROM attention_databases ORDER BY id ASC") else {
        return vec![];
    };
    st.query_map([], |r| {
        Ok(AttentionDb {
            id: r.get(0)?,
            name: r.get(1)?,
            columns_json: r.get(2)?,
            view_mode: r.get(3)?,
        })
    })
    .ok()
    .map(|iter| iter.flatten().collect())
    .unwrap_or_default()
}

pub fn create_db(name: &str, columns: &[String], view_mode: &str) -> Result<AttentionDb, String> {
    with_conn(|c| create_db_in(c, name, columns, view_mode))
}

fn create_db_in(conn: &Connection, name: &str, columns: &[String], view_mode: &str) -> Result<AttentionDb, String> {
    let name = if name.trim().is_empty() { "Untitled Database" } else { name.trim() };
    let cols: Vec<String> = if columns.is_empty() {
        vec!["Item".into(), "Owner".into(), "Status".into()]
    } else {
        columns.to_vec()
    };
    let cols_json = serde_json::to_string(&cols).unwrap_or_else(|_| r#"["Item","Owner","Status"]"#.into());
    let mode = if view_mode == "board" { "board" } else { "table" };
    conn.execute(
        "INSERT INTO attention_databases(name, columns_json, view_mode) VALUES(?1, ?2, ?3)",
        params![name, cols_json, mode],
    )
    .map_err(|e| e.to_string())?;
    let id = conn.last_insert_rowid();
    Ok(AttentionDb {
        id,
        name: name.to_string(),
        columns_json: cols_json,
        view_mode: mode.to_string(),
    })
}

pub fn set_db_view_mode(db_id: i64, view_mode: &str) -> Result<(), String> {
    let mode = if view_mode == "board" { "board" } else { "table" };
    with_conn(|c| {
        c.execute("UPDATE attention_databases SET view_mode = ?1 WHERE id = ?2", params![mode, db_id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

pub fn list_rows(db_id: i64) -> Vec<AttentionRow> {
    with_conn(|c| list_rows_in(c, db_id))
}

fn list_rows_in(conn: &Connection, db_id: i64) -> Vec<AttentionRow> {
    let Ok(mut st) = conn.prepare(
        "SELECT id, db_id, cells_json, status, updated_ms FROM attention_rows WHERE db_id = ?1 ORDER BY id ASC",
    ) else {
        return vec![];
    };
    st.query_map([db_id], |r| {
        Ok(AttentionRow {
            id: r.get(0)?,
            db_id: r.get(1)?,
            cells_json: r.get(2)?,
            status: r.get(3)?,
            updated_ms: r.get::<_, i64>(4)?.max(0) as u64,
        })
    })
    .ok()
    .map(|iter| iter.flatten().collect())
    .unwrap_or_default()
}

pub fn add_row(db_id: i64, cells: &[String], status: &str) -> Result<AttentionRow, String> {
    with_conn(|c| add_row_in(c, db_id, cells, status))
}

fn add_row_in(conn: &Connection, db_id: i64, cells: &[String], status: &str) -> Result<AttentionRow, String> {
    let exists: bool = conn
        .query_row("SELECT 1 FROM attention_databases WHERE id = ?1", [db_id], |_| Ok(true))
        .unwrap_or(false);
    if !exists {
        return Err(format!("Database {db_id} not found"));
    }
    let cells_json = serde_json::to_string(cells).unwrap_or_else(|_| "[]".into());
    let status = if status.trim().is_empty() { "Todo" } else { status.trim() };
    let ts = now_ms();
    conn.execute(
        "INSERT INTO attention_rows(db_id, cells_json, status, updated_ms) VALUES(?1, ?2, ?3, ?4)",
        params![db_id, cells_json, status, ts as i64],
    )
    .map_err(|e| e.to_string())?;
    let id = conn.last_insert_rowid();
    Ok(AttentionRow {
        id,
        db_id,
        cells_json,
        status: status.to_string(),
        updated_ms: ts,
    })
}

pub fn update_row(row_id: i64, cells: Option<&[String]>, status: Option<&str>) -> Result<(), String> {
    with_conn(|c| update_row_in(c, row_id, cells, status))
}

fn update_row_in(conn: &Connection, row_id: i64, cells: Option<&[String]>, status: Option<&str>) -> Result<(), String> {
    let ts = now_ms() as i64;
    if let Some(c) = cells {
        let cells_json = serde_json::to_string(c).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "UPDATE attention_rows SET cells_json = ?1, updated_ms = ?2 WHERE id = ?3",
            params![cells_json, ts, row_id],
        )
        .map_err(|e| e.to_string())?;
    }
    if let Some(s) = status {
        conn.execute(
            "UPDATE attention_rows SET status = ?1, updated_ms = ?2 WHERE id = ?3",
            params![s.trim(), ts, row_id],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn delete_row(row_id: i64) -> Result<(), String> {
    with_conn(|c| {
        c.execute("DELETE FROM attention_rows WHERE id = ?1", [row_id])
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

// ---------------------------------------------------------------------------
// JSON serialization & Agent Tool handler
// ---------------------------------------------------------------------------

fn task_to_json(t: &AttentionTask) -> Value {
    json!({
        "id": t.id,
        "title": t.title,
        "status": t.status,
        "priority": t.priority,
        "page_id": t.page_id,
        "due_date": t.due_date,
        "tags": t.tags,
        "notes": t.notes,
        "created_by": t.created_by,
        "updated_ms": t.updated_ms,
    })
}

fn page_to_json(p: &AttentionPage) -> Value {
    json!({
        "id": p.id,
        "title": p.title,
        "icon": p.icon,
        "parent_id": p.parent_id,
        "content_md": p.content_md,
        "pinned": p.pinned,
        "updated_ms": p.updated_ms,
    })
}

fn db_to_json(d: &AttentionDb, rows: &[AttentionRow]) -> Value {
    json!({
        "id": d.id,
        "name": d.name,
        "columns": d.columns(),
        "view_mode": d.view_mode,
        "rows": rows.iter().map(|r| json!({
            "id": r.id,
            "db_id": r.db_id,
            "cells": r.cells(),
            "status": r.status,
            "updated_ms": r.updated_ms,
        })).collect::<Vec<_>>(),
    })
}

pub fn handle_agent_tool(args: &Value) -> Value {
    with_conn(|conn| handle_agent_tool_in(conn, args))
}

fn arg_i64(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

fn handle_agent_tool_in(conn: &Connection, args: &Value) -> Value {
    let action = args["action"].as_str().unwrap_or("summary").trim().to_ascii_lowercase();
    match action.as_str() {
        "summary" => {
            let tasks = list_tasks_in(conn);
            let pages = list_pages_in(conn);
            let dbs = list_dbs_in(conn);
            let done = tasks.iter().filter(|t| t.status == "done").count();
            json!({
                "ok": true,
                "tasks_total": tasks.len(),
                "tasks_done": done,
                "tasks_open": tasks.len().saturating_sub(done),
                "pages_count": pages.len(),
                "dbs_count": dbs.len(),
                "tasks": tasks.iter().take(20).map(task_to_json).collect::<Vec<_>>(),
                "pages": pages.iter().map(|p| json!({"id": p.id, "title": p.title, "pinned": p.pinned})).collect::<Vec<_>>(),
                "dbs": dbs.iter().map(|d| json!({"id": d.id, "name": d.name, "view_mode": d.view_mode})).collect::<Vec<_>>(),
            })
        }
        "list_tasks" => {
            let status_filter = args["status"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(norm_status);
            let tasks: Vec<Value> = list_tasks_in(conn)
                .into_iter()
                .filter(|t| status_filter.is_none_or(|f| t.status == f))
                .map(|t| task_to_json(&t))
                .collect();
            json!({ "ok": true, "tasks": tasks })
        }
        "add_task" => {
            let title = args["title"].as_str().unwrap_or("");
            let priority = args["priority"].as_str().unwrap_or("medium");
            let due_date = args["due_date"].as_str().unwrap_or("");
            let tags = args["tags"].as_str().unwrap_or("");
            let notes = args["notes"].as_str().unwrap_or("");
            let page_id = arg_i64(&args["page_id"]).filter(|&id| id > 0);
            let created_by = args["created_by"].as_str().unwrap_or("agent");
            match add_task_in(conn, title, priority, due_date, tags, notes, page_id, created_by) {
                Ok(t) => json!({ "ok": true, "task": task_to_json(&t) }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "update_task" => {
            let Some(id) = arg_i64(&args["id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid task id" });
            };
            match update_task_in(
                conn,
                id,
                args["title"].as_str(),
                args["status"].as_str(),
                args["priority"].as_str(),
                args["due_date"].as_str(),
                args["tags"].as_str(),
                args["notes"].as_str(),
            ) {
                Ok(()) => json!({ "ok": true, "id": id }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "toggle_task" => {
            let Some(id) = arg_i64(&args["id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid task id" });
            };
            match toggle_task_done_in(conn, id) {
                Ok(status) => json!({ "ok": true, "id": id, "status": status }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "delete_task" => {
            let Some(id) = arg_i64(&args["id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid task id" });
            };
            match conn.execute("DELETE FROM attention_tasks WHERE id = ?1", [id]) {
                Ok(_) => json!({ "ok": true, "id": id }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            }
        }
        "list_pages" => {
            let pages: Vec<Value> = list_pages_in(conn).iter().map(page_to_json).collect();
            json!({ "ok": true, "pages": pages })
        }
        "create_page" => {
            let title = args["title"].as_str().unwrap_or("Untitled");
            let icon = args["icon"].as_str().unwrap_or("file");
            let content = args["content_md"].as_str().or_else(|| args["content"].as_str()).unwrap_or("");
            let parent_id = arg_i64(&args["parent_id"]).filter(|&id| id > 0);
            match create_page_in(conn, title, icon, content, parent_id) {
                Ok(p) => json!({ "ok": true, "page": page_to_json(&p) }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "update_page" => {
            let Some(id) = arg_i64(&args["id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid page id" });
            };
            let content = args["content_md"].as_str().or_else(|| args["content"].as_str());
            match update_page_in(conn, id, args["title"].as_str(), content, args["pinned"].as_bool()) {
                Ok(()) => json!({ "ok": true, "id": id }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "delete_page" => {
            let Some(id) = arg_i64(&args["id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid page id" });
            };
            match conn.execute("DELETE FROM attention_pages WHERE id = ?1", [id]) {
                Ok(_) => json!({ "ok": true, "id": id }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            }
        }
        "list_dbs" => {
            let dbs: Vec<Value> = list_dbs_in(conn)
                .into_iter()
                .map(|d| {
                    let rows = list_rows_in(conn, d.id);
                    db_to_json(&d, &rows)
                })
                .collect();
            json!({ "ok": true, "dbs": dbs })
        }
        "create_db" => {
            let name = args["name"].as_str().unwrap_or("Untitled Database");
            let cols: Vec<String> = args["columns"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let view_mode = args["view_mode"].as_str().unwrap_or("table");
            match create_db_in(conn, name, &cols, view_mode) {
                Ok(d) => json!({ "ok": true, "db": db_to_json(&d, &[]) }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "add_row" => {
            let Some(db_id) = arg_i64(&args["db_id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid db_id" });
            };
            let cells: Vec<String> = args["cells"]
                .as_array()
                .map(|arr| arr.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect())
                .unwrap_or_default();
            let status = args["status"].as_str().unwrap_or("Todo");
            match add_row_in(conn, db_id, &cells, status) {
                Ok(r) => json!({ "ok": true, "row": { "id": r.id, "db_id": r.db_id, "cells": r.cells(), "status": r.status } }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "update_row" => {
            let Some(id) = arg_i64(&args["id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid row id" });
            };
            let cells: Option<Vec<String>> = args["cells"].as_array().map(|arr| {
                arr.iter()
                    .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                    .collect()
            });
            match update_row_in(conn, id, cells.as_deref(), args["status"].as_str()) {
                Ok(()) => json!({ "ok": true, "id": id }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "delete_row" => {
            let Some(id) = arg_i64(&args["id"]).filter(|&id| id > 0) else {
                return json!({ "ok": false, "error": "Missing or invalid row id" });
            };
            match conn.execute("DELETE FROM attention_rows WHERE id = ?1", [id]) {
                Ok(_) => json!({ "ok": true, "id": id }),
                Err(e) => json!({ "ok": false, "error": e.to_string() }),
            }
        }
        other => json!({ "ok": false, "error": format!("Unknown attention action: {other}") }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crud_and_agent_tool_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("vouy-attention-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let conn = open_at(&tmp);

        let sum = handle_agent_tool_in(&conn, &json!({ "action": "summary" }));
        assert_eq!(sum["ok"], true);
        assert_eq!(sum["pages_count"].as_u64().unwrap(), 0);

        let added = handle_agent_tool_in(&conn, &json!({
            "action": "add_task",
            "title": "Ship release notes",
            "priority": "urgent",
            "tags": "release"
        }));
        assert_eq!(added["ok"], true);
        let tid = added["task"]["id"].as_i64().unwrap();

        let toggled = handle_agent_tool_in(&conn, &json!({ "action": "toggle_task", "id": tid }));
        assert_eq!(toggled["status"], "done");

        let page = handle_agent_tool_in(&conn, &json!({
            "action": "create_page",
            "title": "Sprint Plan",
            "content_md": "# Sprint\n- Item 1"
        }));
        assert_eq!(page["ok"], true);

        let db = handle_agent_tool_in(&conn, &json!({
            "action": "create_db",
            "name": "Roadmap",
            "columns": ["Feature", "Quarter", "Status"],
            "view_mode": "board"
        }));
        let db_id = db["db"]["id"].as_i64().unwrap();
        let row = handle_agent_tool_in(&conn, &json!({
            "action": "add_row",
            "db_id": db_id,
            "cells": ["Office Preview", "Q2", "Done"],
            "status": "Done"
        }));
        assert_eq!(row["ok"], true);

        let _ = std::fs::remove_file(&tmp);
    }
}
