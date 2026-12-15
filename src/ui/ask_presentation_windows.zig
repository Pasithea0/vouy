//! The ask presentation on Windows, where `vouy ask` always prints plain output: the live
//! terminal view needs POSIX terminals. Every call is accepted and does nothing.
const std = @import("std");
const diff_mod = @import("../core/output/diff.zig");
const types = @import("../core/shared/types.zig");

pub fn stopWaitingForTerminal() void {}
pub fn giveBackTerminal() void {}

pub const Runtime = struct {
    command_rows: ?CommandRows = null,
    finished: bool = false,
    freed: bool = false,
    activity_row: u8 = 0,

    pub const CommandRows = struct {
        registry: ?*const anyopaque = null,
        workspace_root: []const u8 = "",
        sessions: struct {
            terminal_client: ?*anyopaque = null,
            managed_executions: ?*anyopaque = null,
        } = .{},
    };

    pub fn init(_: std.mem.Allocator, _: anytype, _: bool) error{ TerminalTooLarge, NotATerminal }!Runtime {
        return error.NotATerminal;
    }
    pub fn themeNotice(_: *const Runtime) ?[]const u8 {
        return null;
    }
    pub fn deinit(_: *Runtime) void {}
    pub fn showTurnPhase(_: *Runtime, _: types.TurnPhase) !void {}
    pub fn pushText(_: *Runtime, _: []const u8) !void {}
    pub fn pushToolLifecycle(_: *Runtime, _: types.ToolLifecycleEvent) !void {}
    pub fn pushDiffBlock(_: *Runtime, _: diff_mod.DiffEntryPayload) !void {}
    pub fn pushNotice(_: *Runtime, _: types.SemanticNotice) !void {}
    pub fn semanticSink(_: *Runtime) @import("../core/agent/agent_runtime.zig").SemanticPresentationSink {
        unreachable;
    }
    pub fn finish(_: *Runtime) !void {}
    pub fn beginOutsidePrompt(_: *Runtime) !void {}
    pub fn endOutsidePrompt(_: *Runtime) void {}
};
