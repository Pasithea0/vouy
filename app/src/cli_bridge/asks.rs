//! Questions a CLI asks the user: may it run this, and which of these.
//!
//! The chat gets one as a step (see `frames`), shows its own card and answers
//! with `answer`. A run asks one thing at a time.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde_json::{Value, json};

struct Waiting {
    seen: bool,
    to: Sender<Option<String>>,
}

fn all() -> MutexGuard<'static, HashMap<String, Waiting>> {
    static ALL: OnceLock<Mutex<HashMap<String, Waiting>>> = OnceLock::new();
    ALL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

const PREFIX: &str = "cli-ask-";

/// Whether an open chat shows this question. A chat read from disk has old
/// ones, and those are over.
pub fn seen(id: &str) -> bool {
    all().get_mut(id).map(|w| w.seen = true).is_some()
}

/// Gives the chosen option, or what the user typed. True when the question was
/// a CLI's, so the engine isn't told.
pub fn answer(id: &Value, outcome: &Value) -> bool {
    let Some(id) = id.as_str().filter(|i| i.starts_with(PREFIX)) else { return false };
    if let Some(w) = all().remove(id) {
        let _ = w.to.send(outcome["outcome"]["optionId"].as_str().map(str::to_string));
    }
    true
}

/// One question to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// An ACP tool call: `title`, `kind`, `rawInput`.
    pub call: Value,
    /// ACP options: `optionId`, `name`, `kind`.
    pub options: Value,
    /// The title is a question to answer, not something to allow.
    pub question: bool,
}

/// A question on the screen. Dropping it takes it back.
pub struct Open {
    id: String,
    pub reply: Receiver<Option<String>>,
}

impl Open {
    pub fn new(ask: &Ask) -> Option<(Self, Value)> {
        let id = format!("{PREFIX}{}", super::random_hex(8)?);
        let (to, reply) = channel();
        all().insert(id.clone(), Waiting { seen: false, to });
        let mut call = ask.call.clone();
        call["_meta"] = json!({"vouy": {"question": ask.question}});
        let update = json!({"sessionUpdate": "cli_ask", "id": id, "toolCall": call, "options": ask.options});
        Some((Self { id, reply }, update))
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Whether a chat took it. A crew run or a schedule has nobody to ask.
    pub fn shown(&self) -> bool {
        all().get(&self.id).is_none_or(|w| w.seen)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        all().remove(&self.id);
    }
}
