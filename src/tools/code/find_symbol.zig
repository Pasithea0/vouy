//! `find_symbol`: where a function, type, or constant is defined, and where
//! its name is used as a whole word. It lists the files grep_files does and
//! reads definitions by file_outline's line heuristics, so it needs no index
//! or language server. A result is a map, not a proof: a name built at run
//! time, or two symbols with one name, look the same to it.

const std = @import("std");
const common = @import("common.zig");
const file_outline = @import("file_outline.zig");
const io_mod = @import("../../core/shared/io.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const text_utils = @import("../../core/shared/text_utils.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");
const tool_files = @import("../../core/workspace/tool_files.zig");

const Allocator = std.mem.Allocator;
const tool_name = "find_symbol";

const max_file_bytes: usize = 2 * 1024 * 1024;
const max_name_bytes: usize = 256;
/// The most definitions and references listed. All are counted.
const max_definitions: usize = 40;
const max_references: usize = 80;
const max_line_bytes: usize = 200;

pub const Input = struct {
    name: []u8,
    path: []u8,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.name);
        alloc.free(self.path);
        self.* = .{ .name = &.{}, .path = &.{} };
    }
};

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = tool_name };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const raw = args.requiredString(parsed.value.object, "name") catch |err| return .{ .failure = try args.takeFailure(err) };
    const path = args.optionalString(parsed.value.object, "path") catch |err| return .{ .failure = try args.takeFailure(err) };
    const name = lastPart(raw);
    if (name.len == 0 or name.len > max_name_bytes or !isIdentifier(name)) {
        return .{ .failure = try ctx.allocator.dupe(u8, "find_symbol field \"name\" must be one identifier, such as parseConfig. Use grep_files or regex_search for other text.") };
    }
    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    const owned_name = try ctx.allocator.dupe(u8, name);
    errdefer ctx.allocator.free(owned_name);
    input.* = .{ .name = owned_name, .path = try ctx.allocator.dupe(u8, path orelse ".") };
    return .{ .input = .{ .ptr = input, .deinit_fn = inputDeinit } };
}

/// `Foo.bar`, `foo::bar` and `Foo#bar` name `bar`; a call's `()` is dropped.
fn lastPart(raw: []const u8) []const u8 {
    var name = std.mem.trim(u8, raw, " \t\r\n");
    if (std.mem.endsWith(u8, name, "()")) name = name[0 .. name.len - 2];
    return if (std.mem.lastIndexOfAny(u8, name, ".:#")) |index| name[index + 1 ..] else name;
}

fn isIdentifier(name: []const u8) bool {
    for (name) |byte| if (!file_outline.isIdentByte(byte)) return false;
    return !std.ascii.isDigit(name[0]);
}

fn inputDeinit(ptr: *anyopaque, alloc: Allocator) void {
    const input: *Input = @ptrCast(@alignCast(ptr));
    input.deinit(alloc);
    alloc.destroy(input);
}

pub fn validate(_: tool_dispatch.DispatchContext, _: tool_dispatch.ToolInput) tool_dispatch.DispatchError!?[]u8 {
    return null;
}

const Hit = struct { path: []const u8, line_number: usize, line: []const u8 };

const Scan = struct {
    definitions: std.ArrayList(Hit) = .empty,
    references: std.ArrayList(Hit) = .empty,
    definition_count: usize = 0,
    reference_count: usize = 0,
    files_with_matches: usize = 0,
    files_searched: usize = 0,
    files_skipped: usize = 0,
    cancelled: bool = false,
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
    var scan: Scan = .{};
    var completeness: tool_files.Completeness = .{};
    const is_directory = if (io_mod.statFile(std.Io.Dir.cwd(), root, .{})) |stat| stat.kind == .directory else |_| false;
    if (is_directory) {
        const listing = tool_files.list(ctx.scratch_allocator, arena, ctx.workspace_root, root, .{ .skipped_names = ctx.ignored_list_entries }) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.FileNotFound => return .{ .failure = try common.fail(ctx, "find_symbol: no folder at {f}.", .{model_context_encoding.scalar(input.path)}) },
        };
        completeness = .of(listing);
        for (listing.files) |relative| {
            if (ctx.cancel_flag) |flag| if (flag.load(.acquire)) {
                scan.cancelled = true;
                break;
            };
            const absolute = try std.Io.Dir.path.join(arena, &.{ root, relative });
            try searchFile(ctx, arena, input.name, absolute, &scan);
        }
    } else try searchFile(ctx, arena, input.name, root, &scan);

    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    render(arena, &out.writer, input.name, &scan) catch return error.OutOfMemory;
    try completeness.writeNotes(&out.writer);
    return .{ .success = try out.toOwnedSlice() };
}

fn searchFile(ctx: tool_dispatch.DispatchContext, arena: Allocator, name: []const u8, absolute: []const u8, scan: *Scan) Allocator.Error!void {
    var file = io_mod.openExistingReadOnlyRegularFile(std.Io.Dir.cwd(), absolute, .follow) catch {
        scan.files_skipped += 1;
        return;
    };
    defer file.close(io_mod.getIo());
    const content = io_mod.readFileToEnd(ctx.scratch_allocator, &file, max_file_bytes + 1) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        scan.files_skipped += 1;
        return;
    };
    defer ctx.scratch_allocator.free(content);
    if (content.len > max_file_bytes or !text_utils.isModelSafeText(content)) {
        scan.files_skipped += 1;
        return;
    }
    scan.files_searched += 1;
    if (std.mem.find(u8, content, name) == null) return;

    const language = file_outline.languageOf(absolute);
    const shown = try common.displayPath(arena, ctx.workspace_root, absolute);
    var matched = false;
    var line_number: usize = 0;
    var lines = common.LineIterator{ .text = content };
    while (lines.next()) |line| {
        line_number += 1;
        if (wholeWord(line, name, 0) == null) continue;
        matched = true;
        var ahead = lines;
        const next = while (ahead.next()) |following| {
            const trimmed = std.mem.trim(u8, following, " \t");
            if (trimmed.len != 0) break trimmed;
        } else "";
        const defines = file_outline.definesSymbol(language, line, next) and declares(line, name);
        const kept = if (defines) &scan.definitions else &scan.references;
        const limit = if (defines) max_definitions else max_references;
        if (defines) scan.definition_count += 1 else scan.reference_count += 1;
        if (kept.items.len >= limit) continue;
        const text = std.mem.trim(u8, line, " \t");
        // One byte past the cut, so the output shows that the line goes on.
        const clipped = text[0..text_utils.utf8BackwardBoundary(text, max_line_bytes + 4)];
        try kept.append(arena, .{ .path = shown, .line_number = line_number, .line = try arena.dupe(u8, clipped) });
    }
    if (matched) scan.files_with_matches += 1;
}

/// The first whole-word `name` in `line` at or after `from`.
fn wholeWord(line: []const u8, name: []const u8, from: usize) ?usize {
    var start = from;
    while (std.mem.findPos(u8, line, start, name)) |index| {
        const end = index + name.len;
        const before = index == 0 or !file_outline.isIdentByte(line[index - 1]);
        const after = end == line.len or !file_outline.isIdentByte(line[end]);
        if (before and after) return index;
        start = index + 1;
    }
    return null;
}

const declaring_words = [_][]const u8{
    "fn",        "func",  "function", "def",    "class", "struct", "enum",   "union",  "trait",    "interface", "type",
    "const",     "let",   "var",      "val",    "mod",   "module", "object", "record", "protocol", "namespace", "typedef",
    "function*", "macro", "actor",    "define",
};

/// Whether a line that defines something defines `name`, and does not only
/// use it: it follows a declaring word, or it is the word right before the
/// first `(`, `=` or `:`, as in `int name(` and `name = () =>`.
fn declares(line: []const u8, name: []const u8) bool {
    var text = std.mem.trim(u8, line, " \t");
    // Go writes a method's receiver before its name.
    if (std.mem.startsWith(u8, text, "func (")) {
        const close = std.mem.findScalar(u8, text, ')') orelse return false;
        text = std.mem.trimStart(u8, text[close + 1 ..], " ");
    }
    const head_end = std.mem.findAny(u8, text, "(=:") orelse text.len;
    const index = wholeWord(text, name, 0) orelse return false;
    if (index >= head_end and head_end != text.len) return false;
    if (std.mem.trim(u8, text[index + name.len .. head_end], " \t").len == 0 and head_end != text.len) return true;
    const before = std.mem.trimEnd(u8, text[0..index], " \t");
    if (before.len == 0) return false;
    const word_start = if (std.mem.lastIndexOfAny(u8, before, " \t")) |space| space + 1 else 0;
    for (declaring_words) |word| if (std.mem.eql(u8, before[word_start..], word)) return true;
    return false;
}

fn render(arena: Allocator, writer: *std.Io.Writer, name: []const u8, scan: *const Scan) error{ OutOfMemory, WriteFailed }!void {
    try writer.print("[symbol] {f}: {d} definition{s}, {d} other line{s} in {d} file{s} ({d} searched)\n", .{
        text_utils.terminalSafe(name),
        scan.definition_count,
        plural(scan.definition_count),
        scan.reference_count,
        plural(scan.reference_count),
        scan.files_with_matches,
        plural(scan.files_with_matches),
        scan.files_searched,
    });
    try renderHits(arena, writer, "definitions", scan.definitions.items, scan.definition_count);
    try renderHits(arena, writer, "references", scan.references.items, scan.reference_count);
    if (scan.files_skipped > 0) try writer.print("... skipped {d} large, binary or unreadable file{s}\n", .{ scan.files_skipped, plural(scan.files_skipped) });
    if (scan.cancelled) try writer.writeAll("... stopped early: the turn was cancelled\n");
}

fn plural(count: usize) []const u8 {
    return if (count == 1) "" else "s";
}

fn renderHits(arena: Allocator, writer: *std.Io.Writer, label: []const u8, hits: []const Hit, total: usize) error{ OutOfMemory, WriteFailed }!void {
    if (total == 0) return;
    try writer.print("{s}:\n", .{label});
    for (hits) |hit| {
        try writer.print(" - {f}:{d}: ", .{ text_utils.terminalSafe(hit.path), hit.line_number });
        try common.writeClipped(arena, writer, hit.line, max_line_bytes);
    }
    if (total > hits.len) try writer.print("... {d} more; pass a narrower path to see them\n", .{total - hits.len});
}

pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

test "find_symbol tells a definition from a use" {
    const Case = struct { line: []const u8, name: []const u8, defines: bool };
    for ([_]Case{
        .{ .line = "pub fn load(config: Config) void {", .name = "load", .defines = true },
        .{ .line = "pub fn load(config: Config) void {", .name = "Config", .defines = false },
        .{ .line = "func (s *Server) Start(ctx Context) error {", .name = "Start", .defines = true },
        .{ .line = "func (s *Server) Start(ctx Context) error {", .name = "Server", .defines = false },
        .{ .line = "class Dog extends Animal {", .name = "Dog", .defines = true },
        .{ .line = "class Dog extends Animal {", .name = "Animal", .defines = false },
        .{ .line = "static Foo make_foo(int a) {", .name = "make_foo", .defines = true },
        .{ .line = "static Foo make_foo(int a) {", .name = "Foo", .defines = false },
        .{ .line = "export const useThing = () => {", .name = "useThing", .defines = true },
    }) |case| try std.testing.expectEqual(case.defines, declares(case.line, case.name));
    try std.testing.expect(wholeWord("loader.load()", "load", 0).? == 7);
    try std.testing.expect(wholeWord("reload loaded", "load", 0) == null);
}

test "find_symbol lists definitions first, then whole-word uses" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);
    try common.testWriteFile(&tmp, "a.zig", "const b = @import(\"b.zig\");\npub fn main() void {\n    b.load(1);\n    reload();\n}\n");
    try common.testWriteFile(&tmp, "b.zig", "pub fn load(n: u8) void {}\n");
    const found = try common.testRun(workspace, decode, call, "{\"name\":\"b.load()\"}");
    defer found.deinit(alloc);
    try std.testing.expectEqualStrings(
        "[symbol] load: 1 definition, 1 other line in 2 files (2 searched)\n" ++
            "definitions:\n - b.zig:1: pub fn load(n: u8) void {}\n" ++
            "references:\n - a.zig:3: b.load(1);\n",
        found.success,
    );
    const phrase = try common.testRun(workspace, decode, call, "{\"name\":\"two words\"}");
    defer phrase.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, phrase.failure, "one identifier") != null);
    const outside = try common.testRun(workspace, decode, call, "{\"name\":\"load\",\"path\":\"/\"}");
    defer outside.deinit(alloc);
    try std.testing.expect(outside == .failure);
}
