use std::collections::BTreeMap;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

pub const INSTABOX_API_BASE: &str = "https://api.instabox.sh/v1";
pub const INSTABOX_MACHINES_URL: &str = "https://api.instabox.sh/v1/machines";

/// InstaBox $0.00/mo free-tier hard limits.
pub const FREE_MAX_VCPU: u16 = 4;
pub const FREE_MAX_RAM_GIB: u16 = 8;
pub const FREE_MAX_STORAGE_GIB: u32 = 20;
pub const FREE_MAX_SNAPSHOTS: usize = 5;
pub const FREE_AUTO_PAUSE_MINUTES: u32 = 30;
pub const FREE_MAX_EGRESS_GIB_MONTH: u32 = 100;
pub const FREE_MIN_CONTINUOUS_MIN: u32 = 120;
pub const FREE_MAX_CONTINUOUS_MIN: u32 = 480;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InstaBoxAuth {
    OAuth { token: String },
    ApiKey { key: String },
    Cli,
}

impl InstaBoxAuth {
    pub fn validate(&self) -> Result<(), InstaBoxError> {
        match self {
            Self::OAuth { token } => {
                if !token.starts_with("iboa_") || token.len() <= 5 {
                    return Err(InstaBoxError::InvalidAuth(
                        "InstaBox OAuth token must start with 'iboa_'".into(),
                    ));
                }
            }
            Self::ApiKey { key } => {
                if !key.starts_with("ibk_") || key.len() <= 4 {
                    return Err(InstaBoxError::InvalidAuth(
                        "InstaBox API key must start with 'ibk_'".into(),
                    ));
                }
            }
            Self::Cli => {}
        }
        Ok(())
    }

    pub fn auth_header(&self) -> Option<(&'static str, String)> {
        match self {
            Self::OAuth { token } => Some(("Authorization", format!("Bearer {token}"))),
            Self::ApiKey { key } => Some(("Authorization", format!("Bearer {key}"))),
            Self::Cli => None,
        }
    }

    pub fn redacted(&self) -> String {
        match self {
            Self::OAuth { .. } => "iboa_***".into(),
            Self::ApiKey { .. } => "ibk_***".into(),
            Self::Cli => "instabox-cli".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstaBoxConfig {
    pub api_base: String,
    pub auth: InstaBoxAuth,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default = "default_auto_pause")]
    pub auto_pause_minutes: u32,
    #[serde(default = "default_vcpu")]
    pub max_vcpu: u16,
    #[serde(default = "default_ram")]
    pub max_ram_gib: u16,
    #[serde(default = "default_storage")]
    pub max_storage_gib: u32,
    #[serde(default = "default_snapshots")]
    pub max_snapshots: usize,
    #[serde(default = "default_true")]
    pub enable_agent_browser: bool,
    #[serde(default = "default_true")]
    pub enable_desktop: bool,
}

fn default_auto_pause() -> u32 {
    FREE_AUTO_PAUSE_MINUTES
}
fn default_vcpu() -> u16 {
    FREE_MAX_VCPU
}
fn default_ram() -> u16 {
    FREE_MAX_RAM_GIB
}
fn default_storage() -> u32 {
    FREE_MAX_STORAGE_GIB
}
fn default_snapshots() -> usize {
    FREE_MAX_SNAPSHOTS
}
fn default_true() -> bool {
    true
}

impl Default for InstaBoxConfig {
    fn default() -> Self {
        Self {
            api_base: INSTABOX_API_BASE.into(),
            auth: InstaBoxAuth::Cli,
            region: None,
            auto_pause_minutes: FREE_AUTO_PAUSE_MINUTES,
            max_vcpu: FREE_MAX_VCPU,
            max_ram_gib: FREE_MAX_RAM_GIB,
            max_storage_gib: FREE_MAX_STORAGE_GIB,
            max_snapshots: FREE_MAX_SNAPSHOTS,
            enable_agent_browser: true,
            enable_desktop: true,
        }
    }
}

impl InstaBoxConfig {
    pub fn with_oauth(token: impl Into<String>) -> Self {
        Self {
            auth: InstaBoxAuth::OAuth { token: token.into() },
            ..Default::default()
        }
    }

    pub fn with_api_key(key: impl Into<String>) -> Self {
        Self {
            auth: InstaBoxAuth::ApiKey { key: key.into() },
            ..Default::default()
        }
    }

    pub fn machines_url(&self) -> String {
        format!("{}/machines", self.api_base.trim_end_matches('/'))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateMachineSpec {
    pub name: String,
    pub vcpu: u16,
    pub ram_gib: u16,
    pub storage_gib: u32,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default = "default_auto_pause")]
    pub auto_pause_minutes: u32,
    #[serde(default = "default_true")]
    pub enable_agent_browser: bool,
    #[serde(default = "default_true")]
    pub enable_desktop: bool,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Default for CreateMachineSpec {
    fn default() -> Self {
        Self {
            name: "vouy-cloud".into(),
            vcpu: FREE_MAX_VCPU,
            ram_gib: FREE_MAX_RAM_GIB,
            storage_gib: FREE_MAX_STORAGE_GIB,
            image: None,
            region: None,
            auto_pause_minutes: FREE_AUTO_PAUSE_MINUTES,
            enable_agent_browser: true,
            enable_desktop: true,
            env: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionRequest {
    #[serde(default = "default_conn_ttl")]
    pub ttl_seconds: u32,
    #[serde(default)]
    pub ssh_public_key: Option<String>,
    #[serde(default)]
    pub tunnel_daemon_port: Option<u16>,
}

fn default_conn_ttl() -> u32 {
    900
}

impl Default for ConnectionRequest {
    fn default() -> Self {
        Self {
            ttl_seconds: 900,
            ssh_public_key: None,
            tunnel_daemon_port: Some(7878),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HttpRequestSpec {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_json: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstaBoxError {
    InvalidAuth(String),
    InvalidMachineId(String),
    InvalidSnapshotLabel(String),
    FreeTierExceeded { field: &'static str, got: u32, limit: u32 },
    SnapshotLimitReached { current: usize, limit: usize },
    InvalidTtl(u32),
}

impl fmt::Display for InstaBoxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAuth(msg) => write!(f, "{msg}"),
            Self::InvalidMachineId(id) => write!(f, "invalid InstaBox machine id '{id}'"),
            Self::InvalidSnapshotLabel(label) => {
                write!(f, "invalid InstaBox snapshot label '{label}'")
            }
            Self::FreeTierExceeded { field, got, limit } => {
                write!(f, "InstaBox free tier limit exceeded for {field}: {got} > {limit}")
            }
            Self::SnapshotLimitReached { current, limit } => write!(
                f,
                "InstaBox free snapshot limit reached ({current}/{limit}); delete an old snapshot first"
            ),
            Self::InvalidTtl(ttl) => {
                write!(f, "connection TTL {ttl}s must be between 60 and 3600 seconds")
            }
        }
    }
}

impl std::error::Error for InstaBoxError {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstaBoxClient {
    pub config: InstaBoxConfig,
}

impl InstaBoxClient {
    pub fn new(config: InstaBoxConfig) -> Self {
        Self { config }
    }

    fn base_headers(&self, include_json_content_type: bool) -> Result<Vec<(String, String)>, InstaBoxError> {
        self.config.auth.validate()?;
        let mut headers = vec![("Accept".to_string(), "application/json".to_string())];
        if include_json_content_type {
            headers.push(("Content-Type".to_string(), "application/json".to_string()));
        }
        if let Some((k, v)) = self.config.auth.auth_header() {
            headers.push((k.to_string(), v));
        }
        Ok(headers)
    }

    fn validate_id(id: &str) -> Result<&str, InstaBoxError> {
        let clean = id.trim();
        if clean.is_empty()
            || clean.contains('/')
            || clean.contains("..")
            || !clean
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(InstaBoxError::InvalidMachineId(id.to_string()));
        }
        Ok(clean)
    }

    pub fn validate_machine_spec(&self, spec: &CreateMachineSpec) -> Result<(), InstaBoxError> {
        Self::validate_id(&spec.name)?;
        if spec.vcpu == 0 || spec.vcpu > self.config.max_vcpu {
            return Err(InstaBoxError::FreeTierExceeded {
                field: "vcpu",
                got: spec.vcpu as u32,
                limit: self.config.max_vcpu as u32,
            });
        }
        if spec.ram_gib == 0 || spec.ram_gib > self.config.max_ram_gib {
            return Err(InstaBoxError::FreeTierExceeded {
                field: "ram_gib",
                got: spec.ram_gib as u32,
                limit: self.config.max_ram_gib as u32,
            });
        }
        if spec.storage_gib == 0 || spec.storage_gib > self.config.max_storage_gib {
            return Err(InstaBoxError::FreeTierExceeded {
                field: "storage_gib",
                got: spec.storage_gib,
                limit: self.config.max_storage_gib,
            });
        }
        if spec.auto_pause_minutes == 0 || spec.auto_pause_minutes > self.config.auto_pause_minutes {
            return Err(InstaBoxError::FreeTierExceeded {
                field: "auto_pause_minutes",
                got: spec.auto_pause_minutes,
                limit: self.config.auto_pause_minutes,
            });
        }
        Ok(())
    }

    pub fn list_machines_request(&self) -> Result<HttpRequestSpec, InstaBoxError> {
        Ok(HttpRequestSpec {
            method: "GET".into(),
            url: self.config.machines_url(),
            headers: self.base_headers(false)?,
            body_json: None,
        })
    }

    pub fn create_machine_request(&self, spec: &CreateMachineSpec) -> Result<HttpRequestSpec, InstaBoxError> {
        self.validate_machine_spec(spec)?;
        let region = spec.region.clone().or_else(|| self.config.region.clone());
        Ok(HttpRequestSpec {
            method: "POST".into(),
            url: self.config.machines_url(),
            headers: self.base_headers(true)?,
            body_json: Some(json!({
                "name": spec.name,
                "resources": {
                    "vcpu": spec.vcpu,
                    "ram_gib": spec.ram_gib,
                    "storage_gib": spec.storage_gib,
                },
                "image": spec.image,
                "region": region,
                "auto_pause_minutes": spec.auto_pause_minutes,
                "features": {
                    "agent_browser": spec.enable_agent_browser,
                    "desktop": spec.enable_desktop,
                },
                "env": spec.env,
            })),
        })
    }

    pub fn get_machine_request(&self, machine_id: &str) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        Ok(HttpRequestSpec {
            method: "GET".into(),
            url: format!("{}/{id}", self.config.machines_url()),
            headers: self.base_headers(false)?,
            body_json: None,
        })
    }

    pub fn start_machine_request(&self, machine_id: &str) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        Ok(HttpRequestSpec {
            method: "POST".into(),
            url: format!("{}/{id}/start", self.config.machines_url()),
            headers: self.base_headers(true)?,
            body_json: Some(json!({})),
        })
    }

    pub fn resume_machine_request(&self, machine_id: &str) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        Ok(HttpRequestSpec {
            method: "POST".into(),
            url: format!("{}/{id}/resume", self.config.machines_url()),
            headers: self.base_headers(true)?,
            body_json: Some(json!({})),
        })
    }

    pub fn pause_machine_request(&self, machine_id: &str) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        Ok(HttpRequestSpec {
            method: "POST".into(),
            url: format!("{}/{id}/pause", self.config.machines_url()),
            headers: self.base_headers(true)?,
            body_json: Some(json!({})),
        })
    }

    pub fn delete_machine_request(&self, machine_id: &str) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        Ok(HttpRequestSpec {
            method: "DELETE".into(),
            url: format!("{}/{id}", self.config.machines_url()),
            headers: self.base_headers(false)?,
            body_json: None,
        })
    }

    /// Build a short-lived SSH certificate request (`POST /v1/machines/{id}/connections`).
    pub fn create_connection_request(
        &self,
        machine_id: &str,
        conn: &ConnectionRequest,
    ) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        if !(60..=3600).contains(&conn.ttl_seconds) {
            return Err(InstaBoxError::InvalidTtl(conn.ttl_seconds));
        }
        Ok(HttpRequestSpec {
            method: "POST".into(),
            url: format!("{}/{id}/connections", self.config.machines_url()),
            headers: self.base_headers(true)?,
            body_json: Some(json!({
                "kind": "ssh_cert",
                "ttl_seconds": conn.ttl_seconds,
                "ssh_public_key": conn.ssh_public_key,
                "tunnel_daemon_port": conn.tunnel_daemon_port,
            })),
        })
    }

    pub fn list_snapshots_request(&self, machine_id: &str) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        Ok(HttpRequestSpec {
            method: "GET".into(),
            url: format!("{}/{id}/snapshots", self.config.machines_url()),
            headers: self.base_headers(false)?,
            body_json: None,
        })
    }

    pub fn create_snapshot_request(
        &self,
        machine_id: &str,
        label: &str,
        existing_snapshot_count: usize,
    ) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        let clean_label = label.trim();
        if clean_label.is_empty() || clean_label.len() > 64 {
            return Err(InstaBoxError::InvalidSnapshotLabel(label.to_string()));
        }
        if existing_snapshot_count >= self.config.max_snapshots {
            return Err(InstaBoxError::SnapshotLimitReached {
                current: existing_snapshot_count,
                limit: self.config.max_snapshots,
            });
        }
        Ok(HttpRequestSpec {
            method: "POST".into(),
            url: format!("{}/{id}/snapshots", self.config.machines_url()),
            headers: self.base_headers(true)?,
            body_json: Some(json!({
                "label": clean_label,
            })),
        })
    }

    pub fn rollback_snapshot_request(
        &self,
        machine_id: &str,
        snapshot_id: &str,
    ) -> Result<HttpRequestSpec, InstaBoxError> {
        let id = Self::validate_id(machine_id)?;
        let snap = Self::validate_id(snapshot_id)?;
        Ok(HttpRequestSpec {
            method: "POST".into(),
            url: format!("{}/{id}/snapshots/{snap}/rollback", self.config.machines_url()),
            headers: self.base_headers(true)?,
            body_json: Some(json!({})),
        })
    }

    pub fn ssh_tunnel_command(
        &self,
        host: &str,
        user: &str,
        cert_path: &str,
        key_path: &str,
        local_port: u16,
        remote_daemon_port: u16,
    ) -> String {
        format!(
            "ssh -N -o CertificateFile={cert_path} -i {key_path} -L 127.0.0.1:{local_port}:127.0.0.1:{remote_daemon_port} {user}@{host}"
        )
    }

    /// Derive a non-reversible fingerprint tying a machine connection to a daemon session.
    pub fn connection_fingerprint(&self, machine_id: &str, session_nonce: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.config.api_base.as_bytes());
        hasher.update(b":");
        hasher.update(machine_id.as_bytes());
        hasher.update(b":");
        hasher.update(session_nonce.as_bytes());
        URL_SAFE_NO_PAD.encode(hasher.finalize())
    }
}
