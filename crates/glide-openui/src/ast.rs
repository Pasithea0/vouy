use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputType {
    #[default]
    Text,
    Email,
    Password,
    Number,
    Search,
    Url,
    TextArea,
}

impl InputType {
    pub fn from_attr(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "email" => Self::Email,
            "password" => Self::Password,
            "number" | "int" | "float" => Self::Number,
            "search" => Self::Search,
            "url" => Self::Url,
            "textarea" | "text_area" | "multiline" => Self::TextArea,
            _ => Self::Text,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChartDatum {
    pub label: String,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineSeries {
    pub name: String,
    pub values: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionVariant {
    #[default]
    Default,
    Primary,
    Danger,
    Ghost,
}

impl ActionVariant {
    pub fn from_attr(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "primary" | "accent" => Self::Primary,
            "danger" | "destructive" | "error" => Self::Danger,
            "ghost" | "subtle" | "secondary" => Self::Ghost,
            _ => Self::Default,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionItem {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub variant: ActionVariant,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
}

/// Framework-agnostic typed OpenUI Lang AST.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OpenUiNode {
    Card {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        #[serde(default)]
        children: Vec<OpenUiNode>,
    },
    Grid {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        columns: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<u16>,
        #[serde(default)]
        children: Vec<OpenUiNode>,
    },
    Form {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        submit_label: Option<String>,
        #[serde(default)]
        children: Vec<OpenUiNode>,
    },
    Input {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default)]
        input_type: InputType,
        #[serde(default)]
        required: bool,
    },
    Toggle {
        id: String,
        label: String,
        checked: bool,
    },
    Slider {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        min: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        value: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    Select {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default)]
        options: Vec<SelectOption>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<String>,
    },
    DatePicker {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    Table {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        headers: Vec<String>,
        #[serde(default)]
        rows: Vec<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<String>,
    },
    BarChart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default)]
        series: Vec<ChartDatum>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    LineChart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default)]
        labels: Vec<String>,
        #[serde(default)]
        series: Vec<LineSeries>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    Sparkline {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default)]
        values: Vec<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    ProgressRing {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        value: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    ActionBar {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        actions: Vec<ActionItem>,
    },
    ConfirmGate {
        id: String,
        title: String,
        message: String,
        confirm_label: String,
        cancel_label: String,
        #[serde(default)]
        destructive: bool,
        #[serde(default)]
        details: Vec<String>,
    },
    Text {
        content: String,
        #[serde(default)]
        muted: bool,
    },
    Heading {
        level: u8,
        text: String,
    },
}

/// Interactive events emitted by any OpenUI renderer back into the agent runtime.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum OpenUiEvent {
    SubmitForm {
        form_id: String,
        values: BTreeMap<String, serde_json::Value>,
    },
    Action {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<serde_json::Value>,
    },
    Confirm {
        id: String,
        approved: bool,
    },
    Toggle {
        id: String,
        value: bool,
    },
    Slider {
        id: String,
        value: f64,
    },
    Select {
        id: String,
        value: String,
    },
}

/// Controls whether assistant responses should be routed through the OpenUI renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenUiMode {
    #[default]
    Auto,
    On,
    Off,
}

const AUTO_TAGS: &[&str] = &[
    "openui",
    "card",
    "grid",
    "form",
    "input",
    "toggle",
    "slider",
    "select",
    "datepicker",
    "date_picker",
    "date-picker",
    "barchart",
    "bar_chart",
    "bar-chart",
    "linechart",
    "line_chart",
    "line-chart",
    "sparkline",
    "progressring",
    "progress_ring",
    "progress-ring",
    "actionbar",
    "action_bar",
    "action-bar",
    "confirmgate",
    "confirm_gate",
    "confirm-gate",
    "heading",
];

/// Heuristic deciding whether `content` should render as OpenUI under `mode`.
pub fn should_render_openui(mode: OpenUiMode, content: &str) -> bool {
    match mode {
        OpenUiMode::On => true,
        OpenUiMode::Off => false,
        OpenUiMode::Auto => detect_openui_content(content),
    }
}

fn detect_openui_content(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("```openui") || lower.contains("```open-ui") {
        return true;
    }

    // Scan `<tag` occurrences with proper boundary checks to avoid matching prose.
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &lower[i + 1..];
            for tag in AUTO_TAGS {
                if let Some(after) = rest.strip_prefix(tag) {
                    if is_tag_boundary(after) {
                        return true;
                    }
                }
            }
            // Match `<Table` (capitalized component tag) or `<table>` with OpenUI table cues.
            if let Some(orig_after) = trimmed.get(i + 1..).and_then(|s| s.strip_prefix("Table")) {
                if is_tag_boundary(orig_after) {
                    return true;
                }
            } else if let Some(after) = rest.strip_prefix("table")
                && is_tag_boundary(after)
                && (after.contains("caption=")
                    || after.contains("headers=")
                    || after.contains("rows=")
                    || lower.contains("<header")
                    || lower.contains("<row"))
            {
                return true;
            }
        }
        i += 1;
    }

    false
}

fn is_tag_boundary(after: &str) -> bool {
    match after.chars().next() {
        None => true,
        Some(ch) => ch.is_ascii_whitespace() || matches!(ch, '>' | '/'),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openui_mode_auto_detects_components_and_ignores_plain_prose() {
        assert!(!should_render_openui(OpenUiMode::Off, "<Card title=\"Hi\"/>"));
        assert!(should_render_openui(OpenUiMode::On, "plain text response"));

        assert!(!should_render_openui(
            OpenUiMode::Auto,
            "I can fill out a form and show you a summary table."
        ));
        assert!(!should_render_openui(
            OpenUiMode::Auto,
            "Use latency < 15ms and keep card layouts crisp."
        ));
        assert!(!should_render_openui(
            OpenUiMode::Auto,
            "<table><tr><td>plain html</td></tr></table>"
        ));

        assert!(should_render_openui(OpenUiMode::Auto, "```openui\n<Card title=\"Metrics\">"));
        assert!(should_render_openui(OpenUiMode::Auto, "<openui><Text>Hi</Text></openui>"));
        assert!(should_render_openui(OpenUiMode::Auto, "Here you go:\n<Card title=\"Status\">"));
        assert!(should_render_openui(OpenUiMode::Auto, "<ConfirmGate id=\"del\" title=\"Delete?\"/>"));
        assert!(should_render_openui(OpenUiMode::Auto, "<Table caption=\"Services\">"));
        // Incomplete mid-stream tag still detected once keyword arrives.
        assert!(should_render_openui(OpenUiMode::Auto, "<BarChart"));
    }

    #[test]
    fn openui_event_serde_round_trip() {
        let mut values = BTreeMap::new();
        values.insert("host".into(), serde_json::json!("127.0.0.1"));
        values.insert("tls".into(), serde_json::json!(true));
        let ev = OpenUiEvent::SubmitForm {
            form_id: "settings".into(),
            values,
        };
        let json = serde_json::to_string(&ev).unwrap();
        let back: OpenUiEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ev);
    }
}
