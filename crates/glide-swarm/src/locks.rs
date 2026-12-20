use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LockTarget {
    Window {
        space: String,
        window_id: String,
    },
    InputField {
        space: String,
        window_id: String,
        field_id: String,
    },
}

impl LockTarget {
    pub fn window(space: impl Into<String>, window_id: impl Into<String>) -> Self {
        Self::Window {
            space: space.into(),
            window_id: window_id.into(),
        }
    }

    pub fn input_field(
        space: impl Into<String>,
        window_id: impl Into<String>,
        field_id: impl Into<String>,
    ) -> Self {
        Self::InputField {
            space: space.into(),
            window_id: window_id.into(),
            field_id: field_id.into(),
        }
    }

    fn conflicts_with(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Window { space: s1, window_id: w1 },
                Self::Window { space: s2, window_id: w2 },
            ) => s1 == s2 && w1 == w2,
            (
                Self::Window { space: s1, window_id: w1 },
                Self::InputField { space: s2, window_id: w2, .. },
            )
            | (
                Self::InputField { space: s1, window_id: w1, .. },
                Self::Window { space: s2, window_id: w2 },
            ) => s1 == s2 && w1 == w2,
            (
                Self::InputField { space: s1, window_id: w1, field_id: f1 },
                Self::InputField { space: s2, window_id: w2, field_id: f2 },
            ) => s1 == s2 && w1 == w2 && f1 == f2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockLease {
    pub agent_id: String,
    pub acquired_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockError {
    AlreadyLocked {
        target: LockTarget,
        held_by: String,
    },
    NotHeldByAgent {
        target: LockTarget,
        requested_by: String,
        held_by: Option<String>,
    },
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyLocked { target, held_by } => {
                write!(f, "target {target:?} is already locked by '{held_by}'")
            }
            Self::NotHeldByAgent { target, requested_by, held_by } => {
                write!(
                    f,
                    "agent '{requested_by}' cannot release {target:?} (held by {held_by:?})"
                )
            }
        }
    }
}

impl std::error::Error for LockError {}

/// Per-window and per-input-field mutex lock table so parallel on-screen agents
/// never collide. Window locks conflict with any input-field lock inside the
/// same window held by a different agent.
#[derive(Clone, Debug, Default)]
pub struct InputLockManager {
    leases: BTreeMap<LockTarget, LockLease>,
}

impl InputLockManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_acquire(
        &mut self,
        agent_id: &str,
        target: LockTarget,
        now_ms: u64,
    ) -> Result<(), LockError> {
        for (existing, lease) in &self.leases {
            if existing.conflicts_with(&target) && lease.agent_id != agent_id {
                return Err(LockError::AlreadyLocked {
                    target,
                    held_by: lease.agent_id.clone(),
                });
            }
        }
        self.leases.insert(
            target,
            LockLease {
                agent_id: agent_id.to_string(),
                acquired_ms: now_ms,
            },
        );
        Ok(())
    }

    /// Atomically acquire multiple targets, rolling back newly acquired locks on contention.
    pub fn try_acquire_batch(
        &mut self,
        agent_id: &str,
        targets: &[LockTarget],
        now_ms: u64,
    ) -> Result<(), LockError> {
        let mut acquired_new = Vec::new();
        for target in targets {
            let already_owned = self
                .leases
                .get(target)
                .is_some_and(|l| l.agent_id == agent_id);
            if let Err(err) = self.try_acquire(agent_id, target.clone(), now_ms) {
                for prev in acquired_new {
                    self.leases.remove(&prev);
                }
                return Err(err);
            }
            if !already_owned {
                acquired_new.push(target.clone());
            }
        }
        Ok(())
    }

    pub fn release(&mut self, agent_id: &str, target: &LockTarget) -> Result<(), LockError> {
        match self.leases.get(target) {
            Some(lease) if lease.agent_id == agent_id => {
                self.leases.remove(target);
                Ok(())
            }
            Some(lease) => Err(LockError::NotHeldByAgent {
                target: target.clone(),
                requested_by: agent_id.to_string(),
                held_by: Some(lease.agent_id.clone()),
            }),
            None => Err(LockError::NotHeldByAgent {
                target: target.clone(),
                requested_by: agent_id.to_string(),
                held_by: None,
            }),
        }
    }

    pub fn release_all(&mut self, agent_id: &str) -> usize {
        let before = self.leases.len();
        self.leases.retain(|_, lease| lease.agent_id != agent_id);
        before - self.leases.len()
    }

    pub fn clear(&mut self) {
        self.leases.clear();
    }

    pub fn holder_of(&self, target: &LockTarget) -> Option<&str> {
        self.leases.get(target).map(|l| l.agent_id.as_str())
    }

    pub fn is_locked_by_other(&self, agent_id: &str, target: &LockTarget) -> bool {
        self.leases
            .iter()
            .any(|(existing, lease)| existing.conflicts_with(target) && lease.agent_id != agent_id)
    }

    pub fn locks_for_agent(&self, agent_id: &str) -> Vec<LockTarget> {
        self.leases
            .iter()
            .filter_map(|(t, l)| (l.agent_id == agent_id).then(|| t.clone()))
            .collect()
    }

    pub fn active_count(&self) -> usize {
        self.leases.len()
    }
}
