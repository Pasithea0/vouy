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
    let mut seen = std::collections::HashSet::new();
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
        if !seen.insert((base_url.trim_end_matches('/'), model.clone())) { continue; }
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
                if text.trim().is_empty() {
                    return json!({"model": t.label, "ok": false, "error": "Provider returned no text"});
                }
                json!({"model": t.label, "ok": true, "answer": text.trim()})
            }
            Err(e) => json!({"model": t.label, "ok": false, "error": e.to_string()}),
        },
        Ok(out) => json!({"model": t.label, "ok": false, "error": String::from_utf8_lossy(&out.stderr).trim()}),
        Err(e) => json!({"model": t.label, "ok": false, "error": e.to_string()}),
    }
}

fn consultation_limit(models: &[String]) -> usize {
    models.iter().map(|m|m.trim().to_ascii_lowercase()).filter(|m|!m.is_empty())
        .collect::<std::collections::HashSet<_>>().len().clamp(1, 12)
}

fn is_trivial_greeting(prompt: &str) -> bool {
    let norm: String = prompt
        .trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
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
    Some(crate::greet::short_title(prompt))
}

pub fn ask(prompt: &str, models: &[String]) -> String {
    if !crate::config::agent_team_enabled() {
        return "Agent Team is turned off in Settings -> Agent & Runtime.".into();
    }
    if prompt.trim().is_empty() || is_trivial_greeting(prompt) {
        return "No consultation needed. Reply directly.".into();
    }
    if prompt.chars().count() > 8000 {
        return "Send a focused question under 8,000 characters with only the relevant evidence.".into();
    }
    let targets = collect_targets(models, consultation_limit(models));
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

#[test]
fn bounded_consultation() {
    assert_eq!(consultation_limit(&[]),1);
    assert_eq!(consultation_limit(&["A".into(),"a".into()]),1);
    assert_eq!(consultation_limit(&["a".into(),"b".into(),"c".into(),"d".into()]),4);
    let many: Vec<String> = (0..15).map(|i| format!("m{i}")).collect();
    assert_eq!(consultation_limit(&many),12);
    assert!(!is_trivial_greeting("Hi 修复"));
}
