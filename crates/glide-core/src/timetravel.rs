use serde::{Deserialize, Serialize};

use crate::types::GlideAction;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UndoOp {
    RestoreClipboard(String),
    RestoreFileMove { from: String, to: String },
    RestoreValue { id: String, previous: String },
    ReopenTab { url: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionLogEntry {
    pub id: u64,
    pub session_id: String,
    pub space: String,
    pub action: GlideAction,
    pub before_dom_hash: String,
    pub undo: Option<UndoOp>,
    pub ts_ms: u64,
}

/// Bounded in-memory Time-Travel Action Log supporting `/undo [n]`.
/// Mirrors cleanly into `app/src/db.rs`'s `action_log` SQLite table.
pub struct TimeTravelLog {
    entries: Vec<ActionLogEntry>,
    next_id: u64,
    cap: usize,
}

impl Default for TimeTravelLog {
    fn default() -> Self {
        Self::new(512)
    }
}

impl TimeTravelLog {
    pub fn new(cap: usize) -> Self {
        Self {
            entries: Vec::new(),
            next_id: 1,
            cap: cap.max(16),
        }
    }

    pub fn record(
        &mut self,
        session_id: impl Into<String>,
        space: impl Into<String>,
        action: GlideAction,
        before_dom_hash: impl Into<String>,
        undo: Option<UndoOp>,
        ts_ms: u64,
    ) -> ActionLogEntry {
        let entry = ActionLogEntry {
            id: self.next_id,
            session_id: session_id.into(),
            space: space.into(),
            action,
            before_dom_hash: before_dom_hash.into(),
            undo,
            ts_ms,
        };
        self.next_id += 1;
        self.entries.push(entry.clone());
        if self.entries.len() > self.cap {
            self.entries.remove(0);
        }
        entry
    }

    pub fn pop_undo(&mut self, count: usize) -> Vec<UndoOp> {
        let mut ops = Vec::new();
        while ops.len() < count {
            let Some(entry) = self.entries.pop() else { break };
            if let Some(u) = entry.undo {
                ops.push(u);
            }
        }
        ops
    }

    pub fn recent(&self, limit: usize) -> &[ActionLogEntry] {
        let start = self.entries.len().saturating_sub(limit);
        &self.entries[start..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pops_reversible_undo_ops_in_lifo_order() {
        let mut log = TimeTravelLog::new(32);
        log.record("s1", "Local", GlideAction::Type { text: "a".into() }, "h1", Some(UndoOp::RestoreClipboard("old1".into())), 1);
        log.record("s1", "Local", GlideAction::Press { id: "e1".into() }, "h2", None, 2);
        log.record("s1", "Local", GlideAction::SetValue { id: "e2".into(), value: "new".into() }, "h3", Some(UndoOp::RestoreValue { id: "e2".into(), previous: "old2".into() }), 3);
        let ops = log.pop_undo(2);
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0], UndoOp::RestoreValue { id: "e2".into(), previous: "old2".into() });
        assert_eq!(ops[1], UndoOp::RestoreClipboard("old1".into()));
    }
}
