use serde_json::Value;
use std::collections::HashMap;
use std::io::BufRead;

#[derive(Default, Clone)]
pub struct Row {
    pub provider: String,
    pub model: String,
    pub calls: u64,
    pub input: u64,
    pub output: u64,
    pub cost: f64,
}

#[derive(Default, Clone)]
pub struct TaskRow {
    pub title: String,
    pub calls: u64,
    pub input: u64,
    pub output: u64,
    pub cost: f64,
    pub last_ms: u64,
}

#[derive(Default, Clone)]
pub struct Summary {
    pub rows: Vec<Row>,
    pub task_rows: Vec<TaskRow>,
    pub daily: Vec<u64>,
    pub week_input: u64,
    pub week_output: u64,
    pub week_cost: f64,
    pub total_input: u64,
    pub total_output: u64,
    pub total_cost: f64,
    pub tasks: usize,
}

pub fn rate_per_m(provider: &str, model: &str) -> (f64, f64) {
    let p = provider.to_ascii_lowercase();
    let m = model.to_ascii_lowercase();
    if matches!(p.as_str(), "ollama" | "ollama-local" | "lmstudio" | "lm-studio" | "llama-cpp" | "vllm" | "jan" | "apple" | "apple-intelligence" | "local")
        || p.starts_with("ollama")
        || m.ends_with(":free")
        || m.contains("apple")
    {
        return (0.0, 0.0);
    }
    if m.contains("opus") {
        (15.0, 75.0)
    } else if m.contains("sonnet") {
        (3.0, 15.0)
    } else if m.contains("haiku") {
        (0.8, 4.0)
    } else if m.contains("deepseek") {
        if m.contains("r1") || m.contains("reasoner") { (0.55, 2.19) } else { (0.27, 1.10) }
    } else if m.contains("grok") {
        if m.contains("mini") || m.contains("fast") { (0.30, 0.50) } else { (3.0, 15.0) }
    } else if m.contains("gemini") {
        if m.contains("flash") || m.contains("lite") { (0.15, 0.60) } else { (1.25, 10.0) }
    } else if m.contains("kimi") || m.contains("moonshot") {
        (0.60, 2.50)
    } else if m.contains("gpt-") || m.contains("codex") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") {
        if m.contains("mini") || m.contains("nano") { (0.25, 1.0) } else { (2.5, 10.0) }
    } else {
        (0.50, 1.50)
    }
}

pub fn estimate_cost_with_cache(provider: &str, model: &str, input: u64, cache_read: u64, output: u64) -> f64 {
    let (ri, ro) = rate_per_m(provider, model);
    let uncached = input.saturating_sub(cache_read);
    (uncached as f64 * ri + cache_read as f64 * (ri * 0.10) + output as f64 * ro) / 1_000_000.0
}

pub fn estimate_cost(provider: &str, model: &str, input: u64, output: u64) -> f64 {
    estimate_cost_with_cache(provider, model, input, 0, output)
}

pub fn usd(cost: f64) -> String {
    if cost <= 0.000_001 {
        "$0".into()
    } else if cost < 0.01 {
        "<$0.01".into()
    } else {
        format!("${cost:.2}")
    }
}

pub fn add_call(map: &mut HashMap<(String, String), Row>, s: &mut Summary, d: &Value, week_start: u64) -> f64 {
    if d["purpose"].as_str().is_some_and(|p| p != "turn") {
        return 0.0;
    }
    if d["outcome"].as_str() == Some("failed") {
        return 0.0;
    }
    let input = d["input_tokens"].as_u64().unwrap_or(0);
    let cache_read = d["cache_read_tokens"].as_u64().unwrap_or(0);
    let output = d["output_tokens"].as_u64().unwrap_or(0);
    let provider = d["provider"].as_str().unwrap_or("unknown").to_string();
    let model = d["served_model"].as_str().or(d["model"].as_str()).unwrap_or("unknown");
    let model = model.strip_prefix(&format!("{provider}/")).unwrap_or(model).to_string();
    let cost = d["cost_usd"]
        .as_f64()
        .unwrap_or_else(|| estimate_cost_with_cache(&provider, &model, input, cache_read, output));
    let r = map.entry((provider.clone(), model.clone())).or_insert_with(|| Row { provider, model, ..Row::default() });
    r.calls += 1;
    r.input += input;
    r.output += output;
    r.cost += cost;
    s.total_input += input;
    s.total_output += output;
    s.total_cost += cost;
    let at = d["at_ms"].as_u64().unwrap_or(0);
    if at >= week_start {
        s.week_input += input;
        s.week_output += output;
        s.week_cost += cost;
    }
    if !s.daily.is_empty() && at > 0 {
        let day_ms = 24 * 3600 * 1000u64;
        let today = week_start.saturating_add(7 * day_ms) / day_ms;
        let d_idx = at / day_ms;
        if d_idx <= today {
            let ago = (today - d_idx) as usize;
            if ago < s.daily.len() {
                let slot = s.daily.len() - 1 - ago;
                s.daily[slot] = s.daily[slot].saturating_add(input + output);
            }
        }
    }
    cost
}

fn load_titles(root: &std::path::Path) -> HashMap<String, String> {
    let mut titles = HashMap::new();
    let Ok(file) = std::fs::File::open(root.join("index.jsonl")) else { return titles };
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        if let Ok(v) = serde_json::from_str::<Value>(&line)
            && let Some(id) = v["id"].as_str()
            && let Some(title) = v["title"].as_str()
            && !title.trim().is_empty()
        {
            titles.insert(id.to_string(), title.to_string());
        }
    }
    titles
}

pub fn load() -> Summary {
    let root = dirs::home_dir().unwrap_or_default().join(".vouy/sessions/v2");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let week_start = now.saturating_sub(7 * 24 * 3600 * 1000);
    let mut s = Summary { daily: vec![0; 280], ..Summary::default() };
    let mut map = HashMap::new();
    let titles = load_titles(&root);
    let Ok(dirs) = std::fs::read_dir(&root) else { return s };
    for entry in dirs.flatten() {
        let Ok(file) = std::fs::File::open(entry.path().join("log.jsonl")) else { continue };
        let id = entry.file_name().to_string_lossy().to_string();
        s.tasks += 1;
        let mut tr = TaskRow {
            title: titles.get(&id).cloned().unwrap_or_else(|| id.chars().take(8).collect()),
            ..TaskRow::default()
        };
        for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
            if !line.contains("\"model_call\"") {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let d = &v["data"];
                if d["purpose"].as_str().is_some_and(|p| p != "turn") {
                    continue;
                }
                if d["outcome"].as_str() == Some("failed") {
                    continue;
                }
                let cost = add_call(&mut map, &mut s, d, week_start);
                tr.calls += 1;
                tr.input += d["input_tokens"].as_u64().unwrap_or(0);
                tr.output += d["output_tokens"].as_u64().unwrap_or(0);
                tr.cost += cost;
                tr.last_ms = tr.last_ms.max(d["at_ms"].as_u64().unwrap_or(0));
            }
        }
        if tr.calls > 0 {
            s.task_rows.push(tr);
        }
    }
    s.rows = map.into_values().collect();
    s.rows.sort_by_key(|r| std::cmp::Reverse(r.input + r.output));
    s.task_rows.sort_by(|a, b| b.last_ms.cmp(&a.last_ms));
    s
}

pub fn short(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}K", n as f64 / 1e3).replace(".0K", "K"),
        _ => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_calls_by_model() {
        let mut map = HashMap::new();
        let mut s = Summary { daily: vec![0; 280], ..Summary::default() };
        let call = serde_json::json!({"purpose": "turn", "provider": "openrouter", "model": "openrouter/x:free", "input_tokens": 1500, "output_tokens": 20, "at_ms": 10});
        add_call(&mut map, &mut s, &call, 5);
        add_call(&mut map, &mut s, &call, 50);
        let r = &map[&("openrouter".to_string(), "x:free".to_string())];
        assert_eq!((r.calls, r.input, s.week_input, s.total_output), (2, 3000, 1500, 40));
        assert_eq!(r.cost, 0.0);
        assert_eq!(short(1500), "1.5K");
        assert_eq!(short(2_000_000), "2M");
    }

    #[test]
    fn estimates_and_formats_cost() {
        assert_eq!(estimate_cost("ollama", "qwen2.5-coder:32b", 100_000, 10_000), 0.0);
        assert_eq!(estimate_cost("ollama-local", "qwen2.5-coder:32b", 100_000, 10_000), 0.0);
        assert_eq!(usd(0.0), "$0");
        assert_eq!(usd(0.002), "<$0.01");
        let c = estimate_cost("anthropic", "claude-sonnet-4", 1_000_000, 100_000);
        assert!((c - 4.5).abs() < 1e-6);
        assert_eq!(usd(c), "$4.50");
    }

    #[test]
    fn skips_failed_calls_and_discounts_cache_read_tokens() {
        let mut map = HashMap::new();
        let mut s = Summary { daily: vec![0; 280], ..Summary::default() };

        let failed = serde_json::json!({
            "purpose": "turn",
            "outcome": "failed",
            "error": "rate_limited",
            "provider": "anthropic",
            "model": "claude-sonnet-4",
            "input_tokens": 0,
            "output_tokens": 0,
            "at_ms": 100
        });
        assert_eq!(add_call(&mut map, &mut s, &failed, 50), 0.0);
        assert!(map.is_empty());
        assert_eq!((s.total_input, s.total_output, s.total_cost), (0, 0, 0.0));

        // Sonnet 4: $3/M input, $0.30/M cache read (10%), $15/M output.
        // 200K uncached ($0.60) + 800K cache_read ($0.24) + 100K output ($1.50) = $2.34.
        let cached = serde_json::json!({
            "purpose": "turn",
            "outcome": "ok",
            "provider": "anthropic",
            "model": "claude-sonnet-4",
            "input_tokens": 1_000_000,
            "cache_read_tokens": 800_000,
            "output_tokens": 100_000,
            "at_ms": 100
        });
        let cost = add_call(&mut map, &mut s, &cached, 50);
        assert!((cost - 2.34).abs() < 1e-6, "expected $2.34, got {cost}");
        let r = &map[&("anthropic".to_string(), "claude-sonnet-4".to_string())];
        assert_eq!((r.calls, r.input, r.output), (1, 1_000_000, 100_000));
        assert!((r.cost - 2.34).abs() < 1e-6);

        // Backward compatibility when cache_read == 0.
        let full = estimate_cost_with_cache("anthropic", "claude-sonnet-4", 1_000_000, 0, 100_000);
        assert!((full - estimate_cost("anthropic", "claude-sonnet-4", 1_000_000, 100_000)).abs() < 1e-9);
    }
}
