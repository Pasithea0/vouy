use std::fmt;

use glide_core::{CommandAst, ContextTag, ControlMode, SlashCmd, SpaceId};
use serde::{Deserialize, Serialize};

use crate::locks::{InputLockManager, LockError};
use crate::teammate::{MentionError, TeammateSpec, resolve_mentions};

pub const MIN_SWARM_TASKS: usize = 2;
pub const MAX_SWARM_TASKS: usize = 8;

/// Restrained, color-coded cursor halo palette (8 distinct hues aligned with Vouy theme accents).
pub const HALO_PALETTE: &[u32] = &[
    0x3b82f6, // Blue
    0x34d399, // Emerald (Moss)
    0xfb923c, // Amber (Ember)
    0x6366f1, // Indigo
    0xf59e0b, // Warm Gold
    0x06b6d4, // Cyan
    0xec4899, // Rose
    0x84cc16, // Lime
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmKind {
    Swarm,
    Megacook,
    Ultrasweep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Queued,
    Running,
    Paused,
    WaitingConfirm,
    Done,
    Failed,
    Stopped,
}

impl AgentState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Stopped)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::WaitingConfirm => "Waiting confirm",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CursorHalo {
    pub agent_id: String,
    pub label: String,
    pub color_hex: u32,
    #[serde(default)]
    pub x: Option<f32>,
    #[serde(default)]
    pub y: Option<f32>,
    #[serde(default)]
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TaskSpec {
    pub agent_id: String,
    pub teammate_name: String,
    pub role: String,
    pub title: String,
    pub instruction: String,
    pub space: SpaceId,
    pub mode: ControlMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwarmTask {
    pub id: String,
    pub agent_id: String,
    pub teammate_name: String,
    pub role: String,
    pub title: String,
    pub instruction: String,
    pub space: SpaceId,
    pub mode: ControlMode,
    pub state: AgentState,
    pub current_step: String,
    pub progress_pct: u8,
    pub started_ms: Option<u64>,
    pub updated_ms: u64,
    pub elapsed_ms: u64,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub steering_notes: Vec<String>,
    #[serde(default)]
    pub confirm_prompt: Option<String>,
    #[serde(default)]
    pub preview_summary: Option<String>,
    pub halo: CursorHalo,
}

/// Framework-agnostic ViewModel card for Swarm Mission Control (zero GPUI types).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MissionControlTaskCard {
    pub task_id: String,
    pub agent_id: String,
    pub teammate_name: String,
    pub role: String,
    pub title: String,
    pub space_label: String,
    pub space_dot_hex: u32,
    pub halo_color_hex: u32,
    pub state: AgentState,
    pub current_step: String,
    pub elapsed_ms: u64,
    pub progress_pct: u8,
    pub preview_summary: Option<String>,
    pub confirm_prompt: Option<String>,
    pub last_error: Option<String>,
    pub can_pause: bool,
    pub can_resume: bool,
    pub can_steer: bool,
    pub can_takeover: bool,
    pub can_stop: bool,
}

/// Framework-agnostic Mission Control drawer snapshot (zero GPUI types).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MissionControlSnapshot {
    pub run_id: Option<String>,
    pub kind: Option<SwarmKind>,
    pub goal: String,
    pub total_tasks: usize,
    pub running_count: usize,
    pub paused_count: usize,
    pub waiting_confirm_count: usize,
    pub done_count: usize,
    pub failed_count: usize,
    pub stopped_count: usize,
    pub elapsed_ms: u64,
    pub tasks: Vec<MissionControlTaskCard>,
    pub active_halos: Vec<CursorHalo>,
    pub lock_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwarmError {
    InvalidTaskCount { count: usize },
    TaskNotFound(String),
    InvalidTransition {
        task_id: String,
        from: AgentState,
        action: &'static str,
    },
    Mention(MentionError),
    Lock(LockError),
    UnsupportedCommand,
}

impl fmt::Display for SwarmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTaskCount { count } => write!(
                f,
                "swarm task count {count} must be between {MIN_SWARM_TASKS} and {MAX_SWARM_TASKS}"
            ),
            Self::TaskNotFound(id) => write!(f, "swarm task '{id}' not found"),
            Self::InvalidTransition { task_id, from, action } => write!(
                f,
                "cannot {action} task '{task_id}' while in state '{}'",
                from.as_str()
            ),
            Self::Mention(e) => write!(f, "{e}"),
            Self::Lock(e) => write!(f, "{e}"),
            Self::UnsupportedCommand => {
                write!(f, "command must be /swarm, /megacook, or /ultrasweep")
            }
        }
    }
}

impl std::error::Error for SwarmError {}

impl From<MentionError> for SwarmError {
    fn from(value: MentionError) -> Self {
        Self::Mention(value)
    }
}

impl From<LockError> for SwarmError {
    fn from(value: LockError) -> Self {
        Self::Lock(value)
    }
}

#[derive(Clone, Debug, Default)]
pub struct SwarmCoordinator {
    run_counter: u64,
    active_run_id: Option<String>,
    active_kind: Option<SwarmKind>,
    goal: String,
    started_ms: Option<u64>,
    tasks: Vec<SwarmTask>,
    locks: InputLockManager,
}

impl SwarmCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lock_manager(&self) -> &InputLockManager {
        &self.locks
    }

    pub fn lock_manager_mut(&mut self) -> &mut InputLockManager {
        &mut self.locks
    }

    pub fn tasks(&self) -> &[SwarmTask] {
        &self.tasks
    }

    pub fn task(&self, task_id: &str) -> Option<&SwarmTask> {
        self.tasks.iter().find(|t| t.id == task_id)
    }

    pub fn create_run(
        &mut self,
        kind: SwarmKind,
        goal: impl Into<String>,
        specs: Vec<TaskSpec>,
        now_ms: u64,
    ) -> Result<String, SwarmError> {
        if !(MIN_SWARM_TASKS..=MAX_SWARM_TASKS).contains(&specs.len()) {
            return Err(SwarmError::InvalidTaskCount { count: specs.len() });
        }
        self.run_counter += 1;
        let run_id = format!("swarm-{}", self.run_counter);
        self.locks.clear();
        self.active_run_id = Some(run_id.clone());
        self.active_kind = Some(kind);
        self.goal = goal.into();
        self.started_ms = Some(now_ms);

        self.tasks = specs
            .into_iter()
            .enumerate()
            .map(|(idx, s)| {
                let color_hex = HALO_PALETTE[idx % HALO_PALETTE.len()];
                SwarmTask {
                    id: format!("{run_id}-t{}", idx + 1),
                    halo: CursorHalo {
                        agent_id: s.agent_id.clone(),
                        label: s.teammate_name.clone(),
                        color_hex,
                        x: None,
                        y: None,
                        visible: false,
                    },
                    agent_id: s.agent_id,
                    teammate_name: s.teammate_name,
                    role: s.role,
                    title: s.title,
                    instruction: s.instruction,
                    space: s.space,
                    mode: s.mode,
                    state: AgentState::Queued,
                    current_step: "Queued".into(),
                    progress_pct: 0,
                    started_ms: None,
                    updated_ms: now_ms,
                    elapsed_ms: 0,
                    last_error: None,
                    steering_notes: Vec::new(),
                    confirm_prompt: None,
                    preview_summary: None,
                }
            })
            .collect();

        Ok(run_id)
    }

    /// Decompose a `/swarm`, `/megacook`, or `/ultrasweep` command into 2–8 parallel tasks.
    ///
    /// Strictly validates `@mentions` via `resolve_mentions` with zero silent substitution.
    pub fn plan_from_command(
        &mut self,
        ast: &CommandAst,
        crew: &[TeammateSpec],
        now_ms: u64,
    ) -> Result<String, SwarmError> {
        let mentioned = resolve_mentions(ast, crew)?;
        let (kind, goal, specs) = match &ast.slash {
            Some(SlashCmd::Swarm { goal }) => {
                let effective_goal = if goal.trim().is_empty() {
                    ast.body.clone()
                } else {
                    goal.clone()
                };
                let specs = decompose_swarm(&effective_goal, &mentioned);
                (SwarmKind::Swarm, effective_goal, specs)
            }
            Some(SlashCmd::Megacook { goal }) => {
                let effective_goal = if goal.trim().is_empty() {
                    ast.body.clone()
                } else {
                    goal.clone()
                };
                let specs = decompose_megacook(&effective_goal, &mentioned, ast);
                (SwarmKind::Megacook, effective_goal, specs)
            }
            Some(SlashCmd::Ultrasweep { target }) => {
                let effective_goal = target
                    .clone()
                    .unwrap_or_else(|| "Workspace cleanup & triage".into());
                let specs = decompose_ultrasweep(&effective_goal, &mentioned, ast);
                (SwarmKind::Ultrasweep, effective_goal, specs)
            }
            _ => return Err(SwarmError::UnsupportedCommand),
        };

        self.create_run(kind, goal, specs, now_ms)
    }

    fn task_mut(&mut self, task_id: &str) -> Result<&mut SwarmTask, SwarmError> {
        self.tasks
            .iter_mut()
            .find(|t| t.id == task_id)
            .ok_or_else(|| SwarmError::TaskNotFound(task_id.to_string()))
    }

    fn tick_elapsed(task: &mut SwarmTask, now_ms: u64) {
        if let Some(started) = task.started_ms {
            task.elapsed_ms = now_ms.saturating_sub(started);
        }
        task.updated_ms = now_ms;
    }

    pub fn start_task(&mut self, task_id: &str, now_ms: u64) -> Result<(), SwarmError> {
        let task = self.task_mut(task_id)?;
        if task.state != AgentState::Queued {
            return Err(SwarmError::InvalidTransition {
                task_id: task_id.into(),
                from: task.state,
                action: "start",
            });
        }
        task.state = AgentState::Running;
        task.started_ms = Some(now_ms);
        task.updated_ms = now_ms;
        task.current_step = "Starting".into();
        task.halo.visible = task.mode == ControlMode::Live;
        Ok(())
    }

    pub fn pause_task(&mut self, task_id: &str, now_ms: u64) -> Result<(), SwarmError> {
        let agent_id = {
            let task = self.task_mut(task_id)?;
            if !matches!(task.state, AgentState::Running | AgentState::WaitingConfirm) {
                return Err(SwarmError::InvalidTransition {
                    task_id: task_id.into(),
                    from: task.state,
                    action: "pause",
                });
            }
            task.state = AgentState::Paused;
            task.current_step = "Paused".into();
            task.halo.visible = false;
            Self::tick_elapsed(task, now_ms);
            task.agent_id.clone()
        };
        self.locks.release_all(&agent_id);
        Ok(())
    }

    pub fn resume_task(&mut self, task_id: &str, now_ms: u64) -> Result<(), SwarmError> {
        let task = self.task_mut(task_id)?;
        if task.state != AgentState::Paused {
            return Err(SwarmError::InvalidTransition {
                task_id: task_id.into(),
                from: task.state,
                action: "resume",
            });
        }
        task.state = AgentState::Running;
        task.current_step = "Resumed".into();
        task.halo.visible = task.mode == ControlMode::Live;
        Self::tick_elapsed(task, now_ms);
        Ok(())
    }

    pub fn request_confirm(
        &mut self,
        task_id: &str,
        prompt: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), SwarmError> {
        let task = self.task_mut(task_id)?;
        if task.state != AgentState::Running {
            return Err(SwarmError::InvalidTransition {
                task_id: task_id.into(),
                from: task.state,
                action: "request_confirm",
            });
        }
        task.state = AgentState::WaitingConfirm;
        task.confirm_prompt = Some(prompt.into());
        task.current_step = "Waiting for confirmation".into();
        Self::tick_elapsed(task, now_ms);
        Ok(())
    }

    pub fn approve_confirm(&mut self, task_id: &str, now_ms: u64) -> Result<(), SwarmError> {
        let task = self.task_mut(task_id)?;
        if task.state != AgentState::WaitingConfirm {
            return Err(SwarmError::InvalidTransition {
                task_id: task_id.into(),
                from: task.state,
                action: "approve_confirm",
            });
        }
        task.state = AgentState::Running;
        task.confirm_prompt = None;
        task.current_step = "Confirmed; continuing".into();
        Self::tick_elapsed(task, now_ms);
        Ok(())
    }

    pub fn steer_task(
        &mut self,
        task_id: &str,
        note: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), SwarmError> {
        let task = self.task_mut(task_id)?;
        if task.state.is_terminal() {
            return Err(SwarmError::InvalidTransition {
                task_id: task_id.into(),
                from: task.state,
                action: "steer",
            });
        }
        let clean = note.into();
        task.steering_notes.push(clean.clone());
        task.current_step = format!("Steered: {clean}");
        Self::tick_elapsed(task, now_ms);
        Ok(())
    }

    pub fn takeover_task(&mut self, task_id: &str, now_ms: u64) -> Result<(), SwarmError> {
        let agent_id = {
            let task = self.task_mut(task_id)?;
            if !matches!(task.state, AgentState::Running | AgentState::WaitingConfirm) {
                return Err(SwarmError::InvalidTransition {
                    task_id: task_id.into(),
                    from: task.state,
                    action: "takeover",
                });
            }
            task.state = AgentState::Paused;
            task.mode = ControlMode::Live;
            task.confirm_prompt = None;
            task.current_step = "Human took over".into();
            task.halo.visible = false;
            Self::tick_elapsed(task, now_ms);
            task.agent_id.clone()
        };
        self.locks.release_all(&agent_id);
        Ok(())
    }

    pub fn complete_task(
        &mut self,
        task_id: &str,
        summary: Option<String>,
        now_ms: u64,
    ) -> Result<(), SwarmError> {
        let agent_id = {
            let task = self.task_mut(task_id)?;
            if task.state != AgentState::Running {
                return Err(SwarmError::InvalidTransition {
                    task_id: task_id.into(),
                    from: task.state,
                    action: "complete",
                });
            }
            task.state = AgentState::Done;
            task.progress_pct = 100;
            task.current_step = "Completed".into();
            task.preview_summary = summary;
            task.confirm_prompt = None;
            task.halo.visible = false;
            Self::tick_elapsed(task, now_ms);
            task.agent_id.clone()
        };
        self.locks.release_all(&agent_id);
        Ok(())
    }

    pub fn fail_task(
        &mut self,
        task_id: &str,
        error: impl Into<String>,
        now_ms: u64,
    ) -> Result<(), SwarmError> {
        let agent_id = {
            let task = self.task_mut(task_id)?;
            if task.state.is_terminal() {
                return Err(SwarmError::InvalidTransition {
                    task_id: task_id.into(),
                    from: task.state,
                    action: "fail",
                });
            }
            let msg = error.into();
            task.state = AgentState::Failed;
            task.last_error = Some(msg.clone());
            task.current_step = format!("Failed: {msg}");
            task.confirm_prompt = None;
            task.halo.visible = false;
            Self::tick_elapsed(task, now_ms);
            task.agent_id.clone()
        };
        self.locks.release_all(&agent_id);
        Ok(())
    }

    pub fn stop_task(&mut self, task_id: &str, now_ms: u64) -> Result<(), SwarmError> {
        let agent_id = {
            let task = self.task_mut(task_id)?;
            if task.state.is_terminal() {
                return Err(SwarmError::InvalidTransition {
                    task_id: task_id.into(),
                    from: task.state,
                    action: "stop",
                });
            }
            task.state = AgentState::Stopped;
            task.current_step = "Stopped".into();
            task.confirm_prompt = None;
            task.halo.visible = false;
            Self::tick_elapsed(task, now_ms);
            task.agent_id.clone()
        };
        self.locks.release_all(&agent_id);
        Ok(())
    }

    /// Global kill switch (double-Esc): stops every non-terminal task and clears all locks.
    pub fn stop_all(&mut self, now_ms: u64) -> usize {
        let mut stopped = 0;
        for task in &mut self.tasks {
            if !task.state.is_terminal() {
                task.state = AgentState::Stopped;
                task.current_step = "Stopped (kill switch)".into();
                task.confirm_prompt = None;
                task.halo.visible = false;
                Self::tick_elapsed(task, now_ms);
                stopped += 1;
            }
        }
        self.locks.clear();
        stopped
    }

    pub fn update_step(
        &mut self,
        task_id: &str,
        step: impl Into<String>,
        progress_pct: u8,
        preview: Option<String>,
        now_ms: u64,
    ) -> Result<(), SwarmError> {
        let task = self.task_mut(task_id)?;
        task.current_step = step.into();
        task.progress_pct = progress_pct.min(100);
        if preview.is_some() {
            task.preview_summary = preview;
        }
        Self::tick_elapsed(task, now_ms);
        Ok(())
    }

    pub fn update_halo_pos(
        &mut self,
        task_id: &str,
        x: f32,
        y: f32,
        visible: bool,
    ) -> Result<(), SwarmError> {
        let task = self.task_mut(task_id)?;
        task.halo.x = Some(x);
        task.halo.y = Some(y);
        task.halo.visible = visible;
        Ok(())
    }

    pub fn snapshot(&self, now_ms: u64) -> MissionControlSnapshot {
        let mut running_count = 0;
        let mut paused_count = 0;
        let mut waiting_confirm_count = 0;
        let mut done_count = 0;
        let mut failed_count = 0;
        let mut stopped_count = 0;

        let mut active_halos = Vec::new();
        let mut cards = Vec::with_capacity(self.tasks.len());

        for t in &self.tasks {
            match t.state {
                AgentState::Running => running_count += 1,
                AgentState::Paused => paused_count += 1,
                AgentState::WaitingConfirm => waiting_confirm_count += 1,
                AgentState::Done => done_count += 1,
                AgentState::Failed => failed_count += 1,
                AgentState::Stopped => stopped_count += 1,
                AgentState::Queued => {}
            }
            if t.halo.visible {
                active_halos.push(t.halo.clone());
            }
            let elapsed_ms = if matches!(t.state, AgentState::Running | AgentState::WaitingConfirm) {
                t.started_ms
                    .map(|s| now_ms.saturating_sub(s))
                    .unwrap_or(t.elapsed_ms)
            } else {
                t.elapsed_ms
            };
            cards.push(MissionControlTaskCard {
                task_id: t.id.clone(),
                agent_id: t.agent_id.clone(),
                teammate_name: t.teammate_name.clone(),
                role: t.role.clone(),
                title: t.title.clone(),
                space_label: t.space.label(),
                space_dot_hex: t.space.dot_hex(),
                halo_color_hex: t.halo.color_hex,
                state: t.state,
                current_step: t.current_step.clone(),
                elapsed_ms,
                progress_pct: t.progress_pct,
                preview_summary: t.preview_summary.clone(),
                confirm_prompt: t.confirm_prompt.clone(),
                last_error: t.last_error.clone(),
                can_pause: matches!(t.state, AgentState::Running | AgentState::WaitingConfirm),
                can_resume: t.state == AgentState::Paused,
                can_steer: !t.state.is_terminal(),
                can_takeover: matches!(t.state, AgentState::Running | AgentState::WaitingConfirm),
                can_stop: !t.state.is_terminal(),
            });
        }

        let elapsed_ms = self
            .started_ms
            .map(|s| now_ms.saturating_sub(s))
            .unwrap_or(0);

        MissionControlSnapshot {
            run_id: self.active_run_id.clone(),
            kind: self.active_kind,
            goal: self.goal.clone(),
            total_tasks: cards.len(),
            running_count,
            paused_count,
            waiting_confirm_count,
            done_count,
            failed_count,
            stopped_count,
            elapsed_ms,
            tasks: cards,
            active_halos,
            lock_count: self.locks.active_count(),
        }
    }
}

fn split_clauses(goal: &str) -> Vec<String> {
    let mut parts = Vec::new();
    for seg in goal.split([';', '\n']) {
        for sub in seg.split(" and ") {
            let clean = sub.trim();
            if !clean.is_empty() {
                parts.push(clean.to_string());
            }
        }
    }
    parts
}

fn teammate_or_fallback(mentioned: &[TeammateSpec], idx: usize, fallback_label: &str) -> (String, String, String, SpaceId, ControlMode) {
    if let Some(m) = mentioned.get(idx) {
        let space = m.resolved_space();
        let mode = m.resolved_mode();
        (m.id.clone(), m.name.clone(), m.role.clone(), space, mode)
    } else if !mentioned.is_empty() {
        let m = &mentioned[idx % mentioned.len()];
        let space = m.resolved_space();
        let mode = m.resolved_mode();
        (format!("{}-{}", m.id, idx + 1), m.name.clone(), m.role.clone(), space, mode)
    } else {
        (
            format!("agent-{}", idx + 1),
            format!("Worker {}", idx + 1),
            fallback_label.to_string(),
            SpaceId::local(ControlMode::Ghost),
            ControlMode::Ghost,
        )
    }
}

fn decompose_swarm(goal: &str, mentioned: &[TeammateSpec]) -> Vec<TaskSpec> {
    let clauses = split_clauses(goal);
    let target_count = clauses
        .len()
        .max(mentioned.len())
        .clamp(MIN_SWARM_TASKS, MAX_SWARM_TASKS);

    let mut specs = Vec::with_capacity(target_count);
    for idx in 0..target_count {
        let (agent_id, teammate_name, role, space, mode) =
            teammate_or_fallback(mentioned, idx, "Swarm Worker");
        let instruction = if let Some(c) = clauses.get(idx) {
            c.clone()
        } else if clauses.is_empty() {
            match idx {
                0 => "Inspect context and draft execution plan".into(),
                _ => "Execute and verify assigned lane".into(),
            }
        } else if idx == 0 {
            format!("Primary lane: {}", clauses[0])
        } else {
            format!("Verify & synthesize: {}", clauses[0])
        };
        let title = format!("Task {}", idx + 1);
        specs.push(TaskSpec {
            agent_id,
            teammate_name,
            role,
            title,
            instruction,
            space,
            mode,
        });
    }
    specs
}

fn decompose_megacook(goal: &str, mentioned: &[TeammateSpec], ast: &CommandAst) -> Vec<TaskSpec> {
    let isolated_space = if ast.tags.iter().any(|t| matches!(t, ContextTag::Cloud)) {
        SpaceId::cloud("instabox")
    } else {
        SpaceId::vm("omarchy")
    };

    let stages = [
        ("Provision & inspect", format!("Prepare isolated workspace for: {goal}")),
        ("Build & implement", format!("Execute deep changes for: {goal}")),
        ("Verify & test", format!("Run tests and verify output for: {goal}")),
        ("Summarize diff", format!("Produce structured summary for: {goal}")),
    ];

    stages
        .iter()
        .enumerate()
        .map(|(idx, (title, instruction))| {
            let (agent_id, teammate_name, role, _, _) =
                teammate_or_fallback(mentioned, idx, "Megacook Runner");
            TaskSpec {
                agent_id,
                teammate_name,
                role,
                title: (*title).into(),
                instruction: instruction.clone(),
                space: isolated_space.clone(),
                mode: ControlMode::Ghost,
            }
        })
        .collect()
}

fn decompose_ultrasweep(goal: &str, mentioned: &[TeammateSpec], ast: &CommandAst) -> Vec<TaskSpec> {
    let mut lanes: Vec<(String, String)> = Vec::new();
    for tag in &ast.tags {
        let lane = match tag {
            ContextTag::Toolkit(k) => (
                format!("Sweep #{k}"),
                format!("Triage and clean stale items in #{k} ({goal})"),
            ),
            ContextTag::Tab => (
                "Sweep tabs".into(),
                format!("Group and close stale browser tabs ({goal})"),
            ),
            ContextTag::File(p) => (
                format!("Sweep {p}"),
                format!("Organize and tidy {p} ({goal})"),
            ),
            ContextTag::Window => (
                "Sweep windows".into(),
                format!("Close idle windows and organize layout ({goal})"),
            ),
            ContextTag::Clipboard => (
                "Sweep clipboard".into(),
                format!("Clean and archive clipboard history ({goal})"),
            ),
            ContextTag::Screen | ContextTag::Vm | ContextTag::Cloud => continue,
        };
        lanes.push(lane);
    }

    if lanes.is_empty() {
        lanes = vec![
            ("Inbox triage".into(), format!("Triage unread inbox items ({goal})")),
            ("Chat digest".into(), format!("Summarize noisy channels and threads ({goal})")),
            ("Stale tabs".into(), format!("Identify and close duplicate/stale tabs ({goal})")),
            ("Desktop cleanup".into(), format!("Organize cluttered desktop/downloads ({goal})")),
        ];
    } else if lanes.len() == 1 {
        lanes.push((
            "Summary report".into(),
            format!("Verify swept items and summarize changes ({goal})"),
        ));
    }

    lanes.truncate(MAX_SWARM_TASKS);
    lanes
        .into_iter()
        .enumerate()
        .map(|(idx, (title, instruction))| {
            let (agent_id, teammate_name, role, space, _) =
                teammate_or_fallback(mentioned, idx, "Ultrasweep Agent");
            TaskSpec {
                agent_id,
                teammate_name,
                role,
                title,
                instruction,
                space,
                mode: ControlMode::Ghost,
            }
        })
        .collect()
}
