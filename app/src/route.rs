pub fn enabled() -> bool {
    crate::db::pref("route_on").and_then(|v| v.as_bool()).unwrap_or(false)
}

pub fn set_enabled(on: bool) {
    let _ = crate::db::set_pref("route_on", serde_json::json!(on));
}

pub fn list() -> Vec<String> {
    crate::db::pref("route").and_then(|v| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())).unwrap_or_default()
}

fn save(list: &[String]) {
    let _ = crate::db::set_pref("route", serde_json::json!(list));
}

pub fn toggle(model: &str) {
    let mut l = list();
    if let Some(i) = l.iter().position(|m| m == model) {
        l.remove(i);
    } else {
        l.push(model.to_string());
    }
    save(&l);
}

pub fn move_up(model: &str) {
    let mut l = list();
    if let Some(i) = l.iter().position(|m| m == model).filter(|&i| i > 0) {
        l.swap(i, i - 1);
        save(&l);
    }
}

pub fn is_cancel(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("cancel") || e.contains("interrupted by the user") || e.contains("stopped by the user")
}

pub fn short(error: &str) -> String {
    let line = error.lines().next().unwrap_or(error).trim();
    if line.chars().count() > 120 { format!("{}…", line.chars().take(120).collect::<String>()) } else { line.to_string() }
}

pub fn next(route: &[String], offered: &[String], tried: &[String]) -> Option<String> {
    route.iter().find(|m| offered.contains(m) && !tried.contains(m)).cloned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn picks_the_next_untried_model() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let route = s(&["grok/grok-4", "mimo/mimo-v2.6-flash", "ollama/qwen3"]);
        let offered = s(&["grok/grok-4", "mimo/mimo-v2.6-flash", "ollama/qwen3", "apple/apple-on-device"]);
        assert_eq!(super::next(&route, &offered, &s(&["grok/grok-4"])).as_deref(), Some("mimo/mimo-v2.6-flash"));
        assert_eq!(super::next(&route, &offered, &s(&["grok/grok-4", "mimo/mimo-v2.6-flash", "ollama/qwen3"])), None);
        assert!(super::is_cancel("Request cancelled"));
    }
}
