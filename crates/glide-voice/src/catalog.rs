use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum VoiceError {
    ModelNotFound(String),
    ChecksumMismatch { expected: String, actual: String },
    InvalidChecksumFormat(String),
    Io(io::Error),
    EngineError(String),
    ModelUnloaded(String),
    InvalidConfig(String),
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ModelNotFound(id) => write!(f, "voice model not found: {id}"),
            Self::ChecksumMismatch { expected, actual } => {
                write!(f, "SHA-256 mismatch: expected {expected}, got {actual}")
            }
            Self::InvalidChecksumFormat(val) => {
                write!(f, "invalid SHA-256 hex digest: {val}")
            }
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::EngineError(msg) => write!(f, "voice engine error: {msg}"),
            Self::ModelUnloaded(id) => write!(f, "voice model is not loaded: {id}"),
            Self::InvalidConfig(msg) => write!(f, "invalid voice configuration: {msg}"),
        }
    }
}

impl std::error::Error for VoiceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for VoiceError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    Vad,
    Stt,
    Tts,
}

impl ModelRole {
    pub fn subdir(self) -> &'static str {
        match self {
            Self::Vad => "vad",
            Self::Stt => "stt",
            Self::Tts => "tts",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelFormat {
    Onnx,
    Ggml,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceModelSpec {
    pub id: String,
    pub display_name: String,
    pub role: ModelRole,
    pub format: ModelFormat,
    pub size_mb: f32,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utmos: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_audio_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_count: Option<u16>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub recommended_default: bool,
    pub filename: String,
    pub download_url: String,
    /// Optional pinned lowercase SHA-256 hex digest verified after download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub summary: String,
}

impl VoiceModelSpec {
    pub fn install_path(&self, base_dir: &Path) -> PathBuf {
        base_dir.join(self.role.subdir()).join(&self.filename)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerificationStatus {
    /// File digest matched the pinned catalog SHA-256.
    Verified { sha256: String },
    /// Catalog entry has no pinned SHA-256 yet; computed digest is returned.
    Unpinned { sha256: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadItem {
    pub model_id: String,
    pub display_name: String,
    pub role: ModelRole,
    pub url: String,
    pub destination: PathBuf,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    pub already_present: bool,
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadPlan {
    pub target_dir: PathBuf,
    pub items: Vec<DownloadItem>,
    pub total_bytes: u64,
    pub missing_bytes: u64,
}

impl DownloadPlan {
    pub fn pending_items(&self) -> Vec<&DownloadItem> {
        self.items.iter().filter(|i| !i.already_present).collect()
    }

    pub fn is_complete(&self) -> bool {
        self.items.iter().all(|i| i.already_present)
    }
}

const MB: u64 = 1024 * 1024;

/// Default local voice model storage directory (`~/.vouy/models/voice`).
pub fn default_models_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        PathBuf::from(home).join(".vouy").join("models").join("voice")
    } else {
        PathBuf::from(".vouy").join("models").join("voice")
    }
}

/// Curated catalog of lightweight local voice models (VAD, STT, TTS).
pub fn default_catalog() -> Vec<VoiceModelSpec> {
    vec![
        // VAD
        VoiceModelSpec {
            id: "silero-vad-v5".into(),
            display_name: "Silero VAD v5".into(),
            role: ModelRole::Vad,
            format: ModelFormat::Onnx,
            size_mb: 2.0,
            size_bytes: 2 * MB,
            utmos: None,
            first_audio_ms: None,
            voice_count: None,
            optional: false,
            recommended_default: true,
            filename: "silero_vad_v5.onnx".into(),
            download_url: "https://models.vouy.local/voice/vad/silero_vad_v5.onnx".into(),
            sha256: None,
            summary: "2 MB ONNX voice activity detector for low-CPU idle gating.".into(),
        },
        // STT
        VoiceModelSpec {
            id: "moonshine-v2-tiny".into(),
            display_name: "Moonshine v2 Tiny".into(),
            role: ModelRole::Stt,
            format: ModelFormat::Onnx,
            size_mb: 27.0,
            size_bytes: 27 * MB,
            utmos: None,
            first_audio_ms: None,
            voice_count: None,
            optional: false,
            recommended_default: true,
            filename: "moonshine_v2_tiny.onnx".into(),
            download_url: "https://models.vouy.local/voice/stt/moonshine_v2_tiny.onnx".into(),
            sha256: None,
            summary: "27 MB ONNX streaming STT model optimized for fast English partial transcripts.".into(),
        },
        VoiceModelSpec {
            id: "moonshine-v2-base".into(),
            display_name: "Moonshine v2 Base".into(),
            role: ModelRole::Stt,
            format: ModelFormat::Onnx,
            size_mb: 61.0,
            size_bytes: 61 * MB,
            utmos: None,
            first_audio_ms: None,
            voice_count: None,
            optional: false,
            recommended_default: false,
            filename: "moonshine_v2_base.onnx".into(),
            download_url: "https://models.vouy.local/voice/stt/moonshine_v2_base.onnx".into(),
            sha256: None,
            summary: "61 MB ONNX streaming STT model with higher accuracy for complex dictation.".into(),
        },
        VoiceModelSpec {
            id: "whisper-large-v3-turbo-q5_0".into(),
            display_name: "whisper.cpp large-v3-turbo-q5_0".into(),
            role: ModelRole::Stt,
            format: ModelFormat::Ggml,
            size_mb: 574.0,
            size_bytes: 574 * MB,
            utmos: None,
            first_audio_ms: None,
            voice_count: None,
            optional: true,
            recommended_default: false,
            filename: "ggml-large-v3-turbo-q5_0.bin".into(),
            download_url: "https://models.vouy.local/voice/stt/ggml-large-v3-turbo-q5_0.bin".into(),
            sha256: None,
            summary: "Optional multilingual quantized whisper.cpp model for high-accuracy transcription.".into(),
        },
        // TTS
        VoiceModelSpec {
            id: "mach-boom".into(),
            display_name: "Mach Boom".into(),
            role: ModelRole::Tts,
            format: ModelFormat::Onnx,
            size_mb: 18.2,
            size_bytes: 19_084_083,
            utmos: Some(4.28),
            first_audio_ms: None,
            voice_count: Some(1),
            optional: false,
            recommended_default: false,
            filename: "mach_boom.onnx".into(),
            download_url: "https://models.vouy.local/voice/tts/mach_boom.onnx".into(),
            sha256: None,
            summary: "18.2 MB compact TTS model (4.28 UTMOS).".into(),
        },
        VoiceModelSpec {
            id: "phonon-31m".into(),
            display_name: "Phonon 31m".into(),
            role: ModelRole::Tts,
            format: ModelFormat::Onnx,
            size_mb: 31.0,
            size_bytes: 31 * MB,
            utmos: Some(4.43),
            first_audio_ms: None,
            voice_count: Some(1),
            optional: false,
            recommended_default: false,
            filename: "phonon_31m.onnx".into(),
            download_url: "https://models.vouy.local/voice/tts/phonon_31m.onnx".into(),
            sha256: None,
            summary: "Lightweight 31M-parameter TTS model with 4.43 UTMOS naturalness.".into(),
        },
        VoiceModelSpec {
            id: "kokoro-82m-onnx".into(),
            display_name: "Kokoro-82M ONNX".into(),
            role: ModelRole::Tts,
            format: ModelFormat::Onnx,
            size_mb: 88.0,
            size_bytes: 88 * MB,
            utmos: Some(4.47),
            first_audio_ms: None,
            voice_count: Some(54),
            optional: false,
            recommended_default: true,
            filename: "kokoro_82m.onnx".into(),
            download_url: "https://models.vouy.local/voice/tts/kokoro_82m.onnx".into(),
            sha256: None,
            summary: "54 natural voices, 4.47+ UTMOS, multi-voice support for Crew teammates.".into(),
        },
        VoiceModelSpec {
            id: "pivo-1.4m".into(),
            display_name: "PiVo-1.4M".into(),
            role: ModelRole::Tts,
            format: ModelFormat::Onnx,
            size_mb: 5.6,
            size_bytes: 5_872_025,
            utmos: Some(4.36),
            first_audio_ms: Some(5),
            voice_count: Some(1),
            optional: false,
            recommended_default: true,
            filename: "pivo_1.4m.onnx".into(),
            download_url: "https://models.vouy.local/voice/tts/pivo_1.4m.onnx".into(),
            sha256: None,
            summary: "Ultra-low-latency streaming TTS with 5 ms first audio and 4.36 UTMOS.".into(),
        },
    ]
}

pub fn find_model_spec(catalog: &[VoiceModelSpec], model_id: &str) -> Option<VoiceModelSpec> {
    catalog.iter().find(|spec| spec.id == model_id).cloned()
}

pub fn models_by_role(catalog: &[VoiceModelSpec], role: ModelRole) -> Vec<VoiceModelSpec> {
    catalog.iter().filter(|spec| spec.role == role).cloned().collect()
}

/// Builds a 1-click download plan for explicit model IDs into `target_dir`.
pub fn build_download_plan(
    catalog: &[VoiceModelSpec],
    model_ids: &[&str],
    target_dir: &Path,
) -> Result<DownloadPlan, VoiceError> {
    let mut items = Vec::with_capacity(model_ids.len());
    let mut total_bytes = 0u64;
    let mut missing_bytes = 0u64;

    for id in model_ids {
        let spec = catalog
            .iter()
            .find(|s| s.id == *id)
            .ok_or_else(|| VoiceError::ModelNotFound((*id).to_string()))?;
        let destination = spec.install_path(target_dir);
        let already_present = destination.is_file();
        total_bytes = total_bytes.saturating_add(spec.size_bytes);
        if !already_present {
            missing_bytes = missing_bytes.saturating_add(spec.size_bytes);
        }
        items.push(DownloadItem {
            model_id: spec.id.clone(),
            display_name: spec.display_name.clone(),
            role: spec.role,
            url: spec.download_url.clone(),
            destination,
            size_bytes: spec.size_bytes,
            expected_sha256: spec.sha256.clone(),
            already_present,
            optional: spec.optional,
        });
    }

    Ok(DownloadPlan {
        target_dir: target_dir.to_path_buf(),
        items,
        total_bytes,
        missing_bytes,
    })
}

/// Builds a 1-click download plan for the recommended default voice pack
/// (optionally including optional models like `whisper.cpp large-v3-turbo-q5_0`).
pub fn plan_one_click_download(target_dir: &Path, include_optional: bool) -> DownloadPlan {
    let catalog = default_catalog();
    let ids: Vec<&str> = catalog
        .iter()
        .filter(|s| s.recommended_default || (include_optional && s.optional))
        .map(|s| s.id.as_str())
        .collect();
    build_download_plan(&catalog, &ids, target_dir).expect("catalog IDs are always valid")
}

/// Computes lowercase hex SHA-256 of an in-memory buffer.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    encode_hex(&digest)
}

/// Streams a file in 64 KiB chunks to compute lowercase hex SHA-256 without spiking RAM.
pub fn sha256_file_hex(path: &Path) -> Result<String, VoiceError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(encode_hex(&hasher.finalize()))
}

fn normalize_sha256(expected_hex: &str) -> Result<String, VoiceError> {
    let normalized = expected_hex.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(VoiceError::InvalidChecksumFormat(expected_hex.to_string()));
    }
    Ok(normalized)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Verifies `bytes` against an expected SHA-256 hex digest (case-insensitive).
pub fn verify_sha256_bytes(bytes: &[u8], expected_hex: &str) -> Result<(), VoiceError> {
    let expected = normalize_sha256(expected_hex)?;
    let actual = sha256_hex(bytes);
    if actual != expected {
        return Err(VoiceError::ChecksumMismatch { expected, actual });
    }
    Ok(())
}

/// Verifies a file on disk against an expected SHA-256 hex digest (case-insensitive).
pub fn verify_sha256_file(path: &Path, expected_hex: &str) -> Result<(), VoiceError> {
    let expected = normalize_sha256(expected_hex)?;
    let actual = sha256_file_hex(path)?;
    if actual != expected {
        return Err(VoiceError::ChecksumMismatch { expected, actual });
    }
    Ok(())
}

/// Verifies a downloaded model file against `spec.sha256`.
/// When `require_pinned` is `true`, an unpinned spec returns `InvalidChecksumFormat`.
pub fn verify_model_file(
    spec: &VoiceModelSpec,
    path: &Path,
    require_pinned: bool,
) -> Result<VerificationStatus, VoiceError> {
    let actual = sha256_file_hex(path)?;
    match &spec.sha256 {
        Some(expected_raw) => {
            let expected = normalize_sha256(expected_raw)?;
            if actual != expected {
                return Err(VoiceError::ChecksumMismatch { expected, actual });
            }
            Ok(VerificationStatus::Verified { sha256: actual })
        }
        None if require_pinned => Err(VoiceError::InvalidChecksumFormat(format!(
            "missing pinned SHA-256 for {}",
            spec.id
        ))),
        None => Ok(VerificationStatus::Unpinned { sha256: actual }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_all_required_models_and_metrics() {
        let catalog = default_catalog();
        assert!(find_model_spec(&catalog, "silero-vad-v5").is_some());
        let silero = find_model_spec(&catalog, "silero-vad-v5").unwrap();
        assert_eq!(silero.role, ModelRole::Vad);
        assert_eq!(silero.format, ModelFormat::Onnx);
        assert_eq!(silero.size_mb, 2.0);

        let tiny = find_model_spec(&catalog, "moonshine-v2-tiny").unwrap();
        assert_eq!(tiny.size_mb, 27.0);
        let base = find_model_spec(&catalog, "moonshine-v2-base").unwrap();
        assert_eq!(base.size_mb, 61.0);
        let whisper = find_model_spec(&catalog, "whisper-large-v3-turbo-q5_0").unwrap();
        assert!(whisper.optional);
        assert_eq!(whisper.format, ModelFormat::Ggml);

        let mach = find_model_spec(&catalog, "mach-boom").unwrap();
        assert!((mach.size_mb - 18.2).abs() < f32::EPSILON);
        assert_eq!(mach.utmos, Some(4.28));

        let phonon = find_model_spec(&catalog, "phonon-31m").unwrap();
        assert_eq!(phonon.utmos, Some(4.43));

        let kokoro = find_model_spec(&catalog, "kokoro-82m-onnx").unwrap();
        assert_eq!(kokoro.voice_count, Some(54));
        assert!(kokoro.utmos.unwrap() >= 4.47);

        let pivo = find_model_spec(&catalog, "pivo-1.4m").unwrap();
        assert_eq!(pivo.first_audio_ms, Some(5));
        assert_eq!(pivo.utmos, Some(4.36));
    }

    #[test]
    fn sha256_verification_accepts_valid_and_rejects_mismatch_or_bad_format() {
        // Known SHA-256 of "vouy"
        let expected = sha256_hex(b"vouy");
        assert_eq!(expected.len(), 64);
        assert!(verify_sha256_bytes(b"vouy", &expected.to_ascii_uppercase()).is_ok());

        let err = verify_sha256_bytes(b"vouy!", &expected).unwrap_err();
        assert!(matches!(err, VoiceError::ChecksumMismatch { .. }));

        let bad = verify_sha256_bytes(b"vouy", "not-a-hash").unwrap_err();
        assert!(matches!(bad, VoiceError::InvalidChecksumFormat(_)));
    }

    #[test]
    fn download_plan_targets_role_subdirs_under_base_dir() {
        let base = PathBuf::from("/tmp/test-vouy/models/voice");
        let plan = plan_one_click_download(&base, false);
        assert!(plan.items.iter().all(|i| !i.optional));
        assert!(plan.items.iter().all(|i| i.destination.starts_with(&base)));
        assert!(plan.total_bytes > 0);
        assert_eq!(plan.missing_bytes, plan.total_bytes);

        let with_opt = plan_one_click_download(&base, true);
        assert!(with_opt.items.iter().any(|i| i.model_id == "whisper-large-v3-turbo-q5_0"));
    }

    #[test]
    fn build_download_plan_errors_on_unknown_model() {
        let catalog = default_catalog();
        let err = build_download_plan(&catalog, &["missing-model"], Path::new("/tmp")).unwrap_err();
        assert!(matches!(err, VoiceError::ModelNotFound(id) if id == "missing-model"));
    }

    #[test]
    fn verify_model_file_round_trip() {
        let temp = std::env::temp_dir().join(format!(
            "glide_voice_sha_test_{}.onnx",
            std::process::id()
        ));
        std::fs::write(&temp, b"silero-dummy-weights").unwrap();
        let digest = sha256_hex(b"silero-dummy-weights");

        let mut spec = find_model_spec(&default_catalog(), "silero-vad-v5").unwrap();
        spec.sha256 = Some(digest.clone());
        assert_eq!(
            verify_model_file(&spec, &temp, true).unwrap(),
            VerificationStatus::Verified { sha256: digest }
        );

        spec.sha256 = None;
        assert!(matches!(
            verify_model_file(&spec, &temp, false).unwrap(),
            VerificationStatus::Unpinned { .. }
        ));
        assert!(matches!(
            verify_model_file(&spec, &temp, true).unwrap_err(),
            VoiceError::InvalidChecksumFormat(_)
        ));

        let _ = std::fs::remove_file(&temp);
    }
}
