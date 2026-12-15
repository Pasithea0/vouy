const std = @import("std");
const Allocator = std.mem.Allocator;
const host_target = @import("../core/hosts/target.zig");
const output_contracts = @import("../core/output/output_contracts.zig");
const experiments = @import("../core/config/experiments.zig");
const server = @import("server.zig");
const sessions = @import("sessions.zig");

pub const Kind = union(enum) {
    cli: struct {
        words: []const []const u8,
        default_args: []const []const u8 = &.{},
    },
    option: struct {
        id: []const u8,
        cli: ?[]const []const u8 = null,
    },
    skills,
    help,
};

pub const Entry = struct {
    name: []const u8,
    description: []const u8,
    kind: Kind,
    hint: ?[]const u8 = null,
    needs_mods: bool = false,
};

pub const entries = [_]Entry{
    .{ .name = "help", .description = "List the slash commands", .kind = .help },
    .{ .name = "status", .description = "Show runtime configuration and the session ID", .kind = .{ .cli = .{ .words = &.{"status"} } } },
    .{ .name = "usage", .description = "Show your provider's usage and spend", .kind = .{ .cli = .{ .words = &.{"usage"} } } },
    .{ .name = "cost", .description = "Show your provider's usage and spend", .kind = .{ .cli = .{ .words = &.{"usage"} } } },
    .{ .name = "credits", .description = "Show gateway credits balance", .kind = .{ .cli = .{ .words = &.{"credits"} } } },
    .{ .name = "doctor", .description = "Check the install, config, sessions and skills", .hint = "[install|config|auth|mcp|sessions|git|skills|themes|--all]", .kind = .{ .cli = .{
        .words = &.{"doctor"},
        .default_args = &.{ "install", "config", "sessions", "skills" },
    } } },
    .{ .name = "version", .description = "Show the vouy version", .kind = .{ .cli = .{ .words = &.{"--version"} } } },
    .{ .name = "model", .description = "Show the current model and the models you can choose", .kind = .{ .option = .{ .id = "model" } } },
    .{ .name = "effort", .description = "Show the reasoning effort for the current model", .kind = .{ .option = .{ .id = "effort" } } },
    .{ .name = "fast", .description = "Show whether Fast mode is on", .kind = .{ .option = .{ .id = "fast" } } },
    .{ .name = "ultrafast", .description = "Show whether Ultrafast mode is on", .kind = .{ .option = .{ .id = "ultrafast" } } },
    .{ .name = "provider", .description = "Show the model provider and the providers you can choose", .kind = .{ .option = .{ .id = "provider" } } },
    .{ .name = "permissions", .description = "Show what vouy is allowed to do", .kind = .{ .option = .{ .id = "mode", .cli = &.{"permissions"} } } },
    .{ .name = "mcp", .description = "Manage MCP servers and their logins", .hint = "[list|show|add|remove|login|logout|approve|reject]", .kind = .{ .cli = .{
        .words = &.{"mcp"},
        .default_args = &.{"list"},
    } } },
    .{ .name = "hook", .description = "List, trust, and test hooks", .hint = "[list|show|trust|untrust|enable|disable|test|log]", .kind = .{ .cli = .{
        .words = &.{"hook"},
        .default_args = &.{"list"},
    } } },
    .{ .name = "mods", .needs_mods = true, .description = "Install and manage mods", .hint = "[list|show|add|update|enable|disable|remove]", .kind = .{ .cli = .{
        .words = &.{"mod"},
        .default_args = &.{"list"},
    } } },
    .{ .name = "skills", .description = "List the skills this session can use", .kind = .skills },
    .{ .name = "workspace", .description = "Manage additional workspace directories", .hint = "[list|add PATH|remove PATH|clear]", .kind = .{ .cli = .{ .words = &.{"workspace"} } } },
    .{ .name = "sessions", .description = "List saved sessions in this workspace", .kind = .{ .cli = .{ .words = &.{"sessions"} } } },
    .{ .name = "models", .description = "List the models of every connected provider", .kind = .{ .cli = .{ .words = &.{"models"} } } },
    .{ .name = "settings", .description = "Show settings, or change one with set KEY VALUE", .hint = "[set KEY VALUE]", .kind = .{ .cli = .{ .words = &.{"config"} } } },
};

pub const Parsed = struct {
    entry: *const Entry,
    args: []const u8,
};

pub fn find(name: []const u8) ?*const Entry {
    for (&entries) |*entry| {
        if (std.mem.eql(u8, entry.name, name)) return entry;
    }
    return null;
}

pub fn parse(text: []const u8) ?Parsed {
    const trimmed = std.mem.trim(u8, text, " \t\r\n");
    if (trimmed.len < 2 or trimmed[0] != '/') return null;
    const end = std.mem.findAny(u8, trimmed, " \t\r\n") orelse trimmed.len;
    const entry = find(trimmed[1..end]) orelse return null;
    return .{ .entry = entry, .args = std.mem.trim(u8, trimmed[end..], " \t\r\n") };
}

pub fn available(state: *const server.ServerState) bool {
    if (comptime host_target.is_wasm) return false;
    if (state.cfg.minimalKernel()) return false;
    return state.cfg.cli_runner != null;
}

pub fn writeAdvertised(w: *std.Io.Writer, state: *const server.ServerState) !void {
    try w.writeByte('[');
    var first = true;
    for (output_contracts.StatusSnapshot.native_acp_commands) |command| {
        if (!first) try w.writeByte(',');
        first = false;
        try std.json.Stringify.value(command, .{}, w);
    }
    if (available(state)) {
        for (&entries) |entry| {
            if (!visible(entry)) continue;
            if (!first) try w.writeByte(',');
            first = false;
            try w.writeAll("{\"name\":");
            try std.json.Stringify.value(entry.name, .{}, w);
            try w.writeAll(",\"description\":");
            try std.json.Stringify.value(entry.description, .{}, w);
            if (entry.hint) |hint| {
                try w.writeAll(",\"input\":{\"hint\":");
                try std.json.Stringify.value(hint, .{}, w);
                try w.writeByte('}');
            }
            try w.writeByte('}');
        }
    }
    try w.writeByte(']');
}

fn visible(entry: Entry) bool {
    return !entry.needs_mods or experiments.on(.mods);
}

const max_output_bytes = 96 * 1024;

pub fn render(alloc: Allocator, state: *server.ServerState, parsed: Parsed) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(alloc);
    errdefer out.deinit();
    if (!visible(parsed.entry.*)) {
        try out.writer.writeAll("Mods are off. Turn on experimental.mods in settings to use them.\n");
        return out.toOwnedSlice();
    }
    switch (parsed.entry.kind) {
        .help => try writeHelp(&out.writer),
        .skills => try writeSkills(&out.writer, state),
        .cli => |cli| try runCli(alloc, state, cli.words, cli.default_args, parsed.args, &out.writer),
        .option => |option| {
            try writeOption(alloc, state, option.id, parsed.args, &out.writer);
            if (option.cli) |words| {
                try out.writer.writeAll("\n");
                try runCli(alloc, state, words, &.{}, "", &out.writer);
            }
        },
    }
    return out.toOwnedSlice();
}

fn writeHelp(w: *std.Io.Writer) !void {
    try w.writeAll("compact  Summarize context into a fresh window\nrename  Rename the session, or name it again from recent messages\n");
    for (&entries) |entry| {
        if (!visible(entry)) continue;
        try w.print("{s}  {s}\n", .{ entry.name, entry.description });
    }
}

fn writeSkills(w: *std.Io.Writer, state: *server.ServerState) !void {
    if (comptime host_target.is_wasm) return;
    var catalog = state.skills.acquireCatalog();
    defer catalog.deinit();
    if (catalog.items.len == 0) {
        try w.writeAll("No skills are installed.\n");
        return;
    }
    var seen: std.StringHashMapUnmanaged(void) = .empty;
    defer seen.deinit(std.heap.c_allocator);
    var count: usize = 0;
    for (catalog.items) |skill| {
        if ((try seen.getOrPut(std.heap.c_allocator, skill.name)).found_existing) continue;
        count += 1;
        const line = firstLine(skill.description);
        const cut = @min(line.len, max_description_bytes);
        try w.print("${s}  {s}{s}\n", .{ skill.name, utf8Prefix(line, cut), if (cut < line.len) "..." else "" });
    }
    try w.print("\n{d} skills\n", .{count});
}

const max_description_bytes = 110;

fn utf8Prefix(text: []const u8, len: usize) []const u8 {
    var end = len;
    while (end > 0 and end < text.len and (text[end] & 0xC0) == 0x80) end -= 1;
    return text[0..end];
}

fn firstLine(text: []const u8) []const u8 {
    const end = std.mem.findScalar(u8, text, '\n') orelse text.len;
    return text[0..end];
}

fn runCli(
    alloc: Allocator,
    state: *server.ServerState,
    words: []const []const u8,
    default_args: []const []const u8,
    args: []const u8,
    w: *std.Io.Writer,
) !void {
    const runner = state.cfg.cli_runner orelse {
        try w.writeAll("This command is not available here.\n");
        return;
    };
    var argv: std.ArrayList([]const u8) = .empty;
    defer argv.deinit(alloc);
    var owned: std.ArrayList([]u8) = .empty;
    defer {
        for (owned.items) |item| alloc.free(item);
        owned.deinit(alloc);
    }
    try argv.appendSlice(alloc, words);
    if (std.mem.trim(u8, args, " \t").len == 0) {
        try argv.appendSlice(alloc, default_args);
    } else if (!try splitWords(alloc, args, &argv, &owned)) {
        try w.writeAll("A quote in the command is not closed.\n");
        return;
    }
    var captured: std.Io.Writer.Allocating = .init(alloc);
    defer captured.deinit();
    const code = try runner.run(alloc, argv.items, &captured.writer);
    const text = std.mem.trimEnd(u8, captured.written(), " \t\r\n");
    if (text.len == 0) {
        try w.writeAll(if (code == 0) "Done.\n" else "The command failed and printed nothing.\n");
        return;
    }
    try w.writeAll(text[0..@min(text.len, max_output_bytes)]);
    if (text.len > max_output_bytes) try w.writeAll("\n[output cut]");
    try w.writeByte('\n');
}

fn splitWords(alloc: Allocator, text: []const u8, argv: *std.ArrayList([]const u8), owned: *std.ArrayList([]u8)) !bool {
    var word: std.ArrayList(u8) = .empty;
    defer word.deinit(alloc);
    var quote: ?u8 = null;
    var started = false;
    for (text) |byte| {
        if (quote) |open| {
            if (byte == open) quote = null else try word.append(alloc, byte);
            continue;
        }
        switch (byte) {
            '"', '\'' => {
                quote = byte;
                started = true;
            },
            ' ', '\t', '\r', '\n' => {
                if (started or word.items.len > 0) try pushWord(alloc, &word, argv, owned);
                started = false;
            },
            else => try word.append(alloc, byte),
        }
    }
    if (quote != null) return false;
    if (started or word.items.len > 0) try pushWord(alloc, &word, argv, owned);
    return true;
}

fn pushWord(alloc: Allocator, word: *std.ArrayList(u8), argv: *std.ArrayList([]const u8), owned: *std.ArrayList([]u8)) !void {
    const copy = try alloc.dupe(u8, word.items);
    errdefer alloc.free(copy);
    try owned.append(alloc, copy);
    try argv.append(alloc, copy);
    word.clearRetainingCapacity();
}

fn writeOption(alloc: Allocator, state: *server.ServerState, id: []const u8, args: []const u8, w: *std.Io.Writer) !void {
    var json: std.Io.Writer.Allocating = .init(alloc);
    defer json.deinit();
    try sessions.writeConfigOptions(&json.writer, state, sessions.activeConfigChoice(state));
    const parsed = std.json.parseFromSlice(std.json.Value, alloc, json.written(), .{}) catch {
        try w.writeAll("The option could not be read.\n");
        return;
    };
    defer parsed.deinit();
    if (parsed.value != .array) return;
    for (parsed.value.array.items) |item| {
        if (item != .object) continue;
        const item_id = stringField(item.object, "id") orelse continue;
        if (!std.mem.eql(u8, item_id, id)) continue;
        try writeOptionRows(w, item.object, args);
        return;
    }
    try w.print("{s} is not available for the current model.\n", .{id});
}

fn stringField(object: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const value = object.get(key) orelse return null;
    return if (value == .string) value.string else null;
}

fn writeOptionRows(w: *std.Io.Writer, option: std.json.ObjectMap, args: []const u8) !void {
    const name = stringField(option, "name") orelse "Option";
    const current = stringField(option, "currentValue") orelse "";
    const current_name = nameOf(option, current) orelse current;
    try w.print("{s}: {s}\n", .{ name, current_name });
    if (args.len > 0) {
        try w.writeAll("Change it from the picker under the message box.\n");
    }
    const list = option.get("options") orelse return;
    if (list != .array) return;
    var shown: usize = 0;
    const cap: usize = 60;
    var total: usize = 0;
    for (list.array.items) |item| total += countChoices(item);
    try w.writeAll("\nChoices\n");
    for (list.array.items) |item| {
        if (item != .object) continue;
        if (item.object.get("options")) |nested| {
            if (nested != .array) continue;
            if (stringField(item.object, "name")) |group| try w.print("{s}\n", .{group});
            for (nested.array.items) |choice| try writeChoice(w, choice, current, &shown, cap);
        } else try writeChoice(w, item, current, &shown, cap);
    }
    if (total > shown) try w.print("and {d} more\n", .{total - shown});
}

fn countChoices(item: std.json.Value) usize {
    if (item != .object) return 0;
    const nested = item.object.get("options") orelse return 1;
    return if (nested == .array) nested.array.items.len else 0;
}

fn writeChoice(w: *std.Io.Writer, choice: std.json.Value, current: []const u8, shown: *usize, cap: usize) !void {
    if (choice != .object or shown.* >= cap) return;
    const value = stringField(choice.object, "value") orelse return;
    const name = stringField(choice.object, "name") orelse value;
    shown.* += 1;
    const mark: []const u8 = if (std.mem.eql(u8, value, current)) "*" else " ";
    try w.print("{s} {s}", .{ mark, value });
    if (!std.mem.eql(u8, name, value)) try w.print("  {s}", .{name});
    try w.writeByte('\n');
}

fn nameOf(option: std.json.ObjectMap, value: []const u8) ?[]const u8 {
    const list = option.get("options") orelse return null;
    if (list != .array) return null;
    for (list.array.items) |item| {
        if (item != .object) continue;
        if (item.object.get("options")) |nested| {
            if (nested != .array) continue;
            for (nested.array.items) |choice| if (choiceName(choice, value)) |found| return found;
        } else if (choiceName(item, value)) |found| return found;
    }
    return null;
}

fn choiceName(choice: std.json.Value, value: []const u8) ?[]const u8 {
    if (choice != .object) return null;
    const candidate = stringField(choice.object, "value") orelse return null;
    if (!std.mem.eql(u8, candidate, value)) return null;
    return stringField(choice.object, "name");
}

test "parse reads the command name and the rest of the line" {
    const parsed = parse("  /mcp add  slack ").?;
    try std.testing.expectEqualStrings("mcp", parsed.entry.name);
    try std.testing.expectEqualStrings("add  slack", parsed.args);
    try std.testing.expect(parse("/nothing") == null);
    try std.testing.expect(parse("status") == null);
    try std.testing.expect(parse("/mcpx") == null);
}

test "split words keeps quoted runs whole" {
    const alloc = std.testing.allocator;
    var argv: std.ArrayList([]const u8) = .empty;
    defer argv.deinit(alloc);
    var owned: std.ArrayList([]u8) = .empty;
    defer {
        for (owned.items) |item| alloc.free(item);
        owned.deinit(alloc);
    }
    try std.testing.expect(try splitWords(alloc, "add x -- \"a b\" 'c d' e", &argv, &owned));
    try std.testing.expectEqual(@as(usize, 6), argv.items.len);
    try std.testing.expectEqualStrings("a b", argv.items[3]);
    try std.testing.expectEqualStrings("c d", argv.items[4]);
    var open: std.ArrayList([]const u8) = .empty;
    defer open.deinit(alloc);
    var open_owned: std.ArrayList([]u8) = .empty;
    defer open_owned.deinit(alloc);
    try std.testing.expect(!try splitWords(alloc, "\"unclosed", &open, &open_owned));
}

test "every entry has a unique name apart from the native commands" {
    for (&entries, 0..) |entry, index| {
        for (entries[index + 1 ..]) |other| try std.testing.expect(!std.mem.eql(u8, entry.name, other.name));
        for (output_contracts.StatusSnapshot.native_acp_commands) |native| {
            try std.testing.expect(!std.mem.eql(u8, entry.name, native.name));
        }
    }
}
