//! Crew: named AI teammates saved in `~/.vouy/crew.json` with per-mate chat
//! histories in `~/.vouy/crew/<id>.json`, shared between the Zig CLI (`vouy crew`)
//! and the Vouy desktop app (`app/src/crew.rs`).

const std = @import("std");
const io_mod = @import("../shared/io.zig");
const profile_paths = @import("../shared/profile_paths.zig");

const Allocator = std.mem.Allocator;

const crew_file_name = "crew.json";
const crew_dir_name = "crew";
const max_file_bytes: usize = 512 * 1024;
const max_id_bytes: usize = 48;
pub const max_mates: usize = 64;
pub const default_accent_hex: u32 = 0x3B82F6;

pub const Error = error{
    MissingName,
    MissingTarget,
    MissingMessage,
    UnknownMate,
    UnknownOp,
    TooMany,
    SaveFailed,
    OutOfMemory,
    WriteFailed,
};

pub fn errorMessage(err: Error) []const u8 {
    return switch (err) {
        error.MissingName => "Give the mate a name",
        error.MissingTarget => "Name the mate by id or name",
        error.MissingMessage => "Include a message to send",
        error.UnknownMate => "No Crew mate matches that id or name",
        error.UnknownOp => "Unknown Crew operation",
        error.TooMany => "Too many Crew mates; remove one first",
        error.SaveFailed => "Could not save Crew data",
        error.OutOfMemory => "Out of memory",
        error.WriteFailed => "Could not write the answer",
    };
}

pub const BotProfile = struct {
    id: []const u8,
    name: []const u8,
    role: []const u8 = "Coworker",
    personality: []const u8 = "",
    workspace: ?[]const u8 = null,
    instance_id: ?[]const u8 = null,
    pinned: bool = false,
    accent_hex: u32 = default_accent_hex,
    avatar_idx: u8 = 0,
    model: ?[]const u8 = null,
    status: []const u8 = "Idle",
    last_message: []const u8 = "",
    last_time: []const u8 = "",
};

pub const CrewMessage = struct {
    id: []const u8,
    from_bot: ?[]const u8 = null,
    forwarded_to: ?[]const u8 = null,
    text: []const u8,
    ts_ms: u64 = 0,
};

pub const Request = struct {
    op: []const u8 = "list",
    id: []const u8 = "",
    name: []const u8 = "",
    role: []const u8 = "",
    personality: []const u8 = "",
    workspace: []const u8 = "",
    instance_id: []const u8 = "",
    model: []const u8 = "",
    avatar_idx: u8 = 0,
    pinned: bool = false,
    message: []const u8 = "",
};

/// Normalizes a raw name or id into a filesystem-safe slug matching `app/src/crew.rs::safe_id`.
pub fn safeId(alloc: Allocator, raw: []const u8) Allocator.Error![]u8 {
    var out: std.ArrayList(u8) = .empty;
    errdefer out.deinit(alloc);
    for (raw) |c| {
        if (std.ascii.isAlphanumeric(c)) {
            if (out.items.len < max_id_bytes) {
                try out.append(alloc, std.ascii.toLower(c));
            }
        } else if ((c == '-' or c == '_' or std.ascii.isWhitespace(c)) and out.items.len > 0 and out.items[out.items.len - 1] != '-') {
            if (out.items.len < max_id_bytes) {
                try out.append(alloc, '-');
            }
        }
    }
    while (out.items.len > 0 and out.items[out.items.len - 1] == '-') {
        _ = out.pop();
    }
    if (out.items.len == 0) {
        try out.appendSlice(alloc, "bot");
    }
    return out.toOwnedSlice(alloc);
}

fn crewFilePath(alloc: Allocator, home: []const u8) ![]u8 {
    return profile_paths.rootPath(alloc, home, &.{crew_file_name});
}

fn crewHistoryDir(alloc: Allocator, home: []const u8) ![]u8 {
    return profile_paths.rootPath(alloc, home, &.{crew_dir_name});
}

fn crewHistoryPath(alloc: Allocator, home: []const u8, bot_id: []const u8) ![]u8 {
    const slug = try safeId(alloc, bot_id);
    defer alloc.free(slug);
    const filename = try std.fmt.allocPrint(alloc, "{s}.json", .{slug});
    defer alloc.free(filename);
    return profile_paths.rootPath(alloc, home, &.{ crew_dir_name, filename });
}

fn readOptionalFile(alloc: Allocator, path: []const u8) ?[]u8 {
    var file = io_mod.openExistingReadOnlyRegularFile(std.Io.Dir.cwd(), path, .no_follow) catch return null;
    defer file.close(io_mod.getIo());
    return io_mod.readFileToEnd(alloc, &file, max_file_bytes) catch null;
}

fn trimNonEmpty(raw: []const u8) ?[]const u8 {
    const trimmed = std.mem.trim(u8, raw, " \t\r\n");
    return if (trimmed.len > 0) trimmed else null;
}

fn jsonString(obj: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const val = obj.get(key) orelse return null;
    return if (val == .string) val.string else null;
}

fn jsonTrimmedNonEmpty(obj: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const raw = jsonString(obj, key) orelse return null;
    return trimNonEmpty(raw);
}

fn jsonBool(obj: std.json.ObjectMap, key: []const u8, default: bool) bool {
    const val = obj.get(key) orelse return default;
    return if (val == .bool) val.bool else default;
}

fn jsonU64(obj: std.json.ObjectMap, key: []const u8, default: u64) u64 {
    const val = obj.get(key) orelse return default;
    if (val == .integer and val.integer >= 0) return @intCast(val.integer);
    return default;
}

fn parseBot(arena: Allocator, val: std.json.Value) Allocator.Error!?BotProfile {
    if (val != .object) return null;
    const obj = val.object;
    const id = jsonTrimmedNonEmpty(obj, "id") orelse return null;
    const name = jsonTrimmedNonEmpty(obj, "name") orelse id;
    const role = jsonString(obj, "role") orelse "Coworker";
    const personality = jsonString(obj, "personality") orelse "";
    const workspace = jsonTrimmedNonEmpty(obj, "workspace");
    const instance_id = jsonTrimmedNonEmpty(obj, "instance_id");
    const model = jsonTrimmedNonEmpty(obj, "model");
    const default_status: []const u8 = if (instance_id != null) "Hosted" else "Idle";
    const status = jsonTrimmedNonEmpty(obj, "status") orelse default_status;
    const last_message = jsonString(obj, "last_message") orelse "";
    const last_time = jsonString(obj, "last_time") orelse "";
    const accent_raw = jsonU64(obj, "accent_hex", default_accent_hex);
    const avatar_raw = jsonU64(obj, "avatar_idx", 0);

    return .{
        .id = try arena.dupe(u8, id),
        .name = try arena.dupe(u8, name),
        .role = try arena.dupe(u8, role),
        .personality = try arena.dupe(u8, personality),
        .workspace = if (workspace) |s| try arena.dupe(u8, s) else null,
        .instance_id = if (instance_id) |s| try arena.dupe(u8, s) else null,
        .pinned = jsonBool(obj, "pinned", false),
        .accent_hex = @truncate(accent_raw),
        .avatar_idx = @intCast(avatar_raw % 4),
        .model = if (model) |s| try arena.dupe(u8, s) else null,
        .status = try arena.dupe(u8, status),
        .last_message = try arena.dupe(u8, last_message),
        .last_time = try arena.dupe(u8, last_time),
    };
}

fn parseMessage(arena: Allocator, val: std.json.Value) Allocator.Error!?CrewMessage {
    if (val != .object) return null;
    const obj = val.object;
    const id = jsonTrimmedNonEmpty(obj, "id") orelse return null;
    const from_bot = jsonTrimmedNonEmpty(obj, "from_bot");
    const forwarded_to = jsonTrimmedNonEmpty(obj, "forwarded_to");
    const text = jsonString(obj, "text") orelse "";
    const ts_ms = jsonU64(obj, "ts_ms", 0);
    return .{
        .id = try arena.dupe(u8, id),
        .from_bot = if (from_bot) |s| try arena.dupe(u8, s) else null,
        .forwarded_to = if (forwarded_to) |s| try arena.dupe(u8, s) else null,
        .text = try arena.dupe(u8, text),
        .ts_ms = ts_ms,
    };
}

pub const Store = struct {
    arena: std.heap.ArenaAllocator,
    bots: std.ArrayList(BotProfile) = .empty,

    /// Loads `~/.vouy/crew.json`. Starts empty if the file does not exist.
    pub fn open(alloc: Allocator, home: []const u8) Allocator.Error!Store {
        var store: Store = .{ .arena = .init(alloc) };
        errdefer store.arena.deinit();
        const path = crewFilePath(alloc, home) catch return store;
        defer alloc.free(path);
        const bytes = readOptionalFile(alloc, path) orelse return store;
        defer alloc.free(bytes);

        const arena = store.arena.allocator();
        const root = std.json.parseFromSliceLeaky(std.json.Value, arena, bytes, .{}) catch return store;
        const items: []const std.json.Value = switch (root) {
            .array => |arr| arr.items,
            .object => |obj| blk: {
                const bots_val = obj.get("bots") orelse return store;
                break :blk if (bots_val == .array) bots_val.array.items else return store;
            },
            else => return store,
        };
        for (items) |item| {
            if (store.bots.items.len >= max_mates) break;
            if (try parseBot(arena, item)) |bot| {
                try store.bots.append(arena, bot);
            }
        }
        return store;
    }

    pub fn deinit(self: *Store) void {
        self.arena.deinit();
    }

    pub fn commit(self: *const Store, alloc: Allocator, home: []const u8) Error!void {
        const root_dir = profile_paths.rootDir(alloc, home) catch return error.SaveFailed;
        defer alloc.free(root_dir);
        std.Io.Dir.cwd().createDirPath(io_mod.getIo(), root_dir) catch return error.SaveFailed;

        const path = crewFilePath(alloc, home) catch return error.SaveFailed;
        defer alloc.free(path);

        var out: std.Io.Writer.Allocating = .init(alloc);
        defer out.deinit();
        var json: std.json.Stringify = .{ .writer = &out.writer, .options = .{ .whitespace = .indent_2 } };
        json.beginArray() catch return error.SaveFailed;
        for (self.bots.items) |bot| {
            writeBot(&json, bot) catch return error.SaveFailed;
        }
        json.endArray() catch return error.SaveFailed;
        io_mod.writeFileAtomic(alloc, path, out.writer.buffered()) catch return error.SaveFailed;
    }

    pub fn findIndex(self: *const Store, alloc: Allocator, id_or_name: []const u8) ?usize {
        const trimmed = trimNonEmpty(id_or_name) orelse return null;
        for (self.bots.items, 0..) |bot, i| {
            if (std.mem.eql(u8, bot.id, trimmed)) return i;
        }
        const slug = safeId(alloc, trimmed) catch null;
        defer if (slug) |s| alloc.free(s);
        if (slug) |s| {
            for (self.bots.items, 0..) |bot, i| {
                if (std.mem.eql(u8, bot.id, s)) return i;
            }
        }
        for (self.bots.items, 0..) |bot, i| {
            if (std.ascii.eqlIgnoreCase(bot.name, trimmed)) return i;
        }
        return null;
    }

    pub fn find(self: *Store, alloc: Allocator, id_or_name: []const u8) ?*BotProfile {
        const idx = self.findIndex(alloc, id_or_name) orelse return null;
        return &self.bots.items[idx];
    }

    pub fn create(self: *Store, req: Request) Error!*BotProfile {
        const name = trimNonEmpty(req.name) orelse return error.MissingName;
        const arena = self.arena.allocator();
        const id = try safeId(arena, if (trimNonEmpty(req.id)) |raw_id| raw_id else name);
        const role = trimNonEmpty(req.role) orelse "Coworker";
        const personality = std.mem.trim(u8, req.personality, " \t\r\n");
        const workspace = trimNonEmpty(req.workspace);
        const instance_id = trimNonEmpty(req.instance_id);
        const model = trimNonEmpty(req.model);
        const status: []const u8 = if (instance_id != null) "Hosted" else "Idle";

        const bot: BotProfile = .{
            .id = id,
            .name = try arena.dupe(u8, name),
            .role = try arena.dupe(u8, role),
            .personality = try arena.dupe(u8, personality),
            .workspace = if (workspace) |s| try arena.dupe(u8, s) else null,
            .instance_id = if (instance_id) |s| try arena.dupe(u8, s) else null,
            .pinned = req.pinned,
            .accent_hex = default_accent_hex,
            .avatar_idx = req.avatar_idx % 4,
            .model = if (model) |s| try arena.dupe(u8, s) else null,
            .status = status,
            .last_message = "",
            .last_time = "",
        };

        for (self.bots.items) |*existing| {
            if (std.mem.eql(u8, existing.id, bot.id)) {
                existing.* = bot;
                return existing;
            }
        }
        if (self.bots.items.len >= max_mates) return error.TooMany;
        try self.bots.append(arena, bot);
        return &self.bots.items[self.bots.items.len - 1];
    }

    pub fn remove(self: *Store, alloc: Allocator, home: []const u8, id_or_name: []const u8) Error![]const u8 {
        const idx = self.findIndex(alloc, id_or_name) orelse return error.UnknownMate;
        const removed_id = self.bots.items[idx].id;
        _ = self.bots.orderedRemove(idx);
        if (crewHistoryPath(alloc, home, removed_id)) |hist_path| {
            defer alloc.free(hist_path);
            std.Io.Dir.cwd().deleteFile(io_mod.getIo(), hist_path) catch {};
        } else |_| {}
        return removed_id;
    }

    pub fn togglePin(self: *Store, alloc: Allocator, id_or_name: []const u8) Error!*BotProfile {
        const bot = self.find(alloc, id_or_name) orelse return error.UnknownMate;
        bot.pinned = !bot.pinned;
        return bot;
    }
};

pub const MessageList = struct {
    arena: std.heap.ArenaAllocator,
    messages: std.ArrayList(CrewMessage) = .empty,

    pub fn open(alloc: Allocator, home: []const u8, bot_id: []const u8) Allocator.Error!MessageList {
        var list: MessageList = .{ .arena = .init(alloc) };
        errdefer list.arena.deinit();
        const path = crewHistoryPath(alloc, home, bot_id) catch return list;
        defer alloc.free(path);
        const bytes = readOptionalFile(alloc, path) orelse return list;
        defer alloc.free(bytes);

        const arena = list.arena.allocator();
        const root = std.json.parseFromSliceLeaky(std.json.Value, arena, bytes, .{}) catch return list;
        if (root != .array) return list;
        for (root.array.items) |item| {
            if (try parseMessage(arena, item)) |msg| {
                try list.messages.append(arena, msg);
            }
        }
        return list;
    }

    pub fn deinit(self: *MessageList) void {
        self.arena.deinit();
    }

    pub fn appendAndSave(self: *MessageList, alloc: Allocator, home: []const u8, bot_id: []const u8, text: []const u8, ts_ms: u64) Error!CrewMessage {
        const arena = self.arena.allocator();
        const id = try std.fmt.allocPrint(arena, "msg-{d}-{d}", .{ ts_ms, self.messages.items.len + 1 });
        const msg: CrewMessage = .{
            .id = id,
            .from_bot = null,
            .forwarded_to = null,
            .text = try arena.dupe(u8, text),
            .ts_ms = ts_ms,
        };
        try self.messages.append(arena, msg);

        const dir = crewHistoryDir(alloc, home) catch return error.SaveFailed;
        defer alloc.free(dir);
        std.Io.Dir.cwd().createDirPath(io_mod.getIo(), dir) catch return error.SaveFailed;

        const path = crewHistoryPath(alloc, home, bot_id) catch return error.SaveFailed;
        defer alloc.free(path);

        var out: std.Io.Writer.Allocating = .init(alloc);
        defer out.deinit();
        var json: std.json.Stringify = .{ .writer = &out.writer, .options = .{ .whitespace = .indent_2 } };
        json.beginArray() catch return error.SaveFailed;
        for (self.messages.items) |m| {
            writeMessage(&json, m) catch return error.SaveFailed;
        }
        json.endArray() catch return error.SaveFailed;
        io_mod.writeFileAtomic(alloc, path, out.writer.buffered()) catch return error.SaveFailed;
        return msg;
    }
};

/// Builds the persona prompt for a mate, matching `app/src/crew.rs::build_bot_prompt`.
pub fn buildBotPrompt(alloc: Allocator, bot: BotProfile, user_text: []const u8) Allocator.Error![]u8 {
    const scope = if (bot.instance_id) |inst|
        try std.fmt.allocPrint(alloc, "You are running in hosted remote instance {s}.", .{inst})
    else
        try alloc.dupe(u8, "You are running locally in the user's Vouy workspace.");
    defer alloc.free(scope);

    return std.fmt.allocPrint(
        alloc,
        "You are {s}, a human-like AI coworker on the user's team. Role: {s}. Personality: {s} {s} " ++
            "Reply warmly, concisely, and naturally like a real teammate. Never dump raw tool logs, shell traces, or noisy command output. " ++
            "Summarize what you did or found clearly, and if another teammate should handle a follow-up step, tag them with @Name (such as @Design mate or @QA mate).\n\nMessage from teammate:\n{s}",
        .{ bot.name, bot.role, bot.personality, scope, std.mem.trim(u8, user_text, " \t\r\n") },
    );
}

fn writeBot(json: *std.json.Stringify, bot: BotProfile) Error!void {
    json.beginObject() catch return error.WriteFailed;
    inline for (.{
        .{ "id", bot.id },
        .{ "name", bot.name },
        .{ "role", bot.role },
        .{ "personality", bot.personality },
        .{ "workspace", bot.workspace },
        .{ "instance_id", bot.instance_id },
        .{ "pinned", bot.pinned },
        .{ "accent_hex", bot.accent_hex },
        .{ "avatar_idx", bot.avatar_idx % 4 },
        .{ "model", bot.model },
        .{ "status", bot.status },
        .{ "last_message", bot.last_message },
        .{ "last_time", bot.last_time },
    }) |pair| {
        json.objectField(pair[0]) catch return error.WriteFailed;
        json.write(pair[1]) catch return error.WriteFailed;
    }
    json.endObject() catch return error.WriteFailed;
}

fn writeMessage(json: *std.json.Stringify, msg: CrewMessage) Error!void {
    json.beginObject() catch return error.WriteFailed;
    inline for (.{
        .{ "id", msg.id },
        .{ "from_bot", msg.from_bot },
        .{ "forwarded_to", msg.forwarded_to },
        .{ "text", msg.text },
        .{ "ts_ms", msg.ts_ms },
    }) |pair| {
        json.objectField(pair[0]) catch return error.WriteFailed;
        json.write(pair[1]) catch return error.WriteFailed;
    }
    json.endObject() catch return error.WriteFailed;
}

pub fn handle(alloc: Allocator, home: []const u8, req: Request, now_ms: u64, writer: *std.Io.Writer) Error!void {
    var store = try Store.open(alloc, home);
    defer store.deinit();

    var json: std.json.Stringify = .{ .writer = writer };

    if (std.mem.eql(u8, req.op, "list")) {
        json.beginObject() catch return error.WriteFailed;
        json.objectField("bots") catch return error.WriteFailed;
        json.beginArray() catch return error.WriteFailed;
        for (store.bots.items) |bot| try writeBot(&json, bot);
        json.endArray() catch return error.WriteFailed;
        json.endObject() catch return error.WriteFailed;
        return;
    }

    if (std.mem.eql(u8, req.op, "create")) {
        const bot = try store.create(req);
        try store.commit(alloc, home);
        json.beginObject() catch return error.WriteFailed;
        json.objectField("bot") catch return error.WriteFailed;
        try writeBot(&json, bot.*);
        json.endObject() catch return error.WriteFailed;
        return;
    }

    if (std.mem.eql(u8, req.op, "remove")) {
        if (trimNonEmpty(req.id) == null) return error.MissingTarget;
        const removed_id = try store.remove(alloc, home, req.id);
        try store.commit(alloc, home);
        json.beginObject() catch return error.WriteFailed;
        json.objectField("removed") catch return error.WriteFailed;
        json.write(removed_id) catch return error.WriteFailed;
        json.endObject() catch return error.WriteFailed;
        return;
    }

    if (std.mem.eql(u8, req.op, "pin")) {
        if (trimNonEmpty(req.id) == null) return error.MissingTarget;
        const bot = try store.togglePin(alloc, req.id);
        try store.commit(alloc, home);
        json.beginObject() catch return error.WriteFailed;
        json.objectField("bot") catch return error.WriteFailed;
        try writeBot(&json, bot.*);
        json.endObject() catch return error.WriteFailed;
        return;
    }

    if (std.mem.eql(u8, req.op, "history")) {
        if (trimNonEmpty(req.id) == null) return error.MissingTarget;
        const bot = store.find(alloc, req.id) orelse return error.UnknownMate;
        var list = try MessageList.open(alloc, home, bot.id);
        defer list.deinit();
        json.beginObject() catch return error.WriteFailed;
        json.objectField("bot_id") catch return error.WriteFailed;
        json.write(bot.id) catch return error.WriteFailed;
        json.objectField("messages") catch return error.WriteFailed;
        json.beginArray() catch return error.WriteFailed;
        for (list.messages.items) |msg| try writeMessage(&json, msg);
        json.endArray() catch return error.WriteFailed;
        json.endObject() catch return error.WriteFailed;
        return;
    }

    if (std.mem.eql(u8, req.op, "send")) {
        if (trimNonEmpty(req.id) == null) return error.MissingTarget;
        const text = trimNonEmpty(req.message) orelse return error.MissingMessage;
        const bot = store.find(alloc, req.id) orelse return error.UnknownMate;
        var list = try MessageList.open(alloc, home, bot.id);
        defer list.deinit();
        const msg = try list.appendAndSave(alloc, home, bot.id, text, now_ms);

        const arena = store.arena.allocator();
        bot.last_message = try arena.dupe(u8, text);
        bot.last_time = "just now";
        try store.commit(alloc, home);

        const prompt = try buildBotPrompt(alloc, bot.*, text);
        defer alloc.free(prompt);

        json.beginObject() catch return error.WriteFailed;
        json.objectField("bot") catch return error.WriteFailed;
        try writeBot(&json, bot.*);
        json.objectField("message") catch return error.WriteFailed;
        try writeMessage(&json, msg);
        json.objectField("prompt") catch return error.WriteFailed;
        json.write(prompt) catch return error.WriteFailed;
        json.endObject() catch return error.WriteFailed;
        return;
    }

    return error.UnknownOp;
}

fn testHome(tmp: *std.testing.TmpDir) ![]u8 {
    return io_mod.dirRealpathAlloc(std.testing.allocator, tmp.dir, ".");
}

fn runTestOp(home: []const u8, req: Request, now_ms: u64) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(std.testing.allocator);
    errdefer out.deinit();
    try handle(std.testing.allocator, home, req, now_ms, &out.writer);
    return out.toOwnedSlice();
}

test "crew starts empty when crew.json does not exist" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try testHome(&tmp);
    defer alloc.free(home);

    const listed = try runTestOp(home, .{ .op = "list" }, 0);
    defer alloc.free(listed);
    try std.testing.expectEqualStrings("{\"bots\":[]}", listed);

    // Listing an empty store must not create crew.json.
    const file_path = try crewFilePath(alloc, home);
    defer alloc.free(file_path);
    try std.testing.expect(readOptionalFile(alloc, file_path) == null);
}

test "crew create, list, pin, rm, and JSON round-trip" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try testHome(&tmp);
    defer alloc.free(home);

    const created = try runTestOp(home, .{
        .op = "create",
        .name = "Design mate",
        .role = "Product Designer",
        .personality = "Detail-oriented visual designer.",
        .model = "claude-sonnet",
        .workspace = "/tmp/design",
        .avatar_idx = 5, // wraps mod 4 -> 1
        .pinned = true,
    }, 1000);
    defer alloc.free(created);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"id\":\"design-mate\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"role\":\"Product Designer\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"model\":\"claude-sonnet\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"workspace\":\"/tmp/design\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"avatar_idx\":1") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"pinned\":true") != null);

    // Verify on-disk crew.json is a top-level JSON array matching app/src/crew.rs.
    const file_path = try crewFilePath(alloc, home);
    defer alloc.free(file_path);
    const raw = readOptionalFile(alloc, file_path).?;
    defer alloc.free(raw);
    try std.testing.expect(std.mem.startsWith(u8, std.mem.trimStart(u8, raw, " \t\r\n"), "["));

    // Reload via list and verify round-trip.
    const listed = try runTestOp(home, .{ .op = "list" }, 1001);
    defer alloc.free(listed);
    try std.testing.expect(std.mem.indexOf(u8, listed, "\"id\":\"design-mate\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, listed, "\"personality\":\"Detail-oriented visual designer.\"") != null);

    // Toggle pin off by name (case-insensitive).
    const unpinned = try runTestOp(home, .{ .op = "pin", .id = "design mate" }, 1002);
    defer alloc.free(unpinned);
    try std.testing.expect(std.mem.indexOf(u8, unpinned, "\"pinned\":false") != null);

    // Toggle pin back on by id.
    const repinned = try runTestOp(home, .{ .op = "pin", .id = "design-mate" }, 1003);
    defer alloc.free(repinned);
    try std.testing.expect(std.mem.indexOf(u8, repinned, "\"pinned\":true") != null);

    // Remove by id and confirm empty.
    const removed = try runTestOp(home, .{ .op = "remove", .id = "design-mate" }, 1004);
    defer alloc.free(removed);
    try std.testing.expectEqualStrings("{\"removed\":\"design-mate\"}", removed);

    const after_rm = try runTestOp(home, .{ .op = "list" }, 1005);
    defer alloc.free(after_rm);
    try std.testing.expectEqualStrings("{\"bots\":[]}", after_rm);

    try std.testing.expectError(error.UnknownMate, runTestOp(home, .{ .op = "remove", .id = "design-mate" }, 1006));
}

test "crew send, history persistence, and cleanup on rm" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try testHome(&tmp);
    defer alloc.free(home);

    const c = try runTestOp(home, .{
        .op = "create",
        .name = "QA mate",
        .role = "Quality Engineer",
        .personality = "Thorough tester.",
    }, 1000);
    alloc.free(c);

    const sent = try runTestOp(home, .{
        .op = "send",
        .id = "qa-mate",
        .message = "Check the sidebar layout",
    }, 1_700_000_001_000);
    defer alloc.free(sent);
    try std.testing.expect(std.mem.indexOf(u8, sent, "\"id\":\"msg-1700000001000-1\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, sent, "\"text\":\"Check the sidebar layout\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, sent, "You are QA mate, a human-like AI coworker") != null);

    const hist = try runTestOp(home, .{ .op = "history", .id = "QA mate" }, 1_700_000_002_000);
    defer alloc.free(hist);
    try std.testing.expect(std.mem.indexOf(u8, hist, "\"bot_id\":\"qa-mate\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, hist, "Check the sidebar layout") != null);

    const hist_path = try crewHistoryPath(alloc, home, "qa-mate");
    defer alloc.free(hist_path);
    const hist_bytes = readOptionalFile(alloc, hist_path).?;
    alloc.free(hist_bytes);

    // Removing the mate also cleans up its history file.
    const rm_res = try runTestOp(home, .{ .op = "remove", .id = "qa-mate" }, 1_700_000_003_000);
    alloc.free(rm_res);
    try std.testing.expect(readOptionalFile(alloc, hist_path) == null);
}

test "crew validates missing inputs and unknown operations" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try testHome(&tmp);
    defer alloc.free(home);

    try std.testing.expectError(error.MissingName, runTestOp(home, .{ .op = "create", .name = "  " }, 0));
    try std.testing.expectError(error.MissingTarget, runTestOp(home, .{ .op = "remove" }, 0));
    try std.testing.expectError(error.MissingTarget, runTestOp(home, .{ .op = "pin" }, 0));
    try std.testing.expectError(error.MissingTarget, runTestOp(home, .{ .op = "history" }, 0));
    try std.testing.expectError(error.MissingTarget, runTestOp(home, .{ .op = "send", .message = "hi" }, 0));
    try std.testing.expectError(error.MissingMessage, runTestOp(home, .{ .op = "send", .id = "x", .message = "  " }, 0));
    try std.testing.expectError(error.UnknownOp, runTestOp(home, .{ .op = "explode" }, 0));
}
