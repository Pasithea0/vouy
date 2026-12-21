//! `diff_files`: a unified diff between two workspace files, or between a
//! file and text the agent gives, such as a file and its backup, two
//! generated outputs, or a file and the content it expects. Lines compare
//! without their line endings, so a CRLF file and its LF copy differ only in
//! a note. The diff is Myers' shortest edit script; files that differ in
//! more lines than it can afford to align come back as one replaced block.

const std = @import("std");
const common = @import("common.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const text_utils = @import("../../core/shared/text_utils.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");

const Allocator = std.mem.Allocator;
const tool_name = "diff_files";

/// The most differing lines Myers aligns; past it the middle is replaced whole.
const max_edit_distance: usize = 2000;
/// The most diff lines the result shows.
const max_output_lines: usize = 1500;
const max_context_lines: usize = 20;
const max_shown_line_bytes: usize = 2000;
/// The most bytes of `text` a call may give.
const max_text_bytes: usize = 1024 * 1024;

pub const Input = struct {
    path: []u8,
    other_path: ?[]u8 = null,
    text: ?[]u8 = null,
    context_lines: usize = 3,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.path);
        if (self.other_path) |value| alloc.free(value);
        if (self.text) |value| alloc.free(value);
        self.* = .{ .path = &.{} };
    }
};

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = tool_name };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const object = parsed.value.object;
    const path = args.requiredString(object, "path") catch |err| return .{ .failure = try args.takeFailure(err) };
    const other_path = args.optionalString(object, "other_path") catch |err| return .{ .failure = try args.takeFailure(err) };
    const text = args.optionalString(object, "text") catch |err| return .{ .failure = try args.takeFailure(err) };
    if (std.mem.trim(u8, path, " \t\r\n").len == 0) return .{ .failure = try ctx.allocator.dupe(u8, "diff_files field \"path\" must name a file") };
    if ((other_path == null) == (text == null)) {
        return .{ .failure = try ctx.allocator.dupe(u8, "diff_files needs exactly one of other_path (a second file) or text (content to compare the file with)") };
    }
    if (text) |value| if (value.len > max_text_bytes) {
        return .{ .failure = try ctx.allocator.print("diff_files field \"text\" must be at most {d} KiB; write it to a file and pass other_path instead", .{max_text_bytes / 1024}) };
    };
    const context_lines: usize = switch (object.get("context_lines") orelse std.json.Value.null) {
        .null => 3,
        .integer => |number| if (number < 0 or number > max_context_lines)
            return .{ .failure = try ctx.allocator.print("diff_files field \"context_lines\" must be from 0 to {d}", .{max_context_lines}) }
        else
            @intCast(number),
        else => return .{ .failure = try ctx.allocator.dupe(u8, "diff_files field \"context_lines\" must be an integer") },
    };

    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    const owned_path = try ctx.allocator.dupe(u8, path);
    errdefer ctx.allocator.free(owned_path);
    const owned_other = if (other_path) |value| try ctx.allocator.dupe(u8, value) else null;
    errdefer if (owned_other) |value| ctx.allocator.free(value);
    const owned_text = if (text) |value| try ctx.allocator.dupe(u8, value) else null;
    input.* = .{ .path = owned_path, .other_path = owned_other, .text = owned_text, .context_lines = context_lines };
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

pub fn call(ctx: tool_dispatch.DispatchContext, erased: tool_dispatch.ToolInput) tool_dispatch.DispatchError!tool_dispatch.ToolResult {
    const input = erased.as(Input);
    var arena_state = common.callArena(ctx);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    const left_absolute = switch (try common.resolveWorkspaceEntry(ctx, arena, tool_name, input.path)) {
        .failure => |body| return .{ .failure = body },
        .absolute => |value| value,
    };
    const left = switch (try common.readText(ctx, arena, tool_name, left_absolute, common.max_source_bytes)) {
        .failure => |body| return .{ .failure = body },
        .text => |value| value,
    };
    const left_name = try common.displayPath(arena, ctx.workspace_root, left_absolute);

    var right: []const u8 = undefined;
    var right_name: []const u8 = undefined;
    if (input.other_path) |other| {
        // Admission checks only `path`; this second file gets the same
        // workspace containment here.
        const right_absolute = switch (try common.resolveWorkspaceEntry(ctx, arena, tool_name, other)) {
            .failure => |body| return .{ .failure = body },
            .absolute => |value| value,
        };
        right = switch (try common.readText(ctx, arena, tool_name, right_absolute, common.max_source_bytes)) {
            .failure => |body| return .{ .failure = body },
            .text => |value| value,
        };
        right_name = try common.displayPath(arena, ctx.workspace_root, right_absolute);
    } else {
        right = input.text.?;
        if (!text_utils.isModelSafeText(right)) return .{ .failure = try ctx.allocator.dupe(u8, "diff_files field \"text\" must be UTF-8 text") };
        right_name = "(given text)";
    }

    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    writeDiff(arena, &out.writer, left_name, left, right_name, right, input.context_lines) catch |err| switch (err) {
        error.OutOfMemory, error.WriteFailed => return error.OutOfMemory,
    };
    return .{ .success = try out.toOwnedSlice() };
}

pub const OpKind = enum { equal, delete, insert };

pub const Op = struct {
    kind: OpKind,
    /// Lines of `a` and `b` before this op.
    a: usize,
    b: usize,
};

fn splitLines(arena: Allocator, text: []const u8) Allocator.Error![]const []const u8 {
    var lines: std.ArrayList([]const u8) = .empty;
    var iterator = common.LineIterator{ .text = text };
    while (iterator.next()) |line| try lines.append(arena, line);
    return lines.items;
}

pub const Counts = struct { added: usize = 0, removed: usize = 0 };

/// How many lines differ between two texts.
pub fn countChanges(alloc: Allocator, old: []const u8, new: []const u8) Allocator.Error!Counts {
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var counts: Counts = .{};
    for (try diffLines(arena, try splitLines(arena, old), try splitLines(arena, new))) |op| switch (op.kind) {
        .equal => {},
        .insert => counts.added += 1,
        .delete => counts.removed += 1,
    };
    return counts;
}

/// The edit script from `a` to `b`, with every line of both: equal lines,
/// then deletions before insertions within each change.
pub fn diffLines(arena: Allocator, a: []const []const u8, b: []const []const u8) Allocator.Error![]Op {
    var prefix: usize = 0;
    while (prefix < a.len and prefix < b.len and std.mem.eql(u8, a[prefix], b[prefix])) prefix += 1;
    var suffix: usize = 0;
    while (suffix < a.len - prefix and suffix < b.len - prefix and std.mem.eql(u8, a[a.len - 1 - suffix], b[b.len - 1 - suffix])) suffix += 1;

    var ops: std.ArrayList(Op) = .empty;
    for (0..prefix) |i| try ops.append(arena, .{ .kind = .equal, .a = i, .b = i });
    const mid_a = a[prefix .. a.len - suffix];
    const mid_b = b[prefix .. b.len - suffix];
    try middleOps(arena, mid_a, mid_b, prefix, &ops);
    for (0..suffix) |i| try ops.append(arena, .{ .kind = .equal, .a = a.len - suffix + i, .b = b.len - suffix + i });
    return ops.items;
}

fn middleOps(arena: Allocator, a: []const []const u8, b: []const []const u8, base: usize, ops: *std.ArrayList(Op)) Allocator.Error!void {
    const n = a.len;
    const m = b.len;
    if (n == 0 and m == 0) return;
    const max_d = @min(n + m, max_edit_distance);
    const offset: isize = @intCast(max_d + 1);
    const v = try arena.alloc(isize, 2 * max_d + 3);
    @memset(v, 0);
    // trace[d] holds V[-d..d] after step d.
    var trace: std.ArrayList([]isize) = .empty;
    const ni: isize = @intCast(n);
    const mi: isize = @intCast(m);
    var found: ?usize = null;
    var d: usize = 0;
    outer: while (d <= max_d) : (d += 1) {
        const di: isize = @intCast(d);
        var k: isize = -di;
        while (k <= di) : (k += 2) {
            var x: isize = if (k == -di or (k != di and v[@intCast(offset + k - 1)] < v[@intCast(offset + k + 1)]))
                v[@intCast(offset + k + 1)]
            else
                v[@intCast(offset + k - 1)] + 1;
            var y = x - k;
            while (x < ni and y < mi and std.mem.eql(u8, a[@intCast(x)], b[@intCast(y)])) {
                x += 1;
                y += 1;
            }
            v[@intCast(offset + k)] = x;
            if (x >= ni and y >= mi) {
                try trace.append(arena, try arena.dupe(isize, v[@intCast(offset - di)..@intCast(offset + di + 1)]));
                found = d;
                break :outer;
            }
        }
        try trace.append(arena, try arena.dupe(isize, v[@intCast(offset - di)..@intCast(offset + di + 1)]));
    }

    const distance = found orelse {
        // Too far apart to align: every line of a out, every line of b in.
        for (0..n) |i| try ops.append(arena, .{ .kind = .delete, .a = base + i, .b = base });
        for (0..m) |j| try ops.append(arena, .{ .kind = .insert, .a = base + n, .b = base + j });
        return;
    };

    var reversed: std.ArrayList(Op) = .empty;
    var x: isize = ni;
    var y: isize = mi;
    var step = distance;
    while (step > 0) : (step -= 1) {
        const prev = trace.items[step - 1];
        const pd: isize = @intCast(step - 1);
        const sd: isize = @intCast(step);
        const k = x - y;
        const at = struct {
            fn get(row: []isize, row_d: isize, key: isize) isize {
                return row[@intCast(key + row_d)];
            }
        }.get;
        const down = k == -sd or (k != sd and at(prev, pd, k - 1) < at(prev, pd, k + 1));
        const prev_k = if (down) k + 1 else k - 1;
        const prev_x = at(prev, pd, prev_k);
        const prev_y = prev_x - prev_k;
        while (x > prev_x and y > prev_y) {
            x -= 1;
            y -= 1;
            try reversed.append(arena, .{ .kind = .equal, .a = base + @as(usize, @intCast(x)), .b = base + @as(usize, @intCast(y)) });
        }
        if (down) {
            y -= 1;
            try reversed.append(arena, .{ .kind = .insert, .a = base + @as(usize, @intCast(x)), .b = base + @as(usize, @intCast(y)) });
        } else {
            x -= 1;
            try reversed.append(arena, .{ .kind = .delete, .a = base + @as(usize, @intCast(x)), .b = base + @as(usize, @intCast(y)) });
        }
    }
    while (x > 0 and y > 0) {
        x -= 1;
        y -= 1;
        try reversed.append(arena, .{ .kind = .equal, .a = base + @as(usize, @intCast(x)), .b = base + @as(usize, @intCast(y)) });
    }
    std.mem.reverse(Op, reversed.items);
    try ops.appendSlice(arena, reversed.items);
}

fn writeDiff(
    arena: Allocator,
    writer: *std.Io.Writer,
    left_name: []const u8,
    left: []const u8,
    right_name: []const u8,
    right: []const u8,
    context: usize,
) error{ OutOfMemory, WriteFailed }!void {
    const a = try splitLines(arena, left);
    const b = try splitLines(arena, right);
    const ops = try diffLines(arena, a, b);

    var added: usize = 0;
    var removed: usize = 0;
    for (ops) |op| switch (op.kind) {
        .insert => added += 1,
        .delete => removed += 1,
        .equal => {},
    };
    const left_shown = text_utils.terminalSafe(left_name);
    const right_shown = text_utils.terminalSafe(right_name);
    if (added == 0 and removed == 0) {
        if (std.mem.eql(u8, left, right)) {
            try writer.print("[diff] {f} and {f} are identical\n", .{ left_shown, right_shown });
        } else {
            try writer.print("[diff] {f} and {f} have the same lines; they differ only in line endings or a final newline\n", .{ left_shown, right_shown });
        }
        return;
    }

    // Hunks: each change run with `context` equal lines around it, merged
    // when two runs are close.
    var hunks: std.ArrayList([2]usize) = .empty;
    var index: usize = 0;
    while (index < ops.len) {
        while (index < ops.len and ops[index].kind == .equal) index += 1;
        if (index == ops.len) break;
        const lo = index -| context;
        var run_end = index;
        while (true) {
            while (run_end < ops.len and ops[run_end].kind != .equal) run_end += 1;
            var next = run_end;
            while (next < ops.len and ops[next].kind == .equal) next += 1;
            if (next < ops.len and next - run_end <= 2 * context) {
                run_end = next;
                continue;
            }
            break;
        }
        const hi = @min(ops.len, run_end + context);
        try hunks.append(arena, .{ lo, hi });
        index = hi;
    }

    try writer.print("[diff] {f} -> {f}: {d} hunk{s}, +{d} -{d} lines\n", .{ left_shown, right_shown, hunks.items.len, if (hunks.items.len == 1) "" else "s", added, removed });
    try writer.print("--- {f}\n+++ {f}\n", .{ left_shown, right_shown });
    var written: usize = 0;
    for (hunks.items) |range| {
        if (written >= max_output_lines) {
            try writer.print("... diff cut at {d} lines; diff a narrower part, such as with read_file ranges\n", .{max_output_lines});
            break;
        }
        const slice = ops[range[0]..range[1]];
        var a_len: usize = 0;
        var b_len: usize = 0;
        for (slice) |op| {
            if (op.kind != .insert) a_len += 1;
            if (op.kind != .delete) b_len += 1;
        }
        const a_start = if (a_len == 0) slice[0].a else slice[0].a + 1;
        const b_start = if (b_len == 0) slice[0].b else slice[0].b + 1;
        try writer.print("@@ -{d},{d} +{d},{d} @@\n", .{ a_start, a_len, b_start, b_len });
        for (slice) |op| {
            if (written >= max_output_lines) break;
            const prefix: u8 = switch (op.kind) {
                .equal => ' ',
                .delete => '-',
                .insert => '+',
            };
            try writer.writeByte(prefix);
            try common.writeClipped(arena, writer, if (op.kind == .insert) b[op.b] else a[op.a], max_shown_line_bytes);
            written += 1;
        }
    }
}

pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

fn applyOps(arena: Allocator, a: []const []const u8, b: []const []const u8, ops: []const Op) ![]const []const u8 {
    var out: std.ArrayList([]const u8) = .empty;
    var a_seen: usize = 0;
    for (ops) |op| switch (op.kind) {
        .equal => {
            try std.testing.expectEqualStrings(a[op.a], b[op.b]);
            try out.append(arena, a[op.a]);
            a_seen += 1;
        },
        .delete => a_seen += 1,
        .insert => try out.append(arena, b[op.b]),
    };
    try std.testing.expectEqual(a.len, a_seen);
    return out.items;
}

test "diff_files edit script rebuilds the second file and is minimal" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const cases = [_][2][]const []const u8{
        .{ &.{ "a", "b", "c", "a", "b", "b", "a" }, &.{ "c", "b", "a", "b", "a", "c" } },
        .{ &.{}, &.{ "x", "y" } },
        .{ &.{ "x", "y" }, &.{} },
        .{ &.{ "same", "same" }, &.{ "same", "same" } },
        .{ &.{ "1", "2", "3", "4", "5" }, &.{ "1", "two", "3", "4", "five", "6" } },
    };
    const expected_edits = [_]usize{ 5, 2, 2, 0, 5 };
    for (cases, expected_edits) |case, edits| {
        const ops = try diffLines(arena, case[0], case[1]);
        const rebuilt = try applyOps(arena, case[0], case[1], ops);
        try std.testing.expectEqual(case[1].len, rebuilt.len);
        for (case[1], rebuilt) |want, got| try std.testing.expectEqualStrings(want, got);
        var count: usize = 0;
        for (ops) |op| count += @intFromBool(op.kind != .equal);
        try std.testing.expectEqual(edits, count);
    }
}

test "diff_files writes unified hunks with context, and compares with given text" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try common.testWriteFile(&tmp, "outside.txt", "secret\n");
    try tmp.dir.createDirPath(std.testing.io, "ws");
    const root = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(root);
    const workspace = try std.Io.Dir.path.join(alloc, &.{ root, "ws" });
    defer alloc.free(workspace);
    try common.testWriteFile(&tmp, "ws/old.txt", "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n");
    try common.testWriteFile(&tmp, "ws/new.txt", "one\ntwo\nTHREE\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\n");
    try common.testWriteFile(&tmp, "ws/crlf.txt", "one\r\ntwo\r\n");

    const files = try common.testRun(workspace, decode, call, "{\"path\":\"old.txt\",\"other_path\":\"new.txt\",\"context_lines\":1}");
    defer files.deinit(alloc);
    try std.testing.expectEqualStrings(
        \\[diff] old.txt -> new.txt: 2 hunks, +2 -1 lines
        \\--- old.txt
        \\+++ new.txt
        \\@@ -2,3 +2,3 @@
        \\ two
        \\-three
        \\+THREE
        \\ four
        \\@@ -10,1 +10,2 @@
        \\ ten
        \\+eleven
        \\
    , files.success);

    const text = try common.testRun(workspace, decode, call, "{\"path\":\"crlf.txt\",\"text\":\"one\\ntwo\\n\"}");
    defer text.deinit(alloc);
    try std.testing.expectEqualStrings("[diff] crlf.txt and (given text) have the same lines; they differ only in line endings or a final newline\n", text.success);

    const same = try common.testRun(workspace, decode, call, "{\"path\":\"old.txt\",\"other_path\":\"old.txt\"}");
    defer same.deinit(alloc);
    try std.testing.expectEqualStrings("[diff] old.txt and old.txt are identical\n", same.success);

    const both = try common.testRun(workspace, decode, call, "{\"path\":\"old.txt\",\"other_path\":\"new.txt\",\"text\":\"x\"}");
    defer both.deinit(alloc);
    try std.testing.expect(std.mem.startsWith(u8, both.failure, "diff_files needs exactly one of"));

    const outside = try common.testRun(workspace, decode, call, "{\"path\":\"old.txt\",\"other_path\":\"../outside.txt\"}");
    defer outside.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, outside.failure, "reads only inside the workspace") != null);
}
