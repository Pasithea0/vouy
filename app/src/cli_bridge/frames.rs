//! What a CLI does, on its way to the chat.
//!
//! The engine passes only text and reasoning on, so each step travels inside
//! the reasoning as one JSON object between two record separators. The object
//! is a `session/update` as the engine itself sends them, and `Session::apply`
//! takes it from there. The engine saves the reasoning with the turn, so the
//! steps come back when the chat is opened again and, through `earlier_steps`,
//! when the CLI has to be told what it did before.

use serde_json::{Value, json};

/// JSON never holds this byte unescaped, and `clean` takes it out of a CLI's
/// own words, so nothing it says can pass for a step.
pub const MARK: char = '\u{1e}';

/// The engine ends a turn whose reasoning passes 4 MB, JSON escapes included.
const ROOMY: usize = 900 * 1024;
const FULL: usize = 1600 * 1024;

pub const OUTPUT: usize = 12_000;
const DIFF: usize = 60_000;

pub fn wrap(update: &Value) -> String {
    format!("{MARK}{update}{MARK}")
}

pub fn clean(text: &str) -> String {
    text.replace(MARK, "")
}

/// Keeps the start and the end, where a command's result usually is.
pub fn shorten(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let head = (0..=max * 2 / 3).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    let tail = (text.len() - max / 3..text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
    format!("{}\n… {} characters left out …\n{}", &text[..head], text[head..tail].chars().count(), &text[tail..])
}

/// Makes a step smaller as the turn's room runs out. None once there is none
/// and the step is only detail.
pub fn fit(update: &Value, used: usize) -> Option<String> {
    let frame = wrap(update);
    if used + frame.len() <= ROOMY {
        return Some(frame);
    }
    let mut small = update.clone();
    if let Some(list) = small["content"].as_array_mut() {
        list.retain(|c| c["type"] != "diff");
        for c in list {
            if let Some(t) = c["content"]["text"].as_str().map(|t| shorten(t, 300)) {
                c["content"]["text"] = json!(t);
            }
        }
    }
    if let Some(map) = small["rawInput"].as_object_mut() {
        for v in map.values_mut() {
            if v.as_str().is_some_and(|s| s.len() > 300) || v.is_array() || v.is_object() {
                *v = json!(shorten(v.as_str().unwrap_or(""), 300));
            }
        }
    }
    let frame = wrap(&small);
    (used + frame.len() <= FULL).then_some(frame)
}

pub fn text_content(text: &str) -> Value {
    json!({"type": "content", "content": {"type": "text", "text": shorten(&clean(text), OUTPUT)}})
}

pub fn diff(path: &str, old: Option<&str>, new: &str) -> Option<Value> {
    (new.len() + old.map_or(0, str::len) <= DIFF).then(|| json!({"type": "diff", "path": path, "oldText": old, "newText": new}))
}

/// Long arguments, such as a whole file being written, are in the diff.
pub fn small_input(input: &Value) -> Value {
    let mut out = input.clone();
    if let Some(map) = out.as_object_mut() {
        for v in map.values_mut() {
            if let Some(s) = v.as_str().filter(|s| s.len() > 4000) {
                *v = json!(shorten(s, 4000));
            }
        }
    }
    out
}

/// The steps an earlier answer took, short, for a CLI that starts afresh.
pub fn earlier_steps(reasoning: &str) -> Vec<String> {
    let mut steps: Vec<(String, String)> = vec![];
    for (i, piece) in reasoning.split(MARK).enumerate() {
        if i % 2 == 0 {
            continue;
        }
        let Ok(u) = serde_json::from_str::<Value>(piece) else { continue };
        if u["_meta"]["vouy"]["parent"].is_string() {
            continue;
        }
        let id = u["toolCallId"].as_str().unwrap_or("").to_string();
        match u["sessionUpdate"].as_str() {
            Some("tool_call") => steps.push((id, format!("{} {}", u["title"].as_str().unwrap_or("Tool"), super::target(&u["rawInput"])).trim().to_string())),
            Some("tool_call_update") => {
                let Some(step) = steps.iter_mut().find(|s| s.0 == id) else { continue };
                let text = u["content"].as_array().into_iter().flatten().find_map(|c| c["content"]["text"].as_str()).unwrap_or("");
                let text = shorten(text.trim(), 600);
                let failed = if u["status"] == "failed" { " (failed)" } else { "" };
                step.1.push_str(&format!("{failed}{}{text}", if text.is_empty() { "" } else { "\n" }));
            }
            _ => {}
        }
    }
    let skip = steps.len().saturating_sub(30);
    steps.into_iter().skip(skip).map(|s| s.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_never_outgrows_the_engine() {
        let step = json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed", "content": [text_content(&"é\"".repeat(9000))]});
        let mut used = 0;
        for _ in 0..5000 {
            used += fit(&step, used).map_or(0, |f| f.len());
        }
        assert!(used <= FULL);
        assert!(shorten(&"é".repeat(1000), 100).len() < 200);
    }

    #[test]
    fn earlier_steps_are_short() {
        let call = wrap(&json!({"sessionUpdate": "tool_call", "toolCallId": "a", "title": "Read", "rawInput": {"file_path": "/p/a"}}));
        let end = wrap(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "failed", "content": [text_content("no such file")]}));
        assert_eq!(earlier_steps(&format!("thinking{call}more{end}")), ["Read /p/a (failed)\nno such file"]);
    }
}
