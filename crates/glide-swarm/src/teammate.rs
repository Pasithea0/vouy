use std::fmt;

use glide_core::{CommandAst, ControlMode, SpaceId};
use serde::{Deserialize, Serialize};

/// Extended Vouy Crew teammate profile (mirrors `app/src/crew.rs::BotProfile`
/// with serde defaults so legacy `~/.vouy/crew.json` profiles deserialize cleanly).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TeammateSpec {
    pub id: String,
    pub name: String,
    pub role: String,
    #[serde(default)]
    pub voice_id: Option<String>,
    #[serde(default)]
    pub voice_speed: Option<f32>,
    #[serde(default)]
    pub voice_pitch: Option<f32>,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub default_space: Option<String>,
    #[serde(default)]
    pub ghost_default: bool,
    #[serde(default)]
    pub toolkits: Vec<String>,
}

impl TeammateSpec {
    pub fn resolved_space(&self) -> SpaceId {
        if let Some(spec) = self.default_space.as_deref().map(str::trim) {
            let lower = spec.to_ascii_lowercase();
            if lower == "local:ghost" {
                return SpaceId::local(ControlMode::Ghost);
            }
            if lower == "local:live" || lower == "local" {
                return SpaceId::local(ControlMode::Live);
            }
            if let Some(name) = spec.strip_prefix("vm:").or_else(|| spec.strip_prefix("VM:")) {
                let clean = name.trim();
                if !clean.is_empty() {
                    return SpaceId::vm(clean);
                }
            }
            if let Some(name) = spec.strip_prefix("cloud:").or_else(|| spec.strip_prefix("Cloud:")) {
                let clean = name.trim();
                if !clean.is_empty() {
                    return SpaceId::cloud(clean);
                }
            }
        }
        if self.ghost_default {
            SpaceId::local(ControlMode::Ghost)
        } else {
            SpaceId::local(ControlMode::Live)
        }
    }

    pub fn resolved_mode(&self) -> ControlMode {
        self.resolved_space().mode
    }

    /// Validate optional voice prosody overrides (`speed: 0.8..=1.4`, `pitch: -0.2..=0.2`).
    pub fn validate_voice(&self) -> Result<(), String> {
        if let Some(speed) = self.voice_speed
            && !(0.8..=1.4).contains(&speed)
        {
            return Err(format!(
                "teammate '{}' voice_speed {speed} out of range (0.8..=1.4)",
                self.id
            ));
        }
        if let Some(pitch) = self.voice_pitch
            && !(-0.2..=0.2).contains(&pitch)
        {
            return Err(format!(
                "teammate '{}' voice_pitch {pitch} out of range (-0.2..=0.2)",
                self.id
            ));
        }
        Ok(())
    }

    fn slug_name(&self) -> String {
        self.name
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '_'], "-")
    }

    fn matches_handle(&self, handle: &str) -> bool {
        let needle = handle.trim().trim_start_matches('@').to_ascii_lowercase();
        if needle.is_empty() {
            return false;
        }
        self.id.eq_ignore_ascii_case(&needle)
            || self.name.eq_ignore_ascii_case(&needle)
            || self.slug_name() == needle
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionError {
    UnknownTeammate {
        name: String,
        available: Vec<String>,
    },
}

impl fmt::Display for MentionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTeammate { name, available } => {
                if available.is_empty() {
                    write!(f, "unknown teammate '@{name}' (no Crew teammates configured)")
                } else {
                    write!(
                        f,
                        "unknown teammate '@{name}'; available: {}",
                        available
                            .iter()
                            .map(|id| format!("@{id}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
        }
    }
}

impl std::error::Error for MentionError {}

/// Strictly resolve `@mentions` in a `CommandAst` against the Crew registry.
///
/// Preserves Vouy's rule: **never silently substitute** an unknown `@teammate`.
/// Supports `@all` to expand to every teammate while still validating any other
/// explicit `@mention` in the same command.
pub fn resolve_mentions(
    ast: &CommandAst,
    crew: &[TeammateSpec],
) -> Result<Vec<TeammateSpec>, MentionError> {
    let available: Vec<String> = crew.iter().map(|t| t.id.clone()).collect();
    let mut resolved: Vec<TeammateSpec> = Vec::new();
    let mut seen_ids: Vec<String> = Vec::new();

    for raw in &ast.mentions {
        let handle = raw.trim().trim_start_matches('@').to_ascii_lowercase();
        if handle.is_empty() {
            continue;
        }
        if handle == "all" {
            for member in crew {
                if !seen_ids.iter().any(|id| id.eq_ignore_ascii_case(&member.id)) {
                    seen_ids.push(member.id.clone());
                    resolved.push(member.clone());
                }
            }
            continue;
        }
        let Some(found) = crew.iter().find(|t| t.matches_handle(&handle)) else {
            return Err(MentionError::UnknownTeammate {
                name: handle,
                available,
            });
        };
        if !seen_ids.iter().any(|id| id.eq_ignore_ascii_case(&found.id)) {
            seen_ids.push(found.id.clone());
            resolved.push(found.clone());
        }
    }

    Ok(resolved)
}
