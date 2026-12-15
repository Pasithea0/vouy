//! `vouy crew list|create|rm|pin|history|send`: command line over saved Crew
//! mates in `~/.vouy/crew.json` and per-mate histories in `~/.vouy/crew/<id>.json`.

const std = @import("std");
const io_mod = @import("../shared/io.zig");
const crew = @import("crew.zig");

const Allocator = std.mem.Allocator;

const usage =
    \\usage: vouy crew list [--json]
    \\       vouy crew create <name> [--role R] [--personality P] [--model M] [--workspace DIR] [--avatar N] [--pinned] [--json]
    \\       vouy crew rm <id-or-name> [--json]
    \\       vouy crew pin <id-or-name> [--json]
    \\       vouy crew history <id-or-name> [--json]
    \\       vouy crew send <id-or-name> <message> [--json]
    \\
;

fn writeOut(text: []const u8) void {
    std.Io.File.stdout().writeStreamingAll(io_mod.getIo(), text) catch {};
}

fn writeErr(text: []const u8) void {
    std.Io.File.stderr().writeStreamingAll(io_mod.getIo(), text) catch {};
}

pub fn nowMs() u64 {
    const now = std.Io.Clock.real.now(io_mod.getIo());
    const ms = @divFloor(now.nanoseconds, 1_000_000);
    return if (ms > 0) @intCast(ms) else 0;
}

const Parsed = struct {
    request: crew.Request,
    json: bool = false,
};

fn parse(alloc: Allocator, args: []const [:0]const u8, words: *std.ArrayList(u8)) !?Parsed {
    if (args.len == 0) return null;
    var parsed: Parsed = .{ .request = .{} };
    const verb = args[0];
    if (std.mem.eql(u8, verb, "rm") or std.mem.eql(u8, verb, "remove")) {
        parsed.request.op = "remove";
    } else if (std.mem.eql(u8, verb, "add")) {
        parsed.request.op = "create";
    } else if (std.mem.eql(u8, verb, "list") or
        std.mem.eql(u8, verb, "create") or
        std.mem.eql(u8, verb, "pin") or
        std.mem.eql(u8, verb, "history") or
        std.mem.eql(u8, verb, "send"))
    {
        parsed.request.op = verb;
    } else {
        return null;
    }

    var index: usize = 1;
    while (index < args.len) : (index += 1) {
        const arg = args[index];
        if (std.mem.eql(u8, arg, "--json")) {
            parsed.json = true;
            continue;
        }
        if (std.mem.eql(u8, arg, "--pinned")) {
            parsed.request.pinned = true;
            continue;
        }
        const takes_value = std.mem.eql(u8, arg, "--role") or
            std.mem.eql(u8, arg, "--personality") or
            std.mem.eql(u8, arg, "--model") or
            std.mem.eql(u8, arg, "--workspace") or
            std.mem.eql(u8, arg, "--folder") or
            std.mem.eql(u8, arg, "--avatar");
        if (takes_value) {
            index += 1;
            if (index >= args.len) return null;
            const value = args[index];
            if (std.mem.eql(u8, arg, "--role")) parsed.request.role = value;
            if (std.mem.eql(u8, arg, "--personality")) parsed.request.personality = value;
            if (std.mem.eql(u8, arg, "--model")) parsed.request.model = value;
            if (std.mem.eql(u8, arg, "--workspace") or std.mem.eql(u8, arg, "--folder")) parsed.request.workspace = value;
            if (std.mem.eql(u8, arg, "--avatar")) {
                const n = std.fmt.parseInt(u32, value, 10) catch return null;
                parsed.request.avatar_idx = @intCast(n % 4);
            }
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--")) return null;

        if (std.mem.eql(u8, parsed.request.op, "create")) {
            if (words.items.len > 0) try words.append(alloc, ' ');
            try words.appendSlice(alloc, arg);
        } else if (std.mem.eql(u8, parsed.request.op, "send")) {
            if (parsed.request.id.len == 0) {
                parsed.request.id = arg;
            } else {
                if (words.items.len > 0) try words.append(alloc, ' ');
                try words.appendSlice(alloc, arg);
            }
        } else if (parsed.request.id.len == 0) {
            parsed.request.id = arg;
        } else {
            return null;
        }
    }

    if (std.mem.eql(u8, parsed.request.op, "create") and words.items.len > 0) {
        parsed.request.name = words.items;
    } else if (std.mem.eql(u8, parsed.request.op, "send") and words.items.len > 0) {
        parsed.request.message = words.items;
    }
    return parsed;
}

fn stringOf(object: std.json.ObjectMap, key: []const u8) []const u8 {
    const value = object.get(key) orelse return "";
    return if (value == .string) value.string else "";
}

fn boolOf(object: std.json.ObjectMap, key: []const u8) bool {
    const value = object.get(key) orelse return false;
    return value == .bool and value.bool;
}

fn writeHumanList(alloc: Allocator, json_text: []const u8) !void {
    var tree = try std.json.parseFromSlice(std.json.Value, alloc, json_text, .{});
    defer tree.deinit();
    const list = tree.value.object.get("bots") orelse {
        writeOut(json_text);
        writeOut("\n");
        return;
    };
    if (list.array.items.len == 0) {
        writeOut("No Crew mates yet. Add one with `vouy crew create <name>`.\n");
        return;
    }
    for (list.array.items) |item| {
        const obj = item.object;
        const model = stringOf(obj, "model");
        const text = try std.fmt.allocPrint(alloc, "{s}  {s}  ({s}){s}{s}{s}\n", .{
            stringOf(obj, "id"),
            stringOf(obj, "name"),
            stringOf(obj, "role"),
            if (boolOf(obj, "pinned")) "  [pinned]" else "",
            if (model.len > 0) "  model:" else "",
            model,
        });
        defer alloc.free(text);
        writeOut(text);
    }
}

fn writeHumanHistory(alloc: Allocator, json_text: []const u8) !void {
    var tree = try std.json.parseFromSlice(std.json.Value, alloc, json_text, .{});
    defer tree.deinit();
    const list = tree.value.object.get("messages") orelse {
        writeOut(json_text);
        writeOut("\n");
        return;
    };
    if (list.array.items.len == 0) {
        writeOut("No messages yet.\n");
        return;
    }
    for (list.array.items) |item| {
        const obj = item.object;
        const from = stringOf(obj, "from_bot");
        const sender: []const u8 = if (from.len > 0) from else "you";
        const line = try std.fmt.allocPrint(alloc, "{s}: {s}\n", .{ sender, stringOf(obj, "text") });
        defer alloc.free(line);
        writeOut(line);
    }
}

pub fn run(alloc: Allocator, args: []const [:0]const u8) !u8 {
    var words: std.ArrayList(u8) = .empty;
    defer words.deinit(alloc);
    const parsed = (try parse(alloc, args, &words)) orelse {
        writeErr(usage);
        return 2;
    };
    const home = io_mod.homeDir() orelse {
        writeErr("vouy crew: no home folder\n");
        return 1;
    };
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    crew.handle(alloc, home, parsed.request, nowMs(), &out.writer) catch |err| {
        const known: crew.Error = @errorCast(err);
        writeErr("vouy crew: ");
        writeErr(crew.errorMessage(known));
        writeErr("\n");
        return 1;
    };
    const text = out.writer.buffered();
    if (parsed.json) {
        writeOut(text);
        writeOut("\n");
    } else if (std.mem.eql(u8, parsed.request.op, "list")) {
        try writeHumanList(alloc, text);
    } else if (std.mem.eql(u8, parsed.request.op, "history")) {
        try writeHumanHistory(alloc, text);
    } else {
        writeOut(text);
        writeOut("\n");
    }
    return 0;
}
