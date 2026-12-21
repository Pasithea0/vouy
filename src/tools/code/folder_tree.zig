//! `folder_tree`: the shape of a project in one call. Each folder shows how
//! many files it holds below it, and folders past the depth are counted, not
//! listed. It lists the files grep_files does, so ignored and generated
//! folders stay out.

const std = @import("std");
const common = @import("common.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const text_utils = @import("../../core/shared/text_utils.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");
const tool_files = @import("../../core/workspace/tool_files.zig");

const Allocator = std.mem.Allocator;
const tool_name = "folder_tree";

const default_depth: usize = 2;
const max_depth: usize = 8;
/// The most rows, and the most file names in one folder.
const max_rows: usize = 400;
const max_files_per_folder: usize = 25;

pub const Input = struct {
    path: []u8,
    depth: usize,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.path);
        self.path = &.{};
    }
};

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = tool_name };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const path = args.optionalString(parsed.value.object, "path") catch |err| return .{ .failure = try args.takeFailure(err) };
    const depth: usize = switch (parsed.value.object.get("depth") orelse std.json.Value.null) {
        .null => default_depth,
        .integer => |value| if (value < 1)
            return .{ .failure = try ctx.allocator.dupe(u8, "folder_tree field \"depth\" must be at least 1") }
        else
            @intCast(@min(value, max_depth)),
        else => return .{ .failure = try ctx.allocator.dupe(u8, "folder_tree field \"depth\" must be an integer") },
    };
    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    input.* = .{ .path = try ctx.allocator.dupe(u8, path orelse "."), .depth = depth };
    return .{ .input = .{ .ptr = input, .deinit_fn = inputDeinit } };
}

fn inputDeinit(ptr: *anyopaque, alloc: Allocator) void {
    const input: *Input = @ptrCast(@alignCast(ptr));
    input.deinit(alloc);
    alloc.destroy(input);
}

pub fn validate(_: tool_dispatch.DispatchContext, _: tool_dispatch.ToolInput) tool_dispatch.DispatchError!?[]u8 {
    return null;
}

const Folder = struct {
    folders: std.array_hash_map.String(*Folder) = .empty,
    files: std.ArrayList([]const u8) = .empty,
    /// Files at any depth below.
    total: usize = 0,
};

pub fn call(ctx: tool_dispatch.DispatchContext, erased: tool_dispatch.ToolInput) tool_dispatch.DispatchError!tool_dispatch.ToolResult {
    const input = erased.as(Input);
    var arena_state = common.callArena(ctx);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    const root = switch (try common.resolveWorkspaceEntry(ctx, arena, tool_name, input.path)) {
        .failure => |body| return .{ .failure = body },
        .absolute => |value| value,
    };
    const listing = tool_files.list(ctx.scratch_allocator, arena, ctx.workspace_root, root, .{ .skipped_names = ctx.ignored_list_entries }) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        error.FileNotFound => return .{ .failure = try common.fail(ctx, "folder_tree: {f} is not a folder.", .{model_context_encoding.scalar(input.path)}) },
    };
    var top: Folder = .{};
    for (listing.files) |relative| try insert(arena, &top, relative);

    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    const shown = try common.displayPath(arena, ctx.workspace_root, root);
    out.writer.print("[tree] {f} ({d} files, depth {d})\n", .{ model_context_encoding.scalar(shown), top.total, input.depth }) catch return error.OutOfMemory;
    var rows: usize = 0;
    render(&out.writer, &top, 1, input.depth, &rows) catch return error.OutOfMemory;
    if (rows >= max_rows) out.writer.print("... cut at {d} rows; pass a folder in path or a smaller depth\n", .{max_rows}) catch return error.OutOfMemory;
    try tool_files.Completeness.of(listing).writeNotes(&out.writer);
    return .{ .success = try out.toOwnedSlice() };
}

fn insert(arena: Allocator, top: *Folder, relative: []const u8) Allocator.Error!void {
    var folder = top;
    folder.total += 1;
    var rest = relative;
    while (std.mem.findAny(u8, rest, "/\\")) |index| {
        // On POSIX a backslash is part of a name.
        if (rest[index] == '\\' and comptime std.Io.Dir.path.sep != '\\') break;
        const entry = try folder.folders.getOrPut(arena, rest[0..index]);
        if (!entry.found_existing) {
            const made = try arena.create(Folder);
            made.* = .{};
            entry.value_ptr.* = made;
        }
        folder = entry.value_ptr.*;
        folder.total += 1;
        rest = rest[index + 1 ..];
    }
    try folder.files.append(arena, rest);
}

fn render(writer: *std.Io.Writer, folder: *Folder, level: usize, depth: usize, rows: *usize) std.Io.Writer.Error!void {
    for (folder.folders.keys(), folder.folders.values()) |name, child| {
        if (rows.* >= max_rows) return;
        rows.* += 1;
        try writer.splatByteAll(' ', (level - 1) * 2);
        try writer.print("{f}/ ({d})\n", .{ text_utils.terminalSafe(name), child.total });
        if (level < depth) try render(writer, child, level + 1, depth, rows);
    }
    for (folder.files.items, 0..) |name, index| {
        if (rows.* >= max_rows) return;
        rows.* += 1;
        try writer.splatByteAll(' ', (level - 1) * 2);
        if (index == max_files_per_folder) {
            try writer.print("... {d} more files\n", .{folder.files.items.len - index});
            return;
        }
        try writer.print("{f}\n", .{text_utils.terminalSafe(name)});
    }
}

pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

test "folder_tree counts what it does not list" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);
    try common.testWriteFile(&tmp, "src/core/a.zig", "");
    try common.testWriteFile(&tmp, "src/core/deep/b.zig", "");
    try common.testWriteFile(&tmp, "src/main.zig", "");
    try common.testWriteFile(&tmp, "readme.md", "");
    const two = try common.testRun(workspace, decode, call, "{}");
    defer two.deinit(alloc);
    try std.testing.expectEqualStrings("[tree] . (4 files, depth 2)\nsrc/ (3)\n  core/ (2)\n  main.zig\nreadme.md\n", two.success);
    const one = try common.testRun(workspace, decode, call, "{\"path\":\"src\",\"depth\":1}");
    defer one.deinit(alloc);
    try std.testing.expectEqualStrings("[tree] src (3 files, depth 1)\ncore/ (2)\nmain.zig\n", one.success);
    const bad = try common.testRun(workspace, decode, call, "{\"depth\":0}");
    defer bad.deinit(alloc);
    try std.testing.expectEqualStrings("folder_tree field \"depth\" must be at least 1", bad.failure);
}
