use std::collections::BTreeMap;
use std::fmt;

use glide_core::{ControlMode, SpaceId, SpaceKind};
use serde::{Deserialize, Serialize};

use crate::byo::ByoConnectionConfig;
use crate::instabox::InstaBoxConfig;
use crate::router::{SpaceRoute, route_space_hint};
use crate::vm::{VmInstance, VmInstanceState, VmRuntimeStatus, VmSnapshot, VmSpec, VmValidationError};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpaceStatus {
    Active,
    #[default]
    Ready,
    Stopped,
    Paused,
    Provisioning,
    NeedsSetup,
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceConfig {
    pub id: SpaceId,
    #[serde(default)]
    pub vm: Option<VmSpec>,
    #[serde(default)]
    pub instabox: Option<InstaBoxConfig>,
    #[serde(default)]
    pub byo: Option<ByoConnectionConfig>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub last_used_ms: u64,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceEntry {
    pub config: SpaceConfig,
    pub status: SpaceStatus,
    pub daemon_connected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceError {
    VmValidation(VmValidationError),
    VmAlreadyExists(String),
    VmNotFound(String),
    CloudAlreadyExists(String),
    SpaceNotFound(String),
    InvalidState { name: String, state: String, action: String },
}

impl fmt::Display for SpaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VmValidation(e) => write!(f, "{e}"),
            Self::VmAlreadyExists(name) => write!(f, "VM '{name}' already exists"),
            Self::VmNotFound(name) => write!(f, "VM '{name}' not found"),
            Self::CloudAlreadyExists(name) => write!(f, "cloud space '{name}' already exists"),
            Self::SpaceNotFound(label) => write!(f, "space '{label}' not found"),
            Self::InvalidState { name, state, action } => {
                write!(f, "cannot {action} VM '{name}' while in state '{state}'")
            }
        }
    }
}

impl std::error::Error for SpaceError {}

impl From<VmValidationError> for SpaceError {
    fn from(value: VmValidationError) -> Self {
        Self::VmValidation(value)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpaceManager {
    active: SpaceId,
    local_mode: ControlMode,
    runtime: VmRuntimeStatus,
    vms: BTreeMap<String, VmInstance>,
    instabox_clouds: BTreeMap<String, InstaBoxConfig>,
    byo_clouds: BTreeMap<String, ByoConnectionConfig>,
}

impl Default for SpaceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SpaceManager {
    pub fn new() -> Self {
        Self {
            active: SpaceId::local(ControlMode::Live),
            local_mode: ControlMode::Live,
            runtime: VmRuntimeStatus::NotInstalled,
            vms: BTreeMap::new(),
            instabox_clouds: BTreeMap::new(),
            byo_clouds: BTreeMap::new(),
        }
    }

    pub fn active_space(&self) -> &SpaceId {
        &self.active
    }

    pub fn local_mode(&self) -> ControlMode {
        self.local_mode
    }

    pub fn set_local_mode(&mut self, mode: ControlMode) {
        self.local_mode = mode;
        if self.active.kind == SpaceKind::Local {
            self.active.mode = mode;
        }
    }

    pub fn runtime_status(&self) -> &VmRuntimeStatus {
        &self.runtime
    }

    pub fn set_runtime_status(&mut self, status: VmRuntimeStatus) {
        self.runtime = status;
    }

    pub fn switch_space(&mut self, id: SpaceId) -> Result<(), SpaceError> {
        match id.kind {
            SpaceKind::Local => {
                self.local_mode = id.mode;
                self.active = SpaceId::local(id.mode);
                Ok(())
            }
            SpaceKind::Vm => {
                if !self.vms.contains_key(&id.name) {
                    return Err(SpaceError::VmNotFound(id.name));
                }
                self.active = SpaceId::vm(id.name);
                Ok(())
            }
            SpaceKind::Cloud => {
                if !self.instabox_clouds.contains_key(&id.name) && !self.byo_clouds.contains_key(&id.name) {
                    return Err(SpaceError::SpaceNotFound(id.label()));
                }
                self.active = SpaceId::cloud(id.name);
                Ok(())
            }
        }
    }

    pub fn get_vm(&self, name: &str) -> Option<&VmInstance> {
        self.vms.get(name)
    }

    pub fn list_vms(&self) -> Vec<&VmInstance> {
        self.vms.values().collect()
    }

    pub fn create_vm(&mut self, spec: VmSpec, now_ms: u64) -> Result<VmInstance, SpaceError> {
        spec.validate()?;
        if self.vms.contains_key(&spec.name) {
            return Err(SpaceError::VmAlreadyExists(spec.name));
        }
        let instance = VmInstance {
            state: VmInstanceState::Created,
            snapshots: Vec::new(),
            vsock_cid: None,
            ssh_port: None,
            daemon_connected: false,
            created_ms: now_ms,
            updated_ms: now_ms,
            spec,
        };
        self.vms.insert(instance.spec.name.clone(), instance.clone());
        Ok(instance)
    }

    pub fn start_vm(&mut self, name: &str, now_ms: u64) -> Result<Vec<String>, SpaceError> {
        let vm = self
            .vms
            .get_mut(name)
            .ok_or_else(|| SpaceError::VmNotFound(name.into()))?;
        match &vm.state {
            VmInstanceState::Created | VmInstanceState::Stopped | VmInstanceState::Paused => {
                vm.state = VmInstanceState::Running;
                vm.updated_ms = now_ms;
                Ok(vm.planned_start_commands())
            }
            other => Err(SpaceError::InvalidState {
                name: name.into(),
                state: format!("{other:?}"),
                action: "start".into(),
            }),
        }
    }

    pub fn pause_vm(&mut self, name: &str, now_ms: u64) -> Result<(), SpaceError> {
        let vm = self
            .vms
            .get_mut(name)
            .ok_or_else(|| SpaceError::VmNotFound(name.into()))?;
        if vm.state != VmInstanceState::Running {
            return Err(SpaceError::InvalidState {
                name: name.into(),
                state: format!("{:?}", vm.state),
                action: "pause".into(),
            });
        }
        vm.state = VmInstanceState::Paused;
        vm.updated_ms = now_ms;
        Ok(())
    }

    pub fn stop_vm(&mut self, name: &str, now_ms: u64) -> Result<(), SpaceError> {
        let vm = self
            .vms
            .get_mut(name)
            .ok_or_else(|| SpaceError::VmNotFound(name.into()))?;
        if matches!(vm.state, VmInstanceState::Stopped) {
            return Ok(());
        }
        vm.state = VmInstanceState::Stopped;
        vm.daemon_connected = false;
        vm.updated_ms = now_ms;
        Ok(())
    }

    pub fn snapshot_vm(&mut self, name: &str, label: impl Into<String>, now_ms: u64) -> Result<VmSnapshot, SpaceError> {
        let vm = self
            .vms
            .get_mut(name)
            .ok_or_else(|| SpaceError::VmNotFound(name.into()))?;
        let snap_id = format!("snap-{}-{}", vm.snapshots.len() + 1, now_ms);
        let snapshot = VmSnapshot {
            id: snap_id,
            vm_name: name.into(),
            label: label.into(),
            created_ms: now_ms,
            size_bytes: 0,
        };
        vm.snapshots.push(snapshot.clone());
        vm.updated_ms = now_ms;
        Ok(snapshot)
    }

    pub fn clone_vm(&mut self, source_name: &str, new_name: &str, now_ms: u64) -> Result<VmInstance, SpaceError> {
        let source = self
            .vms
            .get(source_name)
            .ok_or_else(|| SpaceError::VmNotFound(source_name.into()))?
            .clone();
        let mut cloned_spec = source.spec;
        cloned_spec.name = new_name.into();
        self.create_vm(cloned_spec, now_ms)
    }

    pub fn delete_vm(&mut self, name: &str) -> Result<VmInstance, SpaceError> {
        let removed = self
            .vms
            .remove(name)
            .ok_or_else(|| SpaceError::VmNotFound(name.into()))?;
        if self.active.kind == SpaceKind::Vm && self.active.name == name {
            self.active = SpaceId::local(self.local_mode);
        }
        Ok(removed)
    }

    pub fn register_instabox(
        &mut self,
        name: impl Into<String>,
        cfg: InstaBoxConfig,
    ) -> Result<(), SpaceError> {
        let key = name.into();
        if self.instabox_clouds.contains_key(&key) || self.byo_clouds.contains_key(&key) {
            return Err(SpaceError::CloudAlreadyExists(key));
        }
        self.instabox_clouds.insert(key, cfg);
        Ok(())
    }

    pub fn register_byo(&mut self, cfg: ByoConnectionConfig) -> Result<(), SpaceError> {
        if self.instabox_clouds.contains_key(&cfg.name) || self.byo_clouds.contains_key(&cfg.name) {
            return Err(SpaceError::CloudAlreadyExists(cfg.name));
        }
        self.byo_clouds.insert(cfg.name.clone(), cfg);
        Ok(())
    }

    pub fn list_spaces(&self) -> Vec<SpaceEntry> {
        let local_id = SpaceId::local(self.local_mode);
        let mut entries = vec![SpaceEntry {
            status: if self.active.kind == SpaceKind::Local {
                SpaceStatus::Active
            } else {
                SpaceStatus::Ready
            },
            config: SpaceConfig {
                id: local_id,
                vm: None,
                instabox: None,
                byo: None,
                enabled: true,
                last_used_ms: 0,
            },
            daemon_connected: true,
        }];

        for vm in self.vms.values() {
            let id = SpaceId::vm(&vm.spec.name);
            let status = if self.active == id {
                SpaceStatus::Active
            } else {
                match &vm.state {
                    VmInstanceState::Running => SpaceStatus::Ready,
                    VmInstanceState::Paused => SpaceStatus::Paused,
                    VmInstanceState::Stopped | VmInstanceState::Created => SpaceStatus::Stopped,
                    VmInstanceState::Starting => SpaceStatus::Provisioning,
                    VmInstanceState::Error(e) => SpaceStatus::Error(e.clone()),
                }
            };
            entries.push(SpaceEntry {
                config: SpaceConfig {
                    id,
                    vm: Some(vm.spec.clone()),
                    instabox: None,
                    byo: None,
                    enabled: true,
                    last_used_ms: vm.updated_ms,
                },
                status,
                daemon_connected: vm.daemon_connected,
            });
        }

        for (name, cfg) in &self.instabox_clouds {
            let id = SpaceId::cloud(name);
            let status = if self.active == id {
                SpaceStatus::Active
            } else if cfg.auth.validate().is_ok() {
                SpaceStatus::Ready
            } else {
                SpaceStatus::NeedsSetup
            };
            entries.push(SpaceEntry {
                config: SpaceConfig {
                    id,
                    vm: None,
                    instabox: Some(cfg.clone()),
                    byo: None,
                    enabled: true,
                    last_used_ms: 0,
                },
                status,
                daemon_connected: false,
            });
        }

        for (name, cfg) in &self.byo_clouds {
            let id = SpaceId::cloud(name);
            entries.push(SpaceEntry {
                config: SpaceConfig {
                    id: id.clone(),
                    vm: None,
                    instabox: None,
                    byo: Some(cfg.clone()),
                    enabled: true,
                    last_used_ms: 0,
                },
                status: if self.active == id {
                    SpaceStatus::Active
                } else {
                    SpaceStatus::Ready
                },
                daemon_connected: false,
            });
        }

        entries
    }

    pub fn route(&self, prompt: &str) -> SpaceRoute {
        let lower = prompt.to_ascii_lowercase();
        // Prefer explicitly registered space names before falling back to heuristic routing.
        for vm_name in self.vms.keys() {
            if lower.contains(&vm_name.to_ascii_lowercase()) && lower.contains("vm") {
                return SpaceRoute::Direct(SpaceId::vm(vm_name));
            }
        }
        for cloud_name in self.instabox_clouds.keys().chain(self.byo_clouds.keys()) {
            if lower.contains(&cloud_name.to_ascii_lowercase()) {
                return SpaceRoute::Direct(SpaceId::cloud(cloud_name));
            }
        }
        route_space_hint(prompt)
    }
}
