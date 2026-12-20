use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use glide_core::{
    ControlMode, DesktopDomDiff, DesktopNode, DesktopPlan, DesktopPlanValidator, DesktopSnapshot,
    GlideAction, NodeAction, NodeRole, NodeSource, RectI32, SpaceId,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

/// Maximum single RPC frame payload size (16 MiB) to guard against malformed lengths.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

pub const METHOD_PING: &str = "ping";
pub const METHOD_DOM_SNAPSHOT: &str = "dom.snapshot";
pub const METHOD_DOM_DIFF_STREAM: &str = "dom.diff_stream";
pub const METHOD_CONTROL_EXEC: &str = "control.exec";
pub const METHOD_CAPTURE_FRAME: &str = "capture.frame";
pub const METHOD_SHELL_RUN: &str = "shell.run";
pub const METHOD_FS_SYNC: &str = "fs.sync";

pub const ERR_INVALID_PARAMS: i32 = -32602;
pub const ERR_METHOD_NOT_FOUND: i32 = -32601;
pub const ERR_EXECUTION_FAILED: i32 = -32000;
pub const ERR_POLICY_REJECTED: i32 = -32001;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_id: Option<u32>,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_id: Option<u32>,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(id: u64, stream_id: Option<u32>, result: serde_json::Value) -> Self {
        Self {
            id,
            stream_id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: u64, stream_id: Option<u32>, code: i32, message: impl Into<String>) -> Self {
        Self {
            id,
            stream_id,
            ok: false,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
            }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RpcFrame {
    Request(RpcRequest),
    Response(RpcResponse),
    Event {
        stream_id: u32,
        method: String,
        payload: serde_json::Value,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtocolError {
    FrameTooLarge { len: usize, max: usize },
    #[cfg_attr(not(test), allow(dead_code))]
    TruncatedFrame { expected: usize, got: usize },
    Io(String),
    Json(String),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FrameTooLarge { len, max } => {
                write!(f, "RPC frame length {len} exceeds maximum {max} bytes")
            }
            Self::TruncatedFrame { expected, got } => {
                write!(f, "truncated RPC frame: expected {expected} bytes, got {got}")
            }
            Self::Io(msg) => write!(f, "RPC I/O error: {msg}"),
            Self::Json(msg) => write!(f, "RPC JSON error: {msg}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

/// Encode an `RpcFrame` as a 4-byte big-endian length prefix followed by UTF-8 JSON.
pub fn encode_frame(frame: &RpcFrame) -> Result<Vec<u8>, ProtocolError> {
    let payload = serde_json::to_vec(frame).map_err(|e| ProtocolError::Json(e.to_string()))?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            len: payload.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    let len = payload.len() as u32;
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decode a single length-prefixed JSON RPC frame from an exact byte slice.
#[cfg_attr(not(test), allow(dead_code))]
pub fn decode_frame(bytes: &[u8]) -> Result<RpcFrame, ProtocolError> {
    if bytes.len() < 4 {
        return Err(ProtocolError::TruncatedFrame {
            expected: 4,
            got: bytes.len(),
        });
    }
    let len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            len,
            max: MAX_FRAME_BYTES,
        });
    }
    let payload = &bytes[4..];
    if payload.len() != len {
        return Err(ProtocolError::TruncatedFrame {
            expected: len,
            got: payload.len(),
        });
    }
    serde_json::from_slice(payload).map_err(|e| ProtocolError::Json(e.to_string()))
}

/// Write a length-prefixed frame to any writer and flush.
pub fn write_frame<W: Write>(writer: &mut W, frame: &RpcFrame) -> Result<(), ProtocolError> {
    let bytes = encode_frame(frame)?;
    writer
        .write_all(&bytes)
        .map_err(|e| ProtocolError::Io(e.to_string()))?;
    writer.flush().map_err(|e| ProtocolError::Io(e.to_string()))
}

/// Read the next length-prefixed frame from any reader.
/// Returns `Ok(None)` on clean EOF at a frame boundary.
pub fn read_frame<R: Read>(reader: &mut R) -> Result<Option<RpcFrame>, ProtocolError> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(ProtocolError::Io(e.to_string())),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(ProtocolError::FrameTooLarge {
            len,
            max: MAX_FRAME_BYTES,
        });
    }
    let mut payload = vec![0u8; len];
    reader
        .read_exact(&mut payload)
        .map_err(|e| ProtocolError::Io(e.to_string()))?;
    let frame = serde_json::from_slice(&payload).map_err(|e| ProtocolError::Json(e.to_string()))?;
    Ok(Some(frame))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingResult {
    pub pong: bool,
    pub daemon: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub space: String,
    pub seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomSnapshotParams {
    #[serde(default)]
    pub app_name: Option<String>,
    #[serde(default)]
    pub window_title: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomDiffStreamParams {
    #[serde(default)]
    pub since_seq: u64,
    #[serde(default)]
    pub subscribe: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ControlExecParams {
    #[serde(default)]
    pub actions: Vec<GlideAction>,
    #[serde(default)]
    pub confirmed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureFrameParams {
    #[serde(default)]
    pub max_width: Option<u32>,
    #[serde(default)]
    pub max_height: Option<u32>,
    #[serde(default)]
    pub format: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellRunParams {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsSyncParams {
    pub path: String,
    pub content_base64: String,
    #[serde(default)]
    pub expected_sha256: Option<String>,
}

pub struct DaemonState {
    pub space: SpaceId,
    pub seq: u64,
    pub sync_root: Option<PathBuf>,
    pub last_snapshot: Option<DesktopSnapshot>,
    pub validator: DesktopPlanValidator,
}

impl DaemonState {
    pub fn new(space_name: impl Into<String>, sync_root: Option<PathBuf>) -> Self {
        Self {
            space: SpaceId::vm(space_name),
            seq: 0,
            sync_root,
            last_snapshot: None,
            validator: DesktopPlanValidator::default(),
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn build_snapshot(&mut self, params: &DomSnapshotParams) -> DesktopSnapshot {
        let seq = self.next_seq();
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let source = match std::env::consts::OS {
            "macos" => NodeSource::Ax,
            "windows" => NodeSource::Uia,
            _ => NodeSource::AtSpi,
        };
        let app_name = params
            .app_name
            .clone()
            .unwrap_or_else(|| "vouy-guest-shell".into());
        let window_title = params
            .window_title
            .clone()
            .unwrap_or_else(|| format!("{} ({})", self.space.label(), std::env::consts::OS));

        let snap = DesktopSnapshot {
            seq,
            ts_ms,
            space: self.space.clone(),
            mode: ControlMode::Ghost,
            app_name,
            window_title,
            viewport: (1280, 720),
            nodes: vec![DesktopNode {
                id: "n0".into(),
                role: NodeRole::Window,
                name: format!("{} desktop", self.space.name),
                value: None,
                bounds: RectI32 {
                    x: 0,
                    y: 0,
                    w: 1280,
                    h: 720,
                },
                actions: vec![NodeAction::Focus],
                source,
                parent_id: None,
            }],
            sensitive_masked: false,
        };
        self.last_snapshot = Some(snap.clone());
        snap
    }
}

/// Handle a single RPC request and return one or more multiplexed response/event frames.
pub fn handle_request(state: &mut DaemonState, req: &RpcRequest) -> Vec<RpcFrame> {
    match req.method.as_str() {
        METHOD_PING => {
            let seq = state.next_seq();
            let result = PingResult {
                pong: true,
                daemon: "vouy-daemon".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                os: std::env::consts::OS.into(),
                arch: std::env::consts::ARCH.into(),
                space: state.space.label(),
                seq,
            };
            let val = serde_json::to_value(result).unwrap_or(serde_json::Value::Null);
            vec![RpcFrame::Response(RpcResponse::ok(req.id, req.stream_id, val))]
        }
        METHOD_DOM_SNAPSHOT => {
            let params: DomSnapshotParams = if req.params.is_null() {
                DomSnapshotParams::default()
            } else {
                match serde_json::from_value(req.params.clone()) {
                    Ok(p) => p,
                    Err(e) => {
                        return vec![RpcFrame::Response(RpcResponse::err(
                            req.id,
                            req.stream_id,
                            ERR_INVALID_PARAMS,
                            e.to_string(),
                        ))];
                    }
                }
            };
            let snapshot = state.build_snapshot(&params);
            let val = serde_json::to_value(snapshot).unwrap_or(serde_json::Value::Null);
            vec![RpcFrame::Response(RpcResponse::ok(req.id, req.stream_id, val))]
        }
        METHOD_DOM_DIFF_STREAM => {
            let params: DomDiffStreamParams = if req.params.is_null() {
                DomDiffStreamParams::default()
            } else {
                match serde_json::from_value(req.params.clone()) {
                    Ok(p) => p,
                    Err(e) => {
                        return vec![RpcFrame::Response(RpcResponse::err(
                            req.id,
                            req.stream_id,
                            ERR_INVALID_PARAMS,
                            e.to_string(),
                        ))];
                    }
                }
            };
            let prev_nodes = state
                .last_snapshot
                .as_ref()
                .map(|s| s.nodes.clone())
                .unwrap_or_default();
            let snap = state.build_snapshot(&DomSnapshotParams::default());
            let added = if prev_nodes.is_empty() {
                snap.nodes.clone()
            } else {
                Vec::new()
            };
            let diff = DesktopDomDiff {
                base_seq: params.since_seq,
                new_seq: snap.seq,
                added,
                removed: Vec::new(),
                changed: Vec::new(),
                compact_prompt_text: snap.format_prompt(),
            };
            let diff_val = serde_json::to_value(&diff).unwrap_or(serde_json::Value::Null);
            let mut frames = vec![RpcFrame::Response(RpcResponse::ok(
                req.id,
                req.stream_id,
                json!({
                    "subscribed": params.subscribe,
                    "diff": diff_val.clone(),
                }),
            ))];
            if params.subscribe {
                frames.push(RpcFrame::Event {
                    stream_id: req.stream_id.unwrap_or(1),
                    method: METHOD_DOM_DIFF_STREAM.into(),
                    payload: diff_val,
                });
            }
            frames
        }
        METHOD_CONTROL_EXEC => {
            let params: ControlExecParams = match serde_json::from_value(req.params.clone()) {
                Ok(p) => p,
                Err(e) => {
                    return vec![RpcFrame::Response(RpcResponse::err(
                        req.id,
                        req.stream_id,
                        ERR_INVALID_PARAMS,
                        e.to_string(),
                    ))];
                }
            };
            let plan = DesktopPlan {
                say: None,
                openui: None,
                actions: params.actions.clone(),
                requires_confirm: false,
            };
            let report = state.validator.validate(&plan);
            if !report.is_ok() {
                let errs: Vec<String> = report.errors.iter().map(|e| format!("{e:?}")).collect();
                return vec![RpcFrame::Response(RpcResponse::err(
                    req.id,
                    req.stream_id,
                    ERR_POLICY_REJECTED,
                    format!("action plan rejected: {}", errs.join("; ")),
                ))];
            }
            if report.requires_confirm && !params.confirmed {
                return vec![RpcFrame::Response(RpcResponse::ok(
                    req.id,
                    req.stream_id,
                    json!({
                        "executed": 0,
                        "requires_confirm": true,
                        "confirm_reasons": report.confirm_reasons,
                    }),
                ))];
            }
            vec![RpcFrame::Response(RpcResponse::ok(
                req.id,
                req.stream_id,
                json!({
                    "executed": params.actions.len(),
                    "requires_confirm": false,
                    "mode": "ghost",
                }),
            ))]
        }
        METHOD_CAPTURE_FRAME => {
            let params: CaptureFrameParams = if req.params.is_null() {
                CaptureFrameParams::default()
            } else {
                match serde_json::from_value(req.params.clone()) {
                    Ok(p) => p,
                    Err(e) => {
                        return vec![RpcFrame::Response(RpcResponse::err(
                            req.id,
                            req.stream_id,
                            ERR_INVALID_PARAMS,
                            e.to_string(),
                        ))];
                    }
                }
            };
            let format = params.format.unwrap_or_else(|| "jpeg".into());
            vec![RpcFrame::Response(RpcResponse::ok(
                req.id,
                req.stream_id,
                json!({
                    "available": false,
                    "format": format,
                    "max_width": params.max_width.unwrap_or(1280),
                    "max_height": params.max_height.unwrap_or(720),
                    "reason": "no display capture backend attached in headless daemon mode",
                }),
            ))]
        }
        METHOD_SHELL_RUN => {
            let params: ShellRunParams = match serde_json::from_value(req.params.clone()) {
                Ok(p) => p,
                Err(e) => {
                    return vec![RpcFrame::Response(RpcResponse::err(
                        req.id,
                        req.stream_id,
                        ERR_INVALID_PARAMS,
                        e.to_string(),
                    ))];
                }
            };
            if params.command.trim().is_empty() {
                return vec![RpcFrame::Response(RpcResponse::err(
                    req.id,
                    req.stream_id,
                    ERR_INVALID_PARAMS,
                    "command must not be empty",
                ))];
            }
            let mut cmd = Command::new(&params.command);
            cmd.args(&params.args);
            if let Some(cwd) = &params.cwd {
                cmd.current_dir(cwd);
            }
            match cmd.output() {
                Ok(out) => vec![RpcFrame::Response(RpcResponse::ok(
                    req.id,
                    req.stream_id,
                    json!({
                        "exit_code": out.status.code(),
                        "stdout": String::from_utf8_lossy(&out.stdout),
                        "stderr": String::from_utf8_lossy(&out.stderr),
                    }),
                ))],
                Err(e) => vec![RpcFrame::Response(RpcResponse::err(
                    req.id,
                    req.stream_id,
                    ERR_EXECUTION_FAILED,
                    e.to_string(),
                ))],
            }
        }
        METHOD_FS_SYNC => handle_fs_sync(state, req),
        other => vec![RpcFrame::Response(RpcResponse::err(
            req.id,
            req.stream_id,
            ERR_METHOD_NOT_FOUND,
            format!("method not found: {other}"),
        ))],
    }
}

fn handle_fs_sync(state: &DaemonState, req: &RpcRequest) -> Vec<RpcFrame> {
    let params: FsSyncParams = match serde_json::from_value(req.params.clone()) {
        Ok(p) => p,
        Err(e) => {
            return vec![RpcFrame::Response(RpcResponse::err(
                req.id,
                req.stream_id,
                ERR_INVALID_PARAMS,
                e.to_string(),
            ))];
        }
    };
    let bytes = match STANDARD.decode(params.content_base64.trim()) {
        Ok(b) => b,
        Err(e) => {
            return vec![RpcFrame::Response(RpcResponse::err(
                req.id,
                req.stream_id,
                ERR_INVALID_PARAMS,
                format!("invalid base64 content: {e}"),
            ))];
        }
    };

    let digest = Sha256::digest(&bytes);
    let sha_hex = digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();

    if let Some(expected) = params.expected_sha256.as_deref().map(str::trim)
        && !expected.is_empty()
        && !expected.eq_ignore_ascii_case(&sha_hex)
    {
        return vec![RpcFrame::Response(RpcResponse::err(
            req.id,
            req.stream_id,
            ERR_POLICY_REJECTED,
            format!("sha256 mismatch: expected {expected}, got {sha_hex}"),
        ))];
    }

    let target = match resolve_sync_target(state.sync_root.as_deref(), &params.path) {
        Ok(p) => p,
        Err(msg) => {
            return vec![RpcFrame::Response(RpcResponse::err(
                req.id,
                req.stream_id,
                ERR_POLICY_REJECTED,
                msg,
            ))];
        }
    };

    if let Some(parent) = target.parent()
        && let Err(e) = fs::create_dir_all(parent)
    {
        return vec![RpcFrame::Response(RpcResponse::err(
            req.id,
            req.stream_id,
            ERR_EXECUTION_FAILED,
            e.to_string(),
        ))];
    }

    if let Err(e) = fs::write(&target, &bytes) {
        return vec![RpcFrame::Response(RpcResponse::err(
            req.id,
            req.stream_id,
            ERR_EXECUTION_FAILED,
            e.to_string(),
        ))];
    }

    vec![RpcFrame::Response(RpcResponse::ok(
        req.id,
        req.stream_id,
        json!({
            "path": target.display().to_string(),
            "bytes": bytes.len(),
            "sha256": sha_hex,
        }),
    ))]
}

fn resolve_sync_target(sync_root: Option<&Path>, requested: &str) -> Result<PathBuf, String> {
    let trimmed = requested.trim();
    if trimmed.is_empty() {
        return Err("fs.sync path must not be empty".into());
    }
    let req_path = Path::new(trimmed);
    if req_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("fs.sync path must not contain parent traversal ('..')".into());
    }
    if let Some(root) = sync_root {
        if req_path.is_absolute() {
            return Err("fs.sync path must be relative when --sync-root is configured".into());
        }
        Ok(root.join(req_path))
    } else {
        Ok(req_path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frame_encode_decode_roundtrip_all_variants() {
        let frames = vec![
            RpcFrame::Request(RpcRequest {
                id: 1,
                stream_id: Some(7),
                method: METHOD_PING.into(),
                params: json!({}),
            }),
            RpcFrame::Response(RpcResponse::ok(1, Some(7), json!({ "pong": true }))),
            RpcFrame::Event {
                stream_id: 7,
                method: METHOD_DOM_DIFF_STREAM.into(),
                payload: json!({ "new_seq": 2 }),
            },
        ];

        let mut wire = Vec::new();
        for frame in &frames {
            let encoded = encode_frame(frame).unwrap();
            let decoded = decode_frame(&encoded).unwrap();
            assert_eq!(&decoded, frame);
            write_frame(&mut wire, frame).unwrap();
        }

        let mut cursor = Cursor::new(wire);
        for expected in &frames {
            let got = read_frame(&mut cursor).unwrap().unwrap();
            assert_eq!(&got, expected);
        }
        assert!(read_frame(&mut cursor).unwrap().is_none());

        // Reject truncated and oversized frames.
        assert!(matches!(
            decode_frame(&[0, 0]),
            Err(ProtocolError::TruncatedFrame { .. })
        ));
        let bad_len = (MAX_FRAME_BYTES as u32 + 1).to_be_bytes();
        assert!(matches!(
            decode_frame(&bad_len),
            Err(ProtocolError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn ping_and_dom_snapshot_and_diff_stream_handlers() {
        let mut state = DaemonState::new("omarchy", None);

        let ping_req = RpcRequest {
            id: 10,
            stream_id: None,
            method: METHOD_PING.into(),
            params: json!({}),
        };
        let ping_frames = handle_request(&mut state, &ping_req);
        assert_eq!(ping_frames.len(), 1);
        match &ping_frames[0] {
            RpcFrame::Response(resp) => {
                assert!(resp.ok);
                let result = resp.result.as_ref().unwrap();
                assert_eq!(result["pong"], true);
                assert_eq!(result["daemon"], "vouy-daemon");
                assert_eq!(result["version"], env!("CARGO_PKG_VERSION"));
            }
            other => panic!("expected response, got {other:?}"),
        }

        let snap_req = RpcRequest {
            id: 11,
            stream_id: Some(2),
            method: METHOD_DOM_SNAPSHOT.into(),
            params: json!({ "app_name": "terminal", "window_title": "Ghostty" }),
        };
        let snap_frames = handle_request(&mut state, &snap_req);
        assert_eq!(snap_frames.len(), 1);
        match &snap_frames[0] {
            RpcFrame::Response(resp) => {
                assert!(resp.ok);
                let snap: DesktopSnapshot =
                    serde_json::from_value(resp.result.clone().unwrap()).unwrap();
                assert_eq!(snap.app_name, "terminal");
                assert_eq!(snap.window_title, "Ghostty");
                assert_eq!(snap.space.name, "omarchy");
                assert_eq!(snap.nodes.len(), 1);
            }
            other => panic!("expected response, got {other:?}"),
        }

        let diff_req = RpcRequest {
            id: 12,
            stream_id: Some(3),
            method: METHOD_DOM_DIFF_STREAM.into(),
            params: json!({ "since_seq": 2, "subscribe": true }),
        };
        let diff_frames = handle_request(&mut state, &diff_req);
        assert_eq!(diff_frames.len(), 2);
        assert!(matches!(&diff_frames[0], RpcFrame::Response(r) if r.ok));
        assert!(matches!(&diff_frames[1], RpcFrame::Event { stream_id: 3, .. }));
    }

    #[test]
    fn control_exec_fs_sync_policy_and_unknown_method() {
        let temp_dir = std::env::temp_dir().join(format!(
            "vouy-daemon-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        let mut state = DaemonState::new("guest", Some(temp_dir.clone()));

        let unknown = handle_request(
            &mut state,
            &RpcRequest {
                id: 1,
                stream_id: None,
                method: "does.not_exist".into(),
                params: json!({}),
            },
        );
        assert!(matches!(
            &unknown[0],
            RpcFrame::Response(r) if !r.ok && r.error.as_ref().unwrap().code == ERR_METHOD_NOT_FOUND
        ));

        let exec_ok = handle_request(
            &mut state,
            &RpcRequest {
                id: 2,
                stream_id: None,
                method: METHOD_CONTROL_EXEC.into(),
                params: json!({ "actions": [{ "op": "press", "id": "n0" }] }),
            },
        );
        assert!(matches!(&exec_ok[0], RpcFrame::Response(r) if r.ok));

        // fs.sync rejects traversal and mismatched sha256.
        let payload = b"hello vouy daemon";
        let b64 = STANDARD.encode(payload);
        let traversal = handle_request(
            &mut state,
            &RpcRequest {
                id: 3,
                stream_id: None,
                method: METHOD_FS_SYNC.into(),
                params: json!({ "path": "../escape.txt", "content_base64": b64 }),
            },
        );
        assert!(matches!(
            &traversal[0],
            RpcFrame::Response(r) if !r.ok && r.error.as_ref().unwrap().code == ERR_POLICY_REJECTED
        ));

        let bad_sha = handle_request(
            &mut state,
            &RpcRequest {
                id: 4,
                stream_id: None,
                method: METHOD_FS_SYNC.into(),
                params: json!({
                    "path": "notes.txt",
                    "content_base64": b64,
                    "expected_sha256": "0000",
                }),
            },
        );
        assert!(matches!(
            &bad_sha[0],
            RpcFrame::Response(r) if !r.ok && r.error.as_ref().unwrap().code == ERR_POLICY_REJECTED
        ));

        // Matching sha256 succeeds and writes inside sync_root.
        let expected_sha: String = Sha256::digest(payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let sync_ok = handle_request(
            &mut state,
            &RpcRequest {
                id: 5,
                stream_id: None,
                method: METHOD_FS_SYNC.into(),
                params: json!({
                    "path": "sub/notes.txt",
                    "content_base64": b64,
                    "expected_sha256": expected_sha,
                }),
            },
        );
        assert!(matches!(&sync_ok[0], RpcFrame::Response(r) if r.ok));
        assert_eq!(fs::read(temp_dir.join("sub/notes.txt")).unwrap(), payload);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
