//! Framework-agnostic streaming OpenUI Lang parser, typed AST, mid-stream
//! auto-repair state machine, and interactive event contract for Vouy Glide.
//!
//! Zero GPUI dependencies: safe to reuse across `gpui`, web, `vouy-daemon`, and MCP.

pub mod ast;
pub mod parser;
pub mod repair;

pub use ast::{
    ActionItem, ActionVariant, ChartDatum, InputType, LineSeries, OpenUiEvent, OpenUiMode,
    OpenUiNode, SelectOption, should_render_openui,
};
pub use parser::{ParseSnapshot, StreamingOpenUiParser, parse_openui, parse_plan_openui};
pub use repair::{RepairReport, repair_openui_stream};
