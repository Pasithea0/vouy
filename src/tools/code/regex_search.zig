//! `regex_search`: search file contents with a regular expression, for what
//! grep_files' literal text cannot say, such as `fn \w+Alloc\(` or
//! `TODO|FIXME`. It lists the same files grep_files and glob_files do
//! (`tool_files.list`: git's ignore rules in a repository, the usual build
//! and dependency folders outside one) and matches each line with vouy's
//! linear-time regex engine (`src/core/regex/regex.zig`), so no pattern can
//! hang a search.

const std = @import("std");
const common = @import("common.zig");
const glob_pattern = @import("../../core/workspace/glob_pattern.zig");
const io_mod = @import("../../core/shared/io.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const regex = @import("../../core/regex/regex.zig");
const text_utils = @import("../../core/shared/text_utils.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");
const tool_files = @import("../../core/workspace/tool_files.zig");

const Allocator = std.mem.Allocator;
const tool_name = "regex_search";

/// Files larger than this are skipped, and counted in the result.
const max_file_bytes: usize = 2 * 1024 * 1024;

pub const Mode = enum { matches, files_with_matches, count };

pub const Input = struct {
    pattern: []u8,
    path: []u8,
    include: ?[]u8 = null,
    case_insensitive: bool = false,
    mode: Mode = .matches,
    head_limit: ?usize = null,
    offset: usize = 0,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.pattern);
        alloc.free(self.path);
        if (self.include) |include| alloc.free(include);
        self.* = .{ .pattern = &.{}, .path = &.{} };
    }
};

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = tool_name };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const object = parsed.value.object;
    const pattern = args.requiredString(object, "pattern") catch |err| return .{ .failure = try args.takeFailure(err) };
    const path = args.optionalString(object, "path") catch |err| return .{ .failure = try args.takeFailure(err) };
    const include = args.optionalString(object, "include") catch |err| return .{ .failure = try args.takeFailure(err) };
    const raw_mode = args.optionalString(object, "mode") catch |err| return .{ .failure = try args.takeFailure(err) };
    if (pattern.len == 0) return .{ .failure = try ctx.allocator.dupe(u8, "regex_search field \"pattern\" must not be empty") };
    const mode: Mode = if (raw_mode) |raw| std.meta.stringToEnum(Mode, raw) orelse {
        return .{ .failure = try ctx.allocator.dupe(u8, "regex_search field \"mode\" must be one of matches, files_with_matches, count") };
    } else .matches;
    const case_insensitive = switch (object.get("case_insensitive") orelse std.json.Value.null) {
        .null => false,
        .bool => |value| value,
        else => return .{ .failure = try ctx.allocator.dupe(u8, "regex_search field \"case_insensitive\" must be a boolean") },
    };
    const head_limit = switch (try nonNegativeInt(ctx, object, "head_limit")) {
        .failure => |body| return .{ .failure = body },
        .value => |value| value,
    };
    if (head_limit != null and head_limit.? == 0) return .{ .failure = try ctx.allocator.dupe(u8, "regex_search field \"head_limit\" must be at least 1") };
    const offset = switch (try nonNegativeInt(ctx, object, "offset")) {
        .failure => |body| return .{ .failure = body },
        .value => |value| value orelse 0,
    };

    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    const owned_pattern = try ctx.allocator.dupe(u8, pattern);
    errdefer ctx.allocator.free(owned_pattern);
    const owned_path = try ctx.allocator.dupe(u8, if (path) |value| (if (value.len == 0) "." else value) else ".");
    errdefer ctx.allocator.free(owned_path);
    const owned_include = if (include) |value| (if (value.len == 0) null else try ctx.allocator.dupe(u8, value)) else null;
    input.* = .{
        .pattern = owned_pattern,
        .path = owned_path,
        .include = owned_include,
        .case_insensitive = case_insensitive,
        .mode = mode,
        .head_limit = head_limit,
        .offset = offset,
    };
    return .{ .input = .{ .ptr = input, .deinit_fn = inputDeinit } };
}

const IntField = union(enum) { value: ?usize, failure: []u8 };

fn nonNegativeInt(ctx: tool_dispatch.DispatchContext, object: std.json.ObjectMap, key: []const u8) Allocator.Error!IntField {
    const value = object.get(key) orelse return .{ .value = null };
    return switch (value) {
        .null => .{ .value = null },
        .integer => |number| if (number < 0)
            .{ .failure = try ctx.allocator.print("regex_search field \"{s}\" must not be negative", .{key}) }
        else
            .{ .value = @intCast(number) },
        else => .{ .failure = try ctx.allocator.print("regex_search field \"{s}\" must be an integer", .{key}) },
    };
}

fn inputDeinit(ptr: *anyopaque, alloc: Allocator) void {
    const input: *Input = @ptrCast(@alignCast(ptr));
    input.deinit(alloc);
    alloc.destroy(input);
}

/// Checks the pattern before the call is admitted, so a bad one costs no scan.
pub fn validate(ctx: tool_dispatch.DispatchContext, erased: tool_dispatch.ToolInput) tool_dispatch.DispatchError!?[]u8 {
    const input = erased.as(Input);
    if (input.pattern.len > regex.max_pattern_bytes) {
        return try ctx.allocator.print("regex_search field \"pattern\" must be at most {d} bytes", .{regex.max_pattern_bytes});
    }
    if (regex.diagnose(input.pattern)) |problem| return try invalidPatternMessage(ctx.allocator, input.pattern, problem);
    return null;
}

fn invalidPatternMessage(alloc: Allocator, pattern: []const u8, problem: regex.Problem) Allocator.Error![]u8 {
    const end = @min(pattern.len, problem.offset +| @max(problem.len, 1));
    const start = @min(problem.offset, end);
    const hint = switch (problem.kind) {
        .inline_flag => "Inline flags are not supported; pass case_insensitive=true instead.",
        .word_boundary => "\\b is not supported; use a class such as [^A-Za-z0-9_] or drop it.",
        .counted_repeat => "{n} bounds are not supported; repeat the atom, such as [0-9][0-9] for [0-9]{2}.",
        .lookaround => "Lookaround is not supported; match the text you want directly.",
        .backreference => "Backreferences are not supported.",
        .unmatched_close => "This ) has no matching (; escape it as \\) to match it literally.",
        .unclosed_group => "This ( is never closed; close it or escape it as \\(.",
        .unclosed_class => "This [ is never closed; close it or escape it as \\[.",
        .dangling_quantifier => "There is nothing before this to repeat; escape it with a backslash to match it literally.",
        .other => "Escape a literal ( ) [ ] { } * + ? . | ^ $ or \\ with a backslash.",
    };
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    out.writer.print("regex_search field \"pattern\" is not a supported regex at byte {d} (\"{f}\"). {s} Supported: literals, . ^ $ ( ) (?:) | * + ? and lazy forms, [...] classes, \\d \\w \\s \\D \\W \\S.", .{
        problem.offset,
        text_utils.terminalSafe(pattern[start..end]),
        hint,
    }) catch return error.OutOfMemory;
    return out.toOwnedSlice();
}

/// `pattern` with ASCII letters lowered, except the letter of an escape such
/// as `\D`, so it matches lowered text.
pub fn lowerPattern(alloc: Allocator, pattern: []const u8) Allocator.Error![]u8 {
    const out = try alloc.dupe(u8, pattern);
    var index: usize = 0;
    while (index < out.len) : (index += 1) {
        if (out[index] == '\\') {
            index += 1;
            continue;
        }
        out[index] = std.ascii.toLower(out[index]);
    }
    return out;
}

const Hit = struct {
    path: []const u8,
    line_number: usize,
    line: []const u8,
};

const Scan = struct {
    hits: std.ArrayList(Hit) = .empty,
    /// Every match, past the ones kept too.
    total_matches: usize = 0,
    files_with_matches: std.ArrayList([]const u8) = .empty,
    files_searched: usize = 0,
    skipped_large: usize = 0,
    skipped_binary: usize = 0,
    cancelled: bool = false,
};

pub fn call(ctx: tool_dispatch.DispatchContext, erased: tool_dispatch.ToolInput) tool_dispatch.DispatchError!tool_dispatch.ToolResult {
    const input = erased.as(Input);
    if (try validate(ctx, erased)) |failure| return .{ .failure = failure };

    var arena_state = common.callArena(ctx);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    const root = switch (try common.resolveWorkspaceEntry(ctx, arena, tool_name, input.path)) {
        .failure => |body| return .{ .failure = body },
        .absolute => |value| value,
    };
    const effective_pattern = if (input.case_insensitive) try lowerPattern(arena, input.pattern) else input.pattern;
    var compiled = regex.compile(arena, effective_pattern) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        error.PatternTooLong => return .{ .failure = try ctx.allocator.print("regex_search field \"pattern\" is too complex; split it into simpler searches", .{}) },
        error.InvalidPattern => return .{ .failure = try invalidPatternMessage(ctx.allocator, input.pattern, regex.diagnose(input.pattern) orelse .{ .kind = .other, .offset = 0, .len = 0 }) },
    };
    defer compiled.deinit(arena);

    var include_pattern: ?glob_pattern.Pattern = null;
    if (input.include) |include| {
        include_pattern = glob_pattern.Pattern.compile(arena, include) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.PatternTooLong => return .{ .failure = try ctx.allocator.print("regex_search field \"include\" must be at most {d} bytes", .{glob_pattern.max_pattern_bytes}) },
        };
    }

    const limit = @min(input.head_limit orelse ctx.max_list_entries, ctx.max_list_entries);
    const keep = input.offset +| limit;
    var scan: Scan = .{};
    var completeness: tool_files.Completeness = .{};

    const is_directory = if (io_mod.statFile(std.Io.Dir.cwd(), root, .{})) |stat| stat.kind == .directory else |_| false;
    if (is_directory) {
        const listing = tool_files.list(ctx.scratch_allocator, arena, ctx.workspace_root, root, .{ .skipped_names = ctx.ignored_list_entries }) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.FileNotFound => return .{ .failure = try common.fail(ctx, "regex_search: no folder at {f}.", .{model_context_encoding.scalar(input.path)}) },
        };
        completeness = .of(listing);
        for (listing.files) |relative| {
            if (cancelled(ctx)) {
                scan.cancelled = true;
                break;
            }
            const absolute = try std.Io.Dir.path.join(arena, &.{ root, relative });
            const shown = try common.displayPath(arena, ctx.workspace_root, absolute);
            if (include_pattern) |pattern| {
                const included = if (pattern.has_path_separator) pattern.matchesPath(shown) else pattern.matchesBasename(std.Io.Dir.path.basename(relative));
                if (!included) continue;
            }
            try searchFile(ctx, arena, &compiled, input, absolute, shown, keep, &scan);
        }
    } else {
        const shown = try common.displayPath(arena, ctx.workspace_root, root);
        try searchFile(ctx, arena, &compiled, input, root, shown, keep, &scan);
    }

    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    render(arena, &out.writer, input, &scan, limit, ctx.max_read_file_line_len) catch return error.OutOfMemory;
    try completeness.writeNotes(&out.writer);
    return .{ .success = try out.toOwnedSlice() };
}

fn cancelled(ctx: tool_dispatch.DispatchContext) bool {
    const flag = ctx.cancel_flag orelse return false;
    return flag.load(.acquire);
}

fn searchFile(
    ctx: tool_dispatch.DispatchContext,
    arena: Allocator,
    compiled: *const regex.Regex,
    input: *const Input,
    absolute: []const u8,
    shown: []const u8,
    keep: usize,
    scan: *Scan,
) Allocator.Error!void {
    var file = io_mod.openExistingReadOnlyRegularFile(std.Io.Dir.cwd(), absolute, .follow) catch return;
    defer file.close(io_mod.getIo());
    // Each file's bytes go back as soon as it is searched; only kept lines stay.
    const content = io_mod.readFileToEnd(ctx.scratch_allocator, &file, max_file_bytes + 1) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        error.StreamTooLong => {
            scan.skipped_large += 1;
            return;
        },
        else => return,
    };
    defer ctx.scratch_allocator.free(content);
    if (!text_utils.isModelSafeText(content)) {
        scan.skipped_binary += 1;
        return;
    }
    scan.files_searched += 1;

    var lowered: std.ArrayList(u8) = .empty;
    defer lowered.deinit(ctx.scratch_allocator);
    var file_matched = false;
    var lines = common.LineIterator{ .text = content };
    var line_number: usize = 0;
    while (lines.next()) |line| {
        line_number += 1;
        const subject = if (input.case_insensitive) blk: {
            lowered.clearRetainingCapacity();
            try lowered.ensureTotalCapacity(ctx.scratch_allocator, line.len);
            for (line) |byte| lowered.appendAssumeCapacity(std.ascii.toLower(byte));
            break :blk lowered.items;
        } else line;
        if (!compiled.matches(subject)) continue;
        if (!file_matched) {
            file_matched = true;
            try scan.files_with_matches.append(arena, shown);
        }
        scan.total_matches += 1;
        if (input.mode == .matches and scan.hits.items.len < keep) {
            const kept_line = line[0..text_utils.utf8BackwardBoundary(line, @max(ctx.max_read_file_line_len, 1) + 1)];
            try scan.hits.append(arena, .{ .path = shown, .line_number = line_number, .line = try arena.dupe(u8, kept_line) });
        }
    }
}

fn render(
    arena: Allocator,
    writer: *std.Io.Writer,
    input: *const Input,
    scan: *const Scan,
    limit: usize,
    max_line_len: usize,
) error{ OutOfMemory, WriteFailed }!void {
    const pattern = text_utils.terminalSafe(input.pattern);
    switch (input.mode) {
        .count => try writer.print("[regex] {d} matches in {d} files for {f} ({d} files searched)\n", .{ scan.total_matches, scan.files_with_matches.items.len, pattern, scan.files_searched }),
        .files_with_matches => {
            const files = scan.files_with_matches.items;
            const start = @min(input.offset, files.len);
            const end = @min(start +| limit, files.len);
            if (files.len == 0) {
                try writer.print("[regex] no files match {f} ({d} files searched)\n", .{ pattern, scan.files_searched });
            } else {
                try writer.print("[regex] {d} files match {f}{s}\n", .{ files.len, pattern, if (start > 0 or end < files.len) " (paged)" else "" });
            }
            for (files[start..end]) |file| try writer.print(" - {f}\n", .{text_utils.terminalSafe(file)});
            if (end < files.len) try writer.print("... more files available; use offset {d} to continue\n", .{end});
        },
        .matches => {
            const hits = scan.hits.items;
            const start = @min(input.offset, hits.len);
            const end = @min(start +| limit, hits.len);
            if (scan.total_matches == 0) {
                try writer.print("[regex] no matches for {f} ({d} files searched)\n", .{ pattern, scan.files_searched });
            } else if (start == 0 and end == scan.total_matches) {
                try writer.print("[regex] {d} matches for {f}\n", .{ scan.total_matches, pattern });
            } else {
                try writer.print("[regex] {d} matches for {f} (showing {d}-{d})\n", .{ scan.total_matches, pattern, start + 1, end });
            }
            for (hits[start..end]) |hit| {
                try writer.print(" - {f}:{d}: ", .{ text_utils.terminalSafe(hit.path), hit.line_number });
                try common.writeClipped(arena, writer, hit.line, max_line_len);
            }
            if (end < scan.total_matches) try writer.print("... more matches available; use offset {d} to continue\n", .{end});
        },
    }
    if (scan.skipped_large > 0) try writer.print("... skipped {d} file{s} over {d} MiB\n", .{ scan.skipped_large, if (scan.skipped_large == 1) "" else "s", max_file_bytes / (1024 * 1024) });
    if (scan.skipped_binary > 0) try writer.print("... skipped {d} binary or non-UTF-8 file{s}\n", .{ scan.skipped_binary, if (scan.skipped_binary == 1) "" else "s" });
    if (scan.cancelled) try writer.writeAll("... stopped early: the turn was cancelled\n");
}

pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

test "regex_search lowers a pattern but keeps escape letters" {
    const lowered = try lowerPattern(std.testing.allocator, "Foo\\D[A-Z]\\W");
    defer std.testing.allocator.free(lowered);
    try std.testing.expectEqualStrings("foo\\D[a-z]\\W", lowered);
}

test "regex_search finds regex matches across files, honors include, case, modes, and paging" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);
    try common.testWriteFile(&tmp, "src/a.zig", "fn readAlloc() void {}\nfn write() void {}\r\nfn openAlloc() void {}\n");
    try common.testWriteFile(&tmp, "src/b.ts", "// TODO: fix\nconst x = 1;\n");
    try common.testWriteFile(&tmp, "notes.md", "todo later\n");

    const all = try common.testRun(workspace, decode, call, "{\"pattern\":\"fn \\\\w+Alloc\\\\(\"}");
    defer all.deinit(alloc);
    try std.testing.expectEqualStrings(
        "[regex] 2 matches for fn \\w+Alloc\\(\n - src/a.zig:1: fn readAlloc() void {}\n - src/a.zig:3: fn openAlloc() void {}\n",
        all.success,
    );

    const ci = try common.testRun(workspace, decode, call, "{\"pattern\":\"^(//\\\\s*)?TODO\",\"case_insensitive\":true,\"mode\":\"files_with_matches\"}");
    defer ci.deinit(alloc);
    try std.testing.expectEqualStrings("[regex] 2 files match ^(//\\s*)?TODO\n - notes.md\n - src/b.ts\n", ci.success);

    const included = try common.testRun(workspace, decode, call, "{\"pattern\":\"TODO\",\"include\":\"*.ts\",\"mode\":\"count\"}");
    defer included.deinit(alloc);
    try std.testing.expectEqualStrings("[regex] 1 matches in 1 files for TODO (1 files searched)\n", included.success);

    const paged = try common.testRun(workspace, decode, call, "{\"pattern\":\"^fn\",\"path\":\"src/a.zig\",\"head_limit\":1,\"offset\":1}");
    defer paged.deinit(alloc);
    try std.testing.expectEqualStrings(
        "[regex] 3 matches for ^fn (showing 2-2)\n - src/a.zig:2: fn write() void {}\n... more matches available; use offset 2 to continue\n",
        paged.success,
    );
}

test "regex_search says that it skipped a file over its limit" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);
    const big = try alloc.alloc(u8, max_file_bytes + 1);
    defer alloc.free(big);
    @memset(big, 'a');
    try common.testWriteFile(&tmp, "big.txt", big);
    const result = try common.testRun(workspace, decode, call, "{\"pattern\":\"a+\"}");
    defer result.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, result.success, "... skipped 1 file over 2 MiB") != null);
}

test "regex_search explains unsupported patterns and bad arguments" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);

    const bounded = try common.testRun(workspace, decode, call, "{\"pattern\":\"a{2}\"}");
    defer bounded.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, bounded.failure, "bounds are not supported") != null);

    const flag = try common.testRun(workspace, decode, call, "{\"pattern\":\"(?i)x\"}");
    defer flag.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, flag.failure, "case_insensitive=true") != null);

    const mode = try common.testRun(workspace, decode, call, "{\"pattern\":\"x\",\"mode\":\"lines\"}");
    defer mode.deinit(alloc);
    try std.testing.expectEqualStrings("regex_search field \"mode\" must be one of matches, files_with_matches, count", mode.failure);

    const negative = try common.testRun(workspace, decode, call, "{\"pattern\":\"x\",\"offset\":-1}");
    defer negative.deinit(alloc);
    try std.testing.expectEqualStrings("regex_search field \"offset\" must not be negative", negative.failure);

    const none = try common.testRun(workspace, decode, call, "{\"pattern\":\"zzz\"}");
    defer none.deinit(alloc);
    try std.testing.expectEqualStrings("[regex] no matches for zzz (0 files searched)\n", none.success);
}
