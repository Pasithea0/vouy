//! `_vouy/tides`: create, list, pause, resume, remove and run-state changes
//! for Tides over ACP. The saved Tides are the ones the CLI and the app use.

const std = @import("std");
const jsonrpc = @import("jsonrpc.zig");
const server = @import("server.zig");
const io_mod = @import("../core/shared/io.zig");
const local_time = @import("../core/shared/local_time.zig");
const tides = @import("../core/monitor/tides.zig");
const tides_cli = @import("../core/monitor/tides_cli.zig");

const Allocator = std.mem.Allocator;

pub fn handle(state: *server.ServerState, alloc: Allocator, msg: *jsonrpc.Message) !void {
    const invalid: jsonrpc.RpcError = .{ .code = jsonrpc.ErrorCode.invalid_params, .message = "Invalid Tides request" };
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena_state.allocator(), msg.params_raw orelse "", .{}) catch
        return state.writer.writeError(alloc, msg.id, invalid);
    const request = tides.requestFromJson(parsed) orelse return state.writer.writeError(alloc, msg.id, invalid);
    const home = io_mod.homeDir() orelse return state.writer.writeError(alloc, msg.id, .{ .code = jsonrpc.ErrorCode.invalid_params, .message = "No home folder" });
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    const now = tides_cli.nowMs();
    tides.handle(alloc, home, request, now, local_time.offsetSecondsAt(now), &out.writer) catch |err| {
        const known: tides.Error = @errorCast(err);
        return state.writer.writeError(alloc, msg.id, .{ .code = jsonrpc.ErrorCode.invalid_params, .message = tides.errorMessage(known) });
    };
    try state.writer.writeResponse(alloc, msg.id, out.writer.buffered());
}

/// `_vouy/session/rename`: sets the title of the active session
/// `params.sessionId`, as a person's own title that no generated one replaces.
pub fn handleRename(state: *server.ServerState, alloc: Allocator, msg: *jsonrpc.Message) !void {
    const invalid: jsonrpc.RpcError = .{ .code = jsonrpc.ErrorCode.invalid_params, .message = "Invalid rename request" };
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena_state.allocator(), msg.params_raw orelse "", .{}) catch
        return state.writer.writeError(alloc, msg.id, invalid);
    if (parsed != .object) return state.writer.writeError(alloc, msg.id, invalid);
    const session_id = parsed.object.get("sessionId") orelse return state.writer.writeError(alloc, msg.id, invalid);
    const title = parsed.object.get("title") orelse return state.writer.writeError(alloc, msg.id, invalid);
    if (session_id != .string or title != .string or std.mem.trim(u8, title.string, " \t\r\n").len == 0) return state.writer.writeError(alloc, msg.id, invalid);
    const active = if (state.active_session) |*value| value else return state.writer.writeError(alloc, msg.id, .{ .code = jsonrpc.ErrorCode.invalid_params, .message = "Session is not loaded" });
    if (!std.mem.eql(u8, active.session_id, session_id.string)) return state.writer.writeError(alloc, msg.id, .{ .code = jsonrpc.ErrorCode.invalid_params, .message = "Session is not loaded" });
    active.sink.rename(std.mem.trim(u8, title.string, " \t\r\n")) catch return state.writer.writeError(alloc, msg.id, .{ .code = jsonrpc.ErrorCode.invalid_params, .message = "The session cannot be renamed" });
    try state.writer.writeResponse(alloc, msg.id, "{}");
}
