use glide_core::{PhraseWindow, QuickCommand};
use serde::{Deserialize, Serialize};

use crate::catalog::VoiceError;
use crate::vad::{VadDecision, VadGate};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SttConfig {
    pub model_id: String,
    pub sample_rate_hz: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub emit_partials: bool,
}

impl Default for SttConfig {
    fn default() -> Self {
        Self {
            model_id: "moonshine-v2-tiny".into(),
            sample_rate_hz: 16_000,
            language: None,
            emit_partials: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptFrame {
    pub text: String,
    pub is_final: bool,
    pub confidence: f32,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub model_id: String,
    pub token_count: usize,
}

impl TranscriptFrame {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// Trait hook for streaming STT backends (Moonshine v2 Tiny/Base ONNX, whisper.cpp, etc.).
pub trait StreamingSttEngine: Send {
    fn model_id(&self) -> &str;
    fn push_audio(&mut self, samples: &[f32], timestamp_ms: u64) -> Result<Option<TranscriptFrame>, VoiceError>;
    fn flush(&mut self, timestamp_ms: u64) -> Result<Option<TranscriptFrame>, VoiceError>;
    fn reset(&mut self);
}

/// Connects streaming `TranscriptFrame` output directly to `glide_core::PhraseWindow`
/// so deterministic Tier-0 commands trigger mid-sentence without waiting for silence.
pub struct PhraseWindowHook {
    window: PhraseWindow,
}

impl Default for PhraseWindowHook {
    fn default() -> Self {
        Self {
            window: PhraseWindow::default(),
        }
    }
}

impl PhraseWindowHook {
    pub fn new(cooldown_ms: u64) -> Self {
        Self {
            window: PhraseWindow::new(cooldown_ms),
        }
    }

    pub fn observe_frame(&mut self, frame: &TranscriptFrame) -> Option<QuickCommand> {
        if frame.is_empty() {
            return None;
        }
        self.window.observe(&frame.text, frame.end_ms)
    }

    pub fn reset(&mut self) {
        self.window.reset();
    }

    pub fn window(&self) -> &PhraseWindow {
        &self.window
    }

    pub fn window_mut(&mut self) -> &mut PhraseWindow {
        &mut self.window
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoicePipelineEvent {
    pub vad: VadDecision,
    pub transcript: Option<TranscriptFrame>,
    pub quick_command: Option<QuickCommand>,
}

/// Composes `VadGate`, `StreamingSttEngine`, and `PhraseWindowHook`.
/// Strictly skips STT calls during silence so idle frames spend 0 tokens.
pub struct VoiceSttPipeline<V, S> {
    vad: V,
    stt: S,
    phrase_hook: PhraseWindowHook,
    stt_calls: u64,
}

impl<V: VadGate, S: StreamingSttEngine> VoiceSttPipeline<V, S> {
    pub fn new(vad: V, stt: S, phrase_cooldown_ms: u64) -> Self {
        Self {
            vad,
            stt,
            phrase_hook: PhraseWindowHook::new(phrase_cooldown_ms),
            stt_calls: 0,
        }
    }

    pub fn process_frame(
        &mut self,
        samples: &[f32],
        timestamp_ms: u64,
    ) -> Result<VoicePipelineEvent, VoiceError> {
        let decision = self.vad.process_frame(samples);
        let transcript = match decision {
            VadDecision::Silence { .. } => None,
            VadDecision::SpeechStart { .. } | VadDecision::SpeechContinue { .. } => {
                self.stt_calls += 1;
                self.stt.push_audio(samples, timestamp_ms)?
            }
            VadDecision::SpeechEnd { .. } => {
                self.stt_calls += 1;
                self.stt.flush(timestamp_ms)?
            }
        };

        let quick_command = transcript
            .as_ref()
            .and_then(|frame| self.phrase_hook.observe_frame(frame));

        Ok(VoicePipelineEvent {
            vad: decision,
            transcript,
            quick_command,
        })
    }

    pub fn stt_calls(&self) -> u64 {
        self.stt_calls
    }

    pub fn vad(&self) -> &V {
        &self.vad
    }

    pub fn stt(&self) -> &S {
        &self.stt
    }

    pub fn reset(&mut self) {
        self.vad.reset();
        self.stt.reset();
        self.phrase_hook.reset();
        self.stt_calls = 0;
    }
}

#[cfg(test)]
mod tests {
    use glide_core::QuickIntent;

    use super::*;
    use crate::vad::{EnergyZcrVad, VadConfig};

    struct MockStt {
        emitted: bool,
        calls: u64,
    }

    impl StreamingSttEngine for MockStt {
        fn model_id(&self) -> &str {
            "moonshine-v2-tiny"
        }

        fn push_audio(&mut self, _samples: &[f32], timestamp_ms: u64) -> Result<Option<TranscriptFrame>, VoiceError> {
            self.calls += 1;
            if !self.emitted {
                self.emitted = true;
                return Ok(Some(TranscriptFrame {
                    text: "open spotify".into(),
                    is_final: false,
                    confidence: 0.94,
                    start_ms: timestamp_ms.saturating_sub(100),
                    end_ms: timestamp_ms,
                    language: Some("en".into()),
                    model_id: self.model_id().into(),
                    token_count: 2,
                }));
            }
            Ok(None)
        }

        fn flush(&mut self, timestamp_ms: u64) -> Result<Option<TranscriptFrame>, VoiceError> {
            Ok(Some(TranscriptFrame {
                text: "open spotify".into(),
                is_final: true,
                confidence: 0.97,
                start_ms: timestamp_ms.saturating_sub(200),
                end_ms: timestamp_ms,
                language: Some("en".into()),
                model_id: self.model_id().into(),
                token_count: 2,
            }))
        }

        fn reset(&mut self) {
            self.emitted = false;
            self.calls = 0;
        }
    }

    #[test]
    fn pipeline_skips_stt_in_silence_and_fires_phrase_window_on_partial() {
        let vad = EnergyZcrVad::new(VadConfig {
            min_speech_frames: 1,
            speech_hangover_frames: 1,
            ..VadConfig::default()
        });
        let mut pipe = VoiceSttPipeline::new(vad, MockStt { emitted: false, calls: 0 }, 900);

        let silence = vec![0.0_f32; 512];
        let ev0 = pipe.process_frame(&silence, 100).unwrap();
        assert!(ev0.transcript.is_none());
        assert_eq!(pipe.stt_calls(), 0);

        let tau = std::f32::consts::TAU;
        let speech: Vec<f32> = (0..512).map(|i| 0.25 * (tau * 440.0 * i as f32 / 16_000.0).sin()).collect();
        let ev1 = pipe.process_frame(&speech, 200).unwrap();
        assert_eq!(pipe.stt_calls(), 1);
        assert_eq!(
            ev1.quick_command.unwrap().intent,
            QuickIntent::OpenApp("spotify".into())
        );

        // Hangover frame + end frame: final frame inside cooldown must not double-fire.
        let _ = pipe.process_frame(&silence, 250).unwrap();
        let ev3 = pipe.process_frame(&silence, 300).unwrap();
        assert!(ev3.transcript.unwrap().is_final);
        assert!(ev3.quick_command.is_none());
    }
}
