use serde_json::{Value, json};
use std::process::{Command, Stdio};

pub const NAME: &str = "ollama-cloud";

pub fn sign_in() -> Result<(), String> {
    let out = crate::engine::silent_cmd("ollama").arg("signin").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let child = match out {
        Ok(c) => c,
        Err(_) => return Err("Install Ollama first from ollama.com".into()),
    };
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() || text.contains("already signed in") {
        crate::config::add_ollama_cloud()
    } else if text.contains("connect") || text.contains("refused") {
        Err("Start the Ollama app, then try again".into())
    } else {
        Err("Ollama sign-in did not finish".into())
    }
}

pub fn cloud_name(id: &str) -> String {
    if id.contains(':') { format!("{id}-cloud") } else { format!("{id}:cloud") }
}

pub fn settings_entry() -> Value {
    json!({
        "protocol": "openai-chat-completions",
        "base_url": "http://localhost:11434/v1",
        "auth": {"type": "none"},
        "tool_choice_mode": "send",
        "model_metadata": {"gpt-oss:120b-cloud": {"context_window": 131072, "max_output_tokens": 32768, "supports_tool_use": true, "supports_vision": false}},
    })
}

pub fn models() -> Vec<String> {
    let out = crate::engine::silent_cmd("curl").args(["-s", "-f", "-m", "8", "https://ollama.com/api/tags"]).stdout(Stdio::piped()).stderr(Stdio::null()).output();
    let Ok(out) = out else { return Vec::new() };
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    crate::model_catalog::parse_ids(&v).iter().map(|id| cloud_name(id)).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_cloud_models() {
        assert_eq!(super::cloud_name("gpt-oss:120b"), "gpt-oss:120b-cloud");
        assert_eq!(super::cloud_name("kimi-k3"), "kimi-k3:cloud");
    }
}
