//! High-accuracy, ultra-fast local Windows real-time dictation engine.
//!
//! Primary path (zero Python, zero cloud, ~75 ms CPU decode):
//! - Dynamically loads `~/.vouy/voice/runtime/sherpa-onnx-c-api.dll` (v1.13.0)
//! - Streams 16 kHz mono PCM from the default mic via Win32 `winmm.dll` (`waveIn*`)
//! - Gates speech & end-of-utterance with **Silero VAD v5** (`silero_vad_v5.onnx`)
//! - Decodes live partials (~3 Hz) and final commits with **Moonshine INT8**
//!   (`preprocess.onnx`, `encode.int8.onnx`, `uncached_decode.int8.onnx`, `cached_decode.int8.onnx`)
//! - Keeps the neural engine warm in memory for instant (<5 ms) mute/unmute & resume.
//!
//! Fallback path (only if neural voice files are absent or non-English language requested):
//! - Legacy Windows `System.Speech.Recognition.SpeechRecognitionEngine`.

use crate::preview::VoiceState;
use std::{
    collections::VecDeque,
    ffi::{CStr, CString, c_char, c_void},
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const SAMPLE_RATE: u32 = 16_000;
const CHUNK_SAMPLES: usize = 512; // 32 ms per buffer (Silero VAD v5 native window)
const RING_BUFFERS: usize = 8; // 256 ms hardware ring
const PRE_ROLL_FRAMES: usize = 10; // ~320 ms pre-roll so first syllable is never clipped
const PARTIAL_INTERVAL_MS: i64 = 320;
const MIN_PARTIAL_SAMPLES: usize = 5_600; // 0.35 s minimum speech before streaming partial
const MIN_FINAL_SAMPLES: usize = 2_560; // 0.16 s minimum speech to avoid pop/click hallucinations
const MAX_ACTIVE_SAMPLES: usize = 16_000 * 25; // 25 s safety cap per live buffer

#[derive(Default)]
struct Capture {
    child: Option<Child>, // Only used for legacy System.Speech fallback
    state: VoiceState,
    committed: String,
    generation: u64,
    neural_active: bool,
    finish_requested: bool,
    reset_requested: bool,
}

static CAPTURE: LazyLock<Mutex<Capture>> = LazyLock::new(Default::default);
static SPEAKER: LazyLock<Mutex<Option<Child>>> = LazyLock::new(Default::default);
static NEURAL_ENGINE: LazyLock<Mutex<Option<NeuralEngine>>> = LazyLock::new(|| Mutex::new(None));
static STOP_FLAG: AtomicBool = AtomicBool::new(false);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn voice_dir() -> PathBuf {
    crate::config::dir().join("voice")
}

#[derive(Clone)]
struct NeuralPaths {
    dll: PathBuf,
    preprocessor: PathBuf,
    encoder: PathBuf,
    uncached_decoder: PathBuf,
    cached_decoder: PathBuf,
    tokens: PathBuf,
    vad: PathBuf,
}

impl NeuralPaths {
    fn discover() -> Option<Self> {
        let root = voice_dir();
        let stt = root.join("stt");
        let paths = Self {
            dll: root.join("runtime").join("sherpa-onnx-c-api.dll"),
            preprocessor: stt.join("preprocess.onnx"),
            encoder: stt.join("encode.int8.onnx"),
            uncached_decoder: stt.join("uncached_decode.int8.onnx"),
            cached_decoder: stt.join("cached_decode.int8.onnx"),
            tokens: stt.join("tokens.txt"),
            vad: root.join("silero_vad_v5.onnx"),
        };
        if [
            &paths.dll,
            &paths.preprocessor,
            &paths.encoder,
            &paths.uncached_decoder,
            &paths.cached_decoder,
            &paths.tokens,
            &paths.vad,
        ]
        .iter()
        .all(|p| p.is_file())
        {
            Some(paths)
        } else {
            None
        }
    }
}

fn is_english_lang(code: &str) -> bool {
    let c = code.trim().to_ascii_lowercase();
    c.is_empty() || c == "en" || c.starts_with("en-") || c.starts_with("en_")
}

fn clean_transcript(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let has_alnum = trimmed.chars().any(|c| c.is_alphanumeric());
    if !has_alnum {
        return String::new();
    }
    trimmed.to_string()
}

pub fn voice_state() -> VoiceState {
    let mut s = CAPTURE.lock().unwrap().state.clone();
    if let Ok(mut spk) = SPEAKER.lock()
        && let Some(child) = spk.as_mut()
    {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => {
                *spk = None;
                s.speaking = false;
            }
            Ok(None) => {
                s.speaking = true;
            }
        }
    }
    s
}

pub fn voice_clear_transcript() {
    let mut c = CAPTURE.lock().unwrap();
    c.committed.clear();
    c.state.text.clear();
    c.state.last_speech_ms = 0;
    c.state.has_error = false;
    c.reset_requested = true;
}

pub fn finish_capture() {
    let mut capture = CAPTURE.lock().unwrap();
    capture.finish_requested = true;
    if let Some(stdin) = capture.child.as_mut().and_then(|c| c.stdin.as_mut()) {
        let _ = stdin.write_all(b"\n");
    }
}

pub fn voice_stop() {
    STOP_FLAG.store(true, Ordering::SeqCst);
    let mut capture = CAPTURE.lock().unwrap();
    capture.generation = capture.generation.wrapping_add(1);
    capture.state.listening = false;
    capture.state.level = 0.0;
    capture.neural_active = false;
    capture.finish_requested = false;
    capture.reset_requested = true;
    if let Some(mut child) = capture.child.take() {
        let _ = child.kill();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

pub fn voice_stop_speaking() {
    if let Ok(mut spk) = SPEAKER.lock()
        && let Some(mut child) = spk.take()
    {
        let _ = child.kill();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    if let Ok(mut c) = CAPTURE.lock() {
        c.state.speaking = false;
    }
}

pub fn voice_speak(text: &str) {
    voice_stop_speaking();
    let clean = text.trim();
    if clean.is_empty() {
        return;
    }
    let ps = "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = 1; $s.Speak($env:VOUY_SPEAK_TEXT)";
    if let Ok(child) = Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", ps])
        .env("VOUY_SPEAK_TEXT", clean)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Ok(mut spk) = SPEAKER.lock() {
            *spk = Some(child);
        }
        if let Ok(mut c) = CAPTURE.lock() {
            c.state.speaking = true;
        }
    }
}

pub fn voice_start_in(code: &str) -> bool {
    voice_stop();
    let lang = if code.trim().is_empty() { "en-US" } else { code.trim() };

    if is_english_lang(lang)
        && let Some(paths) = NeuralPaths::discover()
    {
        return start_neural(paths);
    }
    start_sapi_fallback(lang)
}

fn start_neural(paths: NeuralPaths) -> bool {
    STOP_FLAG.store(false, Ordering::SeqCst);
    let generation = {
        let mut capture = CAPTURE.lock().unwrap();
        capture.generation = capture.generation.wrapping_add(1);
        capture.committed.clear();
        capture.neural_active = true;
        capture.finish_requested = false;
        capture.reset_requested = false;
        capture.state = VoiceState {
            listening: true,
            ..Default::default()
        };
        capture.generation
    };

    std::thread::Builder::new()
        .name("vouy-neural-stt".into())
        .spawn(move || run_neural_capture(paths, generation))
        .is_ok()
}

fn run_neural_capture(paths: NeuralPaths, generation: u64) {
    // 1. Ensure warm neural engine (Moonshine INT8 + Silero VAD v5) is loaded
    {
        let Ok(mut slot) = NEURAL_ENGINE.lock() else { return };
        if slot.is_none() {
            match NeuralEngine::load(&paths) {
                Ok(engine) => *slot = Some(engine),
                Err(err) => {
                    let mut c = CAPTURE.lock().unwrap();
                    if c.generation == generation {
                        c.state.listening = false;
                        c.state.has_error = true;
                        c.state.text = format!("Neural STT failed to load: {err}");
                        c.neural_active = false;
                    }
                    return;
                }
            }
        }
        if let Some(eng) = slot.as_mut() {
            eng.reset_vad();
        }
    }

    if STOP_FLAG.load(Ordering::SeqCst) || CAPTURE.lock().map(|c| c.generation != generation).unwrap_or(true) {
        return;
    }

    // 2. Open default Windows microphone at 16 kHz mono 16-bit PCM via winmm.dll
    let mut mic = match WinMic::open(SAMPLE_RATE, CHUNK_SAMPLES) {
        Ok(m) => m,
        Err(err) => {
            let mut c = CAPTURE.lock().unwrap();
            if c.generation == generation {
                c.state.listening = false;
                c.state.has_error = true;
                c.state.text = err;
                c.neural_active = false;
            }
            return;
        }
    };

    let mut pre_roll: VecDeque<Vec<f32>> = VecDeque::with_capacity(PRE_ROLL_FRAMES + 1);
    let mut active_speech: Vec<f32> = Vec::with_capacity(SAMPLE_RATE as usize * 8);
    let mut in_speech = false;
    let mut last_partial_ms: i64 = 0;
    let mut next_buf = 0usize;

    loop {
        if STOP_FLAG.load(Ordering::SeqCst) {
            break;
        }
        let (active, finish_now, reset_now) = {
            let Ok(mut c) = CAPTURE.lock() else { break };
            if c.generation != generation || !c.neural_active {
                break;
            }
            let r = c.reset_requested;
            c.reset_requested = false;
            (true, c.finish_requested, r)
        };
        if !active {
            break;
        }
        if reset_now {
            pre_roll.clear();
            active_speech.clear();
            in_speech = false;
            last_partial_ms = 0;
            if let Ok(mut slot) = NEURAL_ENGINE.lock()
                && let Some(eng) = slot.as_mut()
            {
                eng.reset_vad();
            }
        }

        if finish_now {
            if let Ok(mut slot) = NEURAL_ENGINE.lock()
                && let Some(eng) = slot.as_mut()
            {
                eng.flush_vad();
                let mut final_segments = eng.drain_vad_segments();
                if final_segments.is_empty() && active_speech.len() >= MIN_FINAL_SAMPLES {
                    final_segments.push(active_speech.clone());
                }
                for seg in final_segments {
                    if seg.len() >= MIN_FINAL_SAMPLES {
                        let txt = clean_transcript(&eng.decode(&seg));
                        if !txt.is_empty() {
                            commit_final_text(generation, &txt);
                        }
                    }
                }
            }
            let mut c = CAPTURE.lock().unwrap();
            if c.generation == generation {
                c.state.listening = false;
                c.state.level = 0.0;
                c.neural_active = false;
                c.finish_requested = false;
            }
            break;
        }

        // Poll next completed 32 ms PCM ring buffer (non-blocking sleep 8 ms when waiting)
        let Some(chunk) = mic.poll_chunk(&mut next_buf) else {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        };

        // Compute normalized RMS level meter for the Glide bar halo
        let mut sum_sq = 0.0f32;
        for &s in &chunk {
            sum_sq += s * s;
        }
        let rms = (sum_sq / chunk.len().max(1) as f32).sqrt();
        let level = (rms * 5.2).clamp(0.0, 1.0);
        if let Ok(mut c) = CAPTURE.lock()
            && c.generation == generation
        {
            c.state.level = level;
        }

        // Feed Silero VAD v5 + decode live partial or final segment
        let (detected, completed_segments, partial_text) = {
            let Ok(mut slot) = NEURAL_ENGINE.lock() else { break };
            let Some(eng) = slot.as_mut() else { break };
            eng.accept_vad(&chunk);
            let det = eng.vad_detected();
            let completed = eng.drain_vad_segments();

            if det && !in_speech {
                in_speech = true;
                active_speech.clear();
                for frame in pre_roll.drain(..) {
                    active_speech.extend_from_slice(&frame);
                }
                active_speech.extend_from_slice(&chunk);
                last_partial_ms = now_ms();
            } else if det && in_speech {
                if active_speech.len() + chunk.len() <= MAX_ACTIVE_SAMPLES {
                    active_speech.extend_from_slice(&chunk);
                }
            } else if !det {
                if !in_speech {
                    if pre_roll.len() >= PRE_ROLL_FRAMES {
                        pre_roll.pop_front();
                    }
                    pre_roll.push_back(chunk.clone());
                } else if active_speech.len() + chunk.len() <= MAX_ACTIVE_SAMPLES {
                    // Trailing silence while VAD finishes min_silence_duration
                    active_speech.extend_from_slice(&chunk);
                }
            }

            let mut partial = None;
            if completed.is_empty()
                && in_speech
                && active_speech.len() >= MIN_PARTIAL_SAMPLES
                && now_ms() - last_partial_ms >= PARTIAL_INTERVAL_MS
            {
                last_partial_ms = now_ms();
                let txt = clean_transcript(&eng.decode(&active_speech));
                if !txt.is_empty() {
                    partial = Some(txt);
                }
            }

            let mut finals = Vec::new();
            for seg in completed {
                if seg.len() >= MIN_FINAL_SAMPLES {
                    let txt = clean_transcript(&eng.decode(&seg));
                    if !txt.is_empty() {
                        finals.push(txt);
                    }
                }
            }

            (det, finals, partial)
        };

        if !completed_segments.is_empty() {
            in_speech = detected;
            active_speech.clear();
            pre_roll.clear();
            for txt in completed_segments {
                commit_final_text(generation, &txt);
            }
        } else if let Some(ptxt) = partial_text {
            set_partial_text(generation, &ptxt);
        }
    }

    drop(mic);
}

fn set_partial_text(generation: u64, partial: &str) {
    let Ok(mut c) = CAPTURE.lock() else { return };
    if c.generation != generation || !c.neural_active {
        return;
    }
    let mut combined = c.committed.clone();
    if !combined.is_empty() {
        combined.push(' ');
    }
    combined.push_str(partial);
    c.state.text = combined;
    // Keep last_speech_ms = 0 while actively streaming partials so Glide never cuts off mid-sentence!
    c.state.last_speech_ms = 0;
}

fn commit_final_text(generation: u64, final_seg: &str) {
    let Ok(mut c) = CAPTURE.lock() else { return };
    if c.generation != generation {
        return;
    }
    if !c.committed.is_empty() {
        c.committed.push(' ');
    }
    c.committed.push_str(final_seg);
    c.state.text = c.committed.clone();
    c.state.last_speech_ms = now_ms();
}

// ---------- Dynamic Sherpa-ONNX 1.13.0 C API Wrapper (Moonshine INT8 + Silero VAD v5) ----------

struct NeuralEngine {
    _lib: *mut c_void,
    recognizer: *mut c_void,
    vad: *mut c_void,
    _c_strings: Vec<CString>,
    api: SherpaApi,
}

// Dedicated access is strictly serialized via `NEURAL_ENGINE` Mutex.
unsafe impl Send for NeuralEngine {}

impl Drop for NeuralEngine {
    fn drop(&mut self) {
        unsafe {
            if !self.vad.is_null() {
                (self.api.destroy_vad)(self.vad);
            }
            if !self.recognizer.is_null() {
                (self.api.destroy_recognizer)(self.recognizer);
            }
        }
    }
}

struct SherpaApi {
    create_recognizer: unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerConfig) -> *mut c_void,
    destroy_recognizer: unsafe extern "C" fn(*mut c_void),
    create_stream: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    accept_waveform_offline: unsafe extern "C" fn(*mut c_void, i32, *const f32, i32),
    decode_stream: unsafe extern "C" fn(*mut c_void, *mut c_void),
    get_result: unsafe extern "C" fn(*mut c_void) -> *const SherpaOnnxOfflineRecognizerResult,
    destroy_result: unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerResult),
    destroy_stream: unsafe extern "C" fn(*mut c_void),
    create_vad: unsafe extern "C" fn(*const SherpaOnnxVadModelConfig, f32) -> *mut c_void,
    destroy_vad: unsafe extern "C" fn(*mut c_void),
    vad_accept: unsafe extern "C" fn(*mut c_void, *const f32, i32),
    vad_empty: unsafe extern "C" fn(*mut c_void) -> i32,
    vad_detected: unsafe extern "C" fn(*mut c_void) -> i32,
    vad_front: unsafe extern "C" fn(*mut c_void) -> *const SherpaOnnxSpeechSegment,
    vad_pop: unsafe extern "C" fn(*mut c_void),
    vad_clear: unsafe extern "C" fn(*mut c_void),
    vad_flush: unsafe extern "C" fn(*mut c_void),
    vad_reset: unsafe extern "C" fn(*mut c_void),
    destroy_segment: unsafe extern "C" fn(*const SherpaOnnxSpeechSegment),
}

unsafe fn load_sym<T>(lib: *mut c_void, name: &[u8]) -> Result<T, String> {
    unsafe {
        let p = GetProcAddress(lib, name.as_ptr());
        if p.is_null() {
            return Err(format!("missing symbol {}", String::from_utf8_lossy(name)));
        }
        Ok(std::mem::transmute_copy(&p))
    }
}

fn c_path(p: &Path) -> Result<CString, String> {
    CString::new(p.to_string_lossy().as_bytes()).map_err(|e| e.to_string())
}

impl NeuralEngine {
    fn load(paths: &NeuralPaths) -> Result<Self, String> {
        unsafe {
            let wide: Vec<u16> = paths.dll.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
            let lib = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
            if lib.is_null() {
                return Err(format!("LoadLibraryExW failed for {}", paths.dll.display()));
            }
            let api = SherpaApi {
                create_recognizer: load_sym(lib, b"SherpaOnnxCreateOfflineRecognizer\0")?,
                destroy_recognizer: load_sym(lib, b"SherpaOnnxDestroyOfflineRecognizer\0")?,
                create_stream: load_sym(lib, b"SherpaOnnxCreateOfflineStream\0")?,
                accept_waveform_offline: load_sym(lib, b"SherpaOnnxAcceptWaveformOffline\0")?,
                decode_stream: load_sym(lib, b"SherpaOnnxDecodeOfflineStream\0")?,
                get_result: load_sym(lib, b"SherpaOnnxGetOfflineStreamResult\0")?,
                destroy_result: load_sym(lib, b"SherpaOnnxDestroyOfflineRecognizerResult\0")?,
                destroy_stream: load_sym(lib, b"SherpaOnnxDestroyOfflineStream\0")?,
                create_vad: load_sym(lib, b"SherpaOnnxCreateVoiceActivityDetector\0")?,
                destroy_vad: load_sym(lib, b"SherpaOnnxDestroyVoiceActivityDetector\0")?,
                vad_accept: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorAcceptWaveform\0")?,
                vad_empty: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorEmpty\0")?,
                vad_detected: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorDetected\0")?,
                vad_front: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorFront\0")?,
                vad_pop: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorPop\0")?,
                vad_clear: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorClear\0")?,
                vad_flush: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorFlush\0")?,
                vad_reset: load_sym(lib, b"SherpaOnnxVoiceActivityDetectorReset\0")?,
                destroy_segment: load_sym(lib, b"SherpaOnnxDestroySpeechSegment\0")?,
            };

            let c_pre = c_path(&paths.preprocessor)?;
            let c_enc = c_path(&paths.encoder)?;
            let c_unc = c_path(&paths.uncached_decoder)?;
            let c_cac = c_path(&paths.cached_decoder)?;
            let c_tok = c_path(&paths.tokens)?;
            let c_vad = c_path(&paths.vad)?;
            let c_cpu = CString::new("cpu").unwrap();
            let c_greedy = CString::new("greedy_search").unwrap();

            let mut rec_cfg: SherpaOnnxOfflineRecognizerConfig = std::mem::zeroed();
            rec_cfg.feat_config.sample_rate = SAMPLE_RATE as i32;
            rec_cfg.feat_config.feature_dim = 80;
            rec_cfg.model_config.moonshine.preprocessor = c_pre.as_ptr();
            rec_cfg.model_config.moonshine.encoder = c_enc.as_ptr();
            rec_cfg.model_config.moonshine.uncached_decoder = c_unc.as_ptr();
            rec_cfg.model_config.moonshine.cached_decoder = c_cac.as_ptr();
            rec_cfg.model_config.tokens = c_tok.as_ptr();
            rec_cfg.model_config.num_threads = 4;
            rec_cfg.model_config.provider = c_cpu.as_ptr();
            rec_cfg.decoding_method = c_greedy.as_ptr();

            let recognizer = (api.create_recognizer)(&rec_cfg);
            if recognizer.is_null() {
                return Err("SherpaOnnxCreateOfflineRecognizer returned null".into());
            }

            let mut vad_cfg: SherpaOnnxVadModelConfig = std::mem::zeroed();
            vad_cfg.silero_vad.model = c_vad.as_ptr();
            vad_cfg.silero_vad.threshold = 0.45;
            vad_cfg.silero_vad.min_silence_duration = 0.45;
            vad_cfg.silero_vad.min_speech_duration = 0.15;
            vad_cfg.silero_vad.window_size = CHUNK_SAMPLES as i32;
            vad_cfg.silero_vad.max_speech_duration = 20.0;
            vad_cfg.sample_rate = SAMPLE_RATE as i32;
            vad_cfg.num_threads = 1;
            vad_cfg.provider = c_cpu.as_ptr();

            let vad = (api.create_vad)(&vad_cfg, 30.0);
            if vad.is_null() {
                (api.destroy_recognizer)(recognizer);
                return Err("SherpaOnnxCreateVoiceActivityDetector returned null".into());
            }

            Ok(Self {
                _lib: lib,
                recognizer,
                vad,
                _c_strings: vec![c_pre, c_enc, c_unc, c_cac, c_tok, c_vad, c_cpu, c_greedy],
                api,
            })
        }
    }

    fn reset_vad(&mut self) {
        unsafe {
            (self.api.vad_clear)(self.vad);
            (self.api.vad_reset)(self.vad);
        }
    }

    fn flush_vad(&mut self) {
        unsafe {
            (self.api.vad_flush)(self.vad);
        }
    }

    fn accept_vad(&mut self, samples: &[f32]) {
        unsafe {
            (self.api.vad_accept)(self.vad, samples.as_ptr(), samples.len() as i32);
        }
    }

    fn vad_detected(&self) -> bool {
        unsafe { (self.api.vad_detected)(self.vad) != 0 }
    }

    fn drain_vad_segments(&mut self) -> Vec<Vec<f32>> {
        let mut out = Vec::new();
        unsafe {
            while (self.api.vad_empty)(self.vad) == 0 {
                let seg = (self.api.vad_front)(self.vad);
                if !seg.is_null() {
                    let s = &*seg;
                    if !s.samples.is_null() && s.n > 0 {
                        let slice = std::slice::from_raw_parts(s.samples, s.n as usize);
                        out.push(slice.to_vec());
                    }
                    (self.api.destroy_segment)(seg);
                }
                (self.api.vad_pop)(self.vad);
            }
        }
        out
    }

    fn decode(&self, samples: &[f32]) -> String {
        if samples.is_empty() {
            return String::new();
        }
        unsafe {
            let st = (self.api.create_stream)(self.recognizer);
            if st.is_null() {
                return String::new();
            }
            (self.api.accept_waveform_offline)(st, SAMPLE_RATE as i32, samples.as_ptr(), samples.len() as i32);
            (self.api.decode_stream)(self.recognizer, st);
            let res = (self.api.get_result)(st);
            let text = if !res.is_null() && !(*res).text.is_null() {
                CStr::from_ptr((*res).text).to_string_lossy().into_owned()
            } else {
                String::new()
            };
            if !res.is_null() {
                (self.api.destroy_result)(res);
            }
            (self.api.destroy_stream)(st);
            text
        }
    }
}

// ---------- Exact sherpa-onnx v1.13.0 (b0592803) C ABI structs ----------

#[repr(C)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineParaformerModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineNemoEncDecCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineWhisperModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    task: *const c_char,
    tail_paddings: i32,
    enable_token_timestamps: i32,
    enable_segment_timestamps: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineTdnnModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineSenseVoiceModelConfig {
    model: *const c_char,
    language: *const c_char,
    use_itn: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineMoonshineModelConfig {
    preprocessor: *const c_char,
    encoder: *const c_char,
    uncached_decoder: *const c_char,
    cached_decoder: *const c_char,
    merged_decoder: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineFireRedAsrModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineDolphinModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineZipformerCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineCanaryModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    src_lang: *const c_char,
    tgt_lang: *const c_char,
    use_pnc: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineWenetCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineOmnilingualAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineMedAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineFunASRNanoModelConfig {
    encoder_adaptor: *const c_char,
    llm: *const c_char,
    embedding: *const c_char,
    tokenizer: *const c_char,
    system_prompt: *const c_char,
    user_prompt: *const c_char,
    max_new_tokens: i32,
    temperature: f32,
    top_p: f32,
    seed: i32,
    language: *const c_char,
    itn: i32,
    hotwords: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineFireRedAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineQwen3ASRModelConfig {
    conv_frontend: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    tokenizer: *const c_char,
    max_total_len: i32,
    max_new_tokens: i32,
    temperature: f32,
    top_p: f32,
    seed: i32,
    hotwords: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineCohereTranscribeModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    use_punct: i32,
    use_itn: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineModelConfig {
    transducer: SherpaOnnxOfflineTransducerModelConfig,
    paraformer: SherpaOnnxOfflineParaformerModelConfig,
    nemo_ctc: SherpaOnnxOfflineNemoEncDecCtcModelConfig,
    whisper: SherpaOnnxOfflineWhisperModelConfig,
    tdnn: SherpaOnnxOfflineTdnnModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    telespeech_ctc: *const c_char,
    sense_voice: SherpaOnnxOfflineSenseVoiceModelConfig,
    moonshine: SherpaOnnxOfflineMoonshineModelConfig,
    fire_red_asr: SherpaOnnxOfflineFireRedAsrModelConfig,
    dolphin: SherpaOnnxOfflineDolphinModelConfig,
    zipformer_ctc: SherpaOnnxOfflineZipformerCtcModelConfig,
    canary: SherpaOnnxOfflineCanaryModelConfig,
    wenet_ctc: SherpaOnnxOfflineWenetCtcModelConfig,
    omnilingual: SherpaOnnxOfflineOmnilingualAsrCtcModelConfig,
    medasr: SherpaOnnxOfflineMedAsrCtcModelConfig,
    funasr_nano: SherpaOnnxOfflineFunASRNanoModelConfig,
    fire_red_asr_ctc: SherpaOnnxOfflineFireRedAsrCtcModelConfig,
    qwen3_asr: SherpaOnnxOfflineQwen3ASRModelConfig,
    cohere_transcribe: SherpaOnnxOfflineCohereTranscribeModelConfig,
}

#[repr(C)]
struct SherpaOnnxOfflineLMConfig {
    model: *const c_char,
    scale: f32,
}

#[repr(C)]
struct SherpaOnnxHomophoneReplacerConfig {
    dict_dir: *const c_char,
    lexicon: *const c_char,
    rule_fsts: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineRecognizerConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOfflineModelConfig,
    lm_config: SherpaOnnxOfflineLMConfig,
    decoding_method: *const c_char,
    max_active_paths: i32,
    hotwords_file: *const c_char,
    hotwords_score: f32,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: f32,
    hr: SherpaOnnxHomophoneReplacerConfig,
}

#[repr(C)]
struct SherpaOnnxOfflineRecognizerResult {
    text: *const c_char,
    timestamps: *const f32,
    count: i32,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    json: *const c_char,
    lang: *const c_char,
    emotion: *const c_char,
}

#[repr(C)]
struct SherpaOnnxSileroVadModelConfig {
    model: *const c_char,
    threshold: f32,
    min_silence_duration: f32,
    min_speech_duration: f32,
    window_size: i32,
    max_speech_duration: f32,
}

#[repr(C)]
struct SherpaOnnxTenVadModelConfig {
    model: *const c_char,
    threshold: f32,
    min_silence_duration: f32,
    min_speech_duration: f32,
    window_size: i32,
    max_speech_duration: f32,
}

#[repr(C)]
struct SherpaOnnxVadModelConfig {
    silero_vad: SherpaOnnxSileroVadModelConfig,
    sample_rate: i32,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    ten_vad: SherpaOnnxTenVadModelConfig,
}

#[repr(C)]
struct SherpaOnnxSpeechSegment {
    start: i32,
    samples: *const f32,
    n: i32,
}

// ---------- Native Win32 `winmm.dll` 16 kHz Mono PCM Capture ----------

struct WinMic {
    handle: *mut c_void,
    headers: Vec<Box<WaveHdr>>,
    buffers: Vec<Vec<i16>>,
}

impl WinMic {
    fn open(sample_rate: u32, chunk_samples: usize) -> Result<Self, String> {
        unsafe {
            let fmt = WaveFormatEx {
                w_format_tag: WAVE_FORMAT_PCM,
                n_channels: 1,
                n_samples_per_sec: sample_rate,
                n_avg_bytes_per_sec: sample_rate * 2,
                n_block_align: 2,
                w_bits_per_sample: 16,
                cb_size: 0,
            };
            let mut handle: *mut c_void = std::ptr::null_mut();
            let rc = waveInOpen(&mut handle, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL);
            if rc != 0 || handle.is_null() {
                return Err(format!("Could not open microphone (winmm error {rc}). Check Windows microphone permissions."));
            }

            let mut buffers: Vec<Vec<i16>> = (0..RING_BUFFERS).map(|_| vec![0i16; chunk_samples]).collect();
            let mut headers: Vec<Box<WaveHdr>> = Vec::with_capacity(RING_BUFFERS);
            for buf in &mut buffers {
                let mut hdr = Box::new(WaveHdr {
                    lp_data: buf.as_mut_ptr() as *mut u8,
                    dw_buffer_length: (chunk_samples * 2) as u32,
                    dw_bytes_recorded: 0,
                    dw_user: 0,
                    dw_flags: 0,
                    dw_loops: 0,
                    lp_next: std::ptr::null_mut(),
                    reserved: 0,
                });
                let prc = waveInPrepareHeader(handle, hdr.as_mut(), std::mem::size_of::<WaveHdr>() as u32);
                if prc != 0 {
                    let _ = waveInClose(handle);
                    return Err(format!("waveInPrepareHeader failed ({prc})"));
                }
                let arc = waveInAddBuffer(handle, hdr.as_mut(), std::mem::size_of::<WaveHdr>() as u32);
                if arc != 0 {
                    let _ = waveInClose(handle);
                    return Err(format!("waveInAddBuffer failed ({arc})"));
                }
                headers.push(hdr);
            }

            let src = waveInStart(handle);
            if src != 0 {
                let _ = waveInClose(handle);
                return Err(format!("waveInStart failed ({src})"));
            }

            Ok(Self { handle, headers, buffers })
        }
    }

    fn poll_chunk(&mut self, next_idx: &mut usize) -> Option<Vec<f32>> {
        let idx = *next_idx % self.headers.len();
        if (self.headers[idx].dw_flags & WHDR_DONE) == 0 {
            return None;
        }
        let samples_n = (self.headers[idx].dw_bytes_recorded as usize / 2).min(self.buffers[idx].len());
        let pcm: Vec<f32> = self.buffers[idx][..samples_n]
            .iter()
            .map(|&x| x as f32 / 32768.0)
            .collect();

        unsafe {
            self.headers[idx].dw_bytes_recorded = 0;
            self.headers[idx].dw_flags &= !WHDR_DONE;
            let _ = waveInAddBuffer(
                self.handle,
                self.headers[idx].as_mut(),
                std::mem::size_of::<WaveHdr>() as u32,
            );
        }
        *next_idx = (*next_idx + 1) % self.headers.len();
        (!pcm.is_empty()).then_some(pcm)
    }
}

impl Drop for WinMic {
    fn drop(&mut self) {
        unsafe {
            let _ = waveInStop(self.handle);
            let _ = waveInReset(self.handle);
            for hdr in &mut self.headers {
                let _ = waveInUnprepareHeader(self.handle, hdr.as_mut(), std::mem::size_of::<WaveHdr>() as u32);
            }
            let _ = waveInClose(self.handle);
        }
    }
}

// ---------- Legacy System.Speech Fallback (only if neural models missing or non-English) ----------

const SAPI_SCRIPT: &str = r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Speech
Add-Type -ReferencedAssemblies ([System.Speech.Recognition.SpeechRecognitionEngine].Assembly.Location) -TypeDefinition @'
using System;
using System.Speech.Recognition;
using System.Threading;
public static class VouySpeech {
 public static void Listen(string code) {
    RecognizerInfo match=null;
    foreach(var r in SpeechRecognitionEngine.InstalledRecognizers()){
      if (String.Equals(r.Culture.Name,code,StringComparison.OrdinalIgnoreCase)){match=r;break;}
      if(match==null && r.Culture.TwoLetterISOLanguageName==code.Split('-')[0])match=r;
    }
    if(match==null){ Console.WriteLine("missing");return; }
    using(var engine=new SpeechRecognitionEngine(match))
    using(var done=new ManualResetEvent(false)){
      engine.LoadGrammar(new DictationGrammar());
      engine.SetInputToDefaultAudioDevice();
      engine.AudioLevelUpdated+=(s,e)=>Console.WriteLine("level "+e.AudioLevel);
      engine.SpeechHypothesized+=(s,e)=>{
        if(e.Result!=null && !string.IsNullOrWhiteSpace(e.Result.Text))
          Console.WriteLine("partial "+e.Result.Text);
      };
      engine.SpeechRecognized+=(s,e)=>{
        if(e.Result!=null && !string.IsNullOrWhiteSpace(e.Result.Text))
          Console.WriteLine("text "+e.Result.Text);
      };
      engine.RecognizeCompleted+=(s,e)=>{if(e.Error!=null)Console.WriteLine("error");done.Set();};
      engine.RecognizeAsync(RecognizeMode.Multiple);
      Console.ReadLine();
      engine.RecognizeAsyncStop();
      if(!done.WaitOne(3500))Console.WriteLine("error");
    }
 }
}
'@
[VouySpeech]::Listen($env:VOUY_LANGUAGE)
"#;

fn start_sapi_fallback(lang: &str) -> bool {
    let mut child = match Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", SAPI_SCRIPT])
        .env("VOUY_LANGUAGE", lang)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return false,
    };
    let output = BufReader::new(child.stdout.take().unwrap());
    let mut capture = CAPTURE.lock().unwrap();
    capture.child = Some(child);
    capture.committed.clear();
    capture.neural_active = false;
    capture.state = VoiceState {
        listening: true,
        ..Default::default()
    };
    let generation = capture.generation;
    let separate = !matches!(lang, "zh" | "zh-TW" | "ja");
    std::thread::spawn(move || {
        let mut error = None;
        for line in output.lines().map_while(Result::ok) {
            let mut capture = CAPTURE.lock().unwrap();
            if capture.generation != generation {
                return;
            }
            if let Some(level) = line.strip_prefix("level ") {
                capture.state.level = (level.parse::<f32>().unwrap_or(0.) / 100.).clamp(0.0, 1.0);
            } else if let Some(partial) = line.strip_prefix("partial ") {
                let p = partial.trim();
                if !p.is_empty() {
                    let mut combined = capture.committed.clone();
                    if separate && !combined.is_empty() {
                        combined.push(' ');
                    }
                    combined.push_str(p);
                    capture.state.text = combined;
                    capture.state.last_speech_ms = 0;
                }
            } else if let Some(text) = line.strip_prefix("text ") {
                let t = text.trim();
                if !t.is_empty() {
                    if separate && !capture.committed.is_empty() {
                        capture.committed.push(' ');
                    }
                    capture.committed.push_str(t);
                    capture.state.text = capture.committed.clone();
                    capture.state.last_speech_ms = now_ms();
                }
            } else if line == "missing" {
                error = Some("On-device speech recognition unavailable. Install a Windows speech language pack.");
            } else if line == "error" {
                error = Some("Speech recognition stopped unexpectedly.");
            }
        }
        let mut capture = CAPTURE.lock().unwrap();
        if capture.generation != generation {
            return;
        }
        let Some(mut child) = capture.child.take() else {
            return;
        };
        drop(capture);
        let ok = child.wait().is_ok_and(|status| status.success());
        let mut capture = CAPTURE.lock().unwrap();
        if capture.generation != generation {
            return;
        }
        capture.state.listening = false;
        if !ok || error.is_some() {
            capture.state.has_error = true;
            capture.state.text = error
                .unwrap_or("Check Windows microphone permissions and speech language settings.")
                .into();
        }
    });
    true
}

// ---------- Win32 FFI ----------

const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;
const WAVE_MAPPER: u32 = u32::MAX;
const WAVE_FORMAT_PCM: u16 = 1;
const CALLBACK_NULL: u32 = 0;
const WHDR_DONE: u32 = 0x0000_0001;

#[repr(C)]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    lp_data: *mut u8,
    dw_buffer_length: u32,
    dw_bytes_recorded: u32,
    dw_user: usize,
    dw_flags: u32,
    dw_loops: u32,
    lp_next: *mut WaveHdr,
    reserved: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn waveInOpen(
        phwi: *mut *mut c_void,
        u_device_id: u32,
        pwfx: *const WaveFormatEx,
        dw_callback: usize,
        dw_instance: usize,
        fdw_open: u32,
    ) -> u32;
    fn waveInPrepareHeader(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveInUnprepareHeader(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveInAddBuffer(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveInStart(hwi: *mut c_void) -> u32;
    fn waveInStop(hwi: *mut c_void) -> u32;
    fn waveInReset(hwi: *mut c_void) -> u32;
    fn waveInClose(hwi: *mut c_void) -> u32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sherpa_c_abi_struct_sizes_match_v1_13_0() {
        assert_eq!(std::mem::size_of::<SherpaOnnxSileroVadModelConfig>(), 32);
        assert_eq!(std::mem::size_of::<SherpaOnnxVadModelConfig>(), 88);
    }

    #[test]
    fn cleans_noise_and_punctuation_only_transcripts() {
        assert_eq!(clean_transcript("   "), "");
        assert_eq!(clean_transcript("... , !"), "");
        assert_eq!(clean_transcript(" Open calculator. "), "Open calculator.");
    }

    #[test]
    fn discovers_and_loads_local_moonshine_if_present() {
        if let Some(paths) = NeuralPaths::discover() {
            let mut eng = NeuralEngine::load(&paths).expect("local Moonshine + Silero VAD should load");
            eng.reset_vad();
            let silence = vec![0.0f32; 16_000];
            assert_eq!(clean_transcript(&eng.decode(&silence)), "");
        }
    }
}
