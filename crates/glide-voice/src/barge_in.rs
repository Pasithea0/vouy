use serde::{Deserialize, Serialize};

use crate::vad::VadDecision;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BargeInConfig {
    /// Target maximum latency (ms) from speech onset to playback cut signal.
    pub cut_budget_ms: u64,
    /// Enables acoustic echo cancellation (AEC) suppression gating while TTS plays.
    pub aec_enabled: bool,
    /// Base microphone RMS threshold for speech onset detection.
    pub onset_threshold: f32,
    /// Multiplier applied to reference speaker RMS when AEC echo suppression is active.
    pub echo_leak_ratio: f32,
}

impl Default for BargeInConfig {
    fn default() -> Self {
        Self {
            cut_budget_ms: 15,
            aec_enabled: true,
            onset_threshold: 0.025,
            echo_leak_ratio: 0.35,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BargeInReason {
    UserSpeechOnset,
    ManualInterrupt,
    PhraseStopCommand,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BargeInSignal {
    pub utterance_id: u64,
    pub detected_at_ms: u64,
    pub cut_latency_ms: u64,
    pub within_budget: bool,
    pub reason: BargeInReason,
}

/// Controls `<15 ms` TTS playback interruption on user speech onset, with
/// AEC echo-suppression gating to prevent speaker output from self-interrupting.
#[derive(Clone, Debug)]
pub struct BargeInController {
    config: BargeInConfig,
    tts_playing: bool,
    active_utterance_id: Option<u64>,
    aec_echo_suppression: bool,
    cut_requested: bool,
    last_onset_ms: Option<u64>,
    last_signal: Option<BargeInSignal>,
    total_cuts: u64,
}

impl Default for BargeInController {
    fn default() -> Self {
        Self::new(BargeInConfig::default())
    }
}

impl BargeInController {
    pub fn new(config: BargeInConfig) -> Self {
        let aec_echo_suppression = config.aec_enabled;
        Self {
            config,
            tts_playing: false,
            active_utterance_id: None,
            aec_echo_suppression,
            cut_requested: false,
            last_onset_ms: None,
            last_signal: None,
            total_cuts: 0,
        }
    }

    pub fn begin_playback(&mut self, utterance_id: u64) {
        self.tts_playing = true;
        self.active_utterance_id = Some(utterance_id);
        self.cut_requested = false;
        self.last_onset_ms = None;
    }

    pub fn end_playback(&mut self, utterance_id: u64) {
        if self.active_utterance_id == Some(utterance_id) {
            self.tts_playing = false;
            self.active_utterance_id = None;
            self.last_onset_ms = None;
        }
    }

    pub fn set_aec_echo_suppression(&mut self, active: bool) {
        self.aec_echo_suppression = active;
    }

    pub fn is_aec_echo_suppression_active(&self) -> bool {
        self.aec_echo_suppression
    }

    pub fn is_tts_playing(&self) -> bool {
        self.tts_playing
    }

    pub fn is_playback_cut(&self) -> bool {
        self.cut_requested
    }

    pub fn last_signal(&self) -> Option<&BargeInSignal> {
        self.last_signal.as_ref()
    }

    pub fn total_cuts(&self) -> u64 {
        self.total_cuts
    }

    pub fn effective_threshold(&self, echo_ref_rms: f32) -> f32 {
        if self.aec_echo_suppression && self.tts_playing {
            self.config
                .onset_threshold
                .max(echo_ref_rms.max(0.0) * self.config.echo_leak_ratio)
        } else {
            self.config.onset_threshold
        }
    }

    /// Evaluates a VAD decision during active TTS playback.
    /// Emits a cut signal immediately on user speech onset.
    pub fn evaluate_vad(&mut self, decision: &VadDecision, now_ms: u64) -> Option<BargeInSignal> {
        if !self.tts_playing || self.cut_requested {
            return None;
        }
        match *decision {
            VadDecision::SpeechStart { rms, .. } => {
                if self.aec_echo_suppression && rms < self.config.onset_threshold {
                    return None;
                }
                self.trigger_cut(BargeInReason::UserSpeechOnset, now_ms, now_ms)
            }
            VadDecision::SpeechContinue { rms, .. } => {
                if self.aec_echo_suppression && rms < self.config.onset_threshold {
                    return None;
                }
                let onset = *self.last_onset_ms.get_or_insert(now_ms);
                self.trigger_cut(BargeInReason::UserSpeechOnset, onset, now_ms)
            }
            VadDecision::SpeechEnd { .. } | VadDecision::Silence { .. } => {
                self.last_onset_ms = None;
                None
            }
        }
    }

    /// Evaluates raw mic RMS against the TTS reference RMS using the AEC suppression flag.
    pub fn evaluate_frame(
        &mut self,
        mic_rms: f32,
        echo_ref_rms: f32,
        now_ms: u64,
    ) -> Option<BargeInSignal> {
        if !self.tts_playing || self.cut_requested {
            return None;
        }
        let threshold = self.effective_threshold(echo_ref_rms);
        if mic_rms >= threshold {
            let onset = *self.last_onset_ms.get_or_insert(now_ms);
            self.trigger_cut(BargeInReason::UserSpeechOnset, onset, now_ms)
        } else {
            self.last_onset_ms = None;
            None
        }
    }

    pub fn force_cut(&mut self, reason: BargeInReason, now_ms: u64) -> Option<BargeInSignal> {
        if !self.tts_playing || self.cut_requested {
            return None;
        }
        self.trigger_cut(reason, now_ms, now_ms)
    }

    pub fn reset(&mut self) {
        self.tts_playing = false;
        self.active_utterance_id = None;
        self.cut_requested = false;
        self.last_onset_ms = None;
        self.last_signal = None;
        self.total_cuts = 0;
        self.aec_echo_suppression = self.config.aec_enabled;
    }

    fn trigger_cut(
        &mut self,
        reason: BargeInReason,
        onset_ms: u64,
        cut_ms: u64,
    ) -> Option<BargeInSignal> {
        let utterance_id = self.active_utterance_id?;
        let cut_latency_ms = cut_ms.saturating_sub(onset_ms);
        let signal = BargeInSignal {
            utterance_id,
            detected_at_ms: onset_ms,
            cut_latency_ms,
            within_budget: cut_latency_ms < self.config.cut_budget_ms,
            reason,
        };
        self.cut_requested = true;
        self.tts_playing = false;
        self.active_utterance_id = None;
        self.last_onset_ms = None;
        self.total_cuts += 1;
        self.last_signal = Some(signal.clone());
        Some(signal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_playback_within_15ms_budget_on_speech_onset() {
        let mut ctrl = BargeInController::default();
        ctrl.begin_playback(7);
        assert!(ctrl.is_tts_playing());

        let sig = ctrl
            .evaluate_vad(
                &VadDecision::SpeechStart {
                    probability: 0.92,
                    rms: 0.08,
                    zcr: 0.09,
                },
                1_200,
            )
            .expect("speech onset should trigger cut");
        assert_eq!(sig.utterance_id, 7);
        assert_eq!(sig.reason, BargeInReason::UserSpeechOnset);
        assert!(sig.cut_latency_ms < 15);
        assert!(sig.within_budget);
        assert!(ctrl.is_playback_cut());
        assert!(!ctrl.is_tts_playing());
        assert_eq!(ctrl.total_cuts(), 1);
    }

    #[test]
    fn aec_echo_suppression_ignores_speaker_leak_but_cuts_loud_user_speech() {
        let mut ctrl = BargeInController::new(BargeInConfig {
            cut_budget_ms: 15,
            aec_enabled: true,
            onset_threshold: 0.025,
            echo_leak_ratio: 0.4,
        });
        ctrl.begin_playback(42);
        assert!(ctrl.is_aec_echo_suppression_active());

        // Speaker reference is 0.25 -> effective threshold is 0.10.
        assert!((ctrl.effective_threshold(0.25) - 0.10).abs() < 1e-6);
        // Echo leak at 0.07 is suppressed.
        assert!(ctrl.evaluate_frame(0.07, 0.25, 500).is_none());
        assert!(ctrl.is_tts_playing());

        // User speaking over TTS at 0.14 triggers immediate barge-in cut.
        let sig = ctrl.evaluate_frame(0.14, 0.25, 508).unwrap();
        assert_eq!(sig.utterance_id, 42);
        assert!(sig.within_budget);

        // Disabling AEC lowers effective threshold back to onset_threshold.
        ctrl.begin_playback(43);
        ctrl.set_aec_echo_suppression(false);
        assert!((ctrl.effective_threshold(0.25) - 0.025).abs() < 1e-6);
        assert!(ctrl.evaluate_frame(0.04, 0.25, 600).is_some());
    }

    #[test]
    fn force_cut_only_fires_once_per_utterance() {
        let mut ctrl = BargeInController::default();
        assert!(ctrl.force_cut(BargeInReason::ManualInterrupt, 10).is_none());
        ctrl.begin_playback(9);
        assert!(ctrl.force_cut(BargeInReason::PhraseStopCommand, 20).is_some());
        assert!(ctrl.force_cut(BargeInReason::ManualInterrupt, 21).is_none());
    }
}
