//! `git_history`: the commits that touched a file or folder, or who last
//! changed a range of lines. It runs git only through `safe_git`, which turns
//! off the programs a repository's config can name, so it needs no approval.

const std = @import("std");
const common = @import("common.zig");
const io_mod = @import("../../core/shared/io.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const safe_git = @import("../../core/shell_command/safe_git.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");

const Allocator = std.mem.Allocator;
const tool_name = "git_history";

const default_commits: usize = 20;
const max_commits: usize = 200;
const default_lines: usize = 40;
const max_lines: usize = 400;
const max_line_bytes: usize = 240;
const git_timeout_ms: i64 = 20_000;

pub const Input = struct {
    path: []u8,
    start_line: ?usize,
    /// Commits in a log, lines in a blame.
    limit: ?usize,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.path);
        self.path = &.{};
    }
};

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = tool_name };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const object = parsed.value.object;
    const path = args.optionalString(object, "path") catch |err| return .{ .failure = try args.takeFailure(err) };
    var numbers: [2]?usize = .{ null, null };
    inline for (.{ "start_line", "limit" }, 0..) |key, index| {
        switch (object.get(key) orelse std.json.Value.null) {
            .null => {},
            .integer => |value| {
                if (value < 1) return .{ .failure = try ctx.allocator.dupe(u8, "git_history field \"" ++ key ++ "\" must be at least 1") };
                numbers[index] = @intCast(value);
            },
            else => return .{ .failure = try ctx.allocator.dupe(u8, "git_history field \"" ++ key ++ "\" must be an integer") },
        }
    }
    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    input.* = .{ .path = try ctx.allocator.dupe(u8, path orelse "."), .start_line = numbers[0], .limit = numbers[1] };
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

    const absolute = switch (try common.resolveWorkspaceEntry(ctx, arena, tool_name, input.path)) {
        .failure => |body| return .{ .failure = body },
        .absolute => |value| value,
    };
    const shown = model_context_encoding.scalar(try common.displayPath(arena, ctx.workspace_root, absolute));
    const is_directory = if (io_mod.statFile(std.Io.Dir.cwd(), absolute, .{})) |stat| stat.kind == .directory else |_| false;
    if (is_directory and input.start_line != null) {
        return .{ .failure = try common.fail(ctx, "git_history: {f} is a folder. start_line needs a file.", .{shown}) };
    }
    const cwd = if (is_directory) absolute else std.Io.Dir.path.dirname(absolute) orelse absolute;
    const target = if (is_directory) "." else std.Io.Dir.path.basename(absolute);

    const limits: safe_git.Limits = .{ .timeout_ms = git_timeout_ms, .max_stdout = 1024 * 1024, .cancel = ctx.cancel_flag };
    const ready = switch (try safe_git.prepareWithin(arena, cwd, limits)) {
        .ready => |value| value,
        .refused => |reason| return .{ .failure = try refusal(ctx, reason) },
    };
    if (ready.git_dir == null) return .{ .failure = try common.fail(ctx, "git_history: {f} is not in a git repository.", .{shown}) };

    var args: std.ArrayList([]const u8) = .empty;
    const blame = input.start_line != null;
    if (input.start_line) |start| {
        try args.appendSlice(arena, &.{ "--date=short", "-L", try arena.print("{d},+{d}", .{ start, @min(input.limit orelse default_lines, max_lines) }) });
    } else {
        try args.appendSlice(arena, &.{ "--date=short", "--format=%h %ad %an: %s", try arena.print("--max-count={d}", .{@min(input.limit orelse default_commits, max_commits)}) });
        if (!is_directory) try args.append(arena, "--follow");
    }
    try args.appendSlice(arena, &.{ "--", target });
    const output = switch (try safe_git.runRead(arena, ready, if (blame) .blame else .log, args.items, cwd, limits)) {
        .ok => |stdout| stdout,
        .failed => |failure| return .{ .failure = switch (failure) {
            .timeout => try common.fail(ctx, "git_history: git took longer than {d} seconds on {f}. Try a smaller limit or one file.", .{ @divTrunc(git_timeout_ms, 1000), shown }),
            .cancelled => try ctx.allocator.dupe(u8, "git_history was cancelled"),
            .output_too_large => try common.fail(ctx, "git_history: too much output for {f}. Pass a smaller limit.", .{shown}),
            .exited_nonzero => if (blame)
                try common.fail(ctx, "git_history: git cannot blame {f}. It may not be committed yet, or start_line may be past its end.", .{shown})
            else
                try common.fail(ctx, "git_history: git has no history for {f}. The repository may have no commits yet.", .{shown}),
            else => try common.fail(ctx, "git_history: git could not run ({s}).", .{@tagName(failure)}),
        } },
    };

    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    render(arena, &out.writer, shown, blame, output) catch return error.OutOfMemory;
    return .{ .success = try out.toOwnedSlice() };
}

fn refusal(ctx: tool_dispatch.DispatchContext, reason: safe_git.Refusal) Allocator.Error![]u8 {
    return ctx.allocator.dupe(u8, switch (reason) {
        .git_missing => "git_history: git is not installed in a standard location.",
        .git_too_old => "git_history: the installed git is too old.",
        .timed_out => "git_history: git did not answer in time.",
        .cancelled => "git_history was cancelled",
        else => "git_history: this repository's git config cannot be read safely. Use git in the shell instead.",
    });
}

fn render(arena: Allocator, writer: *std.Io.Writer, shown: anytype, blame: bool, output: []const u8) error{ OutOfMemory, WriteFailed }!void {
    if (output.len == 0) return writer.print("[git] no commits touched {f}\n", .{shown});
    try writer.print("[git] {s} {f}\n", .{ if (blame) "blame of" else "commits to", shown });
    var lines = common.LineIterator{ .text = output };
    while (lines.next()) |line| try common.writeClipped(arena, writer, line, max_line_bytes);
}

pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

fn testGit(workspace: []const u8, argv: []const []const u8) !void {
    const process_group = @import("../../core/shared/process_group.zig");
    var full: std.ArrayList([]const u8) = .empty;
    defer full.deinit(std.testing.allocator);
    try full.appendSlice(std.testing.allocator, &.{ "/usr/bin/git", "-c", "user.name=Ada", "-c", "user.email=ada@example.com", "-c", "commit.gpgsign=false" });
    try full.appendSlice(std.testing.allocator, argv);
    const result = try process_group.runChild(std.testing.allocator, io_mod.getIo(), .{ .argv = full.items, .cwd = .{ .path = workspace } });
    std.testing.allocator.free(result.stdout);
    std.testing.allocator.free(result.stderr);
    if (result.term != .exited or result.term.exited != 0) return error.SkipZigTest;
}

test "git_history lists commits, blames lines, and explains a folder without git" {
    if (comptime @import("builtin").target.os.tag == .windows) return error.SkipZigTest;
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);
    try common.testWriteFile(&tmp, "a [1].txt", "one\ntwo\n");
    try testGit(workspace, &.{ "init", "-q" });
    try testGit(workspace, &.{ "add", "-A" });
    try testGit(workspace, &.{ "commit", "-q", "-m", "first change" });
    try common.testWriteFile(&tmp, "b.txt", "x\n");
    try testGit(workspace, &.{ "add", "-A" });
    try testGit(workspace, &.{ "commit", "-q", "-m", "second change" });

    // The brackets are literal, not a pathspec pattern.
    const log = try common.testRun(workspace, decode, call, "{\"path\":\"a [1].txt\"}");
    defer log.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, log.success, "Ada: first change") != null);
    try std.testing.expect(std.mem.find(u8, log.success, "second change") == null);

    const all = try common.testRun(workspace, decode, call, "{\"limit\":1}");
    defer all.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, all.success, "second change") != null);
    try std.testing.expect(std.mem.find(u8, all.success, "first change") == null);

    const blame = try common.testRun(workspace, decode, call, "{\"path\":\"a [1].txt\",\"start_line\":2,\"limit\":1}");
    defer blame.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, blame.success, "two") != null);
    try std.testing.expect(std.mem.find(u8, blame.success, "one") == null);

    const past = try common.testRun(workspace, decode, call, "{\"path\":\"b.txt\",\"start_line\":99}");
    defer past.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, past.failure, "past its end") != null);

    const zero = try common.testRun(workspace, decode, call, "{\"start_line\":0}");
    defer zero.deinit(alloc);
    try std.testing.expectEqualStrings("git_history field \"start_line\" must be at least 1", zero.failure);
}
