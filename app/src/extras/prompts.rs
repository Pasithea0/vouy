//! Messages the person keeps to send again. Kept in the app's settings.

use serde_json::{Value, json};

const PREF: &str = "saved_prompts";
const MAX: usize = 200;

#[derive(Clone, PartialEq, Debug)]
pub struct Prompt(pub String);

impl Prompt {
    /// The first line that says something.
    pub fn title(&self) -> String {
        let line = self.0.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
        if line.chars().count() > 80 { format!("{}…", line.chars().take(79).collect::<String>().trim_end()) } else { line.to_string() }
    }
}

fn parse(v: Option<Value>) -> Vec<Prompt> {
    v.as_ref().and_then(Value::as_array).into_iter().flatten().filter_map(|p| p.as_str()).map(|s| Prompt(s.into())).collect()
}

/// Newest first, without repeats.
fn with(mut list: Vec<Prompt>, text: &str) -> Vec<Prompt> {
    let new = Prompt(text.trim().to_string());
    list.retain(|p| *p != new);
    list.insert(0, new);
    list.truncate(MAX);
    list
}

pub fn load() -> Vec<Prompt> {
    parse(crate::db::pref(PREF))
}

fn store(list: &[Prompt]) -> Result<(), String> {
    crate::db::set_pref(PREF, json!(list.iter().map(|p| &p.0).collect::<Vec<_>>()))
}

pub fn save(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("Write a message first, then save it.".into());
    }
    if crate::memory::contains_secret(text) {
        return Err("This looks like it holds a key or token, so it wasn't saved.".into());
    }
    store(&with(load(), text))
}

pub fn remove(p: &Prompt) {
    let mut list = load();
    list.retain(|x| x != p);
    let _ = store(&list);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_again_moves_a_prompt_to_the_top() {
        let list = with(with(with(vec![], "review this"), "write tests"), "  review this\n");
        assert_eq!(list, [Prompt("review this".into()), Prompt("write tests".into())]);
        assert_eq!(parse(Some(json!(["a", 3, "b"]))).len(), 2);
        assert!(parse(None).is_empty());
    }

    #[test]
    fn titles_are_one_short_line() {
        assert_eq!(Prompt("\n\n  Fix it  \nmore".into()).title(), "Fix it");
        assert_eq!(Prompt("é".repeat(200)).title().chars().count(), 80);
    }

    #[test]
    fn refuses_keys_and_empty_messages() {
        assert!(save("   ").is_err());
        assert!(save("use sk-proj-abcdefghijklmnopqrstuvwxyz123456").is_err());
    }
}
