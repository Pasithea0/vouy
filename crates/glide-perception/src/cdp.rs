use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdpTarget {
    pub id: String,
    pub title: String,
    pub url: String,
    pub ws_url: String,
}

/// Parse Chrome/Edge/Brave/Arc `/json/list` output into `CdpTarget` entries.
pub fn parse_cdp_targets(json_body: &str) -> Vec<CdpTarget> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json_body) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|v| {
            let kind = v["type"].as_str().unwrap_or("");
            if kind != "page" {
                return None;
            }
            let ws_url = v["webSocketDebuggerUrl"].as_str()?.to_string();
            Some(CdpTarget {
                id: v["id"].as_str().unwrap_or("").to_string(),
                title: v["title"].as_str().unwrap_or("").to_string(),
                url: v["url"].as_str().unwrap_or("").to_string(),
                ws_url,
            })
        })
        .collect()
}

pub fn build_ax_tree_request(id: u64) -> Value {
    json!({ "id": id, "method": "Accessibility.getFullAXTree", "params": {} })
}

pub fn build_dom_snapshot_request(id: u64) -> Value {
    json!({
        "id": id,
        "method": "DOMSnapshot.captureSnapshot",
        "params": { "computedStyles": [], "includeDOMRects": true }
    })
}
