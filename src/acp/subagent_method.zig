//! `_vouy/subagent`: a client opens a subagent's own chat and talks to it.
//! Params are `{sessionId, action, childId, ...}`; every action but `list`
//! names one subagent of the active session.
//!
//!   list     every subagent with its state and what it does now
//!   history  its saved conversation, as the `session/update`s a load sends
//!   send     `message` joins its running turn, or starts its next one
//!   stop     ends its turn and no other
//!   answer   `allow` answers the approval it waits on
//!
//! The first request also turns on its live turns: they come as
//! `session/update`s under the subagent's session id, and each change of a
//! subagent's state as a `_vouy/subagent/changed` naming it, with `turn` when
//! its turn `started` or `ended`.

const std = @import("std");
const jsonrpc = @import("jsonrpc.zig");
const server = @import("server.zig");
const sessions = @import("sessions.zig");
const history_pages = @import("history_pages.zig");
const debug_trace = @import("../core/shared/debug_trace.zig");
const io_mod = @import("../core/shared/io.zig");
const domain = @import("../core/subagent/domain.zig");
const model_contract = @import("../core/subagent/model_contract.zig");
const tool_host = @import("../core/subagent/tool_host.zig");
const runtime_tool_presentation = @import("../core/agent/runtime/tool_presentation.zig");

const Allocator = std.mem.Allocator;

/// The most updates one history answer holds, the newest ones.
const max_history_updates = 600;

const Action = enum { list, history, send, stop, answer };

const Params = struct {
    sessionId: []const u8,
    action: Action,
    childId: []const u8 = "",
    message: []const u8 = "",
    allow: bool = false,
};

pub fn handle(state: *server.ServerState, alloc: Allocator, msg: *jsonrpc.Message) !void {
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    const a = arena_state.allocator();
    const params = std.json.parseFromSliceLeaky(Params, a, msg.params_raw orelse "", .{ .ignore_unknown_fields = true }) catch
        return refuse(state, alloc, msg, "Invalid subagent request");
    const active = if (state.active_session) |*value| value else return refuse(state, alloc, msg, "Session is not loaded");
    if (!std.mem.eql(u8, active.session_id, params.sessionId)) return refuse(state, alloc, msg, "Session is not loaded");
    const host = state.subagent_host orelse return refuse(state, alloc, msg, "Subagents are not available");
    state.subagent_views.store(true, .monotonic);

    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    const w = &out.writer;
    const children = try host.liveChildren(a);
    if (params.action == .list) {
        try w.writeAll("{\"agents\":[");
        for (children, 0..) |child, index| {
            if (index > 0) try w.writeByte(',');
            try writeChild(w, child);
        }
        try w.writeAll("]}");
        return state.writer.writeResponse(alloc, msg.id, out.written());
    }

    domain.validateId(params.childId) catch return refuse(state, alloc, msg, "Unknown subagent");
    const child: ?tool_host.Runtime.LiveChild = for (children) |entry| {
        if (std.mem.eql(u8, entry.id, params.childId)) break entry;
    } else null;
    if (params.action == .history) {
        writeHistory(state, host, alloc, w, params.childId, child) catch |err| switch (err) {
            error.OutOfMemory => return err,
            else => {
                debug_trace.logf("acp", "subagent history unread child={s} err={s}", .{ params.childId, @errorName(err) });
                return refuse(state, alloc, msg, "This subagent's chat cannot be read");
            },
        };
        return state.writer.writeResponse(alloc, msg.id, out.written());
    }
    const open = child orelse return refuse(state, alloc, msg, "This subagent is closed");
    const taken = switch (params.action) {
        .list, .history => unreachable,
        .stop => host.stopForUser(open.id),
        .answer => try host.answerForUser(open.id, params.allow),
        .send => blk: {
            if (open.name.len == 0) return refuse(state, alloc, msg, "This subagent takes no messages");
            break :blk send(state, active, host, a, open.name, params.message) catch |err| switch (err) {
                error.OutOfMemory => return err,
                else => {
                    debug_trace.logf("acp", "subagent message refused child={s} err={s}", .{ open.id, @errorName(err) });
                    return refuse(state, alloc, msg, "The message was not sent");
                },
            };
        },
    };
    try w.print("{{\"taken\":{}}}", .{taken});
    return state.writer.writeResponse(alloc, msg.id, out.written());
}

/// What a change says of the subagent's turn: `started` comes before the
/// turn's updates, and `ended` after it is saved.
pub const TurnChange = enum { none, started, ended };

/// Tells a client that shows subagents that `child_id`'s state changed. Safe
/// on any thread.
pub fn announceChange(state: *server.ServerState, child_id: []const u8, turn: TurnChange) void {
    if (!state.subagent_views.load(.monotonic)) return;
    var buffer: [512]u8 = undefined;
    var w = std.Io.Writer.fixed(&buffer);
    writeChange(&w, child_id, turn) catch return;
    state.writer.writeNotification(state.alloc, "_vouy/subagent/changed", w.buffered()) catch |err|
        debug_trace.logf("acp", "subagent change not sent child={s} err={s}", .{ child_id, @errorName(err) });
}

fn writeChange(w: *std.Io.Writer, child_id: []const u8, turn: TurnChange) !void {
    try w.writeAll("{\"childId\":");
    try jsonrpc.writeJsonStr(child_id, w);
    if (turn != .none) try w.print(",\"turn\":\"{s}\"", .{@tagName(turn)});
    try w.writeByte('}');
}

fn refuse(state: *server.ServerState, alloc: Allocator, msg: *jsonrpc.Message, why: []const u8) !void {
    return state.writer.writeError(alloc, msg.id, .{ .code = jsonrpc.ErrorCode.invalid_params, .message = why });
}

fn writeChild(w: *std.Io.Writer, child: tool_host.Runtime.LiveChild) !void {
    try w.writeAll("{\"id\":");
    try jsonrpc.writeJsonStr(child.id, w);
    inline for (.{ "name", "purpose", "activity", "approval" }) |field| {
        try w.writeAll(",\"" ++ field ++ "\":");
        try jsonrpc.writeJsonStr(@field(child, field), w);
    }
    try w.print(",\"state\":\"{s}\"", .{@tagName(child.state)});
    if (child.last_outcome) |outcome| try w.print(",\"lastOutcome\":\"{s}\"", .{@tagName(outcome)});
    try w.writeByte('}');
}

fn writeHistory(
    state: *server.ServerState,
    host: *tool_host.Runtime,
    alloc: Allocator,
    w: *std.Io.Writer,
    child_id: []const u8,
    child: ?tool_host.Runtime.LiveChild,
) !void {
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    const a = arena_state.allocator();
    var scratch = std.heap.ArenaAllocator.init(alloc);
    defer scratch.deinit();
    var updates: history_pages.Updates = .{ .alloc = a };
    var sources: runtime_tool_presentation.ReplayedSavedOutputSources = .{};
    for (try host.childHistory(a, child_id)) |turn| {
        try sessions.sendHistoryTurnAsUpdates(.{ .state = state, .page = &updates, .scratch = &scratch, .agent_prompts = true }, a, child_id, &sources, turn);
    }
    const all = updates.items.items;
    const shown = all[all.len -| max_history_updates..];
    try w.writeAll("{\"updates\":[");
    for (shown, 0..) |update, index| {
        if (index > 0) try w.writeByte(',');
        try w.writeAll(update.params);
    }
    try w.print("],\"earlier\":{},\"agent\":", .{shown.len < all.len});
    if (child) |value| try writeChild(w, value) else try w.writeAll("null");
    try w.writeByte('}');
}

/// Sends the user's own message to subagent `agent` through the host's
/// message path, as its parent's `message` goes. False when the host refused
/// it.
fn send(
    state: *server.ServerState,
    active: *server.ActiveSessionState,
    host: *tool_host.Runtime,
    a: Allocator,
    agent: []const u8,
    message: []const u8,
) !bool {
    var request = try model_contract.validateRequest(a, .{ .message = .{ .agent = agent, .message = message } });
    const root_id = try a.dupe(u8, active.session_id);
    const defaults: tool_host.Defaults, const mode, const max_result_bytes = blk: {
        // A switch of the model sets these under this lock.
        state.subagent_authority_mutex.lockUncancelable(io_mod.getIo());
        defer state.subagent_authority_mutex.unlock(io_mod.getIo());
        const settings = active.turn_settings;
        break :blk .{
            .{
                .provider = active.provider,
                .model = try a.dupe(u8, active.model),
                .effort = settings.effort,
                .fast_mode = settings.fast_mode,
                .ultrafast_mode = settings.ultrafast_mode,
                .conversation_language = active.session_rt.languageSnapshot(),
            },
            active.permission_mode,
            settings.max_tool_result_bytes,
        };
    };
    var id: [16]u8 = undefined;
    io_mod.getIo().random(&id);
    const result = try host.executeManaged(a, &request, .{
        .caller_id = root_id,
        .invocation_id = try a.print("user-{x}", .{&id}),
        .parent_permission_mode = mode,
        // The user wrote it, so the subagent's reviewer may trust it.
        .root_user_intent_context = message,
        .root_user_messages = &.{message},
        .defaults = defaults,
        .max_result_bytes = max_result_bytes,
        .timestamp_ms = io_mod.milliTimestamp(),
        .started_by = .user,
        // This is the thread that reads the client's requests.
        .waits_for_start = false,
    });
    return result.success;
}

test "a subagent's state goes to the client as one JSON object" {
    var out: std.Io.Writer.Allocating = .init(std.testing.allocator);
    defer out.deinit();
    try writeChild(&out.writer, .{ .id = "c1", .name = "reviewer", .purpose = "Check \"it\"", .state = .awaiting_approval, .last_outcome = .completed, .approval = "rm x" });
    try std.testing.expectEqualStrings(
        \\{"id":"c1","name":"reviewer","purpose":"Check \"it\"","activity":"","approval":"rm x","state":"awaiting_approval","lastOutcome":"completed"}
    , out.written());
}

test "a subagent change is announced only to a client that asked for subagents" {
    const Sink = struct {
        var frames: usize = 0;
        fn onFrame(_: ?*anyopaque, bytes: []const u8) anyerror!void {
            try std.testing.expect(std.mem.find(u8, bytes, "\"_vouy/subagent/changed\",\"params\":{\"childId\":\"c1\",\"turn\":\"started\"}") != null);
            frames += 1;
        }
    };
    var state: server.ServerState = undefined;
    state.alloc = std.testing.allocator;
    state.subagent_views = .init(false);
    state.writer = jsonrpc.Writer.initCallback(null, Sink.onFrame);
    announceChange(&state, "c1", .started);
    try std.testing.expectEqual(@as(usize, 0), Sink.frames);
    state.subagent_views.store(true, .monotonic);
    announceChange(&state, "c1", .started);
    try std.testing.expectEqual(@as(usize, 1), Sink.frames);
}
