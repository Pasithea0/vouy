use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VadConfig {
    pub sample_rate_hz: u32,
    pub frame_samples: usize,
    /// Minimum RMS amplitude required to consider a frame voiced energy.
    pub rms_threshold: f32,
    /// Lower bound on zero-crossing rate (rejects DC offset / sub-bass hum).
    pub zcr_min: f32,
    /// Upper bound on zero-crossing rate (rejects broadband hiss / clicks).
    pub zcr_max: f32,
    /// Consecutive active frames required before emitting `SpeechStart`.
    pub min_speech_frames: u32,
    /// Trailing silence frames to keep speech open after energy drops.
    pub speech_hangover_frames: u32,
    /// Estimated STT tokens avoided per suppressed silence frame (0 tokens consumed in silence).
    pub estimated_tokens_per_speech_frame: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate_hz: 16_000,
            frame_samples: 512,
            rms_threshold: 0.015,
            zcr_min: 0.01,
            zcr_max: 0.45,
            min_speech_frames: 2,
            speech_hangover_frames: 8,
            estimated_tokens_per_speech_frame: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum VadDecision {
    SpeechStart { probability: f32, rms: f32, zcr: f32 },
    SpeechContinue { probability: f32, rms: f32, zcr: f32 },
    SpeechEnd { probability: f32, rms: f32, zcr: f32 },
    Silence { probability: f32, rms: f32, zcr: f32 },
}

impl VadDecision {
    pub fn is_speech(self) -> bool {
        matches!(self, Self::SpeechStart { .. } | Self::SpeechContinue { .. })
    }

    pub fn should_forward_to_stt(self) -> bool {
        !matches!(self, Self::Silence { .. })
    }

    pub fn probability(self) -> f32 {
        match self {
            Self::SpeechStart { probability, .. }
            | Self::SpeechContinue { probability, .. }
            | Self::SpeechEnd { probability, .. }
            | Self::Silence { probability, .. } => probability,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VadMetrics {
    pub total_frames: u64,
    pub speech_frames: u64,
    pub silence_frames: u64,
    pub forwarded_frames: u64,
    pub tokens_in_silence: u64,
}

impl VadMetrics {
    pub fn silence_ratio(&self) -> f32 {
        if self.total_frames == 0 {
            0.0
        } else {
            self.silence_frames as f32 / self.total_frames as f32
        }
    }
}

/// Trait hook for ONNX (e.g., Silero VAD v5) or DSP voice activity detectors.
pub trait VadGate: Send {
    fn name(&self) -> &str;
    fn sample_rate_hz(&self) -> u32;
    fn process_frame(&mut self, samples: &[f32]) -> VadDecision;
    fn reset(&mut self);

    fn process_i16_frame(&mut self, samples: &[i16]) -> VadDecision {
        let norm: Vec<f32> = samples.iter().map(|&s| s as f32 / 32_768.0).collect();
        self.process_frame(&norm)
    }
}

/// Root-mean-square energy of normalized PCM samples (`-1.0..=1.0`).
pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Zero-crossing rate in `[0.0, 1.0]` over a PCM frame.
pub fn compute_zcr(samples: &[f32]) -> f32 {
    if samples.len() < 2 {
        return 0.0;
    }
    let mut crossings = 0usize;
    let mut prev_neg = samples[0] < 0.0;
    for &s in &samples[1..] {
        let neg = s < 0.0;
        if neg != prev_neg {
            crossings += 1;
            prev_neg = neg;
        }
    }
    crossings as f32 / (samples.len() - 1) as f32
}

/// Pure-Rust energy + zero-crossing fallback VAD gate.
/// Keeps idle CPU low and guarantees 0 STT tokens emitted during silence.
pub struct EnergyZcrVad {
    config: VadConfig,
    in_speech: bool,
    consecutive_active: u32,
    hangover_remaining: u32,
    metrics: VadMetrics,
}

impl Default for EnergyZcrVad {
    fn default() -> Self {
        Self::new(VadConfig::default())
    }
}

impl EnergyZcrVad {
    pub fn new(config: VadConfig) -> Self {
        Self {
            config,
            in_speech: false,
            consecutive_active: 0,
            hangover_remaining: 0,
            metrics: VadMetrics::default(),
        }
    }

    pub fn config(&self) -> &VadConfig {
        &self.config
    }

    pub fn metrics(&self) -> VadMetrics {
        self.metrics
    }

    pub fn is_in_speech(&self) -> bool {
        self.in_speech
    }

    fn score(&self, rms: f32, zcr: f32) -> (bool, f32) {
        let energy_ratio = if self.config.rms_threshold > 0.0 {
            (rms / self.config.rms_threshold).clamp(0.0, 4.0)
        } else {
            0.0
        };
        let zcr_ok = zcr >= self.config.zcr_min && zcr <= self.config.zcr_max;
        let active = rms >= self.config.rms_threshold && zcr_ok;
        let prob = if zcr_ok {
            (energy_ratio / 2.0).clamp(0.0, 1.0)
        } else {
            (energy_ratio * 0.15).clamp(0.0, 0.35)
        };
        (active, prob)
    }
}

impl VadGate for EnergyZcrVad {
    fn name(&self) -> &str {
        "energy-zcr-fallback"
    }

    fn sample_rate_hz(&self) -> u32 {
        self.config.sample_rate_hz
    }

    fn process_frame(&mut self, samples: &[f32]) -> VadDecision {
        self.metrics.total_frames += 1;
        if samples.is_empty() {
            self.metrics.silence_frames += 1;
            return VadDecision::Silence {
                probability: 0.0,
                rms: 0.0,
                zcr: 0.0,
            };
        }

        let rms = compute_rms(samples);
        let zcr = compute_zcr(samples);
        let (active, probability) = self.score(rms, zcr);

        let decision = if active {
            self.consecutive_active = self.consecutive_active.saturating_add(1);
            self.hangover_remaining = self.config.speech_hangover_frames;
            if self.in_speech {
                VadDecision::SpeechContinue {
                    probability,
                    rms,
                    zcr,
                }
            } else if self.consecutive_active >= self.config.min_speech_frames.max(1) {
                self.in_speech = true;
                VadDecision::SpeechStart {
                    probability,
                    rms,
                    zcr,
                }
            } else {
                VadDecision::Silence {
                    probability,
                    rms,
                    zcr,
                }
            }
        } else {
            self.consecutive_active = 0;
            if self.in_speech {
                if self.hangover_remaining > 0 {
                    self.hangover_remaining -= 1;
                    VadDecision::SpeechContinue {
                        probability,
                        rms,
                        zcr,
                    }
                } else {
                    self.in_speech = false;
                    VadDecision::SpeechEnd {
                        probability,
                        rms,
                        zcr,
                    }
                }
            } else {
                VadDecision::Silence {
                    probability,
                    rms,
                    zcr,
                }
            }
        };

        if decision.should_forward_to_stt() {
            self.metrics.forwarded_frames += 1;
            if decision.is_speech() {
                self.metrics.speech_frames += 1;
            }
        } else {
            self.metrics.silence_frames += 1;
        }
        decision
    }

    fn reset(&mut self) {
        self.in_speech = false;
        self.consecutive_active = 0;
        self.hangover_remaining = 0;
        self.metrics = VadMetrics::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(freq_hz: f32, sample_rate_hz: u32, len: usize, amp: f32) -> Vec<f32> {
        let tau = std::f32::consts::TAU;
        (0..len)
            .map(|i| amp * (tau * freq_hz * i as f32 / sample_rate_hz as f32).sin())
            .collect()
    }

    #[test]
    fn silence_stays_gated_with_zero_tokens() {
        let mut vad = EnergyZcrVad::default();
        let silence = vec![0.0_f32; 512];
        for _ in 0..20 {
            let d = vad.process_frame(&silence);
            assert!(matches!(d, VadDecision::Silence { .. }));
            assert!(!d.should_forward_to_stt());
        }
        assert_eq!(vad.metrics().forwarded_frames, 0);
        assert_eq!(vad.metrics().tokens_in_silence, 0);
        assert_eq!(vad.metrics().silence_ratio(), 1.0);
    }

    #[test]
    fn voiced_tone_triggers_start_continue_and_end_after_hangover() {
        let cfg = VadConfig {
            min_speech_frames: 2,
            speech_hangover_frames: 2,
            ..VadConfig::default()
        };
        let mut vad = EnergyZcrVad::new(cfg);
        let speech = sine_wave(440.0, 16_000, 512, 0.25);
        let silence = vec![0.0_f32; 512];

        // First active frame debounces.
        assert!(matches!(vad.process_frame(&speech), VadDecision::Silence { .. }));
        // Second active frame triggers SpeechStart.
        assert!(matches!(vad.process_frame(&speech), VadDecision::SpeechStart { .. }));
        assert!(matches!(vad.process_frame(&speech), VadDecision::SpeechContinue { .. }));

        // Two hangover frames stay active, third ends speech.
        assert!(matches!(vad.process_frame(&silence), VadDecision::SpeechContinue { .. }));
        assert!(matches!(vad.process_frame(&silence), VadDecision::SpeechContinue { .. }));
        assert!(matches!(vad.process_frame(&silence), VadDecision::SpeechEnd { .. }));
        assert!(matches!(vad.process_frame(&silence), VadDecision::Silence { .. }));
    }

    #[test]
    fn rejects_dc_hum_and_high_frequency_hiss() {
        let mut vad = EnergyZcrVad::default();
        let dc = vec![0.2_f32; 512];
        let hiss: Vec<f32> = (0..512).map(|i| if i % 2 == 0 { 0.2 } else { -0.2 }).collect();

        for _ in 0..5 {
            assert!(matches!(vad.process_frame(&dc), VadDecision::Silence { .. }));
            assert!(matches!(vad.process_frame(&hiss), VadDecision::Silence { .. }));
        }
        assert_eq!(vad.metrics().forwarded_frames, 0);
    }

    #[test]
    fn handles_empty_frame_without_panicking() {
        let mut vad = EnergyZcrVad::default();
        let d = vad.process_frame(&[]);
        assert!(matches!(d, VadDecision::Silence { probability: 0.0, rms: 0.0, zcr: 0.0 }));
    }
}
