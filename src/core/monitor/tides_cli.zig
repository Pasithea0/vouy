//! `vouy tides list|add|rm|pause|resume|access|due|start|finish`: the command line
//! over the saved Tides. `serve` and `run` start agent turns and live in the
//! Vouy app binary.

const std = @import("std");
const io_mod = @import("../shared/io.zig");
const local_time = @import("../shared/local_time.zig");
const tides = @import("tides.zig");

const Allocator = std.mem.Allocator;

const usage =
    \\usage: vouy tides list [--json]
    \\       vouy tides add <what to do> [--name N] [--folder DIR] [--model M] [--access read|edit|full] (--every 30m | --daily 08:00)
    \\       vouy tides rm|pause|resume <id>
    \\       vouy tides access <id> read|edit|full
    \\       vouy tides due | start <id> | finish <id> [--session S] [--status ok|failed]
    \\       vouy tides run <id> | serve   (Vouy app binary only)
    \\
;

fn writeOut(text: []const u8) void {
    std.Io.File.stdout().writeStreamingAll(io_mod.getIo(), text) catch {};
}

fn writeErr(text: []const u8) void {
    std.Io.File.stderr().writeStreamingAll(io_mod.getIo(), text) catch {};
}

pub fn nowMs() i64 {
    const now = std.Io.Clock.real.now(io_mod.getIo());
    return @intCast(@divFloor(now.nanoseconds, 1_000_000));
}

const Parsed = struct {
    request: tides.Request,
    json: bool = false,
};

fn parse(alloc: Allocator, args: []const [:0]const u8, words: *std.ArrayList(u8)) !?Parsed {
    if (args.len == 0) return null;
    var parsed: Parsed = .{ .request = .{} };
    const verb = args[0];
    parsed.request.op = if (std.mem.eql(u8, verb, "add")) "create" else if (std.mem.eql(u8, verb, "rm")) "remove" else verb;
    var index: usize = 1;
    while (index < args.len) : (index += 1) {
        const arg = args[index];
        if (std.mem.eql(u8, arg, "--json")) {
            parsed.json = true;
            continue;
        }
        const takes_value = std.mem.eql(u8, arg, "--name") or std.mem.eql(u8, arg, "--folder") or std.mem.eql(u8, arg, "--model") or std.mem.eql(u8, arg, "--access") or
            std.mem.eql(u8, arg, "--every") or std.mem.eql(u8, arg, "--daily") or std.mem.eql(u8, arg, "--session") or
            std.mem.eql(u8, arg, "--status");
        if (takes_value) {
            index += 1;
            if (index >= args.len) return null;
            const value = args[index];
            if (std.mem.eql(u8, arg, "--name")) parsed.request.name = value;
            if (std.mem.eql(u8, arg, "--folder")) parsed.request.workspace = value;
            if (std.mem.eql(u8, arg, "--model")) parsed.request.model = value;
            if (std.mem.eql(u8, arg, "--access")) parsed.request.access = value;
            if (std.mem.eql(u8, arg, "--every") or std.mem.eql(u8, arg, "--daily")) parsed.request.schedule = value;
            if (std.mem.eql(u8, arg, "--session")) parsed.request.session = value;
            if (std.mem.eql(u8, arg, "--status")) parsed.request.status = value;
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--")) return null;
        if (std.mem.eql(u8, parsed.request.op, "create")) {
            if (words.items.len > 0) try words.append(alloc, ' ');
            try words.appendSlice(alloc, arg);
        } else if (parsed.request.id.len == 0) {
            parsed.request.id = arg;
        } else if (std.mem.eql(u8, parsed.request.op, "access") and parsed.request.access.len == 0) {
            parsed.request.access = arg;
        } else return null;
    }
    if (words.items.len > 0) parsed.request.prompt = words.items;
    return parsed;
}

fn writeHuman(alloc: Allocator, json_text: []const u8) !void {
    var tree = try std.json.parseFromSlice(std.json.Value, alloc, json_text, .{});
    defer tree.deinit();
    const list = tree.value.object.get("tides") orelse {
        writeOut(json_text);
        writeOut("\n");
        return;
    };
    if (list.array.items.len == 0) {
        writeOut("No Tides yet. Add one with `vouy tides add`.\n");
        return;
    }
    for (list.array.items) |item| {
        const object = item.object;
        const text = try std.fmt.allocPrint(alloc, "{s}  {s}  {s}{s}\n  {s}\n", .{
            stringOf(object, "id"),
            stringOf(object, "schedule"),
            stringOf(object, "name"),
            if (boolOf(object, "paused")) "  (paused)" else "",
            stringOf(object, "workspace"),
        });
        defer alloc.free(text);
        writeOut(text);
    }
}

fn stringOf(object: std.json.ObjectMap, key: []const u8) []const u8 {
    const value = object.get(key) orelse return "";
    return if (value == .string) value.string else "";
}

fn boolOf(object: std.json.ObjectMap, key: []const u8) bool {
    const value = object.get(key) orelse return false;
    return value == .bool and value.bool;
}

pub fn run(alloc: Allocator, args: []const [:0]const u8) !u8 {
    if (args.len > 0 and (std.mem.eql(u8, args[0], "serve") or std.mem.eql(u8, args[0], "run"))) {
        writeErr("vouy tides: serve and run start agent turns; run them with the Vouy app binary\n");
        return 2;
    }
    var words: std.ArrayList(u8) = .empty;
    defer words.deinit(alloc);
    const parsed = (try parse(alloc, args, &words)) orelse {
        writeErr(usage);
        return 2;
    };
    const home = io_mod.homeDir() orelse {
        writeErr("vouy tides: no home folder\n");
        return 1;
    };
    const now = nowMs();
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    tides.handle(alloc, home, parsed.request, now, local_time.offsetSecondsAt(now), &out.writer) catch |err| {
        const known: tides.Error = @errorCast(err);
        writeErr("vouy tides: ");
        writeErr(tides.errorMessage(known));
        writeErr("\n");
        return 1;
    };
    const text = out.writer.buffered();
    const verb = parsed.request.op;
    if (parsed.json or !(std.mem.eql(u8, verb, "list"))) {
        writeOut(text);
        writeOut("\n");
    } else try writeHuman(alloc, text);
    return 0;
}
