use glide_core::{ControlMode, SpaceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmSpecHint {
    pub template_id: String,
    pub cpu_cores: Option<u16>,
    pub ram_gib: Option<u16>,
    pub storage_gib: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpaceRoute {
    Direct(SpaceId),
    AskUser {
        reason: String,
        candidates: Vec<SpaceId>,
    },
}

fn default_candidates() -> Vec<SpaceId> {
    vec![
        SpaceId::local(ControlMode::Live),
        SpaceId::vm("omarchy"),
        SpaceId::cloud("instabox"),
    ]
}

fn detect_mode(lower: &str) -> ControlMode {
    if lower.contains("ghost mode")
        || lower.contains("/ghost")
        || lower.contains("in the background")
        || lower.contains("without touching my mouse")
        || lower.contains("without moving my mouse")
        || lower.contains("silently")
    {
        ControlMode::Ghost
    } else {
        ControlMode::Live
    }
}

/// Extract an optional numeric value immediately preceding one of the given unit tokens.
fn extract_number_before_unit(lower: &str, units: &[&str]) -> Option<u32> {
    let tokens: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '(' || c == ')')
        .filter(|t| !t.is_empty())
        .collect();

    for (idx, tok) in tokens.iter().enumerate() {
        // Handle fused forms like "8gb", "8gib", "4cores"
        for unit in units {
            if let Some(prefix) = tok.strip_suffix(unit)
                && !prefix.is_empty()
                && let Ok(val) = prefix.parse::<u32>()
            {
                return Some(val);
            }
        }
        // Handle separated forms like "4 cores", "8 gb ram", "40 gb disk"
        if units.contains(tok) && idx > 0 && let Ok(val) = tokens[idx - 1].parse::<u32>() {
            return Some(val);
        }
    }
    None
}

/// Parse VM preset and optional CPU/RAM/storage hints from natural language.
pub fn parse_vm_hint(prompt: &str) -> Option<VmSpecHint> {
    let lower = prompt.to_ascii_lowercase();
    let template_id = if lower.contains("omarchy") {
        Some("omarchy")
    } else if lower.contains("ubuntu") || lower.contains("debian") {
        Some("ubuntu-24.04")
    } else if lower.contains("windows 11") || lower.contains("win11") || lower.contains("windows vm") {
        Some("windows-11")
    } else if lower.contains("macos vm") || lower.contains("mac vm") || lower.contains("macos-arm64") {
        Some("macos-arm64")
    } else if lower.contains("local vm")
        || lower.contains("in a vm")
        || lower.contains("in an vm")
        || lower.contains("isolated vm")
        || lower.contains("sandbox vm")
        || lower.contains("#vm")
        || lower.starts_with("/vm")
    {
        Some("omarchy")
    } else {
        None
    }?;

    let cpu_cores = extract_number_before_unit(&lower, &["cores", "core", "vcpu", "vcpus", "cpu", "cpus"])
        .and_then(|v| u16::try_from(v).ok());
    let ram_gib = extract_ram_gib(&lower);
    let storage_gib = extract_storage_gib(&lower);

    Some(VmSpecHint {
        template_id: template_id.into(),
        cpu_cores,
        ram_gib,
        storage_gib,
    })
}

fn extract_ram_gib(lower: &str) -> Option<u16> {
    let tokens: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|t| !t.is_empty())
        .collect();
    for (idx, tok) in tokens.iter().enumerate() {
        let next = tokens.get(idx + 1).copied().unwrap_or("");
        if matches!(*tok, "gb" | "gib") && next.starts_with("ram") && idx > 0 {
            if let Ok(val) = tokens[idx - 1].parse::<u16>() {
                return Some(val);
            }
        }
        for unit in ["gbram", "gibram"] {
            if let Some(p) = tok.strip_suffix(unit)
                && let Ok(val) = p.parse::<u16>()
            {
                return Some(val);
            }
        }
        if (*tok == "memory" || *tok == "ram") && idx >= 2 {
            let unit = tokens[idx - 1];
            if matches!(unit, "gb" | "gib") && let Ok(val) = tokens[idx - 2].parse::<u16>() {
                return Some(val);
            }
        }
    }
    // Fused "8gb ram"
    for (idx, tok) in tokens.iter().enumerate() {
        let next = tokens.get(idx + 1).copied().unwrap_or("");
        if next.starts_with("ram") {
            for unit in ["gb", "gib"] {
                if let Some(p) = tok.strip_suffix(unit)
                    && let Ok(val) = p.parse::<u16>()
                {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn extract_storage_gib(lower: &str) -> Option<u32> {
    let tokens: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .filter(|t| !t.is_empty())
        .collect();
    for (idx, tok) in tokens.iter().enumerate() {
        let next = tokens.get(idx + 1).copied().unwrap_or("");
        if matches!(*tok, "gb" | "gib") && matches!(next, "disk" | "storage" | "ssd") && idx > 0 {
            if let Ok(val) = tokens[idx - 1].parse::<u32>() {
                return Some(val);
            }
        }
        if matches!(next, "disk" | "storage" | "ssd") {
            for unit in ["gb", "gib"] {
                if let Some(p) = tok.strip_suffix(unit)
                    && let Ok(val) = p.parse::<u32>()
                {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn detect_cloud_name(lower: &str) -> Option<&'static str> {
    if lower.contains("instabox") || lower.contains("insta box") {
        Some("instabox")
    } else if lower.contains("hetzner") {
        Some("hetzner")
    } else if lower.contains("fly.io") || lower.contains("fly io") {
        Some("fly-io")
    } else if lower.contains("oracle") {
        Some("oracle-free")
    } else if lower.contains("codespace") {
        Some("codespaces")
    } else if lower.contains("e2b") {
        Some("e2b")
    } else if lower.contains("in the cloud box")
        || lower.contains("cloud box")
        || lower.contains("in the cloud")
        || lower.contains("cloud vm")
        || lower.contains("remote box")
        || lower.contains("#cloud")
        || lower.starts_with("/cloud")
    {
        Some("instabox")
    } else {
        None
    }
}

fn detect_local_hint(lower: &str) -> bool {
    lower.contains("on my pc")
        || lower.contains("on this pc")
        || lower.contains("on my computer")
        || lower.contains("on my machine")
        || lower.contains("on my laptop")
        || lower.contains("on my mac")
        || lower.contains("on this mac")
        || lower.contains("local machine")
        || lower.contains("host desktop")
        || lower.contains("locally")
        || lower.contains("#local")
}

/// Route a natural language prompt to a specific Space or ask the user to disambiguate.
pub fn route_space_hint(prompt: &str) -> SpaceRoute {
    let lower = prompt.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return SpaceRoute::AskUser {
            reason: "Prompt is empty; choose an execution space.".into(),
            candidates: default_candidates(),
        };
    }

    let wants_local = detect_local_hint(&lower);
    let vm_hint = parse_vm_hint(&lower);
    let cloud_name = detect_cloud_name(&lower);

    let match_count = (wants_local as u8) + (vm_hint.is_some() as u8) + (cloud_name.is_some() as u8);
    if match_count > 1 {
        let mut candidates = Vec::new();
        if wants_local {
            candidates.push(SpaceId::local(detect_mode(&lower)));
        }
        if let Some(vm) = vm_hint {
            candidates.push(SpaceId::vm(vm.template_id));
        }
        if let Some(cloud) = cloud_name {
            candidates.push(SpaceId::cloud(cloud));
        }
        return SpaceRoute::AskUser {
            reason: "Multiple execution spaces were mentioned; pick which space to target.".into(),
            candidates,
        };
    }

    if wants_local {
        return SpaceRoute::Direct(SpaceId::local(detect_mode(&lower)));
    }
    if let Some(vm) = vm_hint {
        return SpaceRoute::Direct(SpaceId::vm(vm.template_id));
    }
    if let Some(cloud) = cloud_name {
        return SpaceRoute::Direct(SpaceId::cloud(cloud));
    }

    SpaceRoute::AskUser {
        reason: "No explicit execution space mentioned; confirm Local, Local VM, or Cloud.".into(),
        candidates: default_candidates(),
    }
}
