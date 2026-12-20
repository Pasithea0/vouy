use serde::{Deserialize, Serialize};

use crate::catalog::VoiceError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceGender {
    Female,
    Male,
    Neutral,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TtsVoiceProfile {
    pub voice_id: String,
    pub display_name: String,
    pub engine_model_id: String,
    pub language: String,
    pub gender: VoiceGender,
    pub speed: f32,
    pub pitch: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crew_role: Option<String>,
}

impl TtsVoiceProfile {
    pub fn new(
        voice_id: impl Into<String>,
        display_name: impl Into<String>,
        engine_model_id: impl Into<String>,
        language: impl Into<String>,
        gender: VoiceGender,
    ) -> Self {
        Self {
            voice_id: voice_id.into(),
            display_name: display_name.into(),
            engine_model_id: engine_model_id.into(),
            language: language.into(),
            gender,
            speed: 1.0,
            pitch: 1.0,
            crew_role: None,
        }
    }

    pub fn with_speed(mut self, speed: f32) -> Self {
        self.speed = speed;
        self
    }

    pub fn with_pitch(mut self, pitch: f32) -> Self {
        self.pitch = pitch;
        self
    }

    pub fn with_crew_role(mut self, role: impl Into<String>) -> Self {
        self.crew_role = Some(role.into());
        self
    }

    pub fn validate(&self) -> Result<(), VoiceError> {
        if self.voice_id.trim().is_empty() {
            return Err(VoiceError::InvalidConfig("voice_id cannot be empty".into()));
        }
        if !(0.5..=2.0).contains(&self.speed) || !self.speed.is_finite() {
            return Err(VoiceError::InvalidConfig(format!(
                "voice speed out of range [0.5, 2.0]: {}",
                self.speed
            )));
        }
        if !(0.5..=2.0).contains(&self.pitch) || !self.pitch.is_finite() {
            return Err(VoiceError::InvalidConfig(format!(
                "voice pitch out of range [0.5, 2.0]: {}",
                self.pitch
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub sample_rate_hz: u32,
    pub utterance_id: u64,
    pub seq: u32,
    pub is_final: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_chunk_latency_ms: Option<u32>,
}

/// Trait hook for streaming TTS engines (Mach Boom, Phonon 31m, Kokoro-82M ONNX, PiVo-1.4M).
pub trait StreamingTtsEngine: Send {
    fn model_id(&self) -> &str;
    fn sample_rate_hz(&self) -> u32;
    fn synthesize_stream(
        &mut self,
        utterance_id: u64,
        text: &str,
        profile: &TtsVoiceProfile,
    ) -> Result<Vec<AudioChunk>, VoiceError>;

    /// Streams audio chunks into `on_chunk`. Returning `false` stops synthesis early (barge-in).
    fn synthesize_chunked(
        &mut self,
        utterance_id: u64,
        text: &str,
        profile: &TtsVoiceProfile,
        on_chunk: &mut dyn FnMut(AudioChunk) -> bool,
    ) -> Result<(), VoiceError> {
        profile.validate()?;
        for chunk in self.synthesize_stream(utterance_id, text, profile)? {
            if !on_chunk(chunk) {
                self.cancel(utterance_id);
                break;
            }
        }
        Ok(())
    }

    fn cancel(&mut self, utterance_id: u64);
}

const KOKORO_MODEL_ID: &str = "kokoro-82m-onnx";

const KOKORO_54_SPECS: &[(&str, &str, &str, VoiceGender)] = &[
    // American English female (11)
    ("af_heart", "Heart", "en-US", VoiceGender::Female),
    ("af_alloy", "Alloy", "en-US", VoiceGender::Female),
    ("af_aoede", "Aoede", "en-US", VoiceGender::Female),
    ("af_bella", "Bella", "en-US", VoiceGender::Female),
    ("af_jessica", "Jessica", "en-US", VoiceGender::Female),
    ("af_kore", "Kore", "en-US", VoiceGender::Female),
    ("af_nicole", "Nicole", "en-US", VoiceGender::Female),
    ("af_nova", "Nova", "en-US", VoiceGender::Female),
    ("af_river", "River", "en-US", VoiceGender::Female),
    ("af_sarah", "Sarah", "en-US", VoiceGender::Female),
    ("af_sky", "Sky", "en-US", VoiceGender::Female),
    // American English male (9)
    ("am_adam", "Adam", "en-US", VoiceGender::Male),
    ("am_echo", "Echo", "en-US", VoiceGender::Male),
    ("am_eric", "Eric", "en-US", VoiceGender::Male),
    ("am_fenrir", "Fenrir", "en-US", VoiceGender::Male),
    ("am_liam", "Liam", "en-US", VoiceGender::Male),
    ("am_michael", "Michael", "en-US", VoiceGender::Male),
    ("am_onyx", "Onyx", "en-US", VoiceGender::Male),
    ("am_puck", "Puck", "en-US", VoiceGender::Male),
    ("am_santa", "Santa", "en-US", VoiceGender::Male),
    // British English female (4)
    ("bf_alice", "Alice", "en-GB", VoiceGender::Female),
    ("bf_emma", "Emma", "en-GB", VoiceGender::Female),
    ("bf_isabella", "Isabella", "en-GB", VoiceGender::Female),
    ("bf_lily", "Lily", "en-GB", VoiceGender::Female),
    // British English male (4)
    ("bm_daniel", "Daniel", "en-GB", VoiceGender::Male),
    ("bm_fable", "Fable", "en-GB", VoiceGender::Male),
    ("bm_george", "George", "en-GB", VoiceGender::Male),
    ("bm_lewis", "Lewis", "en-GB", VoiceGender::Male),
    // Spanish (3)
    ("ef_dora", "Dora", "es-ES", VoiceGender::Female),
    ("em_alex", "Alex", "es-ES", VoiceGender::Male),
    ("em_santa", "Santa ES", "es-ES", VoiceGender::Male),
    // French (1)
    ("ff_siwis", "Siwis", "fr-FR", VoiceGender::Female),
    // Hindi (4)
    ("hf_alpha", "Alpha HI", "hi-IN", VoiceGender::Female),
    ("hf_beta", "Beta HI", "hi-IN", VoiceGender::Female),
    ("hm_omega", "Omega HI", "hi-IN", VoiceGender::Male),
    ("hm_psi", "Psi HI", "hi-IN", VoiceGender::Male),
    // Italian (2)
    ("if_sara", "Sara", "it-IT", VoiceGender::Female),
    ("im_nicola", "Nicola", "it-IT", VoiceGender::Male),
    // Japanese (5)
    ("jf_alpha", "Alpha JP", "ja-JP", VoiceGender::Female),
    ("jf_gongitsune", "Gongitsune", "ja-JP", VoiceGender::Female),
    ("jf_nezumi", "Nezumi", "ja-JP", VoiceGender::Female),
    ("jf_tebukuro", "Tebukuro", "ja-JP", VoiceGender::Female),
    ("jm_kumo", "Kumo", "ja-JP", VoiceGender::Male),
    // Portuguese (3)
    ("pf_dora", "Dora PT", "pt-BR", VoiceGender::Female),
    ("pm_alex", "Alex PT", "pt-BR", VoiceGender::Male),
    ("pm_santa", "Santa PT", "pt-BR", VoiceGender::Male),
    // Mandarin Chinese (8)
    ("zf_xiaobei", "Xiaobei", "zh-CN", VoiceGender::Female),
    ("zf_xiaoni", "Xiaoni", "zh-CN", VoiceGender::Female),
    ("zf_xiaoxiao", "Xiaoxiao", "zh-CN", VoiceGender::Female),
    ("zf_xiaoyi", "Xiaoyi", "zh-CN", VoiceGender::Female),
    ("zm_yunjian", "Yunjian", "zh-CN", VoiceGender::Male),
    ("zm_yunxi", "Yunxi", "zh-CN", VoiceGender::Male),
    ("zm_yunxia", "Yunxia", "zh-CN", VoiceGender::Male),
    ("zm_yunyang", "Yunyang", "zh-CN", VoiceGender::Male),
];

/// Sample registry of all 54 Kokoro-82M voices for single- and multi-voice Crew playback.
#[derive(Clone, Debug)]
pub struct KokoroVoiceRegistry {
    voices: Vec<TtsVoiceProfile>,
}

impl Default for KokoroVoiceRegistry {
    fn default() -> Self {
        let voices = KOKORO_54_SPECS
            .iter()
            .map(|(id, name, lang, gender)| {
                TtsVoiceProfile::new(*id, *name, KOKORO_MODEL_ID, *lang, *gender)
            })
            .collect();
        Self { voices }
    }
}

impl KokoroVoiceRegistry {
    pub fn len(&self) -> usize {
        self.voices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }

    pub fn all(&self) -> &[TtsVoiceProfile] {
        &self.voices
    }

    pub fn get(&self, voice_id: &str) -> Option<&TtsVoiceProfile> {
        self.voices.iter().find(|v| v.voice_id == voice_id)
    }

    pub fn by_language(&self, language_prefix: &str) -> Vec<&TtsVoiceProfile> {
        let prefix = language_prefix.to_ascii_lowercase();
        self.voices
            .iter()
            .filter(|v| v.language.to_ascii_lowercase().starts_with(&prefix))
            .collect()
    }

    /// Deterministically resolves a voice profile for a named Crew teammate or role.
    pub fn for_crew_member(&self, teammate_or_role: &str) -> TtsVoiceProfile {
        let key = teammate_or_role.trim().to_ascii_lowercase();
        let preferred_id = match key.as_str() {
            "coordinator" | "lead" | "planner" => Some("af_heart"),
            "architect" => Some("bm_george"),
            "builder" | "coder" | "implementer" => Some("am_fenrir"),
            "reviewer" | "verifier" | "qa" => Some("bf_emma"),
            "researcher" | "scout" => Some("af_nova"),
            "debugger" => Some("am_michael"),
            "designer" => Some("af_bella"),
            "monitor" => Some("bm_daniel"),
            _ => None,
        };

        if let Some(id) = preferred_id
            && let Some(profile) = self.get(id)
        {
            return profile.clone().with_crew_role(key);
        }

        // Stable FNV-1a index over English voices (28 profiles) when unknown role/name.
        let pool = self.by_language("en");
        let source = if pool.is_empty() {
            self.voices.iter().collect::<Vec<_>>()
        } else {
            pool
        };
        let idx = fnv1a_64(key.as_bytes()) as usize % source.len();
        source[idx].clone().with_crew_role(key)
    }

    /// Assigns distinct voices across a Crew roster, avoiding duplicate IDs where possible.
    pub fn assign_crew_voices(&self, teammate_ids: &[&str]) -> Vec<(String, TtsVoiceProfile)> {
        let mut used = std::collections::HashSet::new();
        let mut assigned = Vec::with_capacity(teammate_ids.len());

        for &member in teammate_ids {
            let mut profile = self.for_crew_member(member);
            if !used.insert(profile.voice_id.clone()) {
                if let Some(alt) = self.voices.iter().find(|v| !used.contains(&v.voice_id)) {
                    profile = alt.clone().with_crew_role(member.trim().to_ascii_lowercase());
                    used.insert(profile.voice_id.clone());
                }
            }
            assigned.push((member.to_string(), profile));
        }
        assigned
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn kokoro_registry_has_54_unique_voices() {
        let registry = KokoroVoiceRegistry::default();
        assert_eq!(registry.len(), 54);
        let ids: HashSet<&str> = registry.all().iter().map(|v| v.voice_id.as_str()).collect();
        assert_eq!(ids.len(), 54);
        assert!(registry.get("af_heart").is_some());
        assert!(registry.get("zm_yunyang").is_some());
        assert_eq!(registry.by_language("en").len(), 28);
    }

    #[test]
    fn crew_voice_lookup_is_deterministic_and_deduplicates_roster() {
        let registry = KokoroVoiceRegistry::default();
        let coord = registry.for_crew_member("Coordinator");
        assert_eq!(coord.voice_id, "af_heart");
        assert_eq!(coord.crew_role.as_deref(), Some("coordinator"));

        let rev1 = registry.for_crew_member("reviewer");
        let rev2 = registry.for_crew_member("REVIEWER");
        assert_eq!(rev1.voice_id, rev2.voice_id);
        assert_ne!(coord.voice_id, rev1.voice_id);

        let roster = ["coordinator", "lead", "builder", "researcher", "custom-alpha", "custom-beta"];
        let assigned = registry.assign_crew_voices(&roster);
        assert_eq!(assigned.len(), roster.len());
        let unique: HashSet<&str> = assigned.iter().map(|(_, p)| p.voice_id.as_str()).collect();
        assert_eq!(unique.len(), roster.len());
    }

    #[test]
    fn voice_profile_validation_checks_bounds() {
        let ok = TtsVoiceProfile::new("af_bella", "Bella", KOKORO_MODEL_ID, "en-US", VoiceGender::Female)
            .with_speed(1.15)
            .with_pitch(0.95);
        assert!(ok.validate().is_ok());

        let bad_speed = ok.clone().with_speed(3.0);
        assert!(matches!(bad_speed.validate(), Err(VoiceError::InvalidConfig(_))));

        let bad_pitch = ok.with_pitch(0.2);
        assert!(matches!(bad_pitch.validate(), Err(VoiceError::InvalidConfig(_))));
    }
}
