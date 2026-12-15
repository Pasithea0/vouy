use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folio {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub content: String,
    pub updated_ms: u64,
}

fn dir(scope: &str) -> PathBuf {
    let safe: String = scope.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let name = if safe.is_empty() { "default".to_string() } else { safe };
    crate::config::dir().join("folios").join(name)
}

fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "folio".into() } else { out.chars().take(48).collect() }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn from_value(v: Value) -> Option<Folio> {
    Some(Folio {
        id: v["id"].as_str()?.to_string(),
        title: v["title"].as_str().unwrap_or("Untitled").to_string(),
        kind: v["kind"].as_str().unwrap_or("markdown").to_string(),
        content: v["content"].as_str().unwrap_or("").to_string(),
        updated_ms: v["updated_ms"].as_u64().unwrap_or(0),
    })
}

pub fn load_all(scope: &str) -> Vec<Folio> {
    let root = dir(scope);
    let Ok(rd) = std::fs::read_dir(root) else { return vec![] };
    let mut list: Vec<Folio> = rd
        .flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
        .filter_map(from_value)
        .collect();
    list.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms));
    list
}

pub fn upsert(scope: &str, id: Option<&str>, title: &str, kind: &str, content: &str) -> Result<Folio, String> {
    let root = dir(scope);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let fid = id.map(str::trim).filter(|s| !s.is_empty()).map(slug).unwrap_or_else(|| slug(title));
    let folio = Folio {
        id: fid.clone(),
        title: if title.trim().is_empty() { fid.clone() } else { title.trim().to_string() },
        kind: if kind.trim().is_empty() { "markdown".into() } else { kind.trim().to_string() },
        content: content.to_string(),
        updated_ms: now_ms(),
    };
    let val = json!({
        "id": folio.id,
        "title": folio.title,
        "kind": folio.kind,
        "content": folio.content,
        "updated_ms": folio.updated_ms,
    });
    let text = serde_json::to_string_pretty(&val).map_err(|e| e.to_string())?;
    std::fs::write(root.join(format!("{fid}.json")), text).map_err(|e| e.to_string())?;
    Ok(folio)
}

pub fn remove(scope: &str, id: &str) {
    let fid = slug(id);
    let _ = std::fs::remove_file(dir(scope).join(format!("{fid}.json")));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_roundtrips() {
        assert_eq!(slug("API Design Spec!"), "api-design-spec");
        assert_eq!(slug("   "), "folio");
        let scope = format!("test-{}", now_ms());
        let f = upsert(&scope, None, "Architecture", "markdown", "# Hello\nWorld").unwrap();
        assert_eq!(f.id, "architecture");
        let list = load_all(&scope);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].content, "# Hello\nWorld");
        remove(&scope, &f.id);
        assert!(load_all(&scope).is_empty());
        let _ = std::fs::remove_dir_all(dir(&scope));
    }
}
