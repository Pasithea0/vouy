use std::collections::HashMap;

use glide_core::{DesktopDomDiff, DesktopNode, DesktopSnapshot};

/// Computes incremental `+added`, `-removed`, `~changed` Desktop DOM diffs
/// so Turn 2+ sends ~50–150 tokens instead of re-sending the entire tree.
#[derive(Default)]
pub struct DomDiffer {
    last_seq: u64,
    last_nodes: HashMap<String, (u64, DesktopNode)>,
    last_app: String,
    last_title: String,
}

impl DomDiffer {
    pub fn reset(&mut self) {
        self.last_seq = 0;
        self.last_nodes.clear();
        self.last_app.clear();
        self.last_title.clear();
    }

    pub fn diff(&mut self, snap: &DesktopSnapshot) -> DesktopDomDiff {
        let same_window = self.last_seq > 0 && self.last_app == snap.app_name && self.last_title == snap.window_title;
        let mut next_map: HashMap<String, (u64, DesktopNode)> = HashMap::with_capacity(snap.nodes.len());
        let mut added = Vec::new();
        let mut changed = Vec::new();
        let mut removed = Vec::new();

        for node in &snap.nodes {
            let h = node_hash(node);
            if same_window {
                match self.last_nodes.get(&node.id) {
                    None => added.push(node.clone()),
                    Some((prev_h, _)) if *prev_h != h => changed.push(node.clone()),
                    _ => {}
                }
            }
            next_map.insert(node.id.clone(), (h, node.clone()));
        }

        if same_window {
            for id in self.last_nodes.keys() {
                if !next_map.contains_key(id) {
                    removed.push(id.clone());
                }
            }
        }

        let compact_prompt_text = if !same_window || snap.sensitive_masked {
            snap.format_prompt()
        } else {
            let mut out = format!(
                "SPACE: {} | APP: {} — \"{}\" [{}x{}]\nDIFF: +{} added, -{} removed, ~{} changed since step {}\n",
                snap.space.label(),
                snap.app_name,
                snap.window_title,
                snap.viewport.0,
                snap.viewport.1,
                added.len(),
                removed.len(),
                changed.len(),
                self.last_seq
            );
            for n in &added {
                out.push('+');
                out.push_str(&n.format_compact());
                out.push('\n');
            }
            for n in &changed {
                out.push('~');
                out.push_str(&n.format_compact());
                out.push('\n');
            }
            if !removed.is_empty() {
                out.push_str("-removed: ");
                out.push_str(&removed.join(", "));
                out.push('\n');
            }
            out
        };

        let base_seq = self.last_seq;
        self.last_seq = snap.seq;
        self.last_nodes = next_map;
        self.last_app = snap.app_name.clone();
        self.last_title = snap.window_title.clone();

        DesktopDomDiff {
            base_seq,
            new_seq: snap.seq,
            added,
            removed,
            changed,
            compact_prompt_text,
        }
    }
}

fn node_hash(n: &DesktopNode) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (n.role, &n.name, &n.value, n.bounds.x / 4, n.bounds.y / 4, n.bounds.w / 4, n.bounds.h / 4).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glide_core::{ControlMode, NodeAction, NodeRole, NodeSource, RectI32, SpaceId};

    fn mk_snap(seq: u64, title_val: &str, extra: bool) -> DesktopSnapshot {
        let mut nodes = vec![DesktopNode {
            id: "e1".into(),
            role: NodeRole::Input,
            name: "Title".into(),
            value: Some(title_val.into()),
            bounds: RectI32 { x: 10, y: 10, w: 120, h: 30 },
            actions: vec![NodeAction::SetValue],
            source: NodeSource::Ax,
            parent_id: None,
        }];
        if extra {
            nodes.push(DesktopNode {
                id: "e2".into(),
                role: NodeRole::Button,
                name: "Save".into(),
                value: None,
                bounds: RectI32 { x: 200, y: 10, w: 80, h: 30 },
                actions: vec![NodeAction::Press],
                source: NodeSource::Ax,
                parent_id: None,
            });
        }
        DesktopSnapshot {
            seq,
            ts_ms: seq * 100,
            space: SpaceId::default(),
            mode: ControlMode::Ghost,
            app_name: "Notion".into(),
            window_title: "Doc".into(),
            viewport: (1440, 900),
            nodes,
            sensitive_masked: false,
        }
    }

    #[test]
    fn emits_incremental_diff_on_subsequent_turns() {
        let mut d = DomDiffer::default();
        let d1 = d.diff(&mk_snap(1, "Draft", false));
        assert!(d1.compact_prompt_text.contains("[e1]"));
        let d2 = d.diff(&mk_snap(2, "Final", true));
        assert_eq!(d2.added.len(), 1);
        assert_eq!(d2.changed.len(), 1);
        assert!(d2.compact_prompt_text.contains("DIFF: +1 added, -0 removed, ~1 changed"));
    }
}
