use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Hook {
    pub id: String,
    pub event: String,
    pub matcher: String,
    pub command: String,
    pub file: String,
    pub status: String,
}

#[derive(Clone, Default)]
pub struct HookList {
    pub enabled: bool,
    pub hooks: Vec<Hook>,
    pub problems: Vec<String>,
}

pub fn parse(v: &Value) -> HookList {
    let s = |h: &Value, k: &str| h[k].as_str().unwrap_or_default().to_string();
    HookList {
        enabled: v["enabled"].as_bool().unwrap_or(false),
        hooks: v["hooks"].as_array().into_iter().flatten().map(|h| Hook { id: s(h, "id"), event: s(h, "event"), matcher: s(h, "matcher"), command: s(h, "command"), file: s(h, "file"), status: s(h, "status") }).collect(),
        problems: v["problems"].as_array().into_iter().flatten().map(|p| format!("{}: {}", s(p, "file"), s(p, "message"))).collect(),
    }
}

fn run(cwd: &str, args: &[&str]) -> Result<String, String> {
    let out = crate::engine::command().args(args).current_dir(cwd).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "Could not complete that".into() } else { err })
    }
}

pub fn list(cwd: &str) -> Result<HookList, String> {
    let text = run(cwd, &["hook", "list", "--json"])?;
    serde_json::from_str::<Value>(&text).map(|v| parse(&v)).map_err(|_| "Could not read the hook list".into())
}

pub fn set_enabled(cwd: &str, id: &str, on: bool) -> Result<(), String> {
    run(cwd, &["hook", if on { "enable" } else { "disable" }, id]).map(|_| ())
}

pub fn trust(cwd: &str) -> Result<(), String> {
    run(cwd, &["hook", "trust"]).map(|_| ())
}

pub fn turn_on(cwd: &str) -> Result<(), String> {
    run(cwd, &["config", "set", "experimental.hooks", "true"]).map(|_| ())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_hook_list() {
        let v = serde_json::json!({"kind": "hook_list", "enabled": true, "hooks": [{"id": "h1", "event": "PreToolUse", "matcher": "shell", "command": "./check.sh", "layer": "user", "file": "/h.json", "status": "waiting"}], "problems": [{"file": "/x.json", "where": "", "message": "bad"}]});
        let l = super::parse(&v);
        assert!(l.enabled);
        assert_eq!(l.hooks[0].status, "waiting");
        assert_eq!(l.problems, vec!["/x.json: bad"]);
    }
}
