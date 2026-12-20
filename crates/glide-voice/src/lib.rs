//! Framework-agnostic voice contracts, model catalog, VAD gate, streaming STT/TTS
//! hooks, Kokoro 54-voice Crew registry, `<15 ms` barge-in controller, and lazy
//! idle-unloading model manager for Vouy Glide.
//!
//! Zero native C/ONNX/audio dependencies: safe to compile cleanly on Windows MSVC,
//! macOS, and Linux, while exposing clean trait hooks for `ort`, `whisper.cpp`, and `cpal`.

pub mod barge_in;
pub mod catalog;
pub mod manager;
pub mod stt;
pub mod tts;
pub mod vad;

pub use barge_in::{BargeInConfig, BargeInController, BargeInReason, BargeInSignal};
pub use catalog::{
    DownloadItem, DownloadPlan, ModelFormat, ModelRole, VerificationStatus, VoiceError,
    VoiceModelSpec, build_download_plan, default_catalog, default_models_dir, find_model_spec,
    models_by_role, plan_one_click_download, sha256_file_hex, sha256_hex, verify_model_file,
    verify_sha256_bytes, verify_sha256_file,
};
pub use manager::{
    LazyManagerConfig, LazyModelManager, LoadedModelHandle, ManagerStats, ModelLoader,
};
pub use stt::{
    PhraseWindowHook, SttConfig, StreamingSttEngine, TranscriptFrame, VoicePipelineEvent,
    VoiceSttPipeline,
};
pub use tts::{
    AudioChunk, KokoroVoiceRegistry, StreamingTtsEngine, TtsVoiceProfile, VoiceGender,
};
pub use vad::{EnergyZcrVad, VadConfig, VadDecision, VadGate, VadMetrics, compute_rms, compute_zcr};
