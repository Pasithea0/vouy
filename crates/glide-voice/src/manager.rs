use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::catalog::{ModelRole, VoiceError, VoiceModelSpec, default_catalog};

/// Handle returned by a `ModelLoader` (e.g., ONNX Runtime session or whisper.cpp context).
pub trait LoadedModelHandle: Send {
    fn model_id(&self) -> &str;
    fn role(&self) -> ModelRole;
    fn estimated_ram_bytes(&self) -> u64;
    fn unload(&mut self) {}
}

/// Loader hook decoupling `LazyModelManager` from heavy native backends.
pub trait ModelLoader: Send {
    fn load(&mut self, spec: &VoiceModelSpec) -> Result<Box<dyn LoadedModelHandle>, VoiceError>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LazyManagerConfig {
    /// Unload inactive non-pinned models after this idle duration (ms).
    pub idle_timeout_ms: u64,
    /// Soft steady-state RAM target (~20–35 MB default envelope).
    pub ram_budget_bytes: u64,
    /// Roles that stay resident and are skipped during idle eviction (e.g., lightweight VAD).
    #[serde(default)]
    pub pin_roles: Vec<ModelRole>,
}

impl Default for LazyManagerConfig {
    fn default() -> Self {
        Self {
            idle_timeout_ms: 60_000,
            ram_budget_bytes: 35 * 1024 * 1024,
            pin_roles: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagerStats {
    pub loaded_count: usize,
    pub total_ram_bytes: u64,
    pub ram_budget_bytes: u64,
    pub idle_timeout_ms: u64,
    pub within_budget: bool,
}

struct LoadedEntry {
    handle: Box<dyn LoadedModelHandle>,
    role: ModelRole,
    last_used_ms: u64,
    ram_bytes: u64,
}

/// Loads voice models on demand, tracks `last_used_ms`, and unloads idle models
/// after a configurable timeout to keep steady-state memory around 20–35 MB.
pub struct LazyModelManager<L: ModelLoader> {
    config: LazyManagerConfig,
    catalog: HashMap<String, VoiceModelSpec>,
    loader: L,
    loaded: HashMap<String, LoadedEntry>,
}

impl<L: ModelLoader> LazyModelManager<L> {
    pub fn new(config: LazyManagerConfig, loader: L) -> Self {
        Self::with_catalog(config, default_catalog(), loader)
    }

    pub fn with_catalog(
        config: LazyManagerConfig,
        catalog: Vec<VoiceModelSpec>,
        loader: L,
    ) -> Self {
        let map = catalog.into_iter().map(|s| (s.id.clone(), s)).collect();
        Self {
            config,
            catalog: map,
            loader,
            loaded: HashMap::new(),
        }
    }

    pub fn config(&self) -> &LazyManagerConfig {
        &self.config
    }

    pub fn register_spec(&mut self, spec: VoiceModelSpec) {
        self.catalog.insert(spec.id.clone(), spec);
    }

    /// Ensures `model_id` is loaded and updates `last_used_ms`.
    /// Returns `Ok(true)` if the model was freshly loaded, or `Ok(false)` if already resident.
    pub fn ensure_loaded(&mut self, model_id: &str, now_ms: u64) -> Result<bool, VoiceError> {
        if let Some(entry) = self.loaded.get_mut(model_id) {
            entry.last_used_ms = now_ms;
            return Ok(false);
        }
        let spec = self
            .catalog
            .get(model_id)
            .cloned()
            .ok_or_else(|| VoiceError::ModelNotFound(model_id.to_string()))?;
        let handle = self.loader.load(&spec)?;
        let ram_bytes = handle.estimated_ram_bytes();
        self.loaded.insert(
            model_id.to_string(),
            LoadedEntry {
                handle,
                role: spec.role,
                last_used_ms: now_ms,
                ram_bytes,
            },
        );
        Ok(true)
    }

    pub fn touch(&mut self, model_id: &str, now_ms: u64) -> bool {
        if let Some(entry) = self.loaded.get_mut(model_id) {
            entry.last_used_ms = now_ms;
            true
        } else {
            false
        }
    }

    pub fn get_mut(&mut self, model_id: &str, now_ms: u64) -> Option<&mut dyn LoadedModelHandle> {
        let entry = self.loaded.get_mut(model_id)?;
        entry.last_used_ms = now_ms;
        Some(entry.handle.as_mut())
    }

    pub fn is_loaded(&self, model_id: &str) -> bool {
        self.loaded.contains_key(model_id)
    }

    pub fn last_used_ms(&self, model_id: &str) -> Option<u64> {
        self.loaded.get(model_id).map(|e| e.last_used_ms)
    }

    pub fn loaded_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.loaded.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub fn total_ram_bytes(&self) -> u64 {
        self.loaded.values().map(|e| e.ram_bytes).sum()
    }

    pub fn stats(&self) -> ManagerStats {
        let total_ram_bytes = self.total_ram_bytes();
        ManagerStats {
            loaded_count: self.loaded.len(),
            total_ram_bytes,
            ram_budget_bytes: self.config.ram_budget_bytes,
            idle_timeout_ms: self.config.idle_timeout_ms,
            within_budget: total_ram_bytes <= self.config.ram_budget_bytes,
        }
    }

    pub fn unload(&mut self, model_id: &str) -> bool {
        if let Some(mut entry) = self.loaded.remove(model_id) {
            entry.handle.unload();
            true
        } else {
            false
        }
    }

    /// Evicts every non-pinned model idle for at least `idle_timeout_ms`.
    pub fn evict_idle(&mut self, now_ms: u64) -> Vec<String> {
        let timeout = self.config.idle_timeout_ms;
        let to_evict: Vec<String> = self
            .loaded
            .iter()
            .filter(|(_, entry)| {
                !self.config.pin_roles.contains(&entry.role)
                    && now_ms.saturating_sub(entry.last_used_ms) >= timeout
            })
            .map(|(id, _)| id.clone())
            .collect();

        let mut evicted = Vec::with_capacity(to_evict.len());
        for id in to_evict {
            if self.unload(&id) {
                evicted.push(id);
            }
        }
        evicted.sort();
        evicted
    }

    /// Evicts least-recently-used non-pinned models until total RAM fits within `ram_budget_bytes`.
    pub fn evict_to_budget(&mut self) -> Vec<String> {
        let mut evicted = Vec::new();
        while self.total_ram_bytes() > self.config.ram_budget_bytes {
            let candidate = self
                .loaded
                .iter()
                .filter(|(_, entry)| !self.config.pin_roles.contains(&entry.role))
                .min_by_key(|(id, entry)| (entry.last_used_ms, id.as_str()))
                .map(|(id, _)| id.clone());
            let Some(id) = candidate else {
                break;
            };
            if self.unload(&id) {
                evicted.push(id);
            }
        }
        evicted
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    struct DummyHandle {
        id: String,
        role: ModelRole,
        ram_bytes: u64,
        unloaded: Arc<Mutex<Vec<String>>>,
    }

    impl LoadedModelHandle for DummyHandle {
        fn model_id(&self) -> &str {
            &self.id
        }

        fn role(&self) -> ModelRole {
            self.role
        }

        fn estimated_ram_bytes(&self) -> u64 {
            self.ram_bytes
        }

        fn unload(&mut self) {
            self.unloaded.lock().unwrap().push(self.id.clone());
        }
    }

    struct DummyLoader {
        loads: u64,
        unloaded: Arc<Mutex<Vec<String>>>,
    }

    impl ModelLoader for DummyLoader {
        fn load(&mut self, spec: &VoiceModelSpec) -> Result<Box<dyn LoadedModelHandle>, VoiceError> {
            self.loads += 1;
            Ok(Box::new(DummyHandle {
                id: spec.id.clone(),
                role: spec.role,
                ram_bytes: spec.size_bytes,
                unloaded: Arc::clone(&self.unloaded),
            }))
        }
    }

    #[test]
    fn lazy_loads_on_demand_and_unloads_after_idle_timeout() {
        let unloaded = Arc::new(Mutex::new(Vec::new()));
        let cfg = LazyManagerConfig {
            idle_timeout_ms: 10_000,
            ram_budget_bytes: 35 * 1024 * 1024,
            pin_roles: vec![ModelRole::Vad],
        };
        let mut mgr = LazyModelManager::new(
            cfg,
            DummyLoader {
                loads: 0,
                unloaded: Arc::clone(&unloaded),
            },
        );

        assert!(mgr.ensure_loaded("silero-vad-v5", 0).unwrap());
        assert!(mgr.ensure_loaded("moonshine-v2-tiny", 1_000).unwrap());
        // Already resident -> no duplicate load, refreshes timestamp.
        assert!(!mgr.ensure_loaded("moonshine-v2-tiny", 5_000).unwrap());
        assert_eq!(mgr.last_used_ms("moonshine-v2-tiny"), Some(5_000));
        assert!(mgr.stats().within_budget);

        // At 14_999 ms, moonshine idle is 9_999 ms (< timeout).
        assert!(mgr.evict_idle(14_999).is_empty());

        // At 15_000 ms, moonshine is evicted while pinned VAD stays loaded.
        let evicted = mgr.evict_idle(15_000);
        assert_eq!(evicted, vec!["moonshine-v2-tiny".to_string()]);
        assert!(!mgr.is_loaded("moonshine-v2-tiny"));
        assert!(mgr.is_loaded("silero-vad-v5"));
        assert_eq!(*unloaded.lock().unwrap(), vec!["moonshine-v2-tiny".to_string()]);
    }

    #[test]
    fn evict_to_budget_drops_oldest_unpinned_model_first() {
        let unloaded = Arc::new(Mutex::new(Vec::new()));
        let cfg = LazyManagerConfig {
            idle_timeout_ms: 60_000,
            ram_budget_bytes: 35 * 1024 * 1024,
            pin_roles: vec![],
        };
        let mut mgr = LazyModelManager::new(
            cfg,
            DummyLoader {
                loads: 0,
                unloaded,
            },
        );

        mgr.ensure_loaded("moonshine-v2-tiny", 100).unwrap(); // 27 MB
        mgr.ensure_loaded("mach-boom", 200).unwrap(); // 18.2 MB
        assert!(!mgr.stats().within_budget);

        let evicted = mgr.evict_to_budget();
        assert_eq!(evicted, vec!["moonshine-v2-tiny".to_string()]);
        assert!(mgr.stats().within_budget);
        assert!(mgr.is_loaded("mach-boom"));
    }
}
