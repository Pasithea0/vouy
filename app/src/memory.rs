use std::collections::HashSet;
use std::sync::OnceLock;

use serde_json::{Value, json};

pub use crate::db::MemoryRow;

static MIGRATED: OnceLock<()> = OnceLock::new();

pub fn enabled() -> bool {
    crate::db::pref("memory_enabled").and_then(|v| v.as_bool()).unwrap_or(true)
}

pub fn set_enabled(on: bool) {
    let _ = crate::db::set_pref("memory_enabled", json!(on));
}

pub fn ensure_migrated() {
    MIGRATED.get_or_init(|| {
        if crate::db::pref("memory_md_migrated").and_then(|v| v.as_bool()).unwrap_or(false) {
            return;
        }
        let path = crate::greet::memory_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            let existing: HashSet<String> = crate::db::list_memories().into_iter().map(|m| m.content).collect();
            for line in raw.lines() {
                let clean = line.trim().trim_start_matches('-').trim_start_matches('*').trim();
                if clean.len() < 3 || clean.starts_with('#') || contains_secret(clean) || existing.contains(clean) {
                    continue;
                }
                let category = if clean.to_ascii_lowercase().starts_with("role:") {
                    "profile"
                } else {
                    "note"
                };
                let _ = crate::db::add_memory("global", "", category, clean, "");
            }
        }
        let _ = crate::db::set_pref("memory_md_migrated", json!(true));
    });
}

pub fn contains_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let markers = [
        "-----begin ",
        "private key",
        "sk-ant-",
        "sk-proj-",
        "sk-live-",
        "sk-or-v1-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "github_pat_",
        "aiza",
        "xai-",
        "xoxb-",
        "xoxp-",
        "akia",
        "bearer eyj",
        "password=",
        "api_key=",
        "secret_key=",
    ];
    if markers.iter().any(|m| lower.contains(m)) {
        return true;
    }
    for token in text.split_whitespace() {
        let t = token.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '('));
        if (t.starts_with("sk-") || t.starts_with("rk-") || t.starts_with("pk_live_")) && t.len() >= 24 {
            return true;
        }
        if t.starts_with("eyJ") && t.len() >= 40 && t.matches('.').count() >= 2 {
            return true;
        }
    }
    false
}

/// The project a folder's memories belong to. A worktree task works in a folder
/// of its own but shares the original project's memories.
pub fn project_of(cwd: &str) -> String {
    let cwd = cwd.trim();
    if cwd.is_empty() { String::new() } else { crate::worktrees::project_of(cwd) }
}

impl MemoryRow {
    /// Whether this memory applies in `project` (from `project_of`).
    pub fn applies_to(&self, project: &str) -> bool {
        self.scope == "global" || self.is_for(project)
    }

    pub fn is_for(&self, project: &str) -> bool {
        self.scope == "project" && !project.is_empty() && crate::threads::norm_path(&self.project_path) == crate::threads::norm_path(project)
    }
}

pub fn list_all() -> Vec<MemoryRow> {
    ensure_migrated();
    crate::db::list_memories()
}

pub fn add(scope: &str, project_path: &str, category: &str, content: &str, tags: &str) -> Result<MemoryRow, String> {
    ensure_migrated();
    let clean = content.trim();
    if clean.is_empty() {
        return Err("Memory content cannot be empty.".into());
    }
    if contains_secret(clean) {
        return Err("Refused to store sensitive secret, API key, or token in memory.".into());
    }
    let scope_norm = if scope.eq_ignore_ascii_case("project") && !project_path.trim().is_empty() {
        "project"
    } else {
        "global"
    };
    let proj = if scope_norm == "project" { project_of(project_path) } else { String::new() };
    let cat = if category.trim().is_empty() { "note" } else { category.trim() };
    if let Some(row)=crate::db::list_memories().into_iter().find(|r| r.scope==scope_norm && (scope_norm=="global" || r.is_for(&proj))
        && r.category==cat && r.content.trim().eq_ignore_ascii_case(clean)) {return Ok(row);}
    crate::db::add_memory(scope_norm, &proj, cat, clean, tags.trim())
}

pub fn upsert_role(role: &str) -> Result<MemoryRow, String> {
    ensure_migrated();
    let role = role.trim();
    if role.is_empty() {
        return Err("Role cannot be empty.".into());
    }
    for row in crate::db::list_memories() {
        if row.scope == "global"
            && row.content.to_ascii_lowercase().starts_with("role:")
        {
            let content=format!("Role: {role}");
            update(row.id,&content,None,None)?;
            return Ok(MemoryRow{content,..row});
        }
    }
    add("global", "", "profile", &format!("Role: {role}"), "onboarding,role")
}

pub fn update(id: i64, content: &str, category: Option<&str>, tags: Option<&str>) -> Result<(), String> {
    let clean = content.trim();
    if clean.is_empty() {
        return Err("Memory content cannot be empty.".into());
    }
    if contains_secret(clean) {
        return Err("Refused to store sensitive secret, API key, or token in memory.".into());
    }
    crate::db::update_memory(id, clean, category, tags)
}

pub fn set_item_enabled(id: i64, on: bool) -> Result<(), String> {
    crate::db::set_memory_enabled(id, on)
}

pub fn restore(row: &MemoryRow) -> Result<(), String> {
    crate::db::restore_memory(row)
}

pub fn remove(id: i64) -> Result<(), String> {
    crate::db::delete_memory(id)
}

fn tokenize(text: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "that", "this", "from", "have", "are", "was", "were",
        "you", "your", "our", "can", "will", "should", "into", "about", "when", "what", "how",
    ];
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 3 && !STOP.contains(&w.as_str()))
        .collect()
}

pub fn retrieve_relevant(rows: &[MemoryRow], cwd: &str, query: &str, max_items: usize, max_bytes: usize) -> Vec<MemoryRow> {
    let q_tokens = tokenize(query);
    let project = project_of(cwd);
    let mut scored: Vec<(i32, &MemoryRow)> = rows
        .iter()
        .filter(|r| r.enabled)
        .filter(|r| r.applies_to(&project))
        .map(|r| {
            let mut score: i32 = if r.scope == "project" { 4 } else { 1 };
            if r.category == "profile" || r.category == "preference" {
                score += 2;
            }
            if !q_tokens.is_empty() {
                let hay = tokenize(&format!("{} {} {}", r.content, r.tags, r.category));
                let overlap = q_tokens.intersection(&hay).count() as i32;
                score += overlap * 3;
            }
            (score, r)
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.updated_ms.cmp(&a.1.updated_ms)));

    let mut out = Vec::new();
    let mut seen=HashSet::new();
    let mut bytes = 0usize;
    for (_, row) in scored {
        if out.len() >= max_items {
            break;
        }
        let line_len = row.content.len() + 24;
        if bytes + line_len > max_bytes || !seen.insert(row.content.trim().to_lowercase()) {
            continue;
        }
        bytes += line_len;
        out.push(row.clone());
    }
    out
}

pub fn host_instructions(cwd: &str) -> String {
    if !enabled() {
        return String::new();
    }
    ensure_migrated();
    instructions_from(&crate::db::list_memories(), cwd)
}

/// The memories every task in `cwd` starts with. The model searches for the rest.
pub fn sent_with_tasks(rows: &[MemoryRow], cwd: &str) -> Vec<MemoryRow> {
    retrieve_relevant(rows, cwd, "", 24, 4000)
}

fn instructions_from(rows: &[MemoryRow], cwd: &str) -> String {
    let picked = sent_with_tasks(rows, cwd);
    let mut s = String::from(
        " You have a persistent memory tool (`memory_manage`) supporting global and project scopes. Store lasting user preferences or key project decisions concisely when helpful, and search before repeating discovery. Never store API keys, tokens, or secrets.",
    );
    if !picked.is_empty() {
        s.push_str(" Relevant memories:\n");
        for row in picked {
            let tag = if row.scope == "project" { "project" } else { "global" };
            s.push_str(&format!("- [#{}: {}] {}\n", row.id, tag, row.content));
        }
    }
    s
}

/// A task may change its own project's memories and the global ones, not
/// another project's.
fn own_id(args: &Value, cwd: &str) -> Result<i64, String> {
    let id = args["id"].as_i64().ok_or("Missing memory id")?;
    let project = project_of(cwd);
    crate::db::list_memories().iter().find(|r| r.id == id && r.applies_to(&project)).map(|r| r.id).ok_or_else(|| format!("No memory #{id} in this project."))
}

pub fn run_tool(args: &Value, cwd: &str) -> Result<String, String> {
    let action = args["action"].as_str().unwrap_or("list");
    match action {
        "list" => {
            let scope_filter = args["scope"].as_str().unwrap_or("");
            let project = project_of(cwd);
            let rows: Vec<Value> = list_all()
                .into_iter()
                .filter(|r| matches!(scope_filter, "" | "all") || r.scope == scope_filter)
                .filter(|r| scope_filter == "all" || r.applies_to(&project))
                .take(40)
                .map(|r| {
                    json!({
                        "id": r.id,
                        "scope": r.scope,
                        "project_path": r.project_path,
                        "category": r.category,
                        "content": r.content,
                        "tags": r.tags,
                        "enabled": r.enabled,
                    })
                })
                .collect();
            Ok(serde_json::to_string_pretty(&json!({"count": rows.len(), "memories": rows})).unwrap_or_default())
        }
        "search" => {
            let query = args["query"].as_str().unwrap_or("");
            let limit = args["limit"].as_u64().unwrap_or(8).clamp(1, 25) as usize;
            let all = list_all();
            let matches = retrieve_relevant(&all, cwd, query, limit, 4000);
            let rows: Vec<Value> = matches
                .into_iter()
                .map(|r| json!({"id": r.id, "scope": r.scope, "category": r.category, "content": r.content, "tags": r.tags}))
                .collect();
            Ok(serde_json::to_string_pretty(&json!({"query": query, "matches": rows})).unwrap_or_default())
        }
        "add" => {
            let content = args["content"].as_str().unwrap_or("");
            let scope = args["scope"].as_str().unwrap_or("project");
            let category = args["category"].as_str().unwrap_or("note");
            let tags = args["tags"].as_str().unwrap_or("");
            let row = add(scope, cwd, category, content, tags)?;
            Ok(format!("Saved memory #{} ({}): {}", row.id, row.scope, row.content))
        }
        "update" => {
            let id = own_id(args, cwd)?;
            let content = args["content"].as_str().unwrap_or("");
            update(id, content, args["category"].as_str(), args["tags"].as_str())?;
            Ok(format!("Updated memory #{id}."))
        }
        "toggle" => {
            let id = own_id(args, cwd)?;
            let on = args["enabled"].as_bool().unwrap_or(true);
            set_item_enabled(id, on)?;
            Ok(format!("Memory #{id} {}.", if on { "enabled" } else { "disabled" }))
        }
        "delete" => {
            let id = own_id(args, cwd)?;
            remove(id)?;
            Ok(format!("Deleted memory #{id}."))
        }
        other => Err(format!("Unknown memory_manage action: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_secrets_and_allows_normal_notes() {
        assert!(contains_secret("Use sk-proj-abcdefghijklmnopqrstuvwxyz123456 for OpenAI"));
        assert!(contains_secret("GitHub token ghp_1234567890abcdefghij"));
        assert!(contains_secret("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(!contains_secret("Prefer Bun over npm in this workspace"));
        assert!(!contains_secret("Project uses Zig 0.17.1 and Rust GPUI"));
    }

    #[test]
    fn retrieves_project_and_keyword_relevant_memories_within_budget() {
        let rows = vec![
            MemoryRow {
                id: 1,
                scope: "global".into(),
                project_path: "".into(),
                category: "preference".into(),
                content: "Always use Bun instead of npm".into(),
                tags: "tooling,bun".into(),
                enabled: true,
                created_ms: 10,
                updated_ms: 10,
            },
            MemoryRow {
                id: 2,
                scope: "project".into(),
                project_path: "/repo/a".into(),
                category: "architecture".into(),
                content: "Database schema lives in app/src/db.rs with WAL mode".into(),
                tags: "sqlite,db".into(),
                enabled: true,
                created_ms: 20,
                updated_ms: 20,
            },
            MemoryRow {
                id: 3,
                scope: "project".into(),
                project_path: "/repo/other".into(),
                category: "architecture".into(),
                content: "Unrelated project note".into(),
                tags: "".into(),
                enabled: true,
                created_ms: 30,
                updated_ms: 30,
            },
            MemoryRow {
                id: 4,
                scope: "global".into(),
                project_path: "".into(),
                category: "note".into(),
                content: "Disabled memory should never appear".into(),
                tags: "sqlite".into(),
                enabled: false,
                created_ms: 40,
                updated_ms: 40,
            },
        ];

        let picked = retrieve_relevant(&rows, "/repo/a", "update sqlite schema in db.rs", 5, 2000);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].id, 2);
        assert_eq!(picked[1].id, 1);
    }

    fn row(id: i64, scope: &str, project: &str, content: &str, enabled: bool) -> MemoryRow {
        MemoryRow { id, scope: scope.into(), project_path: project.into(), category: "note".into(), content: content.into(), tags: String::new(), enabled, created_ms: 1, updated_ms: 1 }
    }

    #[test]
    fn the_prompt_gets_this_projects_enabled_memories_and_no_others() {
        let rows = vec![
            row(1, "global", "", "Everywhere note", true),
            row(2, "project", "/repo/a", "Note for a", true),
            row(3, "project", "/repo/a", "Off note for a", false),
            row(4, "project", "/repo/b", "Note for b", true),
            row(5, "global", "", "Off everywhere note", false),
        ];
        for cwd in ["/repo/a", "/repo/a/", "/repo//a"] {
            let text = instructions_from(&rows, cwd);
            assert!(text.contains("Everywhere note") && text.contains("Note for a"), "{cwd}: {text}");
            assert!(!text.contains("Off ") && !text.contains("Note for b"), "{cwd}: {text}");
        }
        // Deleting is a row that is no longer there.
        let left: Vec<_> = rows.iter().filter(|r| r.id != 2).cloned().collect();
        assert!(!instructions_from(&left, "/repo/a").contains("Note for a"));
        // No folder, and a folder inside or beside the project, get only the global one.
        for cwd in ["", "/repo", "/repo/a/sub", "/repo/ab"] {
            assert!(!instructions_from(&rows, cwd).contains("Note for a"), "{cwd}");
        }
    }

    #[test]
    fn windows_spellings_of_one_folder_are_one_project() {
        let saved = row(1, "project", r"C:\Users\Me\App", "x", true);
        for cwd in ["c:/users/me/app", r"C:\Users\Me\App\", r"\\?\C:\Users\Me\App"] {
            assert!(saved.applies_to(cwd), "{cwd}");
        }
        assert!(!saved.applies_to(r"C:\Users\Me\App2"));
    }
}
