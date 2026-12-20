use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ByoProvider {
    Ssh,
    Tailscale,
    Docker,
    FlyIo,
    Hetzner,
    OracleFree,
    Codespaces,
    E2B,
}

impl ByoProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Tailscale => "tailscale",
            Self::Docker => "docker",
            Self::FlyIo => "fly_io",
            Self::Hetzner => "hetzner",
            Self::OracleFree => "oracle_free",
            Self::Codespaces => "codespaces",
            Self::E2B => "e2b",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Ssh => "SSH Host",
            Self::Tailscale => "Tailscale Mesh",
            Self::Docker => "Docker Container",
            Self::FlyIo => "Fly.io Machine",
            Self::Hetzner => "Hetzner Cloud",
            Self::OracleFree => "Oracle Cloud Free Tier",
            Self::Codespaces => "GitHub Codespaces",
            Self::E2B => "E2B Sandbox",
        }
    }

    pub const ALL: &'static [Self] = &[
        Self::Ssh,
        Self::Tailscale,
        Self::Docker,
        Self::FlyIo,
        Self::Hetzner,
        Self::OracleFree,
        Self::Codespaces,
        Self::E2B,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByoTemplate {
    pub provider: ByoProvider,
    pub display_name: String,
    pub default_user: String,
    pub default_port: u16,
    pub auth_hint: String,
    #[serde(default)]
    pub free_tier_note: Option<String>,
    pub setup_steps: Vec<String>,
    #[serde(default)]
    pub required_env: Vec<String>,
    pub daemon_install_cmd: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByoConnectionConfig {
    pub name: String,
    pub provider: ByoProvider,
    pub host: String,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default = "default_daemon_port")]
    pub daemon_port: u16,
    #[serde(default)]
    pub identity_file: Option<String>,
    #[serde(default)]
    pub extra_args: Vec<String>,
}

fn default_daemon_port() -> u16 {
    7878
}

/// Generate a deterministic URL-safe base64 token for authenticating `vouy-daemon`.
pub fn generate_daemon_token(space_name: &str, salt: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"vouy-daemon-v1:");
    hasher.update(space_name.as_bytes());
    hasher.update(b":");
    hasher.update(salt.as_bytes());
    format!("vdt_{}", URL_SAFE_NO_PAD.encode(hasher.finalize()))
}

/// Build the one-line `vouy daemon` install/start command for a BYO Cloud provider.
pub fn daemon_install_line(provider: ByoProvider, daemon_port: u16, auth_token: Option<&str>) -> String {
    let token_flag = auth_token
        .filter(|t| !t.trim().is_empty())
        .map(|t| format!(" --token {t}"))
        .unwrap_or_default();

    match provider {
        ByoProvider::Docker => format!(
            "docker run -d --name vouy-daemon -p 127.0.0.1:{daemon_port}:{daemon_port} ghcr.io/vouy-dev/vouy-daemon:latest --listen 0.0.0.0:{daemon_port}{token_flag}"
        ),
        ByoProvider::Tailscale => format!(
            "curl -fsSL https://vouy.dev/install-daemon.sh | sh && vouy daemon --listen 127.0.0.1:{daemon_port} --tailscale{token_flag}"
        ),
        ByoProvider::FlyIo => format!(
            "fly machine run ghcr.io/vouy-dev/vouy-daemon:latest --port {daemon_port}:{daemon_port}/tcp -- --listen 0.0.0.0:{daemon_port}{token_flag}"
        ),
        ByoProvider::Codespaces => format!(
            "curl -fsSL https://vouy.dev/install-daemon.sh | sh && vouy daemon --stdio{token_flag}"
        ),
        ByoProvider::E2B => format!(
            "curl -fsSL https://vouy.dev/install-daemon.sh | sh && nohup vouy daemon --listen 127.0.0.1:{daemon_port}{token_flag} >/tmp/vouy-daemon.log 2>&1 &"
        ),
        ByoProvider::Ssh | ByoProvider::Hetzner | ByoProvider::OracleFree => format!(
            "curl -fsSL https://vouy.dev/install-daemon.sh | sh && vouy daemon --listen 127.0.0.1:{daemon_port}{token_flag}"
        ),
    }
}

pub fn byo_template(provider: ByoProvider) -> ByoTemplate {
    let daemon_install_cmd = daemon_install_line(provider, 7878, None);
    match provider {
        ByoProvider::Ssh => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "root".into(),
            default_port: 22,
            auth_hint: "SSH key (~/.ssh/id_ed25519) or ssh-agent".into(),
            free_tier_note: None,
            setup_steps: vec![
                "Ensure SSH access to the target host".into(),
                "Install and start vouy-daemon on the remote host".into(),
                "Tunnel port 7878 over SSH to 127.0.0.1".into(),
            ],
            required_env: vec![],
            daemon_install_cmd,
        },
        ByoProvider::Tailscale => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "vouy".into(),
            default_port: 22,
            auth_hint: "Tailscale MagicDNS / tailnet ACL".into(),
            free_tier_note: Some("Free personal tier up to 100 devices".into()),
            setup_steps: vec![
                "Join both machines to your tailnet".into(),
                "Run vouy daemon bound to tailnet/loopback".into(),
                "Connect using the MagicDNS hostname".into(),
            ],
            required_env: vec![],
            daemon_install_cmd,
        },
        ByoProvider::Docker => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "vouy".into(),
            default_port: 7878,
            auth_hint: "Local Docker socket or remote Docker context".into(),
            free_tier_note: Some("Free locally with Docker Engine / OrbStack".into()),
            setup_steps: vec![
                "Run the vouy-daemon container binding only 127.0.0.1:7878".into(),
                "Mount optional project workspace directory".into(),
            ],
            required_env: vec![],
            daemon_install_cmd,
        },
        ByoProvider::FlyIo => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "root".into(),
            default_port: 22,
            auth_hint: "FLY_API_TOKEN or `fly auth login`".into(),
            free_tier_note: Some("Pay-as-you-go Machines with auto-stop".into()),
            setup_steps: vec![
                "Install flyctl and authenticate".into(),
                "Launch a Fly Machine with vouy-daemon".into(),
                "Proxy via `fly proxy 7878:7878` or WireGuard".into(),
            ],
            required_env: vec!["FLY_API_TOKEN".into()],
            daemon_install_cmd,
        },
        ByoProvider::Hetzner => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "root".into(),
            default_port: 22,
            auth_hint: "Hetzner Cloud SSH key".into(),
            free_tier_note: None,
            setup_steps: vec![
                "Provision an Ubuntu/Arch VPS on Hetzner Cloud".into(),
                "Install vouy-daemon over SSH".into(),
                "Keep daemon bound to loopback and forward over SSH".into(),
            ],
            required_env: vec!["HCLOUD_TOKEN".into()],
            daemon_install_cmd,
        },
        ByoProvider::OracleFree => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "ubuntu".into(),
            default_port: 22,
            auth_hint: "OCI SSH key pair".into(),
            free_tier_note: Some("Always Free Ampere A1 (up to 4 OCPU / 24 GiB RAM)".into()),
            setup_steps: vec![
                "Create an Always Free Ampere A1 compute instance".into(),
                "Install vouy-daemon over SSH".into(),
                "Tunnel port 7878 via SSH".into(),
            ],
            required_env: vec![],
            daemon_install_cmd,
        },
        ByoProvider::Codespaces => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "vscode".into(),
            default_port: 22,
            auth_hint: "GitHub CLI (`gh auth login`)".into(),
            free_tier_note: Some("60 free core-hours/month on GitHub Free".into()),
            setup_steps: vec![
                "Open or create a GitHub Codespace".into(),
                "Install vouy-daemon and connect via `gh codespace ssh -- vouy daemon --stdio`".into(),
            ],
            required_env: vec!["GITHUB_TOKEN".into()],
            daemon_install_cmd,
        },
        ByoProvider::E2B => ByoTemplate {
            provider,
            display_name: provider.display_name().into(),
            default_user: "user".into(),
            default_port: 7878,
            auth_hint: "E2B_API_KEY".into(),
            free_tier_note: Some("Free hobby tier sandbox credits".into()),
            setup_steps: vec![
                "Create an E2B sandbox via API or SDK".into(),
                "Bootstrap vouy-daemon inside the sandbox".into(),
            ],
            required_env: vec!["E2B_API_KEY".into()],
            daemon_install_cmd,
        },
    }
}

pub fn all_byo_templates() -> Vec<ByoTemplate> {
    ByoProvider::ALL.iter().copied().map(byo_template).collect()
}
