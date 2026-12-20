use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MIN_CPU_CORES: u16 = 1;
pub const MAX_CPU_CORES: u16 = 128;
pub const MIN_RAM_GIB: u16 = 1;
pub const MAX_RAM_GIB: u16 = 512;
pub const MIN_STORAGE_GIB: u32 = 4;
pub const MAX_STORAGE_GIB: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VmHypervisor {
    VirtualizationFramework,
    HyperV,
    Wsl2,
    QemuWhpx,
    Kvm,
    Incus,
}

impl VmHypervisor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VirtualizationFramework => "virtualization_framework",
            Self::HyperV => "hyper_v",
            Self::Wsl2 => "wsl2",
            Self::QemuWhpx => "qemu_whpx",
            Self::Kvm => "kvm",
            Self::Incus => "incus",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::VirtualizationFramework => "Apple Virtualization.framework",
            Self::HyperV => "Microsoft Hyper-V",
            Self::Wsl2 => "WSL2",
            Self::QemuWhpx => "QEMU (WHPX)",
            Self::Kvm => "Linux KVM / QEMU",
            Self::Incus => "Incus",
        }
    }

    pub fn host_os(self) -> &'static str {
        match self {
            Self::VirtualizationFramework => "macos",
            Self::HyperV | Self::Wsl2 | Self::QemuWhpx => "windows",
            Self::Kvm | Self::Incus => "linux",
        }
    }

    pub fn install_command(self) -> &'static str {
        match self {
            Self::VirtualizationFramework => "xcode-select --install",
            Self::HyperV => "Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V-All -NoRestart",
            Self::Wsl2 => "wsl --install --no-distribution",
            Self::QemuWhpx => "winget install --id SoftwareFreedomConservancy.QEMU -e",
            Self::Kvm => "sudo apt-get update && sudo apt-get install -y qemu-system-x86 qemu-utils libvirt-daemon-system",
            Self::Incus => "curl -fsSL https://pkgs.zabbly.com/incus/stable.sh | sudo sh && sudo incus admin init --auto",
        }
    }

    /// Detect compatible hypervisors for an OS, arch, and discovered tool names.
    pub fn detect_for_os(os: &str, arch: &str, available_tools: &[&str]) -> Vec<Self> {
        let os_norm = os.to_ascii_lowercase();
        let arch_norm = arch.to_ascii_lowercase();
        let has = |needle: &str| {
            available_tools
                .iter()
                .any(|t| t.eq_ignore_ascii_case(needle))
        };

        let mut found = Vec::new();
        match os_norm.as_str() {
            "macos" | "darwin" => {
                if arch_norm == "aarch64" || arch_norm == "arm64" || arch_norm == "x86_64" {
                    found.push(Self::VirtualizationFramework);
                }
            }
            "windows" => {
                if has("wsl") || has("wsl.exe") {
                    found.push(Self::Wsl2);
                }
                if has("hyperv") || has("hyper-v") || has("pwsh-hyperv") {
                    found.push(Self::HyperV);
                }
                if has("qemu-system-x86_64") || has("qemu-system-x86_64.exe") || has("qemu") {
                    found.push(Self::QemuWhpx);
                }
            }
            "linux" => {
                if has("kvm") || has("/dev/kvm") || has("qemu-system-x86_64") || has("qemu-system-aarch64") {
                    found.push(Self::Kvm);
                }
                if has("incus") {
                    found.push(Self::Incus);
                }
            }
            _ => {}
        }
        found
    }

    /// Choose the preferred hypervisor for the given host OS and discovered tools.
    pub fn primary_for_os(os: &str, arch: &str, available_tools: &[&str]) -> Option<Self> {
        let candidates = Self::detect_for_os(os, arch, available_tools);
        candidates.into_iter().next()
    }

    /// Best-effort detection for the current compile-time host target OS/arch
    /// without probing external daemons or executing shell commands.
    pub fn host_defaults() -> Vec<Self> {
        match std::env::consts::OS {
            "macos" => vec![Self::VirtualizationFramework],
            "windows" => vec![Self::Wsl2, Self::HyperV, Self::QemuWhpx],
            "linux" => vec![Self::Kvm, Self::Incus],
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedFolder {
    pub host_path: String,
    pub guest_path: String,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmTemplate {
    pub id: String,
    pub name: String,
    pub os: String,
    pub arch: String,
    #[serde(default)]
    pub desktop_env: Option<String>,
    #[serde(default)]
    pub hypervisors: Vec<VmHypervisor>,
    pub default_cpu_cores: u16,
    pub default_ram_gib: u16,
    pub default_storage_gib: u32,
    #[serde(default = "default_min_cpu")]
    pub min_cpu_cores: u16,
    #[serde(default = "default_min_ram")]
    pub min_ram_gib: u16,
    #[serde(default = "default_min_storage")]
    pub min_storage_gib: u32,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub image_sha256: Option<String>,
    #[serde(default)]
    pub cloud_init_preset: Option<String>,
    pub daemon_bootstrap_cmd: String,
    #[serde(default)]
    pub notes: Option<String>,
}

fn default_min_cpu() -> u16 {
    MIN_CPU_CORES
}
fn default_min_ram() -> u16 {
    MIN_RAM_GIB
}
fn default_min_storage() -> u32 {
    MIN_STORAGE_GIB
}

impl VmTemplate {
    pub fn from_toml(input: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(input)
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    pub fn to_vm_spec(&self, name: impl Into<String>, hypervisor: VmHypervisor) -> VmSpec {
        VmSpec {
            name: name.into(),
            template_id: self.id.clone(),
            os: self.os.clone(),
            arch: self.arch.clone(),
            hypervisor,
            cpu_cores: self.default_cpu_cores,
            ram_gib: self.default_ram_gib,
            storage_gib: self.default_storage_gib,
            shared_folders: Vec::new(),
            image_url: self.image_url.clone(),
            image_sha256: self.image_sha256.clone(),
            daemon_bootstrap_cmd: Some(self.daemon_bootstrap_cmd.clone()),
            auto_start: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmSpec {
    pub name: String,
    pub template_id: String,
    pub os: String,
    pub arch: String,
    pub hypervisor: VmHypervisor,
    pub cpu_cores: u16,
    pub ram_gib: u16,
    pub storage_gib: u32,
    #[serde(default)]
    pub shared_folders: Vec<SharedFolder>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub image_sha256: Option<String>,
    #[serde(default)]
    pub daemon_bootstrap_cmd: Option<String>,
    #[serde(default)]
    pub auto_start: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VmValidationError {
    EmptyName,
    InvalidName(String),
    InvalidCpuCores { got: u16, min: u16, max: u16 },
    InvalidRamGib { got: u16, min: u16, max: u16 },
    InvalidStorageGib { got: u32, min: u32, max: u32 },
    InvalidSharedFolder { index: usize, reason: String },
    InvalidImageSha256(String),
    IncompatibleHypervisor { hypervisor: VmHypervisor, host_os: String },
    BelowTemplateMinimum { field: &'static str, got: u32, min: u32 },
}

impl fmt::Display for VmValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => write!(f, "VM name must not be empty"),
            Self::InvalidName(n) => write!(
                f,
                "VM name '{n}' must start with alphanumeric and contain only letters, digits, '-' or '_'"
            ),
            Self::InvalidCpuCores { got, min, max } => {
                write!(f, "CPU cores {got} out of range ({min}..={max})")
            }
            Self::InvalidRamGib { got, min, max } => {
                write!(f, "RAM {got} GiB out of range ({min}..={max})")
            }
            Self::InvalidStorageGib { got, min, max } => {
                write!(f, "Storage {got} GiB out of range ({min}..={max})")
            }
            Self::InvalidSharedFolder { index, reason } => {
                write!(f, "shared_folders[{index}] invalid: {reason}")
            }
            Self::InvalidImageSha256(s) => {
                write!(f, "image_sha256 '{s}' must be 64 hexadecimal characters")
            }
            Self::IncompatibleHypervisor { hypervisor, host_os } => write!(
                f,
                "hypervisor {} is incompatible with host OS '{host_os}'",
                hypervisor.display_name()
            ),
            Self::BelowTemplateMinimum { field, got, min } => {
                write!(f, "{field} ({got}) is below template minimum ({min})")
            }
        }
    }
}

impl std::error::Error for VmValidationError {}

impl VmSpec {
    pub fn validate(&self) -> Result<(), VmValidationError> {
        let trimmed = self.name.trim();
        if trimmed.is_empty() {
            return Err(VmValidationError::EmptyName);
        }
        let mut chars = trimmed.chars();
        let first_ok = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !first_ok || !rest_ok || trimmed.len() > 64 {
            return Err(VmValidationError::InvalidName(self.name.clone()));
        }
        if !(MIN_CPU_CORES..=MAX_CPU_CORES).contains(&self.cpu_cores) {
            return Err(VmValidationError::InvalidCpuCores {
                got: self.cpu_cores,
                min: MIN_CPU_CORES,
                max: MAX_CPU_CORES,
            });
        }
        if !(MIN_RAM_GIB..=MAX_RAM_GIB).contains(&self.ram_gib) {
            return Err(VmValidationError::InvalidRamGib {
                got: self.ram_gib,
                min: MIN_RAM_GIB,
                max: MAX_RAM_GIB,
            });
        }
        if !(MIN_STORAGE_GIB..=MAX_STORAGE_GIB).contains(&self.storage_gib) {
            return Err(VmValidationError::InvalidStorageGib {
                got: self.storage_gib,
                min: MIN_STORAGE_GIB,
                max: MAX_STORAGE_GIB,
            });
        }
        for (index, folder) in self.shared_folders.iter().enumerate() {
            if folder.host_path.trim().is_empty() {
                return Err(VmValidationError::InvalidSharedFolder {
                    index,
                    reason: "host_path must not be empty".into(),
                });
            }
            if folder.guest_path.trim().is_empty() {
                return Err(VmValidationError::InvalidSharedFolder {
                    index,
                    reason: "guest_path must not be empty".into(),
                });
            }
            if folder.guest_path.contains("..") {
                return Err(VmValidationError::InvalidSharedFolder {
                    index,
                    reason: "guest_path must not contain '..'".into(),
                });
            }
        }
        if let Some(sha) = &self.image_sha256 {
            let clean = sha.trim();
            if !clean.is_empty() && (clean.len() != 64 || !clean.chars().all(|c| c.is_ascii_hexdigit())) {
                return Err(VmValidationError::InvalidImageSha256(sha.clone()));
            }
        }
        Ok(())
    }

    pub fn validate_for_host(&self, host_os: &str) -> Result<(), VmValidationError> {
        self.validate()?;
        let normalized = match host_os.to_ascii_lowercase().as_str() {
            "darwin" => "macos",
            other => other,
        }
        .to_string();
        if self.hypervisor.host_os() != normalized {
            return Err(VmValidationError::IncompatibleHypervisor {
                hypervisor: self.hypervisor,
                host_os: host_os.to_string(),
            });
        }
        Ok(())
    }

    pub fn validate_against_template(&self, template: &VmTemplate) -> Result<(), VmValidationError> {
        self.validate()?;
        if self.cpu_cores < template.min_cpu_cores {
            return Err(VmValidationError::BelowTemplateMinimum {
                field: "cpu_cores",
                got: self.cpu_cores as u32,
                min: template.min_cpu_cores as u32,
            });
        }
        if self.ram_gib < template.min_ram_gib {
            return Err(VmValidationError::BelowTemplateMinimum {
                field: "ram_gib",
                got: self.ram_gib as u32,
                min: template.min_ram_gib as u32,
            });
        }
        if self.storage_gib < template.min_storage_gib {
            return Err(VmValidationError::BelowTemplateMinimum {
                field: "storage_gib",
                got: self.storage_gib,
                min: template.min_storage_gib,
            });
        }
        Ok(())
    }

    /// Deterministic SHA-256 digest (URL-safe base64) identifying this VM configuration.
    pub fn spec_digest(&self) -> String {
        let mut hasher = Sha256::new();
        let canonical = serde_json::to_vec(self).unwrap_or_default();
        hasher.update(canonical);
        URL_SAFE_NO_PAD.encode(hasher.finalize())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum VmRuntimeStatus {
    #[default]
    NotInstalled,
    Installing {
        progress_pct: u8,
        step: String,
    },
    Installed {
        version: String,
        hypervisors: Vec<VmHypervisor>,
    },
    Unavailable {
        reason: String,
    },
}

impl VmRuntimeStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Installed { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInstallPlan {
    pub hypervisor: VmHypervisor,
    pub commands: Vec<String>,
    pub estimated_download_mb: u32,
    pub requires_reboot: bool,
    pub notes: String,
}

/// Produce an opt-in install plan for the optional Local VM Runtime add-on.
/// Base `vouy-app` ships zero VM images or hypervisor binaries.
pub fn plan_runtime_install(host_os: &str, arch: &str, preferred: Option<VmHypervisor>) -> Option<RuntimeInstallPlan> {
    let os_norm = match host_os.to_ascii_lowercase().as_str() {
        "darwin" => "macos",
        other => other,
    }
    .to_string();

    let hypervisor = match preferred {
        Some(h) if h.host_os() == os_norm => h,
        Some(_) => return None,
        None => match os_norm.as_str() {
            "macos" => VmHypervisor::VirtualizationFramework,
            "windows" => VmHypervisor::Wsl2,
            "linux" => VmHypervisor::Kvm,
            _ => return None,
        },
    };

    let plan = match hypervisor {
        VmHypervisor::VirtualizationFramework => RuntimeInstallPlan {
            hypervisor,
            commands: vec![
                "vouy vm runtime download --backend virtualization_framework".into(),
            ],
            estimated_download_mb: 35,
            requires_reboot: false,
            notes: format!("Uses native Apple Virtualization.framework on {arch}."),
        },
        VmHypervisor::Wsl2 => RuntimeInstallPlan {
            hypervisor,
            commands: vec![
                hypervisor.install_command().into(),
                "vouy vm runtime download --backend wsl2".into(),
            ],
            estimated_download_mb: 120,
            requires_reboot: true,
            notes: "Enables WSL2 lightweight Linux VM backend on Windows.".into(),
        },
        VmHypervisor::HyperV => RuntimeInstallPlan {
            hypervisor,
            commands: vec![
                hypervisor.install_command().into(),
                "vouy vm runtime download --backend hyper_v".into(),
            ],
            estimated_download_mb: 85,
            requires_reboot: true,
            notes: "Requires Windows Pro/Enterprise/Education with virtualization enabled.".into(),
        },
        VmHypervisor::QemuWhpx => RuntimeInstallPlan {
            hypervisor,
            commands: vec![
                hypervisor.install_command().into(),
                "Enable-WindowsOptionalFeature -Online -FeatureName HypervisorPlatform -NoRestart".into(),
                "vouy vm runtime download --backend qemu_whpx".into(),
            ],
            estimated_download_mb: 240,
            requires_reboot: true,
            notes: "Runs Linux/Omarchy VMs via QEMU accelerated by Windows Hypervisor Platform.".into(),
        },
        VmHypervisor::Kvm => RuntimeInstallPlan {
            hypervisor,
            commands: vec![
                hypervisor.install_command().into(),
                "sudo usermod -aG kvm $USER".into(),
                "vouy vm runtime download --backend kvm".into(),
            ],
            estimated_download_mb: 180,
            requires_reboot: false,
            notes: "Uses native Linux /dev/kvm hardware virtualization.".into(),
        },
        VmHypervisor::Incus => RuntimeInstallPlan {
            hypervisor,
            commands: vec![
                hypervisor.install_command().into(),
                "vouy vm runtime download --backend incus".into(),
            ],
            estimated_download_mb: 160,
            requires_reboot: false,
            notes: "Manages system containers and VMs cleanly via Incus.".into(),
        },
    };
    Some(plan)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmSnapshot {
    pub id: String,
    pub vm_name: String,
    pub label: String,
    pub created_ms: u64,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VmInstanceState {
    #[default]
    Created,
    Starting,
    Running,
    Paused,
    Stopped,
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmInstance {
    pub spec: VmSpec,
    pub state: VmInstanceState,
    #[serde(default)]
    pub snapshots: Vec<VmSnapshot>,
    #[serde(default)]
    pub vsock_cid: Option<u32>,
    #[serde(default)]
    pub ssh_port: Option<u16>,
    #[serde(default)]
    pub daemon_connected: bool,
    pub created_ms: u64,
    pub updated_ms: u64,
}

impl VmInstance {
    pub fn planned_start_commands(&self) -> Vec<String> {
        let name = &self.spec.name;
        let cpu = self.spec.cpu_cores;
        let ram_mb = (self.spec.ram_gib as u32) * 1024;
        match self.spec.hypervisor {
            VmHypervisor::VirtualizationFramework => vec![
                format!("vouy-vm start --backend vz --name {name} --cpus {cpu} --memory-mib {ram_mb}"),
            ],
            VmHypervisor::Wsl2 => vec![
                format!("wsl -d vouy-{name} -- true"),
            ],
            VmHypervisor::HyperV => vec![
                format!("Start-VM -Name 'vouy-{name}'"),
            ],
            VmHypervisor::QemuWhpx => vec![
                format!(
                    "qemu-system-x86_64 -accel whpx -smp {cpu} -m {ram_mb} -name vouy-{name} -daemonize"
                ),
            ],
            VmHypervisor::Kvm => vec![
                format!(
                    "qemu-system-x86_64 -enable-kvm -smp {cpu} -m {ram_mb} -name vouy-{name} -daemonize"
                ),
            ],
            VmHypervisor::Incus => vec![
                format!("incus start vouy-{name}"),
            ],
        }
    }
}
