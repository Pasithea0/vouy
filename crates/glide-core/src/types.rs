use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    #[default]
    Live,
    Ghost,
}

impl ControlMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Ghost => "Ghost",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpaceKind {
    #[default]
    Local,
    Vm,
    Cloud,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpaceId {
    pub kind: SpaceKind,
    /// e.g. "local", "omarchy", "windows-11", "instabox", "hetzner-01"
    pub name: String,
    pub mode: ControlMode,
}

impl Default for SpaceId {
    fn default() -> Self {
        Self {
            kind: SpaceKind::Local,
            name: "Local".into(),
            mode: ControlMode::Live,
        }
    }
}

impl SpaceId {
    pub fn local(mode: ControlMode) -> Self {
        Self { kind: SpaceKind::Local, name: "Local".into(), mode }
    }

    pub fn vm(name: impl Into<String>) -> Self {
        Self { kind: SpaceKind::Vm, name: name.into(), mode: ControlMode::Ghost }
    }

    pub fn cloud(name: impl Into<String>) -> Self {
        Self { kind: SpaceKind::Cloud, name: name.into(), mode: ControlMode::Ghost }
    }

    /// Vouy Theme accent hue for the subtle 6px Space indicator dot.
    pub fn dot_hex(&self) -> u32 {
        match self.kind {
            SpaceKind::Local => 0x34d399, // Moss / Emerald
            SpaceKind::Vm => 0xfb923c,    // Ember / Amber
            SpaceKind::Cloud => 0x58a6ff, // Midnight / Sky
        }
    }

    pub fn label(&self) -> String {
        match self.kind {
            SpaceKind::Local => format!("Local · {}", self.mode.as_str()),
            SpaceKind::Vm => format!("VM · {}", self.name),
            SpaceKind::Cloud => format!("Cloud · {}", self.name),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct RectI32 {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI32 {
    pub fn center(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRole {
    Window,
    Button,
    Input,
    TextArea,
    Link,
    Cell,
    Table,
    Row,
    MenuItem,
    Menu,
    Toggle,
    Checkbox,
    Radio,
    Tab,
    Text,
    List,
    ListItem,
    ComboBox,
    Slider,
    Image,
    Group,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeAction {
    Press,
    SetValue,
    Focus,
    Toggle,
    Select,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeSource {
    Ax,
    Uia,
    AtSpi,
    Cdp,
    Ocr,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopNode {
    pub id: String,
    pub role: NodeRole,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub bounds: RectI32,
    #[serde(default)]
    pub actions: Vec<NodeAction>,
    pub source: NodeSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

impl DesktopNode {
    pub fn format_compact(&self) -> String {
        let (cx, cy) = self.bounds.center();
        let val = self
            .value
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| format!(" val=\"{}\"", truncate(v, 64)))
            .unwrap_or_default();
        let acts = if self.actions.is_empty() {
            String::new()
        } else {
            let list: Vec<&str> = self
                .actions
                .iter()
                .map(|a| match a {
                    NodeAction::Press => "press",
                    NodeAction::SetValue => "set_value",
                    NodeAction::Focus => "focus",
                    NodeAction::Toggle => "toggle",
                    NodeAction::Select => "select",
                    NodeAction::Scroll => "scroll",
                })
                .collect();
            format!(" actions=[{}]", list.join(", "))
        };
        format!("[{}] {:?} \"{}\"{} ({},{}){}", self.id, self.role, truncate(&self.name, 80), val, cx, cy, acts)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopSnapshot {
    pub seq: u64,
    pub ts_ms: u64,
    pub space: SpaceId,
    pub mode: ControlMode,
    pub app_name: String,
    pub window_title: String,
    pub viewport: (u32, u32),
    pub nodes: Vec<DesktopNode>,
    #[serde(default)]
    pub sensitive_masked: bool,
}

impl DesktopSnapshot {
    pub fn format_prompt(&self) -> String {
        let mut out = format!(
            "SPACE: {} | APP: {} — \"{}\" [{}x{}]\n",
            self.space.label(),
            self.app_name,
            self.window_title,
            self.viewport.0,
            self.viewport.1
        );
        if self.sensitive_masked {
            out.push_str("[SENSITIVE WINDOW MASKED]\n");
            return out;
        }
        for node in &self.nodes {
            out.push_str(&node.format_compact());
            out.push('\n');
        }
        out
    }

    pub fn semantic_node_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| matches!(n.source, NodeSource::Ax | NodeSource::Uia | NodeSource::AtSpi | NodeSource::Cdp))
            .count()
    }

    pub fn needs_vision_fallback(&self) -> bool {
        !self.sensitive_masked && self.nodes.len() < 5
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopDomDiff {
    pub base_seq: u64,
    pub new_seq: u64,
    pub added: Vec<DesktopNode>,
    pub removed: Vec<String>,
    pub changed: Vec<DesktopNode>,
    pub compact_prompt_text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseBtn {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnnotKind {
    #[default]
    Box,
    Circle,
    Pointer,
    Arrow,
    Spotlight,
    Callout,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CdpOp {
    Navigate { url: String },
    NewTab { url: Option<String>, background: bool },
    CloseTab { tab_id: Option<String> },
    ClickSelector { selector: String },
    FillSelector { selector: String, value: String },
    Eval { expression: String },
    Snapshot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GlideAction {
    Press { id: String },
    SetValue { id: String, value: String },
    Focus { id: String },
    Toggle { id: String },
    Select { id: String },
    Click {
        x: f32,
        y: f32,
        #[serde(default)]
        button: MouseBtn,
        #[serde(default = "default_clicks")]
        clicks: u8,
    },
    DoubleClick { x: f32, y: f32 },
    RightClick { x: f32, y: f32 },
    Move { x: f32, y: f32 },
    Drag { x: f32, y: f32, to_x: f32, to_y: f32 },
    Type { text: String },
    Key { combo: String },
    Scroll {
        #[serde(default)]
        dy: i32,
        #[serde(default)]
        dx: i32,
    },
    OpenApp { app: String },
    OpenUrl {
        url: String,
        #[serde(default)]
        background: bool,
    },
    BrowserCdp {
        #[serde(default)]
        tab_id: Option<String>,
        #[serde(flatten)]
        cdp: CdpOp,
    },
    Annotate {
        #[serde(default)]
        kind: AnnotKind,
        x: f32,
        y: f32,
        #[serde(default)]
        w: f32,
        #[serde(default)]
        h: f32,
        #[serde(default)]
        text: String,
        #[serde(default = "default_ttl_ms")]
        ttl_ms: u32,
    },
    ToolCall {
        toolkit: String,
        tool: String,
        #[serde(default)]
        args: serde_json::Value,
    },
    WaitReady {
        #[serde(default = "default_true")]
        expect_diff: bool,
        #[serde(default = "default_wait_ms")]
        timeout_ms: u32,
    },
}

fn default_clicks() -> u8 { 1 }
fn default_ttl_ms() -> u32 { 3200 }
fn default_true() -> bool { true }
fn default_wait_ms() -> u32 { 150 }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DesktopPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openui: Option<String>,
    #[serde(default)]
    pub actions: Vec<GlideAction>,
    #[serde(default)]
    pub requires_confirm: bool,
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
