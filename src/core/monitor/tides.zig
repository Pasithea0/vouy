//! Tides: recurring agent tasks saved in the profile, shared by the CLI, the
//! ACP `_vouy/tides` method and the desktop app. A Tide is a saved monitor
//! record (`monitors/tides.json`) with a prompt, a workspace, a model and a
//! schedule. When it is due a runner starts a normal agent turn in a new
//! session in its workspace. Schedule arithmetic lives in `schedule.zig`.

const std = @import("std");
const saved = @import("saved.zig");
const schedule = @import("schedule.zig");

const Allocator = std.mem.Allocator;

const store_id = "tides";
const max_name_bytes: usize = 80;

pub const Entry = saved.Entry;

pub const Error = error{
    InvalidSchedule,
    MissingPrompt,
    MissingId,
    PromptTooLong,
    UnknownTide,
    UnknownOp,
    TooMany,
    SaveFailed,
    OutOfMemory,
    WriteFailed,
};

pub fn errorMessage(err: Error) []const u8 {
    return switch (err) {
        error.InvalidSchedule => "The schedule must be an interval such as 30m, 2h or 1d, or a daily time such as 08:00",
        error.MissingPrompt => "A Tide needs something to do",
        error.MissingId => "Name the Tide with its id",
        error.PromptTooLong => "That prompt is too long",
        error.UnknownTide => "No Tide has that id",
        error.UnknownOp => "Unknown Tides operation",
        error.TooMany => "Too many Tides; remove one first",
        error.SaveFailed => "Could not save the Tides",
        error.OutOfMemory => "Out of memory",
        error.WriteFailed => "Could not write the answer",
    };
}

pub const Request = struct {
    op: []const u8 = "list",
    id: []const u8 = "",
    name: []const u8 = "",
    prompt: []const u8 = "",
    workspace: []const u8 = "",
    model: []const u8 = "",
    access: []const u8 = "",
    schedule: []const u8 = "",
    session: []const u8 = "",
    status: []const u8 = "",
};

pub const Store = struct {
    arena: std.heap.ArenaAllocator,
    next_id: u64 = 1,
    entries: std.ArrayList(Entry) = .empty,

    pub fn open(alloc: Allocator, home: []const u8) Allocator.Error!Store {
        var store: Store = .{ .arena = .init(alloc) };
        errdefer store.arena.deinit();
        var loaded = saved.load(alloc, home, store_id) orelse return store;
        defer loaded.deinit();
        store.next_id = loaded.next_id;
        const arena = store.arena.allocator();
        for (loaded.entries) |entry| {
            try store.entries.append(arena, .{
                .id = try arena.dupe(u8, entry.id),
                .label = try arena.dupe(u8, entry.label),
                .every = try dupeOptional(arena, entry.every),
                .prompt = try dupeOptional(arena, entry.prompt),
                .next_run_ms = entry.next_run_ms,
                .workspace = try dupeOptional(arena, entry.workspace),
                .model = try dupeOptional(arena, entry.model),
                .access = try dupeOptional(arena, entry.access),
                .paused = entry.paused,
                .last_run_ms = entry.last_run_ms,
                .last_session = try dupeOptional(arena, entry.last_session),
                .last_status = try dupeOptional(arena, entry.last_status),
            });
        }
        return store;
    }

    pub fn deinit(self: *Store) void {
        self.arena.deinit();
    }

    pub fn commit(self: *Store, alloc: Allocator, home: []const u8) Error!void {
        saved.save(alloc, home, store_id, self.next_id, self.entries.items) catch return error.SaveFailed;
    }

    pub fn find(self: *Store, id: []const u8) ?*Entry {
        for (self.entries.items) |*entry| {
            if (std.mem.eql(u8, entry.id, id)) return entry;
        }
        return null;
    }

    pub fn add(self: *Store, req: Request, home: []const u8, now_ms: i64, offset_s: i32) Error!*Entry {
        const prompt = std.mem.trim(u8, req.prompt, " \t\r\n");
        if (prompt.len == 0) return error.MissingPrompt;
        if (prompt.len > saved.max_prompt_bytes) return error.PromptTooLong;
        if (self.entries.items.len >= saved.max_entries) return error.TooMany;
        const spec = schedule.parseSpec(req.schedule) catch return error.InvalidSchedule;
        const arena = self.arena.allocator();
        const schedule_text = try scheduleText(arena, spec);
        const raw_name = std.mem.trim(u8, req.name, " \t\r\n");
        const name = if (raw_name.len > 0) raw_name else prompt;
        const workspace = if (req.workspace.len > 0) req.workspace else home;
        const model = std.mem.trim(u8, req.model, " \t\r\n");
        const id = try std.fmt.allocPrint(arena, "tide-{d}", .{self.next_id});
        self.next_id += 1;
        try self.entries.append(arena, .{
            .id = id,
            .label = try arena.dupe(u8, name[0..cutAt(name, max_name_bytes)]),
            .every = schedule_text,
            .prompt = try arena.dupe(u8, prompt),
            .next_run_ms = schedule.firstRun(spec, now_ms, offset_s),
            .workspace = try arena.dupe(u8, workspace),
            .model = if (model.len > 0) try arena.dupe(u8, model) else null,
            .access = accessLevel(req.access),
        });
        return &self.entries.items[self.entries.items.len - 1];
    }

    pub fn remove(self: *Store, id: []const u8) bool {
        for (self.entries.items, 0..) |entry, index| {
            if (std.mem.eql(u8, entry.id, id)) {
                _ = self.entries.orderedRemove(index);
                return true;
            }
        }
        return false;
    }

    pub fn setPaused(self: *Store, id: []const u8, paused: bool, now_ms: i64, offset_s: i32) Error!*Entry {
        const entry = self.find(id) orelse return error.UnknownTide;
        if (entry.paused and !paused) {
            if (specOf(entry)) |spec| entry.next_run_ms = schedule.firstRun(spec, now_ms, offset_s);
        }
        entry.paused = paused;
        return entry;
    }

    pub fn start(self: *Store, id: []const u8, now_ms: i64) Error!*Entry {
        const entry = self.find(id) orelse return error.UnknownTide;
        entry.last_run_ms = now_ms;
        entry.last_status = "running";
        return entry;
    }

    pub fn finish(self: *Store, id: []const u8, session: []const u8, status: []const u8) Error!*Entry {
        const entry = self.find(id) orelse return error.UnknownTide;
        const arena = self.arena.allocator();
        if (session.len > 0) entry.last_session = try arena.dupe(u8, session);
        entry.last_status = try arena.dupe(u8, if (status.len > 0) status else "ok");
        return entry;
    }

    pub fn takeDue(self: *Store, alloc: Allocator, now_ms: i64, offset_s: i32) Allocator.Error!std.ArrayList(usize) {
        var due: std.ArrayList(usize) = .empty;
        errdefer due.deinit(alloc);
        for (self.entries.items, 0..) |*entry, index| {
            if (entry.paused) continue;
            const spec = specOf(entry) orelse continue;
            const next = entry.next_run_ms orelse {
                entry.next_run_ms = schedule.firstRun(spec, now_ms, offset_s);
                continue;
            };
            if (next > now_ms) continue;
            entry.next_run_ms = schedule.nextRun(spec, now_ms, next, offset_s);
            entry.last_run_ms = now_ms;
            entry.last_status = "running";
            try due.append(alloc, index);
        }
        return due;
    }
};

fn dupeOptional(arena: Allocator, value: ?[]const u8) Allocator.Error!?[]const u8 {
    return if (value) |text| try arena.dupe(u8, text) else null;
}

fn cutAt(text: []const u8, limit: usize) usize {
    var end = @min(text.len, limit);
    while (end > 0 and end < text.len and (text[end] & 0xC0) == 0x80) end -= 1;
    return end;
}

fn specOf(entry: *const Entry) ?schedule.Spec {
    return schedule.parseSpec(entry.every orelse return null) catch null;
}

fn scheduleText(arena: Allocator, spec: schedule.Spec) Allocator.Error![]const u8 {
    return switch (spec) {
        .every_ms => |ms| blk: {
            if (@mod(ms, schedule.day_ms) == 0) break :blk try std.fmt.allocPrint(arena, "{d}d", .{@divExact(ms, schedule.day_ms)});
            if (@mod(ms, 3_600_000) == 0) break :blk try std.fmt.allocPrint(arena, "{d}h", .{@divExact(ms, 3_600_000)});
            if (@mod(ms, 60_000) == 0) break :blk try std.fmt.allocPrint(arena, "{d}m", .{@divExact(ms, 60_000)});
            break :blk try std.fmt.allocPrint(arena, "{d}s", .{@divExact(ms, 1000)});
        },
        .daily_minute => |minute| try std.fmt.allocPrint(arena, "daily {d:0>2}:{d:0>2}", .{ minute / 60, minute % 60 }),
    };
}

/// The permission level a Tide runs with: `read` (default), `edit` or `full`.
pub fn accessLevel(text: []const u8) []const u8 {
    const trimmed = std.mem.trim(u8, text, " \t\r\n");
    inline for (.{ "edit", "full" }) |level| {
        if (std.ascii.eqlIgnoreCase(trimmed, level)) return level;
    }
    return "read";
}

fn writeTide(json: *std.json.Stringify, entry: Entry) Error!void {
    json.beginObject() catch return error.WriteFailed;
    inline for (.{
        .{ "id", entry.id },
        .{ "name", entry.label },
        .{ "prompt", entry.prompt },
        .{ "workspace", entry.workspace },
        .{ "model", entry.model },
        .{ "access", entry.access orelse "read" },
        .{ "schedule", entry.every },
        .{ "paused", entry.paused },
        .{ "nextRunMs", entry.next_run_ms },
        .{ "lastRunMs", entry.last_run_ms },
        .{ "lastSession", entry.last_session },
        .{ "lastStatus", entry.last_status },
    }) |pair| {
        json.objectField(pair[0]) catch return error.WriteFailed;
        json.write(pair[1]) catch return error.WriteFailed;
    }
    json.endObject() catch return error.WriteFailed;
}

fn writeList(json: *std.json.Stringify, store: *Store, only: ?[]const usize) Error!void {
    json.beginObject() catch return error.WriteFailed;
    json.objectField("tides") catch return error.WriteFailed;
    json.beginArray() catch return error.WriteFailed;
    if (only) |indexes| {
        for (indexes) |index| try writeTide(json, store.entries.items[index]);
    } else {
        for (store.entries.items) |entry| try writeTide(json, entry);
    }
    json.endArray() catch return error.WriteFailed;
    json.endObject() catch return error.WriteFailed;
}

fn writeOne(json: *std.json.Stringify, entry: Entry) Error!void {
    json.beginObject() catch return error.WriteFailed;
    json.objectField("tide") catch return error.WriteFailed;
    try writeTide(json, entry);
    json.endObject() catch return error.WriteFailed;
}

/// Runs one Tides operation (`list`, `create`, `remove`, `pause`, `resume`,
/// `due`, `start`, `finish`) against the saved Tides and writes the JSON
/// answer to `out`. Changes are saved before the answer is written.
pub fn handle(alloc: Allocator, home: []const u8, req: Request, now_ms: i64, offset_s: i32, out: *std.Io.Writer) Error!void {
    var store = try Store.open(alloc, home);
    defer store.deinit();
    var json: std.json.Stringify = .{ .writer = out, .options = .{} };
    const op = req.op;
    if (std.mem.eql(u8, op, "list")) return writeList(&json, &store, null);
    if (std.mem.eql(u8, op, "create")) {
        const entry = try store.add(req, home, now_ms, offset_s);
        try store.commit(alloc, home);
        return writeOne(&json, entry.*);
    }
    if (std.mem.eql(u8, op, "due")) {
        var due = try store.takeDue(alloc, now_ms, offset_s);
        defer due.deinit(alloc);
        try store.commit(alloc, home);
        return writeList(&json, &store, due.items);
    }
    if (req.id.len == 0) return error.MissingId;
    if (std.mem.eql(u8, op, "remove")) {
        if (!store.remove(req.id)) return error.UnknownTide;
        try store.commit(alloc, home);
        json.beginObject() catch return error.WriteFailed;
        json.objectField("removed") catch return error.WriteFailed;
        json.write(true) catch return error.WriteFailed;
        json.endObject() catch return error.WriteFailed;
        return;
    }
    const entry = if (std.mem.eql(u8, op, "pause"))
        try store.setPaused(req.id, true, now_ms, offset_s)
    else if (std.mem.eql(u8, op, "resume"))
        try store.setPaused(req.id, false, now_ms, offset_s)
    else if (std.mem.eql(u8, op, "access")) blk: {
        const found = store.find(req.id) orelse return error.UnknownTide;
        found.access = accessLevel(req.access);
        break :blk found;
    } else if (std.mem.eql(u8, op, "start"))
        try store.start(req.id, now_ms)
    else if (std.mem.eql(u8, op, "finish"))
        try store.finish(req.id, req.session, req.status)
    else
        return error.UnknownOp;
    try store.commit(alloc, home);
    return writeOne(&json, entry.*);
}

/// Reads a `Request` from the object `value`, borrowing its strings.
pub fn requestFromJson(value: std.json.Value) ?Request {
    if (value != .object) return null;
    var req: Request = .{};
    inline for (.{ "op", "id", "name", "prompt", "workspace", "model", "access", "schedule", "session", "status" }) |name| {
        if (value.object.get(name)) |item| {
            if (item != .string) return null;
            @field(req, name) = item.string;
        }
    }
    return req;
}

const io_mod = @import("../shared/io.zig");

fn testHome(tmp: *std.testing.TmpDir) ![]u8 {
    return io_mod.dirRealpathAlloc(std.testing.allocator, tmp.dir, ".");
}

fn run(home: []const u8, req: Request, now_ms: i64) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(std.testing.allocator);
    errdefer out.deinit();
    try handle(std.testing.allocator, home, req, now_ms, 0, &out.writer);
    return out.toOwnedSlice();
}

test "a Tide is created, listed, paused, resumed and removed through one store" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try testHome(&tmp);
    defer alloc.free(home);

    const created = try run(home, .{ .op = "create", .prompt = "Summarize my email", .workspace = "/work", .model = "m1", .schedule = "daily 8:00" }, 0);
    defer alloc.free(created);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"id\":\"tide-1\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"schedule\":\"daily 08:00\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"nextRunMs\":28800000") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"workspace\":\"/work\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, created, "\"access\":\"read\"") != null);

    const full = try run(home, .{ .op = "access", .id = "tide-1", .access = "FULL" }, 0);
    defer alloc.free(full);
    try std.testing.expect(std.mem.indexOf(u8, full, "\"access\":\"full\"") != null);
    const odd = try run(home, .{ .op = "access", .id = "tide-1", .access = "root" }, 0);
    defer alloc.free(odd);
    try std.testing.expect(std.mem.indexOf(u8, odd, "\"access\":\"read\"") != null);
    const edit = try run(home, .{ .op = "access", .id = "tide-1", .access = "edit" }, 0);
    defer alloc.free(edit);
    const relisted = try run(home, .{ .op = "list" }, 0);
    defer alloc.free(relisted);
    try std.testing.expect(std.mem.indexOf(u8, relisted, "\"access\":\"edit\"") != null);

    const second = try run(home, .{ .op = "create", .name = "Bugs", .prompt = "Find bugs", .schedule = "60m" }, 1000);
    defer alloc.free(second);
    try std.testing.expect(std.mem.indexOf(u8, second, "\"id\":\"tide-2\"") != null);
    try std.testing.expect(std.mem.indexOf(u8, second, "\"schedule\":\"1h\"") != null);

    const listed = try run(home, .{ .op = "list" }, 0);
    defer alloc.free(listed);
    try std.testing.expect(std.mem.indexOf(u8, listed, "tide-1") != null and std.mem.indexOf(u8, listed, "tide-2") != null);

    const paused = try run(home, .{ .op = "pause", .id = "tide-2" }, 0);
    defer alloc.free(paused);
    try std.testing.expect(std.mem.indexOf(u8, paused, "\"paused\":true") != null);
    const resumed = try run(home, .{ .op = "resume", .id = "tide-2" }, 5000);
    defer alloc.free(resumed);
    try std.testing.expect(std.mem.indexOf(u8, resumed, "\"paused\":false") != null);
    try std.testing.expect(std.mem.indexOf(u8, resumed, "\"nextRunMs\":3605000") != null);

    const removed = try run(home, .{ .op = "remove", .id = "tide-1" }, 0);
    defer alloc.free(removed);
    try std.testing.expectError(error.UnknownTide, run(home, .{ .op = "remove", .id = "tide-1" }, 0));
    const third = try run(home, .{ .op = "create", .prompt = "x", .schedule = "1d" }, 0);
    defer alloc.free(third);
    try std.testing.expect(std.mem.indexOf(u8, third, "\"id\":\"tide-3\"") != null);
}

test "due Tides run once, skip paused ones, and move to the next time" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try testHome(&tmp);
    defer alloc.free(home);

    const a = try run(home, .{ .op = "create", .prompt = "a", .schedule = "1h" }, 0);
    alloc.free(a);
    const b = try run(home, .{ .op = "create", .prompt = "b", .schedule = "1h" }, 0);
    alloc.free(b);
    const p = try run(home, .{ .op = "pause", .id = "tide-2" }, 0);
    alloc.free(p);

    const none = try run(home, .{ .op = "due" }, 1000);
    defer alloc.free(none);
    try std.testing.expectEqualStrings("{\"tides\":[]}", none);

    const due = try run(home, .{ .op = "due" }, 3_700_000);
    defer alloc.free(due);
    try std.testing.expect(std.mem.indexOf(u8, due, "tide-1") != null);
    try std.testing.expect(std.mem.indexOf(u8, due, "tide-2") == null);
    try std.testing.expect(std.mem.indexOf(u8, due, "\"lastStatus\":\"running\"") != null);

    const again = try run(home, .{ .op = "due" }, 3_800_000);
    defer alloc.free(again);
    try std.testing.expectEqualStrings("{\"tides\":[]}", again);

    const done = try run(home, .{ .op = "finish", .id = "tide-1", .session = "abc", .status = "ok" }, 0);
    defer alloc.free(done);
    try std.testing.expect(std.mem.indexOf(u8, done, "\"lastSession\":\"abc\"") != null);
    const listed = try run(home, .{ .op = "list" }, 0);
    defer alloc.free(listed);
    try std.testing.expect(std.mem.indexOf(u8, listed, "\"nextRunMs\":7300000") != null);
}

test "a Tide needs a prompt and a valid schedule, and unknown ids and ops are refused" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try testHome(&tmp);
    defer alloc.free(home);
    try std.testing.expectError(error.MissingPrompt, run(home, .{ .op = "create", .prompt = "  ", .schedule = "1h" }, 0));
    try std.testing.expectError(error.InvalidSchedule, run(home, .{ .op = "create", .prompt = "x", .schedule = "soon" }, 0));
    try std.testing.expectError(error.InvalidSchedule, run(home, .{ .op = "create", .prompt = "x", .schedule = "25:00" }, 0));
    try std.testing.expectError(error.UnknownTide, run(home, .{ .op = "pause", .id = "tide-9" }, 0));
    try std.testing.expectError(error.MissingId, run(home, .{ .op = "pause" }, 0));
    try std.testing.expectError(error.UnknownOp, run(home, .{ .op = "explode", .id = "x" }, 0));
}

test "requestFromJson reads strings and refuses other shapes" {
    const alloc = std.testing.allocator;
    var parsed = try std.json.parseFromSlice(std.json.Value, alloc, "{\"op\":\"create\",\"prompt\":\"p\",\"schedule\":\"1h\"}", .{});
    defer parsed.deinit();
    const req = requestFromJson(parsed.value).?;
    try std.testing.expectEqualStrings("create", req.op);
    try std.testing.expectEqualStrings("1h", req.schedule);
    var bad = try std.json.parseFromSlice(std.json.Value, alloc, "{\"op\":3}", .{});
    defer bad.deinit();
    try std.testing.expect(requestFromJson(bad.value) == null);
}
