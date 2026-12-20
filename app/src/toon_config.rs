use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "vouy.toon";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToonConfig {
    pub effort: Option<String>,
    pub model: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    pub rules: Option<String>,
}

pub fn config_path(cwd: &str) -> PathBuf {
    Path::new(cwd).join(FILE_NAME)
}

fn unquote(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn format_value(val: &str) -> String {
    let trimmed = val.trim();
    if trimmed.contains('\n') || trimmed.contains('\r') {
        let single = trimmed.replace(['\r', '\n'], " ");
        return format!("\"{}\"", single.replace('"', "\\\""));
    }
    trimmed.to_string()
}

pub fn parse(input: &str) -> ToonConfig {
    let mut cfg = ToonConfig::default();
    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let val = unquote(val);
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "effort" => cfg.effort = Some(val),
            "model" => cfg.model = Some(val),
            "branch" => cfg.branch = Some(val),
            "title" => cfg.title = Some(val),
            "rules" => cfg.rules = Some(val),
            _ => {}
        }
    }
    cfg
}

pub fn serialize(cfg: &ToonConfig) -> String {
    let mut out = String::from("# Vouy project config (TOON)\n");
    let fields = [
        ("effort", cfg.effort.as_deref()),
        ("model", cfg.model.as_deref()),
        ("branch", cfg.branch.as_deref()),
        ("title", cfg.title.as_deref()),
        ("rules", cfg.rules.as_deref()),
    ];
    for (key, value) in fields {
        if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
            out.push_str(key);
            out.push_str(": ");
            out.push_str(&format_value(v));
            out.push('\n');
        }
    }
    out
}

pub fn load(cwd: &str) -> Option<ToonConfig> {
    if cwd.trim().is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(config_path(cwd)).ok()?;
    Some(parse(&text))
}

#[allow(dead_code)]
pub fn save(cwd: &str, cfg: &ToonConfig) -> Result<(), String> {
    if cwd.trim().is_empty() {
        return Err("Empty workspace path".into());
    }
    let path = config_path(cwd);
    std::fs::write(&path, serialize(cfg)).map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_full_config() {
        let cfg = ToonConfig {
            effort: Some("high".into()),
            model: Some("claude-sonnet-4-6".into()),
            branch: Some("vouy/main".into()),
            title: Some("Project Name".into()),
            rules: Some("VOUY.md".into()),
        };
        let serialized = serialize(&cfg);
        assert!(serialized.starts_with("# Vouy project config (TOON)\n"));
        assert!(serialized.contains("effort: high\n"));
        assert!(serialized.contains("model: claude-sonnet-4-6\n"));
        assert!(serialized.contains("branch: vouy/main\n"));
        assert!(serialized.contains("title: Project Name\n"));
        assert!(serialized.contains("rules: VOUY.md\n"));
        assert_eq!(parse(&serialized), cfg);
    }

    #[test]
    fn parses_comments_blank_lines_and_quotes() {
        let raw = r#"
        # Header comment
        effort:   medium  
        model: "claude-opus-4-6"
        unknown_key: ignored
        # Inline section
        title: 'My App'
        rules:
        "#;
        let parsed = parse(raw);
        assert_eq!(parsed.effort.as_deref(), Some("medium"));
        assert_eq!(parsed.model.as_deref(), Some("claude-opus-4-6"));
        assert_eq!(parsed.branch, None);
        assert_eq!(parsed.title.as_deref(), Some("My App"));
        assert_eq!(parsed.rules, None);
    }

    #[test]
    fn save_and_load_round_trip() {
        let tmp = std::env::temp_dir().join(format!("vouy-toon-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let cwd = tmp.to_string_lossy().to_string();

        assert_eq!(load(&cwd), None);

        let cfg = ToonConfig {
            effort: Some("high".into()),
            model: Some("claude-sonnet-4-6".into()),
            branch: Some("vouy/main".into()),
            title: Some("Vouy".into()),
            rules: Some("VOUY.md".into()),
        };
        save(&cwd, &cfg).unwrap();
        assert_eq!(load(&cwd), Some(cfg));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
