//! Shared pieces of the code-insight tools (`file_outline`, `regex_search`,
//! `json_query`, `diff_files`): workspace-only path resolution with failures
//! a person can read, bounded text reads that refuse binary files, and the
//! workspace-relative path each result names.
//!
//! These tools only read. Admission already confines their `path` to the
//! workspace (`permissions.allowsExternalPath` does not list them); the
//! resolution here checks again, so a second path a tool takes, such as
//! `diff_files`'s `other_path`, gets the same containment.

const std = @import("std");
const io_mod = @import("../../core/shared/io.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const pathing = @import("../../core/workspace/pathing.zig");
const text_utils = @import("../../core/shared/text_utils.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");
const tool_result_errors = @import("../../core/tooling/tool_result_errors.zig");

const Allocator = std.mem.Allocator;

/// The largest file these tools read whole.
pub const max_source_bytes: usize = 4 * 1024 * 1024;

pub const Resolved = union(enum) {
    /// Absolute and real, inside the workspace. Owned by the arena.
    absolute: []const u8,
    /// The tool's failure body, owned by `ctx.allocator`.
    failure: []u8,
};

/// A failure body that quotes a model-given value safely.
pub fn fail(ctx: tool_dispatch.DispatchContext, comptime fmt: []const u8, args: anytype) Allocator.Error![]u8 {
    return (try tool_dispatch.failureWithScalar(ctx, fmt, args)).failure;
}

/// Resolves `path`, which must exist inside the workspace.
pub fn resolveWorkspaceEntry(
    ctx: tool_dispatch.DispatchContext,
    arena: Allocator,
    tool_name: []const u8,
    path: []const u8,
) Allocator.Error!Resolved {
    const requested = if (std.mem.trim(u8, path, " \t\r\n").len == 0) "." else path;
    const absolute = pathing.resolveWorkspacePath(arena, ctx.workspace_root, requested, .existing) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        if (tool_result_errors.isFilesystemAccessDenied(err)) {
            return .{ .failure = try tool_result_errors.filesystemAccessDeniedJson(ctx.allocator, tool_name, requested, err) };
        }
        return .{ .failure = switch (err) {
            error.FileNotFound => try fail(ctx, "{s}: no file or folder at {f}. Check the path with glob_files.", .{ tool_name, model_context_encoding.scalar(requested) }),
            error.PathOutsideWorkspace => try fail(ctx, "{s} reads only inside the workspace, and {f} is outside it. Use read_file for files elsewhere.", .{ tool_name, model_context_encoding.scalar(requested) }),
            error.WorkspaceUnavailable => try fail(ctx, "{s} needs a workspace folder, and this session has none.", .{tool_name}),
            error.InvalidPath, error.BadPathName => try fail(ctx, "{s}: {f} is not a valid path.", .{ tool_name, model_context_encoding.scalar(requested) }),
            else => try fail(ctx, "{s} could not open {f} ({s}).", .{ tool_name, model_context_encoding.scalar(requested), @errorName(err) }),
        } };
    };
    return .{ .absolute = absolute };
}

pub const Text = union(enum) {
    /// File bytes, owned by the arena.
    text: []const u8,
    failure: []u8,
};

/// Reads the regular text file at `absolute` whole, up to `max_bytes`.
/// A folder, a file over the cap, or a binary file is a failure that says so.
pub fn readText(
    ctx: tool_dispatch.DispatchContext,
    arena: Allocator,
    tool_name: []const u8,
    absolute: []const u8,
    max_bytes: usize,
) Allocator.Error!Text {
    const shown = try displayPath(arena, ctx.workspace_root, absolute);
    if (io_mod.statFile(std.Io.Dir.cwd(), absolute, .{})) |stat| {
        if (stat.kind == .directory) {
            return .{ .failure = try fail(ctx, "{s}: {f} is a folder, not a file.", .{ tool_name, model_context_encoding.scalar(shown) }) };
        }
    } else |_| {}
    var file = io_mod.openExistingReadOnlyRegularFile(std.Io.Dir.cwd(), absolute, .follow) catch |err| {
        if (tool_result_errors.isFilesystemAccessDenied(err)) {
            return .{ .failure = try tool_result_errors.filesystemAccessDeniedJson(ctx.allocator, tool_name, shown, err) };
        }
        return .{ .failure = switch (err) {
            error.IsDir => try fail(ctx, "{s}: {f} is a folder, not a file.", .{ tool_name, model_context_encoding.scalar(shown) }),
            error.FileNotFound => try fail(ctx, "{s}: no file at {f}.", .{ tool_name, model_context_encoding.scalar(shown) }),
            else => try fail(ctx, "{s}: {f} is not a regular file it can read ({s}).", .{ tool_name, model_context_encoding.scalar(shown), @errorName(err) }),
        } };
    };
    defer file.close(io_mod.getIo());
    const content = io_mod.readFileToEnd(arena, &file, max_bytes + 1) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        return .{ .failure = try fail(ctx, "{s} could not read {f} ({s}).", .{ tool_name, model_context_encoding.scalar(shown), @errorName(err) }) };
    };
    if (content.len > max_bytes) {
        return .{ .failure = try fail(ctx, "{s}: {f} is larger than {d} KiB, the most it reads. Use read_file with start_line for part of it.", .{ tool_name, model_context_encoding.scalar(shown), max_bytes / 1024 }) };
    }
    if (!text_utils.isModelSafeText(content)) {
        return .{ .failure = try fail(ctx, "{s}: {f} is not UTF-8 text.", .{ tool_name, model_context_encoding.scalar(shown) }) };
    }
    return .{ .text = content };
}

/// `absolute` relative to the workspace, with `/` separators, or `absolute`
/// itself outside it.
pub fn displayPath(arena: Allocator, workspace_root: []const u8, absolute: []const u8) Allocator.Error![]const u8 {
    if (workspace_root.len == 0) return absolute;
    const relative = try pathing.workspaceRelativePath(arena, workspace_root, absolute);
    return if (relative.len == 0) "." else relative;
}

/// Splits `text` into lines without their `\n` or `\r\n`. A final newline
/// does not start another line.
pub const LineIterator = struct {
    text: []const u8,
    index: usize = 0,

    pub fn next(self: *LineIterator) ?[]const u8 {
        if (self.index >= self.text.len) return null;
        const rest = self.text[self.index..];
        const end = std.mem.findScalar(u8, rest, '\n') orelse rest.len;
        self.index += end + 1;
        var line = rest[0..end];
        if (line.len > 0 and line[line.len - 1] == '\r') line = line[0 .. line.len - 1];
        return line;
    }
};

/// Writes `line` cut to `max_len` bytes on a UTF-8 boundary, then a newline.
/// File text can hold escape sequences a terminal would act on (RULES.md
/// R4.6), so control bytes become visible escapes.
pub fn writeClipped(arena: Allocator, writer: *std.Io.Writer, line: []const u8, max_len: usize) error{ OutOfMemory, WriteFailed }!void {
    const clipped = line[0..text_utils.utf8BackwardBoundary(line, max_len)];
    var safe: std.ArrayList(u8) = .empty;
    defer safe.deinit(arena);
    try text_utils.appendTerminalSafeLine(arena, &safe, clipped);
    try writer.writeAll(safe.items);
    if (clipped.len < line.len) try writer.writeAll("...");
    try writer.writeByte('\n');
}

/// The arena for one call, from the call's scratch allocator.
pub fn callArena(ctx: tool_dispatch.DispatchContext) std.heap.ArenaAllocator {
    return std.heap.ArenaAllocator.init(ctx.scratch_allocator);
}

/// For tests: a real workspace path for `tmp`, owned by `alloc`.
pub fn testWorkspace(alloc: Allocator, tmp: *std.testing.TmpDir) ![]u8 {
    return io_mod.dirRealpathAlloc(alloc, tmp.dir, ".");
}

/// For tests: writes `content` at `sub_path` under `tmp`.
pub fn testWriteFile(tmp: *std.testing.TmpDir, sub_path: []const u8, content: []const u8) !void {
    if (std.Io.Dir.path.dirname(sub_path)) |parent| try tmp.dir.createDirPath(io_mod.getIo(), parent);
    var file = try tmp.dir.createFile(std.testing.io, sub_path, .{});
    defer file.close(io_mod.getIo());
    try file.writeStreamingAll(std.testing.io, content);
}

fn noopInputDeinit(_: *anyopaque, _: Allocator) void {}

/// For tests: decodes `args_json` with `decode`, runs `call`, and returns the
/// result, which the caller frees with `std.testing.allocator`.
pub fn testRun(
    workspace: []const u8,
    decode: tool_dispatch.DecodeFn,
    call: tool_dispatch.CallFn,
    args_json: []const u8,
) !tool_dispatch.ToolResult {
    const alloc = std.testing.allocator;
    const ctx = tool_dispatch.DispatchContext{ .allocator = alloc, .scratch_allocator = alloc, .workspace_root = workspace };
    const decoded = try decode(ctx, args_json);
    switch (decoded) {
        .failure => |body| return .{ .failure = body },
        .input => |input| {
            defer input.deinit(alloc);
            return call(ctx, input);
        },
    }
}

test "LineIterator drops CRLF and the final newline" {
    var lines = LineIterator{ .text = "a\r\nb\n\nc\n" };
    try std.testing.expectEqualStrings("a", lines.next().?);
    try std.testing.expectEqualStrings("b", lines.next().?);
    try std.testing.expectEqualStrings("", lines.next().?);
    try std.testing.expectEqualStrings("c", lines.next().?);
    try std.testing.expect(lines.next() == null);
}
