use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Greeting {
    pub title: String,
    pub titles: Vec<String>,
    pub suggestions: Vec<String>,
}

impl Greeting {
    pub fn pick(&self, idx: usize) -> &str {
        if !self.titles.is_empty() {
            &self.titles[idx % self.titles.len()]
        } else {
            &self.title
        }
    }
}

pub fn memory_path() -> PathBuf {
    crate::config::dir().join("memory.md")
}

pub fn short_title(prompt: &str) -> String {
    // Skip markdown code fences or blank lines and grab the first meaningful intent line.
    let mut in_fence = false;
    let first = prompt
        .lines()
        .map(str::trim)
        .find(|l| {
            if l.starts_with("```") {
                in_fence = !in_fence;
                return false;
            }
            !in_fence && !l.is_empty() && !l.starts_with("http://") && !l.starts_with("https://")
        })
        .unwrap_or("")
        .trim_start_matches(['#', '-', '*', '>', '`', ' ']);
    if first.is_empty() {
        return crate::i18n::tr("New task");
    }
    let prefixes = [
        "can you please ", "could you please ", "would you please ", "please ", "can you ",
        "could you ", "would you ", "go ahead and ", "help me ", "i want to ", "i need to ",
        "i'd like to ", "let's ", "lets ", "just ", "hey vouy ", "hi vouy ", "hey ", "hi ",
        "hello ", "alr ", "ok ", "okay ",
    ];
    let mut trimmed = first;
    for _ in 0..3 {
        let lower = trimmed.to_lowercase();
        let mut matched = false;
        for p in prefixes {
            if lower.starts_with(p) {
                trimmed = trimmed[p.len()..].trim();
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    let mut words: Vec<&str> = trimmed
        .split_whitespace()
        .filter(|w| !w.starts_with("http://") && !w.starts_with("https://"))
        .take(6)
        .collect();
    while words.len() > 2
        && matches!(
            words.last().map(|w| w.to_ascii_lowercase()).as_deref(),
            Some("with" | "for" | "the" | "a" | "an" | "to" | "in" | "on" | "of" | "and" | "or" | "from" | "that" | "this" | "at" | "by" | "please")
        )
    {
        words.pop();
    }
    let mut out = words.join(" ").replace(['`', '*', '_'], "");
    out = out.trim_end_matches(|c: char| matches!(c, '.' | ',' | ':' | ';' | '?' | '!')).trim().to_string();
    if out.chars().count() > 42 {
        out = out.chars().take(42).collect::<String>().trim_end().to_string();
    }
    let mut chars = out.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
        None => crate::i18n::tr("New task"),
    }
}

pub fn memory() -> String {
    let rows = crate::memory::list_all();
    if !rows.is_empty() {
        let mut out = String::new();
        for r in rows.into_iter().filter(|r| r.enabled).take(30) {
            out.push_str("- ");
            out.push_str(&r.content);
            out.push('\n');
        }
        return out.trim().to_string();
    }
    let text = std::fs::read_to_string(memory_path()).unwrap_or_default();
    let text = text.trim();
    if text.len() > 6000 {
        let start = text.len() - 6000;
        let boundary = (start..text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
        text[boundary..].to_string()
    } else {
        text.to_string()
    }
}

pub fn instructions() -> String {
    crate::memory::host_instructions("")
}

fn readme(cwd: &Path) -> String {
    for name in ["README.md", "readme.md", "README", "AGENTS.md", "CLAUDE.md"] {
        if let Ok(t) = std::fs::read_to_string(cwd.join(name)) {
            return t.chars().take(900).collect();
        }
    }
    String::new()
}

pub fn folder_brief(cwd: &str) -> String {
    let path = Path::new(cwd);
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| cwd.to_string());
    let mut entries: Vec<String> = std::fs::read_dir(path)
        .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| !n.starts_with('.')).collect())
        .unwrap_or_default();
    entries.sort();
    entries.truncate(40);
    let recent: Vec<String> = crate::threads::load()
        .into_iter()
        .filter(|p| p.path == cwd)
        .flat_map(|p| p.threads.into_iter().map(|t| t.title))
        .filter(|t| !t.is_empty())
        .take(8)
        .collect();
    format!("Folder: {name}\nFiles: {}\nRecent tasks here: {}\nREADME start:\n{}", entries.join(", "), recent.join("; "), readme(path))
}

fn cache_path(cwd: &str, language: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cwd.hash(&mut h);
    language.hash(&mut h);
    crate::config::dir().join("cache/greetings").join(format!("{day}-{:x}.json", h.finish()))
}

pub fn parse(text: &str) -> Option<Greeting> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let v: serde_json::Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    let mut titles: Vec<String> = v["greetings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s.len() < 80)
        .take(6)
        .collect();
    if let Some(one) = v["greeting"].as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() < 80) {
        if !titles.iter().any(|t| t == one) {
            titles.insert(0, one.to_string());
        }
    }
    let title = titles.first()?.clone();
    let suggestions: Vec<String> = v["suggestions"].as_array().into_iter().flatten().filter_map(|s| s.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s.len() < 120).take(4).collect();
    Some(Greeting { title, titles, suggestions })
}

pub fn generate(cwd: &str, model: Option<String>, language: &str) -> Option<Greeting> {
    let cp = cache_path(cwd, language);
    if let Ok(raw) = std::fs::read_to_string(&cp)
        && let Some(cached) = parse(&raw)
    {
        return Some(cached);
    }
    let system = "You write welcome headlines for a coding app. Reply with JSON only: {\"greetings\": [string, string, string, string, string, string], \"suggestions\": [string, string, string]}. Give 6 distinct, warm, personal headlines under 7 words each using what you remember about the user and this folder. Each suggestion is a concrete task for this folder under 9 words, written as the user would type it. No emoji, no em dashes.";
    let prompt = format!("Write in this language: {language}.\nWhat you remember about the user:\n{}\n\n{}", if memory().is_empty() { "nothing yet".into() } else { memory() }, folder_brief(cwd));
    let mut cmd = crate::engine::command();
    cmd.args(["ask", "--no-save", "--quiet", "--no-color", "--ask", "--timeout", "45", "--system", system]);
    if let Some((provider, model)) = model.as_deref().and_then(|m| m.split_once('/')) {
        cmd.args(["--provider", provider, "--model", model]);
    }
    let out = cmd.arg("--").arg(prompt).current_dir(cwd).stdin(std::process::Stdio::null()).output().ok()?;
    let raw = String::from_utf8_lossy(&out.stdout).to_string();
    let parsed = parse(&raw)?;
    if let Some(parent) = cp.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&cp, &raw);
    Some(parsed)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_greeting() {
        let g = super::parse("sure: {\"greeting\": \"Back to Vouy, Alex?\", \"suggestions\": [\"Fix the light theme\", \"Add a test\"]}").unwrap();
        assert_eq!(g.title, "Back to Vouy, Alex?");
        assert_eq!(g.suggestions.len(), 2);
        assert!(super::parse("no json").is_none());
    }
}
