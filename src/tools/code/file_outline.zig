//! `file_outline`: the functions, types, and headings of one source file,
//! each with its line number, so the agent can jump to the right lines with
//! read_file instead of reading the whole file. The language comes from the
//! file's extension; each language is read by line heuristics, not a parser,
//! so the outline is a map, never a proof that a symbol is absent.

const std = @import("std");
const common = @import("common.zig");
const model_context_encoding = @import("../../core/shared/model_context_encoding.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");

const Allocator = std.mem.Allocator;
const tool_name = "file_outline";

/// The most symbols one outline lists.
pub const max_symbols: usize = 400;
/// The most bytes of one symbol's line the outline shows.
const max_symbol_line_bytes: usize = 160;

pub const Language = enum {
    zig,
    rust,
    javascript,
    python,
    go,
    markdown,
    c_family,
    ruby,
    shell,
    lua,
    generic,

    pub fn label(self: Language) []const u8 {
        return switch (self) {
            .javascript => "js/ts",
            .c_family => "c-family",
            else => @tagName(self),
        };
    }
};

const extension_languages = [_]struct { []const u8, Language }{
    .{ ".zig", .zig },
    .{ ".zon", .zig },
    .{ ".rs", .rust },
    .{ ".ts", .javascript },
    .{ ".tsx", .javascript },
    .{ ".mts", .javascript },
    .{ ".cts", .javascript },
    .{ ".js", .javascript },
    .{ ".jsx", .javascript },
    .{ ".mjs", .javascript },
    .{ ".cjs", .javascript },
    .{ ".py", .python },
    .{ ".pyi", .python },
    .{ ".go", .go },
    .{ ".md", .markdown },
    .{ ".mdx", .markdown },
    .{ ".markdown", .markdown },
    .{ ".c", .c_family },
    .{ ".h", .c_family },
    .{ ".cc", .c_family },
    .{ ".cpp", .c_family },
    .{ ".cxx", .c_family },
    .{ ".hpp", .c_family },
    .{ ".hh", .c_family },
    .{ ".m", .c_family },
    .{ ".mm", .c_family },
    .{ ".java", .c_family },
    .{ ".kt", .c_family },
    .{ ".kts", .c_family },
    .{ ".cs", .c_family },
    .{ ".swift", .c_family },
    .{ ".scala", .c_family },
    .{ ".dart", .c_family },
    .{ ".php", .c_family },
    .{ ".rb", .ruby },
    .{ ".sh", .shell },
    .{ ".bash", .shell },
    .{ ".zsh", .shell },
    .{ ".lua", .lua },
};

/// The language `path`'s extension names, or `generic`.
pub fn languageOf(path: []const u8) Language {
    const ext = std.Io.Dir.path.extension(path);
    for (extension_languages) |entry| {
        if (std.ascii.eqlIgnoreCase(ext, entry[0])) return entry[1];
    }
    return .generic;
}

pub const Input = struct {
    path: []u8,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.path);
        self.* = .{ .path = &.{} };
    }
};

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = tool_name };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const path = args.requiredString(parsed.value.object, "path") catch |err| return .{ .failure = try args.takeFailure(err) };
    if (std.mem.trim(u8, path, " \t\r\n").len == 0) {
        return .{ .failure = try ctx.allocator.dupe(u8, "file_outline field \"path\" must name a file") };
    }
    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    input.* = .{ .path = try ctx.allocator.dupe(u8, path) };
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
    const text = switch (try common.readText(ctx, arena, tool_name, absolute, common.max_source_bytes)) {
        .failure => |body| return .{ .failure = body },
        .text => |value| value,
    };
    const shown = try common.displayPath(arena, ctx.workspace_root, absolute);
    const language = languageOf(absolute);

    var symbols: std.ArrayList(Symbol) = .empty;
    const total_lines = try outline(arena, text, language, &symbols);

    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    render(arena, &out.writer, shown, language, total_lines, symbols.items) catch return error.OutOfMemory;
    return .{ .success = try out.toOwnedSlice() };
}

pub const Symbol = struct {
    line: usize,
    /// Leading whitespace in columns, tabs counted as 4.
    indent: usize,
    /// The line, trimmed, without a trailing `{` or `:`.
    text: []const u8,
};

/// Appends `text`'s symbols to `symbols`, at most `max_symbols` plus one so
/// the caller can tell the list was cut. Returns the file's line count.
pub fn outline(arena: Allocator, text: []const u8, language: Language, symbols: *std.ArrayList(Symbol)) Allocator.Error!usize {
    var lines: std.ArrayList([]const u8) = .empty;
    var iterator = common.LineIterator{ .text = text };
    while (iterator.next()) |line| try lines.append(arena, line);

    var in_fence = false;
    for (lines.items, 0..) |line, index| {
        const trimmed = std.mem.trim(u8, line, " \t");
        if (language == .markdown) {
            if (std.mem.startsWith(u8, trimmed, "```") or std.mem.startsWith(u8, trimmed, "~~~")) {
                in_fence = !in_fence;
                continue;
            }
            if (in_fence) continue;
        }
        if (trimmed.len == 0) continue;
        const next = nextNonEmpty(lines.items, index + 1);
        if (!isSymbol(language, line, trimmed, next)) continue;
        if (symbols.items.len > max_symbols) break;
        try symbols.append(arena, .{
            .line = index + 1,
            .indent = indentColumns(line),
            .text = symbolText(trimmed),
        });
    }
    return lines.items.len;
}

fn render(
    arena: Allocator,
    writer: *std.Io.Writer,
    shown: []const u8,
    language: Language,
    total_lines: usize,
    symbols: []const Symbol,
) error{ OutOfMemory, WriteFailed }!void {
    const listed = @min(symbols.len, max_symbols);
    try writer.print("[outline] {f} ({s}, {d} lines, {d}{s} symbols)\n", .{
        model_context_encoding.scalar(shown),
        language.label(),
        total_lines,
        listed,
        if (symbols.len > max_symbols) "+" else "",
    });
    if (listed == 0) {
        try writer.writeAll("No functions, types, or headings found. Use read_file to read it.\n");
        return;
    }
    const base_indent = minIndent(symbols[0..listed]);
    for (symbols[0..listed]) |symbol| {
        try writer.print("{d:>6}: ", .{symbol.line});
        const depth = @min((symbol.indent - base_indent) / 2, 12);
        try writer.splatByteAll(' ', depth);
        try common.writeClipped(arena, writer, symbol.text, max_symbol_line_bytes);
    }
    if (symbols.len > max_symbols) {
        try writer.print("... cut at {d} symbols; read_file with start_line shows the rest of the file.\n", .{max_symbols});
    }
}

fn minIndent(symbols: []const Symbol) usize {
    var least: usize = std.math.maxInt(usize);
    for (symbols) |symbol| least = @min(least, symbol.indent);
    return if (least == std.math.maxInt(usize)) 0 else least;
}

fn nextNonEmpty(lines: []const []const u8, from: usize) []const u8 {
    for (lines[@min(from, lines.len)..]) |line| {
        const trimmed = std.mem.trim(u8, line, " \t");
        if (trimmed.len > 0) return trimmed;
    }
    return "";
}

fn indentColumns(line: []const u8) usize {
    var columns: usize = 0;
    for (line) |byte| switch (byte) {
        ' ' => columns += 1,
        '\t' => columns += 4,
        else => break,
    };
    return columns;
}

fn symbolText(trimmed: []const u8) []const u8 {
    var text = trimmed;
    while (text.len > 0) {
        const last = text[text.len - 1];
        if (last == '{' or last == ' ' or last == '\t') {
            text = text[0 .. text.len - 1];
        } else break;
    }
    return if (text.len == 0) trimmed else text;
}

/// Whether `line` defines something, by the outline's own rules. `next` is
/// the next line that is not blank, trimmed. Markdown headings define nothing.
pub fn definesSymbol(language: Language, line: []const u8, next: []const u8) bool {
    const trimmed = std.mem.trim(u8, line, " \t");
    if (language == .markdown or trimmed.len == 0) return false;
    return isSymbol(language, line, trimmed, next);
}

fn isSymbol(language: Language, line: []const u8, trimmed: []const u8, next: []const u8) bool {
    if (language != .markdown and isComment(language, trimmed)) return false;
    return switch (language) {
        .zig => isZigSymbol(trimmed),
        .rust => isRustSymbol(trimmed),
        .javascript => isJsSymbol(line, trimmed),
        .python => isPythonSymbol(trimmed),
        .go => isGoSymbol(trimmed),
        .markdown => isMarkdownHeading(line),
        .c_family => isCFamilySymbol(line, trimmed, next),
        .ruby => startsWithAny(trimmed, &.{ "def ", "class ", "module " }),
        .shell => isShellFunction(trimmed),
        .lua => startsWithAny(trimmed, &.{ "function ", "local function " }),
        .generic => isGenericSymbol(trimmed),
    };
}

fn isComment(language: Language, trimmed: []const u8) bool {
    if (startsWithAny(trimmed, &.{ "//", "/*", "* ", "*/" })) return true;
    if (std.mem.eql(u8, trimmed, "*")) return true;
    return switch (language) {
        .python, .ruby, .shell, .generic => trimmed[0] == '#',
        .c_family => std.mem.startsWith(u8, trimmed, "#"),
        .lua => std.mem.startsWith(u8, trimmed, "--"),
        else => false,
    };
}

fn startsWithAny(text: []const u8, prefixes: []const []const u8) bool {
    for (prefixes) |prefix| {
        if (std.mem.startsWith(u8, text, prefix)) return true;
    }
    return false;
}

/// `text` without any leading `words`, each followed by a space.
fn stripWords(text: []const u8, words: []const []const u8) []const u8 {
    var rest = text;
    outer: while (true) {
        for (words) |word| {
            if (rest.len > word.len and std.mem.startsWith(u8, rest, word) and rest[word.len] == ' ') {
                rest = std.mem.trimStart(u8, rest[word.len..], " ");
                continue :outer;
            }
        }
        return rest;
    }
}

fn isIdentStart(byte: u8) bool {
    return std.ascii.isAlphabetic(byte) or byte == '_' or byte == '$' or byte >= 0x80;
}

pub fn isIdentByte(byte: u8) bool {
    return isIdentStart(byte) or std.ascii.isDigit(byte);
}

fn identLen(text: []const u8) usize {
    if (text.len == 0 or !isIdentStart(text[0])) return 0;
    var len: usize = 1;
    while (len < text.len and isIdentByte(text[len])) len += 1;
    return len;
}

fn isZigSymbol(trimmed: []const u8) bool {
    const rest = stripWords(trimmed, &.{ "pub", "export", "extern", "inline", "noinline" });
    if (std.mem.startsWith(u8, rest, "fn ")) return true;
    if (std.mem.startsWith(u8, rest, "test \"") or std.mem.startsWith(u8, rest, "test {")) return true;
    if (!(std.mem.startsWith(u8, rest, "const ") or std.mem.startsWith(u8, rest, "var "))) return false;
    const eq = std.mem.find(u8, rest, " = ") orelse return false;
    const value = stripWords(rest[eq + 3 ..], &.{ "extern", "packed" });
    return startsWithAny(value, &.{ "struct", "enum", "union", "opaque", "error{", "error {" });
}

fn isRustSymbol(trimmed: []const u8) bool {
    var rest = trimmed;
    if (std.mem.startsWith(u8, rest, "pub(")) {
        const close = std.mem.findScalar(u8, rest, ')') orelse return false;
        rest = std.mem.trimStart(u8, rest[close + 1 ..], " ");
    }
    rest = stripWords(rest, &.{ "pub", "async", "unsafe", "default", "extern \"C\"", "extern", "const" });
    return startsWithAny(rest, &.{ "fn ", "struct ", "enum ", "trait ", "impl ", "impl<", "mod ", "type ", "union ", "macro_rules!" });
}

const js_modifiers = [_][]const u8{ "export", "default", "declare", "abstract", "async", "public", "private", "protected", "static", "readonly", "override", "get", "set" };
const control_words = [_][]const u8{ "if", "for", "while", "switch", "catch", "return", "else", "do", "with", "new", "await", "typeof", "super", "this", "throw", "case", "using", "lock", "foreach", "synchronized", "sizeof", "defer", "try", "when", "guard", "elif" };

fn isControlWord(word: []const u8) bool {
    for (control_words) |control| {
        if (std.mem.eql(u8, word, control)) return true;
    }
    return false;
}

fn isJsSymbol(line: []const u8, trimmed: []const u8) bool {
    const rest = stripWords(trimmed, &js_modifiers);
    if (startsWithAny(rest, &.{ "function ", "function*", "class ", "interface ", "enum ", "namespace ", "module ", "const enum " })) return true;
    if (std.mem.startsWith(u8, rest, "type ") and std.mem.findScalar(u8, rest, '=') != null) return true;
    if (startsWithAny(rest, &.{ "const ", "let ", "var " })) {
        const eq = std.mem.find(u8, rest, "= ") orelse return false;
        const value = std.mem.trimStart(u8, rest[eq + 2 ..], " ");
        if (std.mem.startsWith(u8, value, "function") or std.mem.startsWith(u8, value, "async")) return true;
        return std.mem.find(u8, value, "=>") != null and (value.len > 0 and (value[0] == '(' or isIdentStart(value[0])));
    }
    // A method: indented `name(...) {`.
    if (indentColumns(line) == 0) return false;
    return isMethodLine(rest);
}

/// `name(...)` or `name<T>(...)` ending with `{`, whose name is no control word.
fn isMethodLine(rest: []const u8) bool {
    if (rest.len == 0 or rest[rest.len - 1] != '{') return false;
    var start: usize = 0;
    if (rest[0] == '#' or rest[0] == '*') start = 1;
    const len = identLen(rest[start..]);
    if (len == 0) return false;
    if (isControlWord(rest[start .. start + len])) return false;
    var after = std.mem.trimStart(u8, rest[start + len ..], " ");
    if (after.len > 0 and after[0] == '<') {
        const close = std.mem.findScalar(u8, after, '>') orelse return false;
        after = after[close + 1 ..];
    }
    return after.len > 0 and after[0] == '(';
}

fn isPythonSymbol(trimmed: []const u8) bool {
    const rest = stripWords(trimmed, &.{"async"});
    return std.mem.startsWith(u8, rest, "def ") or std.mem.startsWith(u8, rest, "class ");
}

fn isGoSymbol(trimmed: []const u8) bool {
    if (std.mem.startsWith(u8, trimmed, "func ") or std.mem.startsWith(u8, trimmed, "func(")) return true;
    return std.mem.startsWith(u8, trimmed, "type ") and !std.mem.startsWith(u8, trimmed, "type (");
}

fn isMarkdownHeading(line: []const u8) bool {
    var level: usize = 0;
    while (level < line.len and line[level] == '#') level += 1;
    return level >= 1 and level <= 6 and level < line.len and line[level] == ' ';
}

const c_family_modifiers = [_][]const u8{
    "public",    "private",  "protected", "internal", "static",   "final",  "abstract", "override",
    "open",      "virtual",  "async",     "suspend",  "inline",   "native", "sealed",   "data",
    "partial",   "readonly", "extern",    "unsafe",   "export",   "const",  "constexpr", "explicit",
    "fileprivate", "mutating", "required", "convenience", "operator", "infix", "tailrec", "synchronized",
    "template",  "typedef",
};

fn isCFamilySymbol(line: []const u8, trimmed: []const u8, next: []const u8) bool {
    const rest = stripWords(trimmed, &c_family_modifiers);
    if (startsWithAny(rest, &.{ "class ", "interface ", "enum ", "struct ", "union ", "record ", "object ", "trait ", "protocol ", "extension ", "namespace ", "fun ", "func ", "def ", "function ", "impl " })) {
        // A forward declaration or a variable of that type is no definition.
        return rest[rest.len - 1] != ';';
    }
    if (std.mem.startsWith(u8, rest, "}")) return false;
    if (isMethodDefinition(rest)) return true;
    // A C function whose `{` sits on the next line.
    if (indentColumns(line) == 0 and std.mem.eql(u8, next, "{")) {
        return isFunctionHead(rest);
    }
    return false;
}

/// `type name(...) {`, `name(...) {`, or `type name(...) const {`, with no `=` before the `(`.
fn isMethodDefinition(rest: []const u8) bool {
    if (rest.len == 0 or rest[rest.len - 1] != '{') return false;
    return isFunctionHead(rest[0 .. rest.len - 1]);
}

fn isFunctionHead(head: []const u8) bool {
    const paren = std.mem.findScalar(u8, head, '(') orelse return false;
    if (std.mem.findScalar(u8, head[0..paren], '=') != null) return false;
    const trimmed = std.mem.trimEnd(u8, head, " ");
    if (trimmed.len == 0 or trimmed[trimmed.len - 1] == ';' or trimmed[trimmed.len - 1] == ',') return false;
    if (std.mem.findScalar(u8, head[paren..], ')') == null) return false;
    // The word just before `(` is the name; it must be no control word.
    const before = std.mem.trimEnd(u8, head[0..paren], " ");
    var start = before.len;
    while (start > 0 and (isIdentByte(before[start - 1]) or before[start - 1] == ':' or before[start - 1] == '~')) start -= 1;
    const name = before[start..];
    if (name.len == 0) return false;
    const first_len = identLen(before);
    if (first_len > 0 and isControlWord(before[0..first_len])) return false;
    return !isControlWord(name);
}

fn isShellFunction(trimmed: []const u8) bool {
    if (std.mem.startsWith(u8, trimmed, "function ")) return true;
    var len: usize = 0;
    while (len < trimmed.len and (isIdentByte(trimmed[len]) or trimmed[len] == '-' or trimmed[len] == ':' or trimmed[len] == '.')) len += 1;
    if (len == 0) return false;
    const after = std.mem.trimStart(u8, trimmed[len..], " ");
    return std.mem.startsWith(u8, after, "()");
}

fn isGenericSymbol(trimmed: []const u8) bool {
    const rest = stripWords(trimmed, &(js_modifiers ++ [_][]const u8{ "pub", "async" }));
    return startsWithAny(rest, &.{ "fn ", "func ", "fun ", "def ", "function ", "class ", "interface ", "struct ", "enum ", "trait ", "impl ", "module ", "type ", "protocol " });
}

/// Reports that file_outline only reads.
pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

fn expectOutline(language: Language, text: []const u8, expected: []const struct { usize, []const u8 }) !void {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    var symbols: std.ArrayList(Symbol) = .empty;
    _ = try outline(arena_state.allocator(), text, language, &symbols);
    if (symbols.items.len != expected.len) {
        for (symbols.items) |symbol| std.debug.print("got {d}: {s}\n", .{ symbol.line, symbol.text });
        return error.TestExpectedEqual;
    }
    for (expected, symbols.items) |want, got| {
        try std.testing.expectEqual(want[0], got.line);
        try std.testing.expectEqualStrings(want[1], got.text);
    }
}

test "file_outline reads zig declarations, tests, and container types" {
    try expectOutline(.zig,
        \\const std = @import("std");
        \\pub const Point = struct {
        \\    x: i32,
        \\    pub fn len(self: Point) i32 {
        \\        return self.x;
        \\    }
        \\};
        \\const Kind = enum(u8) { a, b };
        \\// fn commented() void {}
        \\pub inline fn fast() void {}
        \\const E = error{Bad};
        \\test "point length" {}
        \\
    , &.{
        .{ 2, "pub const Point = struct" },
        .{ 4, "pub fn len(self: Point) i32" },
        .{ 8, "const Kind = enum(u8) { a, b };" },
        .{ 10, "pub inline fn fast() void {}" },
        .{ 11, "const E = error{Bad};" },
        .{ 12, "test \"point length\" {}" },
    });
}

test "file_outline reads rust items" {
    try expectOutline(.rust,
        \\use std::fmt;
        \\pub(crate) struct Thing {
        \\}
        \\impl fmt::Display for Thing {
        \\    pub async fn run(&self) -> u8 {
        \\        let x = 1;
        \\    }
        \\}
        \\const LIMIT: usize = 4;
        \\macro_rules! go {
        \\
    , &.{
        .{ 2, "pub(crate) struct Thing" },
        .{ 4, "impl fmt::Display for Thing" },
        .{ 5, "pub async fn run(&self) -> u8" },
        .{ 10, "macro_rules! go" },
    });
}

test "file_outline reads ts functions, classes, arrow functions, and methods, not control flow" {
    try expectOutline(.javascript,
        \\import x from "y";
        \\export default async function main() {
        \\}
        \\export const add = (a: number, b: number) => a + b;
        \\const value = 3;
        \\export interface Props {
        \\}
        \\type Id = string;
        \\class Store {
        \\  private async load(id: Id): Promise<void> {
        \\    if (id) {
        \\    }
        \\    for (const a of b) {
        \\    }
        \\  }
        \\}
        \\
    , &.{
        .{ 2, "export default async function main()" },
        .{ 4, "export const add = (a: number, b: number) => a + b;" },
        .{ 6, "export interface Props" },
        .{ 8, "type Id = string;" },
        .{ 9, "class Store" },
        .{ 10, "private async load(id: Id): Promise<void>" },
    });
}

test "file_outline reads python, go, and markdown outside code fences" {
    try expectOutline(.python,
        \\import os
        \\# def not_this():
        \\class Model:
        \\    async def save(self):
        \\        pass
        \\def helper():
        \\
    , &.{
        .{ 3, "class Model:" },
        .{ 4, "async def save(self):" },
        .{ 6, "def helper():" },
    });
    try expectOutline(.go,
        \\package main
        \\type Server struct {
        \\}
        \\func (s *Server) Run() error {
        \\}
        \\
    , &.{
        .{ 2, "type Server struct" },
        .{ 4, "func (s *Server) Run() error" },
    });
    try expectOutline(.markdown,
        \\# Title
        \\text
        \\```sh
        \\# not a heading
        \\```
        \\## Usage
        \\#nospace
        \\
    , &.{
        .{ 1, "# Title" },
        .{ 6, "## Usage" },
    });
}

test "file_outline reads C-family functions and types, with a brace on the next line" {
    try expectOutline(.c_family,
        \\#include <stdio.h>
        \\struct point;
        \\typedef struct node {
        \\} node;
        \\static int add(int a, int b)
        \\{
        \\    if (a) {
        \\    }
        \\    return a + b;
        \\}
        \\public class Main {
        \\    public static void main(String[] args) {
        \\        while (true) {
        \\        }
        \\    }
        \\}
        \\
    , &.{
        .{ 3, "typedef struct node" },
        .{ 5, "static int add(int a, int b)" },
        .{ 11, "public class Main" },
        .{ 12, "public static void main(String[] args)" },
    });
}

test "file_outline language follows the extension, in any case" {
    try std.testing.expectEqual(Language.zig, languageOf("src/a.zig"));
    try std.testing.expectEqual(Language.javascript, languageOf("C:\\proj\\App.TSX"));
    try std.testing.expectEqual(Language.markdown, languageOf("README.md"));
    try std.testing.expectEqual(Language.generic, languageOf("Makefile"));
}

test "file_outline call lists symbols with line numbers and refuses paths outside the workspace" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const workspace = try common.testWorkspace(alloc, &tmp);
    defer alloc.free(workspace);
    try common.testWriteFile(&tmp, "src/app.py", "import os\r\n\r\ndef main():\r\n    pass\r\n");

    const ok = try common.testRun(workspace, decode, call, "{\"path\":\"src/app.py\"}");
    defer ok.deinit(alloc);
    try std.testing.expectEqualStrings(
        "[outline] src/app.py (python, 4 lines, 1 symbols)\n     3: def main():\n",
        ok.success,
    );

    const outside = try common.testRun(workspace, decode, call, "{\"path\":\"../elsewhere.py\"}");
    defer outside.deinit(alloc);
    try std.testing.expect(outside == .failure);

    const missing = try common.testRun(workspace, decode, call, "{\"path\":\"nope.zig\"}");
    defer missing.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, missing.failure, "no file or folder at") != null);

    const folder = try common.testRun(workspace, decode, call, "{\"path\":\"src\"}");
    defer folder.deinit(alloc);
    try std.testing.expect(std.mem.find(u8, folder.failure, "is a folder") != null);

    const no_path = try common.testRun(workspace, decode, call, "{}");
    defer no_path.deinit(alloc);
    try std.testing.expectEqualStrings("file_outline requires string field \"path\"", no_path.failure);
}
