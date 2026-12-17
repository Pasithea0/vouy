//! The Woozlit login the built-in remote runner reads (R2) and its expiry
//! check (R3). Parsing and the choice of source are pure: the environment,
//! the files and the trace sink come in as values (module rule 6), so tests
//! pass fakes. Only `disk` touches the disk.

const std = @import("std");
const fmt_rt = @import("../../shared/fmt_rt.zig");
const io_mod = @import("../../shared/io.zig");
const secret = @import("../../auth/secret.zig");
const testing_fifo = @import("../../shared/testing_fifo.zig");

/// The largest auth.json read (R3.7). The Woozlit CLI writes a few hundred bytes.
pub const max_auth_file_bytes: usize = 64 * 1024;
/// The largest token accepted from any source (R3.7).
pub const max_token_bytes: usize = 4 * 1024;
/// A token that expires within this many seconds counts as expired (R3).
pub const expiry_margin_s: i64 = 60;

/// The largest config.json read (R3.7). The disk reader applies one byte limit to every login file, so this matches `max_auth_file_bytes`.
const max_cli_config_bytes: usize = max_auth_file_bytes;
/// The longest team id accepted from config.json (R3.7).
const max_team_id_bytes: usize = 256;

const woozlit_dir = "com.woozlit.cli";
const auth_file = "auth.json";
const config_file = "config.json";

/// The Woozlit token. Its text is reached only through `bytes`. Formatting it
/// prints a fixed label, so a stray print cannot show the value (R4.8).
pub const Token = struct {
    value: []const u8,

    pub fn bytes(self: Token) []const u8 {
        return self.value;
    }

    /// Wipes and frees a token that `load` copied onto `arena`. The arena gives its
    /// blocks back as they are, so its owner wipes the token first (R4.8).
    pub fn wipe(self: Token, arena: std.mem.Allocator) void {
        secret.zeroAndFree(arena, @constCast(self.value));
    }

    pub fn format(self: Token, writer: *std.Io.Writer) std.Io.Writer.Error!void {
        _ = self;
        try writer.writeAll("Token(redacted)");
    }
};

/// `token` is usable. `missing` is E5 (no login). `expired` is E6 (the saved
/// login is too close to its end to use).
pub const AuthResult = union(enum) {
    token: Token,
    missing,
    expired,
};

/// The environment values the login reads. Null means not set.
pub const Env = struct {
    woozlit_token: ?[]const u8 = null,
    home: ?[]const u8 = null,
    xdg_data_home: ?[]const u8 = null,
};

pub const FileRead = union(enum) {
    absent,
    /// The file exists but cannot be read, or is larger than `max_auth_file_bytes`.
    unreadable,
    bytes: []const u8,
};

/// Reads one file for the login. The caller owns the returned bytes through `arena`.
pub const Files = struct {
    context: ?*anyopaque,
    read: *const fn (context: ?*anyopaque, arena: std.mem.Allocator, path: []const u8) std.mem.Allocator.Error!FileRead,
};

/// Where one trace line goes. A line names the step and the outcome only (U12).
pub const Trace = struct {
    context: ?*anyopaque,
    line: *const fn (context: ?*anyopaque, text: []const u8) void,

    pub fn write(self: Trace, text: []const u8) void {
        self.line(self.context, text);
    }
};

pub const discard_trace: Trace = .{ .context = null, .line = ignoreLine };

fn ignoreLine(context: ?*anyopaque, text: []const u8) void {
    _ = context;
    _ = text;
}

/// The reader of the real disk, the only I/O in this file. A path that is not
/// absolute is unreadable, so a relative HOME cannot reach the filesystem.
pub const disk: Files = .{ .context = null, .read = readDisk };

fn readDisk(context: ?*anyopaque, arena: std.mem.Allocator, path: []const u8) std.mem.Allocator.Error!FileRead {
    _ = context;
    if (!std.Io.Dir.path.isAbsolute(path)) return .unreadable;
    const io = io_mod.getIo();
    // A FIFO or other non-regular file is refused without a wait, and reads as unreadable (R3.1).
    var file = io_mod.openExistingReadOnlyRegularFile(std.Io.Dir.cwd(), path, .follow) catch |err| switch (err) {
        error.FileNotFound => return .absent,
        else => return .unreadable,
    };
    defer file.close(io);
    const bytes = io_mod.readFileToEnd(arena, &file, max_auth_file_bytes) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return .unreadable,
    };
    return .{ .bytes = bytes };
}

/// Reads one auth.json. Bytes over `max_auth_file_bytes`, broken JSON, a root
/// that is not an object, a token that is not a JSON string, a token that is
/// empty or not visible ASCII, and an `expiresAt` that is neither absent,
/// null, nor a JSON integer all give `missing`. An absent or null `expiresAt`
/// skips the expiry check. A token expires when `expiresAt` is not later than
/// `now_unix_s + expiry_margin_s`. The token is a copy on `arena`, which the
/// caller frees with `Token.wipe`.
pub fn parseAuthJson(arena: std.mem.Allocator, bytes: []const u8, now_unix_s: i64) std.mem.Allocator.Error!AuthResult {
    if (bytes.len > max_auth_file_bytes) return .missing;
    // The parse decodes the token, even one the file only escapes, and `arena`
    // gives its blocks back unwiped, so the parse runs on a scratch arena that is
    // wiped before its blocks go back (R4.8).
    var wiping: secret.Wiping = .init(arena);
    var scratch: std.heap.ArenaAllocator = .init(wiping.allocator());
    defer scratch.deinit();
    const root = std.json.parseFromSliceLeaky(std.json.Value, scratch.allocator(), bytes, .{}) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return .missing,
    };
    const object = switch (root) {
        .object => |map| map,
        else => return .missing,
    };
    const token = switch (object.get("token") orelse return .missing) {
        .string => |text| text,
        else => return .missing,
    };
    if (!usableToken(token)) return .missing;
    const expires_at: ?i64 = switch (object.get("expiresAt") orelse .null) {
        .null => null,
        .integer => |value| value,
        else => return .missing,
    };
    if (expires_at) |value| {
        if (value <= now_unix_s +| expiry_margin_s) return .expired;
    }
    return .{ .token = .{ .value = try arena.dupe(u8, token) } };
}

/// A token that can go into an HTTP header: non-empty, short, and visible
/// ASCII with no spaces, so no header can be split by a stray byte.
fn usableToken(token: []const u8) bool {
    if (token.len == 0 or token.len > max_token_bytes) return false;
    for (token) |byte| {
        if (byte < 0x21 or byte > 0x7e) return false;
    }
    return true;
}

/// The login order of R2. A set, non-empty `WOOZLIT_TOKEN` wins with no expiry
/// check. Otherwise the first auth.json that exists decides, and a file that
/// exists but is broken does not fall through to the next path. The macOS path
/// is tried only on macOS. The token is a copy on `arena`, from either source,
/// and the caller frees it with `Token.wipe`.
pub fn load(
    arena: std.mem.Allocator,
    env: Env,
    os: std.Target.Os.Tag,
    files: Files,
    trace: Trace,
    now_unix_s: i64,
) std.mem.Allocator.Error!AuthResult {
    if (env.woozlit_token) |value| {
        if (value.len != 0) {
            const result: AuthResult = if (usableToken(value)) .{ .token = .{ .value = try arena.dupe(u8, value) } } else .missing;
            traceOutcome(trace, "env", result);
            return result;
        }
    }

    var wiping: secret.Wiping = .init(arena);
    var scratch: std.heap.ArenaAllocator = .init(wiping.allocator());
    defer scratch.deinit();
    const chosen = try chooseAuthFile(arena, scratch.allocator(), env, os, files);
    switch (chosen.read) {
        .absent => {
            traceOutcome(trace, "none", .missing);
            return .missing;
        },
        .unreadable => {
            traceOutcome(trace, "auth file", .missing);
            return .missing;
        },
        .bytes => |bytes| {
            const result = try parseAuthJson(arena, bytes, now_unix_s);
            traceOutcome(trace, "auth file", result);
            return result;
        },
    }
}

/// The auth.json vouy uses: the first one in login order that exists. `folder`
/// is its folder, and `read` is `absent` when no auth.json exists. `load` and
/// `loadCliTeamId` both call this, so a login and its team come from one profile.
const ChosenAuth = struct {
    folder: []const u8,
    read: FileRead,
};

/// The folder is on `arena`. The file's bytes hold the token, so they are read
/// onto `wiped`, an arena that is wiped before it gives its blocks back (R4.8).
fn chooseAuthFile(arena: std.mem.Allocator, wiped: std.mem.Allocator, env: Env, os: std.Target.Os.Tag, files: Files) std.mem.Allocator.Error!ChosenAuth {
    for (try authFolders(arena, env, os)) |folder| {
        const path = try std.Io.Dir.path.join(arena, &.{ folder, auth_file });
        switch (try files.read(files.context, wiped, path)) {
            .absent => continue,
            .unreadable => return .{ .folder = folder, .read = .unreadable },
            .bytes => |bytes| return .{ .folder = folder, .read = .{ .bytes = bytes } },
        }
    }
    return .{ .folder = "", .read = .absent };
}

/// The folders that may hold auth.json, in login order. The macOS folder comes
/// first on macOS only. The arena owns the returned slice.
fn authFolders(arena: std.mem.Allocator, env: Env, os: std.Target.Os.Tag) std.mem.Allocator.Error![]const []const u8 {
    var folders: std.ArrayList([]const u8) = .empty;
    if (os == .macos) {
        if (env.home) |home| {
            try folders.append(arena, try std.Io.Dir.path.join(arena, &.{ home, "Library", "Application Support", woozlit_dir }));
        }
    }
    if (env.xdg_data_home) |xdg| {
        if (xdg.len != 0) {
            try folders.append(arena, try std.Io.Dir.path.join(arena, &.{ xdg, woozlit_dir }));
        }
    }
    if (env.home) |home| {
        try folders.append(arena, try std.Io.Dir.path.join(arena, &.{ home, ".local", "share", woozlit_dir }));
    }
    return folders.items;
}

/// The Woozlit CLI's active team id: the `currentTeam` of config.json in the
/// folder of the auth.json that `load` uses. It is `null` when vouy used
/// WOOZLIT_TOKEN, when no auth.json exists, or when config.json is missing or
/// unusable. The id is owned by `arena`, so it lives until the arena is freed.
pub fn loadCliTeamId(arena: std.mem.Allocator, env: Env, os: std.Target.Os.Tag, files: Files, trace: Trace) std.mem.Allocator.Error!?[]const u8 {
    if (env.woozlit_token) |value| {
        if (value.len != 0) return null;
    }
    const folder = folder: {
        var wiping: secret.Wiping = .init(arena);
        var scratch: std.heap.ArenaAllocator = .init(wiping.allocator());
        defer scratch.deinit();
        const chosen = try chooseAuthFile(arena, scratch.allocator(), env, os, files);
        if (chosen.read == .absent) return null;
        break :folder chosen.folder;
    };

    const path = try std.Io.Dir.path.join(arena, &.{ folder, config_file });
    const bytes = switch (try files.read(files.context, arena, path)) {
        .absent => return null,
        .unreadable => {
            traceTeamRejection(trace, .unreadable);
            return null;
        },
        .bytes => |content| content,
    };
    switch (try parseCliConfig(arena, bytes)) {
        .team => |team| return team,
        .rejected => |reason| {
            traceTeamRejection(trace, reason);
            return null;
        },
    }
}

const TeamRejection = enum {
    unreadable,
    not_json,
    no_current_team,
    not_string,
    empty,
    too_long,
    control_character,
};

const TeamParse = union(enum) {
    team: []const u8,
    rejected: TeamRejection,
};

/// Reads the `currentTeam` string from config.json bytes. The team's bytes
/// are owned by `arena`. Control bytes are refused, so the id stays one clean line.
fn parseCliConfig(arena: std.mem.Allocator, bytes: []const u8) std.mem.Allocator.Error!TeamParse {
    if (bytes.len > max_cli_config_bytes) return .{ .rejected = .too_long };
    const root = std.json.parseFromSliceLeaky(std.json.Value, arena, bytes, .{}) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return .{ .rejected = .not_json },
    };
    const object = switch (root) {
        .object => |map| map,
        else => return .{ .rejected = .no_current_team },
    };
    const value = object.get("currentTeam") orelse return .{ .rejected = .no_current_team };
    const team = switch (value) {
        .string => |text| text,
        else => return .{ .rejected = .not_string },
    };
    if (team.len == 0) return .{ .rejected = .empty };
    if (team.len > max_team_id_bytes) return .{ .rejected = .too_long };
    for (team) |byte| {
        if (byte < 0x20 or byte == 0x7f) return .{ .rejected = .control_character };
    }
    return .{ .team = team };
}

/// One trace line for a config.json that exists but is not used. It names the
/// reason, never the file's value or path (R4.8).
fn traceTeamRejection(trace: Trace, reason: TeamRejection) void {
    var buffer: [128]u8 = undefined;
    const text = fmt_rt.bufPrint(&buffer, "woozlit cli team: config.json rejected, reason {s}", .{@tagName(reason)}) catch return;
    trace.write(text);
}

/// One trace line: the source and the outcome. Never the token or a path.
fn traceOutcome(trace: Trace, source: []const u8, result: AuthResult) void {
    var buffer: [128]u8 = undefined;
    const text = fmt_rt.bufPrint(&buffer, "woozlit login: source {s}, result {s}", .{ source, @tagName(result) }) catch return;
    trace.write(text);
}

const FakeFiles = struct {
    entries: []const Entry,
    requested: [4][]const u8 = undefined,
    requested_count: usize = 0,

    const Entry = struct { path: []const u8, read: FileRead };

    fn read(context: ?*anyopaque, arena: std.mem.Allocator, path: []const u8) std.mem.Allocator.Error!FileRead {
        _ = arena;
        const self: *FakeFiles = @ptrCast(@alignCast(context.?));
        self.requested[self.requested_count] = path;
        self.requested_count += 1;
        for (self.entries) |entry| {
            if (std.mem.eql(u8, entry.path, path)) return entry.read;
        }
        return .absent;
    }

    fn files(self: *FakeFiles) Files {
        return .{ .context = self, .read = read };
    }
};

/// A trace sink that keeps every line, for tests that check what was written.
pub const CaptureTrace = struct {
    buffer: [2048]u8 = undefined,
    len: usize = 0,
    overflow: bool = false,

    fn record(context: ?*anyopaque, text: []const u8) void {
        const self: *CaptureTrace = @ptrCast(@alignCast(context.?));
        if (self.len + text.len + 1 > self.buffer.len) {
            self.overflow = true;
            return;
        }
        @memcpy(self.buffer[self.len..][0..text.len], text);
        self.len += text.len;
        self.buffer[self.len] = '\n';
        self.len += 1;
    }

    pub fn trace(self: *CaptureTrace) Trace {
        return .{ .context = self, .line = record };
    }

    pub fn captured(self: *const CaptureTrace) []const u8 {
        return self.buffer[0..self.len];
    }
};

const probe_token = "vouy-leak-probe-7Q2";
const test_home = "/Users/example";
const test_now: i64 = 1_800_000_000;

const wipe_probe = "vca_fake_wipe_probe_3485";
// The same token with its first letter JSON-escaped: the file's bytes never hold it, only
// the parse that decodes it and the copy that `load` returns.
const wipe_probe_escaped = "\\u0076" ++ wipe_probe[1..];

/// Makes `data` the auth.json under `~/.local/share` of `dir`.
fn writeAuthJsonIn(dir: std.Io.Dir, data: []const u8) !void {
    try dir.createDirPath(io_mod.getIo(), ".local/share/com.woozlit.cli");
    try dir.writeFile(io_mod.getIo(), .{ .sub_path = ".local/share/com.woozlit.cli/auth.json", .data = data });
}

// This runs in ReleaseFast too, where a free does not overwrite a block, so a copy of the
// token that the arena gives back unwiped stays in the scanned block (R4.8).
const probe_team = "team_fake_probe_7Q2";

fn configTeam(arena: std.mem.Allocator, config: FileRead, capture: *CaptureTrace) std.mem.Allocator.Error!?[]const u8 {
    var fake: FakeFiles = .{ .entries = &.{
        .{ .path = "/xdg/com.woozlit.cli/auth.json", .read = .{ .bytes = "{\"token\":\"vca_fake\"}" } },
        .{ .path = "/xdg/com.woozlit.cli/config.json", .read = config },
    } };
    return loadCliTeamId(arena, .{ .home = test_home, .xdg_data_home = "/xdg" }, .linux, fake.files(), capture.trace());
}

fn expectRejectedConfig(config: FileRead, reason: []const u8) !void {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    var capture: CaptureTrace = .{};
    try std.testing.expect((try configTeam(arena_state.allocator(), config, &capture)) == null);
    try std.testing.expect(std.mem.find(u8, capture.captured(), reason) != null);
    try std.testing.expect(std.mem.find(u8, capture.captured(), probe_team) == null);
}

/// The fuzz oracle: the same rules, written again from the standard parser.
const Oracle = struct {
    token: []const u8,
    expires_at: ?i64,
};

fn oracleOf(arena: std.mem.Allocator, bytes: []const u8) ?Oracle {
    const root = std.json.parseFromSliceLeaky(std.json.Value, arena, bytes, .{}) catch return null;
    if (root != .object) return null;
    const token_value = root.object.get("token") orelse return null;
    const token = switch (token_value) {
        .string => |text| text,
        else => return null,
    };
    const expires_value = root.object.get("expiresAt") orelse .null;
    const expires_at: ?i64 = switch (expires_value) {
        .null => null,
        .integer => |value| value,
        else => return null,
    };
    return .{ .token = token, .expires_at = expires_at };
}

fn fuzzAuthJson(_: void, smith: *std.testing.Smith) !void {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const raw = try arena.alloc(u8, max_auth_file_bytes);
    const len = smith.slice(raw);
    const bytes = raw[0..len];
    const now = smith.value(i64);

    const result = try parseAuthJson(arena, bytes, now);
    const oracle = oracleOf(arena, bytes);
    switch (result) {
        .token => |token| {
            const file = oracle orelse return error.TestUnexpectedResult;
            try std.testing.expectEqualStrings(file.token, token.bytes());
            if (file.expires_at) |expires_at| try std.testing.expect(expires_at > now +| expiry_margin_s);
        },
        .expired => {
            const file = oracle orelse return error.TestUnexpectedResult;
            const expires_at = file.expires_at orelse return error.TestUnexpectedResult;
            try std.testing.expect(expires_at <= now +| expiry_margin_s);
        },
        .missing => {
            const file = oracle orelse return;
            if (file.token.len == 0 or file.token.len > max_token_bytes) return;
            for (file.token) |byte| {
                if (byte < 0x21 or byte > 0x7e) return;
            }
            if (file.expires_at) |expires_at| {
                if (expires_at <= now +| expiry_margin_s) return;
            }
            return error.TestUnexpectedResult;
        },
    }
}

/// The fuzz oracle for config.json: the same rules, written again from the standard parser.
fn oracleCliTeam(arena: std.mem.Allocator, bytes: []const u8) ?[]const u8 {
    if (bytes.len > max_cli_config_bytes) return null;
    const root = std.json.parseFromSliceLeaky(std.json.Value, arena, bytes, .{}) catch return null;
    if (root != .object) return null;
    const value = root.object.get("currentTeam") orelse return null;
    if (value != .string) return null;
    const team = value.string;
    if (team.len == 0 or team.len > max_team_id_bytes) return null;
    for (team) |byte| {
        if (byte < 0x20 or byte == 0x7f) return null;
    }
    return team;
}

fn fuzzCliConfig(_: void, smith: *std.testing.Smith) !void {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const raw = try arena.alloc(u8, max_cli_config_bytes);
    const len = smith.slice(raw);
    const bytes = raw[0..len];

    const result = try parseCliConfig(arena, bytes);
    const oracle = oracleCliTeam(arena, bytes);
    switch (result) {
        .team => |team| {
            const expected = oracle orelse return error.TestUnexpectedResult;
            try std.testing.expectEqualStrings(expected, team);
        },
        .rejected => {
            if (oracle != null) return error.TestUnexpectedResult;
        },
    }
}

