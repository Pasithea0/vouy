use std::path::PathBuf;

#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Greeting {
    pub title: String,
    pub titles: Vec<String>,
    pub suggestions: Vec<String>,
}

pub fn memory_path() -> PathBuf {
    crate::config::dir().join("memory.md")
}

const MAX_TITLE_CHARS: usize = 48;

const GREETING_LINES: &[&str] = &[
    "hey", "hello", "hi", "yo", "sup", "ok", "okay", "alr", "alright", "please",
    "hey there", "hi there", "hello there", "hey vouy", "hi vouy", "hello vouy",
    "good morning", "good afternoon", "good evening", "gm", "thanks", "thank you",
];

const FILLER_PREFIXES: &[&str] = &[
    "can you please ", "could you please ", "would you please ", "will you please ",
    "can you help me to ", "could you help me to ", "would you help me to ",
    "can you help me ", "could you help me ", "would you help me ",
    "please help me to ", "please help me ",
    "i would like you to ", "i'd like you to ", "id like you to ",
    "i want you to ", "i need you to ",
    "i would like to ", "i'd like to ", "id like to ",
    "i need help with ", "i need help to ", "i need help ",
    "i want to ", "i need to ", "i'm trying to ", "im trying to ",
    "we need to ", "we should ", "we want to ",
    "help me to ", "help me ",
    "go ahead and ", "make sure to ", "try to ",
    "can you ", "could you ", "would you ", "will you ",
    "let's ", "lets ", "let us ",
    "please ", "pls ", "plz ", "just ",
    "hey vouy ", "hi vouy ", "hello vouy ",
    "hey there ", "hi there ", "hello there ",
    "quick question ", "one quick thing ",
    "hey ", "hi ", "hello ", "yo ", "alr ", "alright ", "ok ", "okay ", "so ", "well ", "btw ",
];

const TRAILING_STOPWORDS: &[&str] = &[
    "with", "for", "the", "a", "an", "to", "in", "on", "of", "and", "or",
    "from", "that", "this", "at", "by", "about", "into", "as", "is", "are",
    "please", "pls", "plz", "my", "our", "your",
];

fn is_url(token: &str) -> bool {
    let t = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '.'));
    t.starts_with("http://") || t.starts_with("https://") || t.starts_with("www.")
}

fn url_host(token: &str) -> Option<String> {
    let t = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '.'));
    let rest = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(t);
    let host = rest.split(['/', '?', '#']).next()?.trim();
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.is_empty() || !host.contains('.') {
        None
    } else {
        Some(host.to_string())
    }
}

fn looks_like_path(token: &str) -> bool {
    let t = token.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | ',' | ';' | ':' | '(' | ')'));
    if t.is_empty() || is_url(t) {
        return false;
    }
    let has_windows_drive = t.len() >= 3 && t.as_bytes()[0].is_ascii_alphabetic() && t.as_bytes()[1] == b':' && matches!(t.as_bytes()[2], b'\\' | b'/');
    let has_slash_prefix = t.starts_with('/') || t.starts_with("~/") || t.starts_with("./") || t.starts_with("../");
    let multi_segment_path = t.matches('/').count() >= 2 || t.matches('\\').count() >= 2;
    has_windows_drive || has_slash_prefix || multi_segment_path
}

fn path_basename(token: &str) -> Option<&str> {
    let t = token.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | ',' | ';' | ':' | '(' | ')'));
    let t = t.trim_end_matches(['/', '\\']);
    let name = t.rsplit(['/', '\\']).next().unwrap_or(t);
    if name.is_empty() { None } else { Some(name) }
}

fn strip_markdown_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'['
            && let Some(close_br) = line[i + 1..].find(']')
        {
            let label_end = i + 1 + close_br;
            if line.as_bytes().get(label_end + 1) == Some(&b'(')
                && let Some(close_par) = line[label_end + 2..].find(')')
            {
                out.push_str(&line[i + 1..label_end]);
                i = label_end + 2 + close_par + 1;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_leading_list_or_heading(s: &str) -> &str {
    let mut s = s.trim();
    loop {
        let before = s;
        s = s.trim_start_matches(['#', '>', '*', '-', '•', ' ']);
        // Strip numbered list prefixes like "1. " or "2) "
        let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0
            && digits <= 3
            && s.as_bytes().get(digits).is_some_and(|b| matches!(b, b'.' | b')'))
            && s.as_bytes().get(digits + 1) == Some(&b' ')
        {
            s = s[digits + 2..].trim_start();
        }
        if s == before {
            break;
        }
    }
    s
}

fn strip_filler(mut s: &str) -> &str {
    for _ in 0..5 {
        s = s.trim_start_matches(|c: char| matches!(c, ' ' | '\t' | ',' | ':' | '-' | '—'));
        let lower = s.to_ascii_lowercase();
        let mut matched = false;
        // Handle leading greeting with punctuation ("hey, ...", "hi! ...", "alr, ...")
        for g in ["hey vouy", "hi vouy", "hello vouy", "hey there", "hi there", "hey", "hi", "hello", "yo", "okay", "ok", "alr", "alright", "so", "well", "btw"] {
            if let Some(rest) = lower.strip_prefix(g)
                && rest.starts_with([',', '!', '.', ':'])
            {
                s = s[g.len() + 1..].trim_start();
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        for p in FILLER_PREFIXES {
            if lower.starts_with(p) {
                s = s[p.len()..].trim_start();
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    s
}

fn clean_inline_tokens(line: &str) -> Vec<String> {
    let unlinked = strip_markdown_links(line);
    let mut tokens: Vec<String> = Vec::new();
    let raw_words: Vec<&str> = unlinked.split_whitespace().collect();
    let has_non_skill_words = raw_words.iter().any(|w| !w.starts_with('$') && !is_url(w));

    for raw in raw_words {
        if is_url(raw) {
            continue;
        }
        // Drop $skill tags if there is real prose alongside them
        if raw.starts_with('$') && raw.len() > 1 {
            if !has_non_skill_words {
                let slug = raw.trim_start_matches('$').replace(['-', '_'], " ");
                if !slug.is_empty() {
                    tokens.push(slug);
                }
            }
            continue;
        }
        // Clean @mentions and @path/to/file references
        if let Some(mention) = raw.strip_prefix('@')
            && !mention.is_empty()
        {
            if looks_like_path(mention) {
                if let Some(base) = path_basename(mention) {
                    tokens.push(base.to_string());
                }
            } else {
                let cleaned = mention.trim_matches(|c: char| matches!(c, '`' | '*' | '_'));
                if !cleaned.is_empty() {
                    tokens.push(cleaned.to_string());
                }
            }
            continue;
        }
        if looks_like_path(raw) {
            if let Some(base) = path_basename(raw) {
                tokens.push(base.to_string());
            }
            continue;
        }
        let cleaned = raw.replace(['`', '*'], "");
        let cleaned = cleaned.trim_matches('_').to_string();
        if !cleaned.is_empty() {
            tokens.push(cleaned);
        }
    }
    tokens
}

fn finalize_title(tokens: Vec<String>, prefix: Option<&str>) -> String {
    let mut words: Vec<String> = Vec::new();
    if let Some(p) = prefix {
        words.push(p.to_string());
    }
    let mut char_len = words.iter().map(|w| w.chars().count()).sum::<usize>();
    for tok in tokens {
        let tok_len = tok.chars().count();
        let next_len = if words.is_empty() { tok_len } else { char_len + 1 + tok_len };
        if !words.is_empty() && next_len > MAX_TITLE_CHARS {
            break;
        }
        if words.is_empty() && tok_len > MAX_TITLE_CHARS {
            words.push(tok.chars().take(MAX_TITLE_CHARS).collect());
            break;
        }
        char_len = next_len;
        words.push(tok);
    }

    while words.len() > 2
        && words
            .last()
            .map(|w| w.trim_end_matches(|c: char| matches!(c, '.' | ',' | ':' | ';' | '?' | '!' | '-')).to_ascii_lowercase())
            .as_deref()
            .is_some_and(|w| TRAILING_STOPWORDS.contains(&w))
    {
        words.pop();
    }

    let mut out = words.join(" ");
    out = out
        .trim_end_matches(|c: char| matches!(c, '.' | ',' | ':' | ';' | '?' | '!' | '-' | '—' | '/'))
        .trim()
        .to_string();

    if out.is_empty() {
        return String::new();
    }

    let mut chars = out.chars();
    match chars.next() {
        Some(c) if c.is_lowercase() => format!("{}{}", c.to_uppercase(), chars.as_str()),
        Some(_) => out,
        None => String::new(),
    }
}

fn parse_slash_command(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix('/')?;
    let cmd_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let cmd = &rest[..cmd_end];
    if cmd.is_empty() || !cmd.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    Some((cmd, rest[cmd_end..].trim()))
}

fn slash_prefix_label(cmd: &str) -> Option<&'static str> {
    match cmd.to_ascii_lowercase().as_str() {
        "sites" | "site" => Some("Site:"),
        "plan" => Some("Plan:"),
        "goal" => Some("Goal:"),
        "forge" => Some("Forge:"),
        _ => None,
    }
}

fn slash_fallback_title(cmd: &str) -> String {
    match cmd.to_ascii_lowercase().as_str() {
        "sites" | "site" => "Build website".to_string(),
        "plan" => "Project plan".to_string(),
        "goal" => "New goal".to_string(),
        "forge" => "Forge build".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
                None => crate::i18n::tr("New task"),
            }
        }
    }
}

pub fn short_title(prompt: &str) -> String {
    let visible = crate::threads::visible_prompt(prompt);
    if let Some(command) = crate::commands::title(visible) {
        return command;
    }
    let mut in_fence = false;
    let mut first_url_host: Option<String> = None;
    let mut first_file_name: Option<String> = None;
    let mut first_skill: Option<String> = None;
    let mut chosen: Option<&str> = None;

    for raw_line in visible.lines() {
        let l = raw_line.trim();
        if l.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || l.is_empty() || l.starts_with('<') {
            continue;
        }
        if l.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | '#' | '`')) {
            continue;
        }
        let norm_g = l.trim_end_matches(['!', '.', ',', '?']).to_ascii_lowercase();
        if GREETING_LINES.contains(&norm_g.as_str()) {
            continue;
        }
        if first_url_host.is_none() {
            for tok in l.split_whitespace() {
                if let Some(h) = url_host(tok) {
                    first_url_host = Some(h);
                    break;
                }
            }
        }
        if first_file_name.is_none() {
            for tok in l.split_whitespace() {
                let candidate = tok.strip_prefix('@').unwrap_or(tok);
                if looks_like_path(candidate)
                    && let Some(base) = path_basename(candidate)
                {
                    first_file_name = Some(base.to_string());
                    break;
                }
            }
        }
        if first_skill.is_none() {
            for tok in l.split_whitespace() {
                if let Some(slug) = tok.strip_prefix('$')
                    && !slug.is_empty()
                {
                    first_skill = Some(slug.replace(['-', '_'], " "));
                    break;
                }
            }
        }
        // Skip lines that are ONLY a URL when there may be prose on a later line
        if is_url(l) {
            continue;
        }
        chosen = Some(l);
        break;
    }

    let Some(line) = chosen else {
        if let Some(host) = first_url_host {
            return format!("Inspect {host}");
        }
        if let Some(file) = first_file_name {
            return format!("Review {file}");
        }
        if let Some(skill) = first_skill {
            return finalize_title(skill.split_whitespace().map(str::to_string).collect(), None);
        }
        return if prompt.contains("```") {
            crate::i18n::tr("Code review")
        } else {
            crate::i18n::tr("Quick chat")
        };
    };

    if let Some((cmd, rest)) = parse_slash_command(line) {
        if rest.is_empty() {
            return slash_fallback_title(cmd);
        }
        let cleaned_rest = strip_filler(strip_leading_list_or_heading(rest));
        let tokens = clean_inline_tokens(cleaned_rest);
        let prefix = slash_prefix_label(cmd);
        let titled = finalize_title(tokens, prefix);
        if !titled.is_empty() {
            return titled;
        }
        return slash_fallback_title(cmd);
    }

    let stripped = strip_filler(strip_leading_list_or_heading(line));
    let tokens = clean_inline_tokens(stripped);
    let out = finalize_title(tokens, None);
    if !out.is_empty() {
        return out;
    }
    if let Some(host) = first_url_host {
        return format!("Inspect {host}");
    }
    if let Some(file) = first_file_name {
        return format!("Review {file}");
    }
    if prompt.contains("```") {
        crate::i18n::tr("Code review")
    } else {
        crate::i18n::tr("New task")
    }
}

pub fn is_weak_title(title: &str) -> bool {
    let t = title.trim();
    if t.is_empty()
        || crate::threads::placeholder(t)
        || t == crate::i18n::tr("New task")
        || t == crate::i18n::tr("Quick chat")
        || t == crate::i18n::tr("Code review")
    {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "quick chat" | "code review" | "help" | "question" | "check this" | "look at this" | "fix this" | "test" | "testing"
    )
}

fn title_from_reply(reply: &str) -> Option<String> {
    let mut in_fence = false;
    let reply_prefixes = [
        "sure! ", "sure, ", "sure. ", "of course! ", "of course, ", "happy to help! ",
        "i'll ", "i will ", "i can ", "i've ", "i have ", "let me ", "let's ",
        "here is ", "here's ", "heres ", "below is ", "this ", "we can ", "we'll ",
        "to do this, ", "certainly! ", "certainly, ", "got it! ", "got it, ",
    ];
    for raw_line in reply.lines() {
        let l = raw_line.trim();
        if l.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || l.is_empty() || l.starts_with('<') {
            continue;
        }
        if l.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | '#' | '`')) {
            continue;
        }
        let mut s = strip_leading_list_or_heading(l);
        // Take first sentence if it's a long paragraph
        if let Some(idx) = s.find(". ")
            && idx >= 8
        {
            s = &s[..idx];
        }
        for _ in 0..3 {
            let lower = s.to_ascii_lowercase();
            let mut matched = false;
            for p in reply_prefixes {
                if lower.starts_with(p) {
                    s = s[p.len()..].trim_start();
                    matched = true;
                    break;
                }
            }
            if !matched {
                break;
            }
        }
        let tokens = clean_inline_tokens(s);
        let candidate = finalize_title(tokens, None);
        if !is_weak_title(&candidate) && candidate.chars().count() >= 6 {
            return Some(candidate);
        }
    }
    None
}

/// Produce a sharp, readable task title immediately from the user prompt,
/// and optionally refine weak/generic titles once the first assistant reply arrives.
pub fn smart_title(prompt: &str, reply_hint: Option<&str>) -> String {
    let base = short_title(prompt);
    if !is_weak_title(&base) {
        return base;
    }
    if let Some(reply) = reply_hint
        && let Some(refined) = title_from_reply(reply)
    {
        return refined;
    }
    base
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

#[cfg(test)]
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

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_greeting() {
        let g = super::parse("sure: {\"greeting\": \"Back to Vouy, Alex?\", \"suggestions\": [\"Fix the light theme\", \"Add a test\"]}").unwrap();
        assert_eq!(g.title, "Back to Vouy, Alex?");
        assert_eq!(g.suggestions.len(), 2);
        assert!(super::parse("no json").is_none());
    }

    #[test]
    fn short_title_strips_filler_and_preserves_verbs() {
        assert_eq!(super::short_title("hey, can you please fix the sidebar deletion bug?"), "Fix the sidebar deletion bug");
        assert_eq!(super::short_title("alr lets build a landing page for Nova Coffee"), "Build a landing page for Nova Coffee");
        assert_eq!(super::short_title("Could you help me debug the auth crash in @app/src/auth.rs"), "Debug the auth crash in auth.rs");
    }

    #[test]
    fn short_title_handles_slash_skills_urls_and_code() {
        assert_eq!(super::short_title("/sites build a portfolio for Maya"), "Site: build a portfolio for Maya");
        assert_eq!(super::short_title("/plan"), "Project plan");
        assert_eq!(super::short_title("$vouy-office-suite create Q3 revenue spreadsheet"), "Create Q3 revenue spreadsheet");
        assert_eq!(super::short_title("https://docs.rs/gpui/latest/gpui/"), "Inspect docs.rs");
        assert_eq!(super::short_title("```rust\nfn main() {}\n```"), crate::i18n::tr("Code review"));
    }

    #[test]
    fn short_title_avoids_dangling_stopwords_and_midword_cuts() {
        let t = super::short_title("Refactor the entire authentication middleware pipeline for the enterprise billing portal");
        assert!(t.chars().count() <= 48);
        assert!(!t.ends_with(" for") && !t.ends_with(" the") && !t.ends_with(" in"));
    }

    #[test]
    fn smart_title_refines_weak_prompt_from_reply() {
        assert_eq!(
            super::smart_title("```rust\nfn broken() {}\n```", Some("Sure! I'll fix the borrow checker lifetime error in `broken()`.")),
            "Fix the borrow checker lifetime error in"
                .strip_suffix(" in")
                .unwrap()
        );
        assert_eq!(
            super::smart_title("Fix the login redirect loop", Some("Sure! Let me look at your router.")),
            "Fix the login redirect loop"
        );
    }
}
