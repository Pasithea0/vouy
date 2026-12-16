use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    OpenAiChat,
    AnthropicMessages,
    Gemini,
}

struct Target {
    label: String,
    base_url: String,
    model: String,
    key: Option<String>,
    protocol: Protocol,
}

fn read_json(path: std::path::PathBuf) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

fn detect_protocol(name: &str, base_url: &str, explicit: Option<&str>) -> Protocol {
    if let Some(p) = explicit {
        let lp = p.to_ascii_lowercase();
        if lp.contains("anthropic") {
            return Protocol::AnthropicMessages;
        }
        if lp.contains("gemini") || lp.contains("google") {
            return Protocol::Gemini;
        }
    }
    let ln = name.to_ascii_lowercase();
    let lu = base_url.to_ascii_lowercase();
    if ln == "anthropic" || lu.contains("api.anthropic.com") {
        Protocol::AnthropicMessages
    } else if ln == "gemini" || ln == "google" || lu.contains("generativelanguage.googleapis.com") {
        Protocol::Gemini
    } else {
        Protocol::OpenAiChat
    }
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
        if !requested.is_empty()
            && !requested.iter().any(|r| {
                r.eq_ignore_ascii_case(name)
                    || r.eq_ignore_ascii_case(&model)
                    || r.eq_ignore_ascii_case(&format!("{name}/{model}"))
            })
        {
            continue;
        }
        let key = keys[name]
            .as_str()
            .map(str::to_string)
            .or_else(|| p["auth"]["env"].as_str().and_then(|v| std::env::var(v).ok()));
        let needs_key = !base_url.contains("localhost") && !base_url.contains("127.0.0.1");
        if needs_key && key.as_deref().unwrap_or("").is_empty() {
            continue;
        }
        let protocol = detect_protocol(name, base_url, p["protocol"].as_str());
        out.push(Target {
            label: format!("{name}/{model}"),
            base_url: base_url.trim_end_matches('/').to_string(),
            model,
            key,
            protocol,
        });
    }
    out
}

fn query_one(t: &Target, prompt: &str) -> Value {
    let mut cmd = crate::engine::silent_cmd("curl");
    cmd.args(["-sS", "--max-time", "35", "-X", "POST", "-H", "Content-Type: application/json"]);

    let (url, body) = match t.protocol {
        Protocol::AnthropicMessages => {
            let url = if t.base_url.ends_with("/messages") {
                t.base_url.clone()
            } else if t.base_url.ends_with("/v1") {
                format!("{}/messages", t.base_url)
            } else {
                format!("{}/v1/messages", t.base_url)
            };
            if let Some(k) = t.key.as_deref().filter(|k| !k.is_empty()) {
                cmd.args(["-H", &format!("x-api-key: {k}"), "-H", "anthropic-version: 2023-06-01"]);
            }
            let body = json!({
                "model": t.model,
                "max_tokens": 700,
                "system": "Be concise, accurate, and direct. Focus on the highest-leverage insight.",
                "messages": [{"role": "user", "content": prompt}]
            })
            .to_string();
            (url, body)
        }
        Protocol::Gemini => {
            let key = t.key.as_deref().unwrap_or("");
            let url = format!("{}/models/{}:generateContent?key={key}", t.base_url, t.model);
            let body = json!({
                "contents": [{"parts": [{"text": format!("Be concise and direct.\n\n{prompt}")}]}],
                "generationConfig": {"maxOutputTokens": 700}
            })
            .to_string();
            (url, body)
        }
        Protocol::OpenAiChat => {
            let url = if t.base_url.ends_with("/chat/completions") {
                t.base_url.clone()
            } else {
                format!("{}/chat/completions", t.base_url)
            };
            if let Some(k) = t.key.as_deref().filter(|k| !k.is_empty()) {
                cmd.args(["-H", &format!("Authorization: Bearer {k}")]);
            }
            let body = json!({
                "model": t.model,
                "messages": [
                    {"role": "system", "content": "Be concise, accurate, and direct. Focus on the highest-leverage insight."},
                    {"role": "user", "content": prompt}
                ],
                "max_tokens": 700
            })
            .to_string();
            (url, body)
        }
    };

    cmd.args(["-d", &body, &url]);
    match cmd.output() {
        Ok(out) if out.status.success() => match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(v) => {
                if let Some(err) = v["error"]["message"].as_str() {
                    return json!({"model": t.label, "ok": false, "error": err});
                }
                let text = match t.protocol {
                    Protocol::AnthropicMessages => v["content"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|b| b["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default(),
                    Protocol::Gemini => v["candidates"][0]["content"]["parts"][0]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    Protocol::OpenAiChat => v["choices"][0]["message"]["content"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                };
                json!({"model": t.label, "ok": true, "answer": text.trim()})
            }
            Err(e) => json!({"model": t.label, "ok": false, "error": e.to_string()}),
        },
        Ok(out) => json!({"model": t.label, "ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}),
        Err(e) => json!({"model": t.label, "ok": false, "error": e.to_string()}),
    }
}

fn is_trivial_greeting(prompt: &str) -> bool {
    let norm: String = prompt
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(
        norm.trim(),
        "hi" | "hey" | "hello" | "yo" | "sup" | "thanks" | "thank you" | "ok" | "okay" | "hi there" | "hello there" | "hey there" | "good morning" | "good evening"
    )
}

pub fn quick_title(prompt: &str) -> Option<String> {
    if is_trivial_greeting(prompt) {
        return Some("Quick chat".into());
    }
    let settings = read_json(crate::config::dir().join("settings.json"));
    let active = settings["defaultProvider"].as_str().or_else(|| settings["provider"].as_str()).unwrap_or("").to_string();
    let mut targets = if active.is_empty() { vec![] } else { collect_targets(std::slice::from_ref(&active), 1) };
    if targets.is_empty() {
        targets = collect_targets(&[], 1);
    }
    let clipped: String = prompt.chars().take(400).collect();
    if let Some(t) = targets.first() {
        let sys = "Write a sharp 2 to 5 word title for this coding/workspace task. Output ONLY the title with no quotes, markdown, or trailing punctuation.";
        let mut cmd = crate::engine::silent_cmd("curl");
        cmd.args(["-sS", "--max-time", "5", "-X", "POST", "-H", "Content-Type: application/json"]);
        let (url, body) = match t.protocol {
            Protocol::AnthropicMessages => {
                let url = if t.base_url.ends_with("/messages") {
                    t.base_url.clone()
                } else if t.base_url.ends_with("/v1") {
                    format!("{}/messages", t.base_url)
                } else {
                    format!("{}/v1/messages", t.base_url)
                };
                if let Some(k) = t.key.as_deref().filter(|k| !k.is_empty()) {
                    cmd.args(["-H", &format!("x-api-key: {k}"), "-H", "anthropic-version: 2023-06-01"]);
                }
                (url, json!({"model": t.model, "max_tokens": 24, "system": sys, "messages": [{"role": "user", "content": clipped}]}).to_string())
            }
            Protocol::Gemini => {
                let key = t.key.as_deref().unwrap_or("");
                let url = format!("{}/models/{}:generateContent?key={key}", t.base_url, t.model);
                (url, json!({"contents": [{"parts": [{"text": format!("{sys}\n\n{clipped}")}]}], "generationConfig": {"maxOutputTokens": 24}}).to_string())
            }
            Protocol::OpenAiChat => {
                let url = if t.base_url.ends_with("/chat/completions") {
                    t.base_url.clone()
                } else {
                    format!("{}/chat/completions", t.base_url)
                };
                if let Some(k) = t.key.as_deref().filter(|k| !k.is_empty()) {
                    cmd.args(["-H", &format!("Authorization: Bearer {k}")]);
                }
                (url, json!({"model": t.model, "messages": [{"role": "system", "content": sys}, {"role": "user", "content": clipped}], "max_tokens": 24, "think": false}).to_string())
            }
        };
        cmd.args(["-d", &body, &url]);
        if let Ok(out) = cmd.output()
            && out.status.success()
            && let Ok(v) = serde_json::from_slice::<Value>(&out.stdout)
        {
            let raw = match t.protocol {
                Protocol::AnthropicMessages => v["content"][0]["text"].as_str(),
                Protocol::Gemini => v["candidates"][0]["content"]["parts"][0]["text"].as_str(),
                Protocol::OpenAiChat => v["choices"][0]["message"]["content"].as_str(),
            };
            if let Some(raw) = raw
                && let Some(clean) = sanitize_title(raw)
            {
                return Some(clean);
            }
        }
    }
    // Derive crisp local title cleanly instead of burning a slow CLI `vouy ask` call.
    Some(crate::greet::short_title(&clipped))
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
    let targets = collect_targets(models, 4);
    if targets.is_empty() {
        return "No configured AI models are available for Agent Team. Add providers in Settings -> Providers.".into();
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

    #[test]
    fn detects_provider_protocols_accurately() {
        assert!(detect_protocol("anthropic", "https://api.anthropic.com", None) == Protocol::AnthropicMessages);
        assert!(detect_protocol("gemini", "https://generativelanguage.googleapis.com/v1beta", None) == Protocol::Gemini);
        assert!(detect_protocol("openai", "https://api.openai.com/v1", None) == Protocol::OpenAiChat);
        assert!(detect_protocol("custom", "https://example.com", Some("anthropic-messages")) == Protocol::AnthropicMessages);
    }

    #[test]
    fn skips_llm_title_call_for_trivial_greetings() {
        assert_eq!(quick_title("hi").as_deref(), Some("Quick chat"));
        assert_eq!(quick_title("Hello!").as_deref(), Some("Quick chat"));
    }
}
