use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Default, Clone)]
pub struct Live {
    pub models: HashMap<String, Vec<String>>,
    pub offline: Vec<String>,
}

impl gpui::Global for Live {}

fn read(path: &std::path::Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

fn is_local(url: &str) -> bool {
    url.contains("://localhost") || url.contains("://127.0.0.1") || url.contains("://[::1]") || url.contains("://0.0.0.0")
}

fn get(url: &str, key: Option<&str>) -> Option<Value> {
    let mut child = crate::engine::silent_cmd("curl")
        .args(["-s", "-f", "-m", "6", "-H", "@-", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let header = key.map(|k| format!("Authorization: Bearer {k}\n")).unwrap_or_else(|| "Accept: application/json\n".into());
    child.stdin.take()?.write_all(header.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

pub fn parse_ids(v: &Value) -> Vec<String> {
    let list = v["data"].as_array().or_else(|| v["models"].as_array());
    let mut ids: Vec<String> = list
        .into_iter()
        .flatten()
        .filter(|m| m["architecture"]["output_modalities"].as_array().is_none_or(|o| o.iter().any(|x| x == "text")))
        .filter_map(|m| m["id"].as_str().or_else(|| m["name"].as_str()).or_else(|| m["model"].as_str()).map(str::to_string))
        .filter(|id| !id.is_empty() && !id.contains("embed"))
        .collect();
    ids.dedup();
    ids
}

pub fn fetch() -> Live {
    let dir = dirs::home_dir().unwrap_or_default().join(".vouy");
    let settings = read(&dir.join("settings.json"));
    let keys = read(&dir.join("keys.json"));
    let mut live = Live::default();
    let Some(providers) = settings["providers"].as_object() else { return live };
    let jobs: Vec<_> = providers
        .iter()
        .filter(|(name, _)| name.as_str() != "apple")
        .filter_map(|(name, p)| {
            let base = p["base_url"].as_str()?.trim_end_matches('/').to_string();
            let env = p["auth"]["env"].as_str();
            let key = keys[name].as_str().map(str::to_string).or_else(|| env.and_then(|e| std::env::var(e).ok())).filter(|k| !k.trim().is_empty());
            let needs_key = p["auth"]["type"].as_str() == Some("bearer");
            if needs_key && key.is_none() {
                return None;
            }
            Some((name.clone(), base, key))
        })
        .collect();
    let handles: Vec<_> = jobs
        .into_iter()
        .map(|(name, base, key)| {
            std::thread::spawn(move || {
                if name == crate::ollama_cloud::NAME {
                    return (name, false, crate::ollama_cloud::models());
                }
                let mut ids = get(&format!("{base}/models"), key.as_deref()).map(|v| parse_ids(&v)).unwrap_or_default();
                if ids.is_empty() && is_local(&base) {
                    let root = base.trim_end_matches("/v1");
                    ids = get(&format!("{root}/api/tags"), None).map(|v| parse_ids(&v)).unwrap_or_default();
                }
                (name, is_local(&base), ids)
            })
        })
        .collect();
    for h in handles {
        if let Ok((name, local, ids)) = h.join() {
            if ids.is_empty() {
                if local {
                    live.offline.push(name);
                }
            } else {
                let mut ids = ids;
                ids.sort_by_key(|id| !id.ends_with(":free"));
                live.models.insert(name, ids);
            }
        }
    }
    live
}

#[cfg(test)]
mod tests {
    use super::parse_ids;

    #[test]
    fn reads_openai_and_ollama_lists() {
        let openai = serde_json::json!({"data": [{"id": "anthropic/claude-x", "architecture": {"output_modalities": ["text"]}}, {"id": "img/gen", "architecture": {"output_modalities": ["image"]}}, {"id": "nomic-embed-text"}]});
        assert_eq!(parse_ids(&openai), vec!["anthropic/claude-x"]);
        let ollama = serde_json::json!({"models": [{"name": "qwen3:8b"}, {"name": "llama3.2:3b"}]});
        assert_eq!(parse_ids(&ollama), vec!["qwen3:8b", "llama3.2:3b"]);
    }
}
