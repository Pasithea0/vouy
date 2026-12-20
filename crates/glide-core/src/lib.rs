//! Core framework-agnostic contracts, parsers, validator, streaming action
//! dispatcher, `PhraseWindow`, and `TimeTravelLog` for Vouy Glide.
//!
//! Zero GPUI dependencies: safe to reuse across `gpui 0.3.0`, `gpui-fast`,
//! `zgx`, `vouy-daemon`, and `vouy mcp`.

pub mod command;
pub mod phrase;
pub mod streaming;
pub mod timetravel;
pub mod types;
pub mod validator;

pub use command::{CommandAst, ContextTag, SlashCmd, parse_command};
pub use phrase::{PhraseWindow, QuickCommand, QuickIntent, match_phrase};
pub use streaming::StreamingActionParser;
pub use timetravel::{ActionLogEntry, TimeTravelLog, UndoOp};
pub use types::{
    AnnotKind, CdpOp, ControlMode, DesktopDomDiff, DesktopNode, DesktopPlan, DesktopSnapshot,
    GlideAction, MouseBtn, NodeAction, NodeRole, NodeSource, RectI32, SpaceId, SpaceKind,
};
pub use validator::{DesktopPlanValidator, ValidationError, ValidationReport, is_destructive_action, tag_untrusted_dom};
