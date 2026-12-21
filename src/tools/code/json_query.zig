//! `json_query`: read one value out of a JSON file by path, such as
//! `scripts.build` in package.json or `compilerOptions.paths` in tsconfig, or
//! check that a file is valid JSON and say where it breaks. Files with `//`
//! and `/* */` comments or trailing commas (tsconfig, VS Code settings) are
//! read as JSON with comments.

const std = @import("std");
const common = @import("common.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");

const Allocator = std.mem.Allocator;
const tool_name = "json_query";

/// The most bytes of a value the result shows.
const max_value_bytes: usize = 24 * 1024;
/// The most keys a "no such key" failure lists.
const max_listed_keys: usize = 40;

pub const Input = struct {
    path: []u8,
    query: []u8,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.path);
        alloc.free(self.query);
        self.* = .{ .path = &.{}, .query = &.{} };
    }
};

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = tool_name };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const object = parsed.value.object;
    const path = args.requiredString(object, "path") catch |err| return .{ .failure = try args.takeFailure(err) };
    const query = args.optionalString(object, "query") catch |err| return .{ .failure = try args.takeFailure(err) };
    if (std.mem.trim(u8, path, " \t\r\n").len == 0) return .{ .failure = try ctx.allocator.dupe(u8, "json_query field \"path\" must name a file") };
    var steps_arena = std.heap.ArenaAllocator.init(ctx.scratch_allocator);
    defer steps_arena.deinit();
    if (parseQuery(steps_arena.allocator(), query orelse "")) |_| {} else |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        error.InvalidQuery => return .{ .failure = try ctx.allocator.dupe(u8, "json_query field \"query\" must be a path such as a.b[0].c, [\"key.with.dots\"], or empty for the whole file") },
    }
    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    const owned_path = try ctx.allocator.dupe(u8, path);
    errdefer ctx.allocator.free(owned_path);
    input.* = .{ .path = owned_path, .query = try ctx.allocator.dupe(u8, query orelse "") };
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

pub const Step = union(enum) {
    key: []const u8,
    index: usize,
};

/// Reads `a.b[0].c`, `$.a`, `.a`, `a["x.y"]`, and `a[-1]`-free paths. An
/// empty query is the whole document.
pub fn parseQuery(arena: Allocator, raw: []const u8) error{ OutOfMemory, InvalidQuery }![]Step {
    var steps: std.ArrayList(Step) = .empty;
    var query = std.mem.trim(u8, raw, " \t\r\n");
    if (std.mem.startsWith(u8, query, "$")) query = query[1..];
    var index: usize = 0;
    if (index < query.len and query[index] == '.') index += 1;
    while (index < query.len) {
        switch (query[index]) {
            '[' => {
                index += 1;
                if (index < query.len and (query[index] == '"' or query[index] == '\'')) {
                    const quote = query[index];
                    var key: std.ArrayList(u8) = .empty;
                    index += 1;
                    while (index < query.len and query[index] != quote) : (index += 1) {
                        if (query[index] == '\\' and index + 1 < query.len) index += 1;
                        try key.append(arena, query[index]);
                    }
                    if (index + 1 >= query.len or query[index + 1] != ']') return error.InvalidQuery;
                    index += 2;
                    try steps.append(arena, .{ .key = key.items });
                } else {
                    const close = std.mem.findScalarPos(u8, query, index, ']') orelse return error.InvalidQuery;
                    const number = std.fmt.parseInt(usize, std.mem.trim(u8, query[index..close], " "), 10) catch return error.InvalidQuery;
                    try steps.append(arena, .{ .index = number });
                    index = close + 1;
                }
            },
            '.' => {
                index += 1;
                if (index >= query.len or query[index] == '.' or query[index] == '[') return error.InvalidQuery;
            },
            else => {
                const start = index;
                while (index < query.len and query[index] != '.' and query[index] != '[') index += 1;
                const key = query[start..index];
                // A bare number after a dot, as in `items.0`, reads as an index.
                if (std.fmt.parseInt(usize, key, 10)) |number| {
                    try steps.append(arena, .{ .index = number });
                } else |_| {
                    try steps.append(arena, .{ .key = key });
                }
            },
        }
    }
    return steps.items;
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
    const text = switch (try common.readText(ctx, arena, tool_name, absolute, common.max_source_bytes)) {
        .failure => |body| return .{ .failure = body },
        .text => |value| value,
    };
    const shown = try common.displayPath(arena, ctx.workspace_root, absolute);

    var with_comments = false;
    const root = switch (try parseDocument(arena, text)) {
        .value => |value| value,
        .invalid => |where| blk: {
            const relaxed = try stripCommentsAndTrailingCommas(arena, text);
            switch (try parseDocument(arena, relaxed)) {
                .value => |value| {
                    with_comments = true;
                    break :blk value;
                },
                .invalid => {},
            }
            return .{ .failure = try common.fail(ctx, "json_query: {f} is not valid JSON: {s} at line {d}, column {d}.", .{ model_context_encoding.scalar(shown), where.reason, where.line, where.column }) };
        },
    };

    const steps = parseQuery(arena, input.query) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        error.InvalidQuery => return .{ .failure = try ctx.allocator.dupe(u8, "json_query field \"query\" must be a path such as a.b[0].c") },
    };

    var current = root;
    var walked: std.Io.Writer.Allocating = .init(arena);
    walked.writer.writeByte('$') catch return error.OutOfMemory;
    for (steps) |step| {
        switch (step) {
            .key => |key| {
                if (current != .object) {
                    return .{ .failure = try common.fail(ctx, "json_query: {f} is {s}, not an object, so it has no key {f}.", .{ model_context_encoding.scalar(walked.written()), typeName(current), model_context_encoding.scalar(key) }) };
                }
                current = current.object.get(key) orelse {
                    return .{ .failure = try missingKey(ctx, arena, walked.written(), key, current.object) };
                };
                writeStep(&walked.writer, step) catch return error.OutOfMemory;
            },
            .index => |position| {
                if (current != .array) {
                    return .{ .failure = try common.fail(ctx, "json_query: {f} is {s}, not an array, so it has no item [{d}].", .{ model_context_encoding.scalar(walked.written()), typeName(current), position }) };
                }
                if (position >= current.array.items.len) {
                    return .{ .failure = try common.fail(ctx, "json_query: {f} has {d} items, so it has no item [{d}].", .{ model_context_encoding.scalar(walked.written()), current.array.items.len, position }) };
                }
                current = current.array.items[position];
                writeStep(&walked.writer, step) catch return error.OutOfMemory;
            },
        }
    }

    const rendered = std.json.Stringify.valueAlloc(arena, current, .{ .whitespace = .indent_2 }) catch return error.OutOfMemory;
    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    const w = &out.writer;
    w.print("[json] {s} {s} = {s}", .{ shown, walked.written(), typeName(current) }) catch return error.OutOfMemory;
    switch (current) {
        .object => |object| w.print(" with {d} keys", .{object.count()}) catch return error.OutOfMemory,
        .array => |array| w.print(" with {d} items", .{array.items.len}) catch return error.OutOfMemory,
        else => {},
    }
    if (with_comments) w.writeAll(" (read as JSON with comments)") catch return error.OutOfMemory;
    w.writeByte('\n') catch return error.OutOfMemory;
    if (rendered.len <= max_value_bytes) {
        w.writeAll(rendered) catch return error.OutOfMemory;
        w.writeByte('\n') catch return error.OutOfMemory;
    } else {
        const cut = @import("../../core/shared/text_utils.zig").utf8BackwardBoundary(rendered, max_value_bytes);
        w.writeAll(rendered[0..cut]) catch return error.OutOfMemory;
        w.print("\n... cut at {d} KiB of {d} KiB; query a narrower path to see the rest.\n", .{ max_value_bytes / 1024, rendered.len / 1024 }) catch return error.OutOfMemory;
    }
    return .{ .success = try out.toOwnedSlice() };
}

fn writeStep(writer: *std.Io.Writer, step: Step) std.Io.Writer.Error!void {
    switch (step) {
        .index => |position| try writer.print("[{d}]", .{position}),
        .key => |key| {
            const plain = key.len > 0 and for (key) |byte| {
                if (!(std.ascii.isAlphanumeric(byte) or byte == '_' or byte == '-' or byte == '$')) break false;
            } else true;
            if (plain) {
                try writer.print(".{s}", .{key});
            } else {
                try writer.writeByte('[');
                try std.json.Stringify.encodeJsonString(key, .{}, writer);
                try writer.writeByte(']');
            }
        },
    }
}

fn missingKey(ctx: tool_dispatch.DispatchContext, arena: Allocator, at: []const u8, key: []const u8, object: std.json.ObjectMap) Allocator.Error![]u8 {
    var keys: std.Io.Writer.Allocating = .init(arena);
    var listed: usize = 0;
    var iterator = object.iterator();
    while (iterator.next()) |entry| {
        if (listed == max_listed_keys) {
            keys.writer.print(", and {d} more", .{object.count() - listed}) catch return error.OutOfMemory;
            break;
        }
        if (listed > 0) keys.writer.writeAll(", ") catch return error.OutOfMemory;
        keys.writer.writeAll(entry.key_ptr.*) catch return error.OutOfMemory;
        listed += 1;
    }
    if (listed == 0) {
        return common.fail(ctx, "json_query: {f} has no key {f}; it is an empty object.", .{ model_context_encoding.scalar(at), model_context_encoding.scalar(key) });
    }
    return common.fail(ctx, "json_query: {f} has no key {f}. Its keys: {f}", .{ model_context_encoding.scalar(at), model_context_encoding.scalar(key), model_context_encoding.scalar(keys.written()) });
}

fn typeName(value: std.json.Value) []const u8 {
    return switch (value) {
        .null => "null",
        .bool => "a boolean",
        .integer, .float, .number_string => "a number",
        .string => "a string",
        .array => "an array",
        .object => "an object",
    };
}

const Where = struct { reason: []const u8, line: u64, column: u64 };
const Parsed = union(enum) { value: std.json.Value, invalid: Where };

fn parseDocument(arena: Allocator, text: []const u8) Allocator.Error!Parsed {
    const body = if (std.mem.startsWith(u8, text, "\xEF\xBB\xBF")) text[3..] else text;
    var scanner = std.json.Scanner.initCompleteInput(arena, body);
    defer scanner.deinit();
    var diagnostics: std.json.Diagnostics = .{};
    scanner.enableDiagnostics(&diagnostics);
    const value = std.json.parseFromTokenSourceLeaky(std.json.Value, arena, &scanner, .{
        .duplicate_field_behavior = .use_last,
        .max_value_len = std.json.default_max_value_len,
    }) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return .{ .invalid = .{
            .reason = switch (err) {
                error.UnexpectedEndOfInput => "the file ends early",
                error.SyntaxError => "unexpected character",
                error.ValueTooLong => "a value is too long",
                else => "it cannot be parsed",
            },
            .line = diagnostics.getLine(),
            .column = diagnostics.getColumn(),
        } },
    };
    return .{ .value = value };
}

/// `text` with `//` and `/* */` comments blanked and trailing commas before
/// `}` or `]` removed, outside strings. Line breaks stay, so a later error
/// still names the right line.
pub fn stripCommentsAndTrailingCommas(arena: Allocator, text: []const u8) Allocator.Error![]u8 {
    const out = try arena.dupe(u8, text);
    // Comments first, so a comma before a comment before `}` is trailing too.
    var index: usize = 0;
    while (index < out.len) {
        if (out[index] == '"') {
            index = stringEnd(out, index);
        } else if (out[index] == '/' and index + 1 < out.len and out[index + 1] == '/') {
            while (index < out.len and out[index] != '\n') : (index += 1) out[index] = ' ';
        } else if (out[index] == '/' and index + 1 < out.len and out[index + 1] == '*') {
            const close = std.mem.findPos(u8, out, index + 2, "*/") orelse out.len - 2;
            const end = @min(close + 2, out.len);
            for (out[index..end]) |*byte| {
                if (byte.* != '\n') byte.* = ' ';
            }
            index = end;
        } else index += 1;
    }
    index = 0;
    while (index < out.len) {
        if (out[index] == '"') {
            index = stringEnd(out, index);
            continue;
        }
        if (out[index] == ',') {
            var look = index + 1;
            while (look < out.len and std.ascii.isWhitespace(out[look])) look += 1;
            if (look < out.len and (out[look] == '}' or out[look] == ']')) out[index] = ' ';
        }
        index += 1;
    }
    return out;
}

/// The index just past the string that opens at `start`.
fn stringEnd(text: []const u8, start: usize) usize {
    var index = start + 1;
    while (index < text.len) : (index += 1) {
        if (text[index] == '\\') {
            index += 1;
            continue;
        }
        if (text[index] == '"') return index + 1;
    }
    return text.len;
}

pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

test "json_query parses dotted, bracketed, and numeric paths" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const steps = try parseQuery(arena, "$.scripts[\"build:prod\"].args[2].x.0");
    try std.testing.expectEqual(@as(usize, 6), steps.len);
    try std.testing.expectEqualStrings("scripts", steps[0].key);
    try std.testing.expectEqualStrings("build:prod", steps[1].key);
    try std.testing.expectEqualStrings("args", steps[2].key);
    try std.testing.expectEqual(@as(usize, 2), steps[3].index);
    try std.testing.expectEqualStrings("x", steps[4].key);
    try std.testing.expectEqual(@as(usize, 0), steps[5].index);
    try std.testing.expectEqual(@as(usize, 0), (try parseQuery(arena, "")).len);
    try std.testing.expectError(error.InvalidQuery, parseQuery(arena, "a..b"));
    try std.testing.expectError(error.InvalidQuery, parseQuery(arena, "a[x]"));
    try std.testing.expectError(error.InvalidQuery, parseQuery(arena, "a[\"open"));
}

test "json_query strips comments and trailing commas outside strings" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const stripped = try stripCommentsAndTrailingCommas(arena_state.allocator(), "{\"a\": \"//x\", // c\n \"b\": [1,], /* d */}");
    try std.testing.expectEqualStrings("{\"a\": \"//x\",     \n \"b\": [1 ]         }", stripped);
}

test "json_query returns values, reports missing keys, and locates syntax errors" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);
    try common.testWriteFile(&tmp, "package.json", "{\"name\":\"app\",\"scripts\":{\"build\":\"zig build\",\"test\":\"bun test\"},\"files\":[\"a\",\"b\"]}");
    try common.testWriteFile(&tmp, "tsconfig.json", "{\n  // comment\n  \"compilerOptions\": {\"strict\": true,},\n}\n");
    try common.testWriteFile(&tmp, "bad.json", "{\n  \"a\": 1,\n  \"b\" 2\n}\n");

    const build = try common.testRun(workspace, decode, call, "{\"path\":\"package.json\",\"query\":\"scripts.build\"}");
    defer build.deinit(alloc);
    try std.testing.expectEqualStrings("[json] package.json $.scripts.build = a string\n\"zig build\"\n", build.success);

    const item = try common.testRun(workspace, decode, call, "{\"path\":\"package.json\",\"query\":\"files[1]\"}");
    defer item.deinit(alloc);
    try std.testing.expectEqualStrings("[json] package.json $.files[1] = a string\n\"b\"\n", item.success);

    const scripts = try common.testRun(workspace, decode, call, "{\"path\":\"package.json\",\"query\":\"scripts\"}");
    defer scripts.deinit(alloc);
    try std.testing.expectEqualStrings("[json] package.json $.scripts = an object with 2 keys\n{\n  \"build\": \"zig build\",\n  \"test\": \"bun test\"\n}\n", scripts.success);

    const missing = try common.testRun(workspace, decode, call, "{\"path\":\"package.json\",\"query\":\"scripts.lint\"}");
    defer missing.deinit(alloc);
    try std.testing.expectEqualStrings("json_query: $.scripts has no key lint. Its keys: build, test", missing.failure);

    const range = try common.testRun(workspace, decode, call, "{\"path\":\"package.json\",\"query\":\"files[5]\"}");
    defer range.deinit(alloc);
    try std.testing.expectEqualStrings("json_query: $.files has 2 items, so it has no item [5].", range.failure);

    const relaxed = try common.testRun(workspace, decode, call, "{\"path\":\"tsconfig.json\",\"query\":\"compilerOptions.strict\"}");
    defer relaxed.deinit(alloc);
    try std.testing.expectEqualStrings("[json] tsconfig.json $.compilerOptions.strict = a boolean (read as JSON with comments)\ntrue\n", relaxed.success);

    const bad = try common.testRun(workspace, decode, call, "{\"path\":\"bad.json\"}");
    defer bad.deinit(alloc);
    try std.testing.expectEqualStrings("json_query: bad.json is not valid JSON: unexpected character at line 3, column 7.", bad.failure);

    const bad_query = try common.testRun(workspace, decode, call, "{\"path\":\"package.json\",\"query\":\"a[\"}");
    defer bad_query.deinit(alloc);
    try std.testing.expect(std.mem.startsWith(u8, bad_query.failure, "json_query field \"query\" must be a path"));
}
