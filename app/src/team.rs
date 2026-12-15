use serde_json::{Value, json};

struct Target {
    label: String,
    base_url: String,
    model: String,
    key: Option<String>,
}

fn read_json(path: std::path::PathBuf) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

fn collect_targets(requested: &[String], max_count: usize) -> Vec<Target> {
    let dir = crate::config::dir();
    let settings = read_json(dir.join("settings.json"));
    let keys = read_json(dir.join("keys.json"));
    let mut out = Vec::new();
    let Some(providers) = settings["providers"].as_object() else { return out };
    for (name, p) in providers {
        if out.len() >= max_count {
            break;
        }
        let Some(base_url) = p["base_url"].as_str().filter(|u| !u.is_empty()) else { continue };
        let model = p["model"].as_str().unwrap_or("").to_string();
        if model.is_empty() {
            continue;
        }
        if !requested.is_empty() && !requested.iter().any(|r| r.eq_ignore_ascii_case(name) || r.eq_ignore_ascii_case(&model)) {
            continue;
        }
        let key = keys[name].as_str().map(str::to_string).or_else(|| p["auth"]["env"].as_str().and_then(|v| std::env::var(v).ok()));
        let needs_key = !base_url.contains("localhost") && !base_url.contains("127.0.0.1");
        if needs_key && key.as_deref().unwrap_or("").is_empty() {
            continue;
        }
        out.push(Target {
            label: format!("{name}/{model}"),
            base_url: base_url.trim_end_matches('/').to_string(),
            model,
            key,
        });
    }
    out
}

fn query_one(t: &Target, prompt: &str) -> Value {
    let url = if t.base_url.ends_with("/chat/completions") {
        t.base_url.clone()
    } else {
        format!("{}/chat/completions", t.base_url)
    };
    let body = json!({
        "model": t.model,
        "messages": [
            {"role": "system", "content": "Be concise, accurate, and direct. Focus on the highest-leverage insight."},
            {"role": "user", "content": prompt}
        ],
        "max_tokens": 600
    })
    .to_string();
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-sS", "--max-time", "30", "-X", "POST", "-H", "Content-Type: application/json"]);
    if let Some(k) = t.key.as_deref().filter(|k| !k.is_empty()) {
        cmd.args(["-H", &format!("Authorization: Bearer {k}")]);
    }
    cmd.args(["-d", &body, &url]);
    match cmd.output() {
        Ok(out) if out.status.success() => match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(v) => {
                let text = v["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().to_string();
                json!({"model": t.label, "ok": true, "answer": text})
            }
            Err(e) => json!({"model": t.label, "ok": false, "error": e.to_string()}),
        },
        Ok(out) => json!({"model": t.label, "ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}),
        Err(e) => json!({"model": t.label, "ok": false, "error": e.to_string()}),
    }
}

pub fn quick_title(prompt: &str) -> Option<String> {
    let settings = read_json(crate::config::dir().join("settings.json"));
    let active = settings["defaultProvider"].as_str().or_else(|| settings["provider"].as_str()).unwrap_or("").to_string();
    let mut targets = if active.is_empty() { vec![] } else { collect_targets(std::slice::from_ref(&active), 1) };
    if targets.is_empty() {
        targets = collect_targets(&[], 1);
    }
    let clipped: String = prompt.chars().take(400).collect();
    if let Some(t) = targets.first() {
        let url = if t.base_url.ends_with("/chat/completions") {
            t.base_url.clone()
        } else {
            format!("{}/chat/completions", t.base_url)
        };
        let body = json!({
            "model": t.model,
            "messages": [
                {"role": "system", "content": "Write a concise 2 to 4 word title for this task. Output ONLY the title with no quotes, markdown, or trailing punctuation."},
                {"role": "user", "content": clipped}
            ],
            "max_tokens": 64,
            "think": false
        })
        .to_string();
        let mut cmd = std::process::Command::new("curl");
        cmd.args(["-sS", "--max-time", "10", "-X", "POST", "-H", "Content-Type: application/json"]);
        if let Some(k) = t.key.as_deref().filter(|k| !k.is_empty()) {
            cmd.args(["-H", &format!("Authorization: Bearer {k}")]);
        }
        cmd.args(["-d", &body, &url]);
        if let Ok(out) = cmd.output()
            && out.status.success()
            && let Ok(v) = serde_json::from_slice::<Value>(&out.stdout)
            && let Some(raw) = v["choices"][0]["message"]["content"].as_str()
            && let Some(clean) = sanitize_title(raw)
        {
            return Some(clean);
        }
    }
    let internal = crate::config::dir().join("internal/titles");
    let _ = std::fs::create_dir_all(&internal);
    let ask = format!("INSTANT TITLE: Reply with ONLY a short 2 to 4 word title for this task. No quotes or punctuation:\n{clipped}");
    let out = crate::engine::command()
        .args(["ask", &ask])
        .current_dir(&internal)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    sanitize_title(&String::from_utf8_lossy(&out.stdout))
}

fn sanitize_title(raw: &str) -> Option<String> {
    let clean = raw
        .lines()
        .find(|l| !l.trim().is_empty())?
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '*' | '#' | '.'))
        .trim();
    if clean.len() < 2 || clean.len() > 48 {
        return None;
    }
    Some(clean.to_string())
}

pub fn ask(prompt: &str, models: &[String]) -> String {
    if !crate::config::agent_team_enabled() {
        return "Agent Team is turned off in Settings -> Agent & Runtime.".into();
    }
    let targets = collect_targets(models, 3);
    if targets.is_empty() {
        return "No configured OpenAI-compatible or local models are available for Agent Team.".into();
    }
    let results: Vec<Value> = std::thread::scope(|s| {
        let handles: Vec<_> = targets.iter().map(|t| s.spawn(move || query_one(t, prompt))).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    json!({"consulted": results.len(), "responses": results}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_bounded_targets() {
        let t = collect_targets(&["nonexistent-provider-xyz".into()], 3);
        assert!(t.is_empty());
    }
}
