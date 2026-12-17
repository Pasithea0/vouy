//! Pure schedule logic for monitors: `every` duration parsing (`30s`..`30d`),
//! wall-clock tick advancement across sleep/wake and clock jumps, scheduled
//! run fingerprints, and `/monitor` slash-command parsing.
//!
//! No I/O, no clock reads, and no global state. Model-checked in
//! `tests/tla/monitor/MonitorSchedule.tla`.

const std = @import("std");

pub const min_every_ms: i64 = 30 * 1000;
pub const max_every_ms: i64 = 30 * 24 * 60 * 60 * 1000;
pub const run_timeout_ms: usize = 60 * 1000;
pub const max_prompt_bytes: usize = 4096;

pub const ParseEveryError = error{
    InvalidFormat,
    OutOfRange,
};

/// Parses `<whole number><s|m|h|d>` into milliseconds within `[30s, 30d]`.
pub fn parseEvery(raw: []const u8) ParseEveryError!i64 {
    const trimmed = std.mem.trim(u8, raw, " \t\r\n");
    if (trimmed.len < 2) return error.InvalidFormat;
    const unit = trimmed[trimmed.len - 1];
    const unit_ms: i64 = switch (unit) {
        's' => 1_000,
        'm' => 60 * 1_000,
        'h' => 60 * 60 * 1_000,
        'd' => 24 * 60 * 60 * 1_000,
        else => return error.InvalidFormat,
    };
    const digits = trimmed[0 .. trimmed.len - 1];
    for (digits) |byte| {
        if (!std.ascii.isDigit(byte)) return error.InvalidFormat;
    }
    const count = std.fmt.parseInt(i64, digits, 10) catch return error.OutOfRange;
    const ms = std.math.mul(i64, count, unit_ms) catch return error.OutOfRange;
    if (ms < min_every_ms or ms > max_every_ms) return error.OutOfRange;
    return ms;
}

pub const day_ms: i64 = 24 * 60 * 60 * 1000;

/// When a recurring task runs: every fixed interval, or once a day at a local
/// clock time given as minutes after midnight.
pub const Spec = union(enum) {
    every_ms: i64,
    daily_minute: u16,
};

pub const ParseSpecError = error{
    InvalidFormat,
    OutOfRange,
};

/// Parses `HH:MM` (24 hour clock, optionally after `daily `) into minutes
/// after midnight.
pub fn parseDailyTime(raw: []const u8) ParseSpecError!u16 {
    var text = std.mem.trim(u8, raw, " \t\r\n");
    if (std.mem.startsWith(u8, text, "daily")) text = std.mem.trim(u8, text["daily".len..], " \t");
    const colon = std.mem.indexOfScalar(u8, text, ':') orelse return error.InvalidFormat;
    const hours_text = text[0..colon];
    const minutes_text = text[colon + 1 ..];
    if (hours_text.len == 0 or hours_text.len > 2 or minutes_text.len != 2) return error.InvalidFormat;
    for (hours_text) |byte| if (!std.ascii.isDigit(byte)) return error.InvalidFormat;
    for (minutes_text) |byte| if (!std.ascii.isDigit(byte)) return error.InvalidFormat;
    const hours = std.fmt.parseInt(u16, hours_text, 10) catch return error.InvalidFormat;
    const minutes = std.fmt.parseInt(u16, minutes_text, 10) catch return error.InvalidFormat;
    if (hours > 23 or minutes > 59) return error.OutOfRange;
    return hours * 60 + minutes;
}

/// Parses a schedule: an `every` duration such as `30m`, or a daily time such
/// as `daily 08:00` or `08:00`.
pub fn parseSpec(raw: []const u8) ParseSpecError!Spec {
    const trimmed = std.mem.trim(u8, raw, " \t\r\n");
    if (std.mem.indexOfScalar(u8, trimmed, ':') != null) return .{ .daily_minute = try parseDailyTime(trimmed) };
    return .{ .every_ms = parseEvery(trimmed) catch |err| return err };
}

/// The first local `minute_of_day` strictly after `now_ms`, in a zone
/// `offset_s` seconds east of UTC.
pub fn nextDaily(now_ms: i64, minute_of_day: u16, offset_s: i32) i64 {
    const offset_ms = @as(i64, offset_s) * 1000;
    const local_now = now_ms +| offset_ms;
    const midnight = local_now - @mod(local_now, day_ms);
    var candidate = midnight + @as(i64, minute_of_day) * 60 * 1000;
    if (candidate <= local_now) candidate += day_ms;
    return candidate - offset_ms;
}

/// The first run of `spec` after `now_ms`.
pub fn firstRun(spec: Spec, now_ms: i64, offset_s: i32) i64 {
    return switch (spec) {
        .every_ms => |interval| now_ms +| interval,
        .daily_minute => |minute| nextDaily(now_ms, minute, offset_s),
    };
}

/// The run after a due tick of `spec`, reusing `advanceNext` for intervals.
pub fn nextRun(spec: Spec, now_ms: i64, current_next_ms: i64, offset_s: i32) i64 {
    return switch (spec) {
        .every_ms => |interval| advanceNext(now_ms, current_next_ms, interval),
        .daily_minute => |minute| nextDaily(now_ms, minute, offset_s),
    };
}

/// Computes the next run time after a due tick or backward wall-clock jump.
/// Coalesces sleep/wake gaps into a single run (`now_ms + interval_ms`) and
/// clamps backward clock jumps past one interval so a schedule never stalls
/// (`tests/tla/monitor/MonitorSchedule.tla` SingleCatchUpAfterSleep).
pub fn advanceNext(now_ms: i64, current_next_ms: i64, interval_ms: i64) i64 {
    const step = @max(interval_ms, 1);
    if (now_ms >= current_next_ms) return now_ms +| step;
    if (current_next_ms -| now_ms > step) return now_ms +| step;
    return current_next_ms;
}

/// Fingerprint of a completed non-timeout scheduled command run.
pub const RunFingerprint = struct {
    output_hash: u64,
    exit_code: i64,

    pub fn eql(self: RunFingerprint, other: RunFingerprint) bool {
        return self.output_hash == other.output_hash and self.exit_code == other.exit_code;
    }
};

pub const SlashAction = union(enum) {
    list,
    stop: []const u8,
    invalid,
};

/// Parses the arguments after `/monitor`: bare `/monitor`, `list`, `ls`, or
/// `stop <id>`.
pub fn parseSlashCommand(rest: []const u8) SlashAction {
    var words = std.mem.tokenizeAny(u8, rest, " \t\r\n");
    const first = words.next() orelse return .list;
    if (std.mem.eql(u8, first, "list") or std.mem.eql(u8, first, "ls")) {
        return if (words.next() == null) .list else .invalid;
    }
    if (std.mem.eql(u8, first, "stop")) {
        const id = words.next() orelse return .invalid;
        return if (words.next() == null) .{ .stop = id } else .invalid;
    }
    return .invalid;
}

test "parseEvery accepts 30s to 30d and rejects out-of-range or malformed intervals" {
    try std.testing.expectEqual(@as(i64, 30_000), try parseEvery("30s"));
    try std.testing.expectEqual(@as(i64, 5 * 60_000), try parseEvery("5m"));
    try std.testing.expectEqual(@as(i64, 2 * 3_600_000), try parseEvery("2h"));
    try std.testing.expectEqual(@as(i64, 30 * 86_400_000), try parseEvery("30d"));
    try std.testing.expectEqual(@as(i64, 86_400_000), try parseEvery("1d"));
    try std.testing.expectEqual(@as(i64, 60_000), try parseEvery(" 60s "));

    try std.testing.expectError(error.OutOfRange, parseEvery("0s"));
    try std.testing.expectError(error.OutOfRange, parseEvery("29s"));
    try std.testing.expectError(error.OutOfRange, parseEvery("31d"));
    try std.testing.expectError(error.OutOfRange, parseEvery("999999999999d"));
    try std.testing.expectError(error.InvalidFormat, parseEvery(""));
    try std.testing.expectError(error.InvalidFormat, parseEvery("5"));
    try std.testing.expectError(error.InvalidFormat, parseEvery("m"));
    try std.testing.expectError(error.InvalidFormat, parseEvery("-5m"));
    try std.testing.expectError(error.InvalidFormat, parseEvery("1.5m"));
    try std.testing.expectError(error.InvalidFormat, parseEvery("5ms"));
    try std.testing.expectError(error.InvalidFormat, parseEvery("5M"));
}

test "advanceNext coalesces sleep jumps and clamps backward clock jumps" {
    try std.testing.expectEqual(@as(i64, 10_000 + 30_000), advanceNext(10_000, 10_000, 30_000));
    try std.testing.expectEqual(@as(i64, 350_000 + 30_000), advanceNext(350_000, 40_000, 30_000));
    try std.testing.expectEqual(@as(i64, 40_000), advanceNext(25_000, 40_000, 30_000));
    try std.testing.expectEqual(@as(i64, 5_000 + 30_000), advanceNext(5_000, 100_000, 30_000));
}

test "parseSpec reads intervals and daily times and rejects the rest" {
    try std.testing.expectEqual(Spec{ .every_ms = 30 * 60_000 }, try parseSpec("30m"));
    try std.testing.expectEqual(Spec{ .daily_minute = 8 * 60 }, try parseSpec("daily 08:00"));
    try std.testing.expectEqual(Spec{ .daily_minute = 8 * 60 }, try parseSpec("8:00"));
    try std.testing.expectEqual(Spec{ .daily_minute = 23 * 60 + 59 }, try parseSpec(" 23:59 "));
    try std.testing.expectError(error.OutOfRange, parseSpec("24:00"));
    try std.testing.expectError(error.OutOfRange, parseSpec("12:60"));
    try std.testing.expectError(error.InvalidFormat, parseSpec("12:6"));
    try std.testing.expectError(error.InvalidFormat, parseSpec("ab:cd"));
    try std.testing.expectError(error.InvalidFormat, parseSpec(":30"));
    try std.testing.expectError(error.OutOfRange, parseSpec("5s"));
}

test "nextDaily picks the next local occurrence in any zone" {
    const hour: i64 = 3_600_000;
    try std.testing.expectEqual(@as(i64, 8 * hour), nextDaily(0, 8 * 60, 0));
    try std.testing.expectEqual(@as(i64, day_ms + 8 * hour), nextDaily(8 * hour, 8 * 60, 0));
    try std.testing.expectEqual(@as(i64, day_ms + 8 * hour), nextDaily(9 * hour, 8 * 60, 0));
    try std.testing.expectEqual(@as(i64, 6 * hour), nextDaily(0, 8 * 60, 2 * 3600));
    try std.testing.expectEqual(@as(i64, 13 * hour), nextDaily(0, 8 * 60, -5 * 3600));
    try std.testing.expectEqual(@as(i64, 45 * hour), nextDaily(23 * hour, 0, 3 * 3600));
}

test "firstRun and nextRun coalesce missed daily and interval runs" {
    const hour: i64 = 3_600_000;
    try std.testing.expectEqual(@as(i64, 5_000 + 30_000), firstRun(.{ .every_ms = 30_000 }, 5_000, 0));
    try std.testing.expectEqual(@as(i64, 8 * hour), firstRun(.{ .daily_minute = 480 }, 0, 0));
    try std.testing.expectEqual(@as(i64, 4 * day_ms + 8 * hour), nextRun(.{ .daily_minute = 480 }, 3 * day_ms + 9 * hour, 8 * hour, 0));
    try std.testing.expectEqual(@as(i64, 350_000 + 30_000), nextRun(.{ .every_ms = 30_000 }, 350_000, 40_000, 0));
}

test "parseSlashCommand parses bare /monitor, list, ls, stop <id>, and rejects extra or missing args" {
    try std.testing.expectEqual(SlashAction.list, parseSlashCommand(""));
    try std.testing.expectEqual(SlashAction.list, parseSlashCommand("   "));
    try std.testing.expectEqual(SlashAction.list, parseSlashCommand("list"));
    try std.testing.expectEqual(SlashAction.list, parseSlashCommand("ls"));
    try std.testing.expectEqualStrings("mon-3", parseSlashCommand("stop mon-3").stop);
    try std.testing.expectEqualStrings("mon-12", parseSlashCommand("  stop   mon-12  ").stop);
    try std.testing.expectEqual(SlashAction.invalid, parseSlashCommand("stop"));
    try std.testing.expectEqual(SlashAction.invalid, parseSlashCommand("stop mon-1 extra"));
    try std.testing.expectEqual(SlashAction.invalid, parseSlashCommand("list extra"));
    try std.testing.expectEqual(SlashAction.invalid, parseSlashCommand("start echo hi"));
}

const max_every_fuzz_bytes: usize = 64;

fn fuzzMonitorEvery(_: void, smith: *std.testing.Smith) anyerror!void {
    var buffer: [max_every_fuzz_bytes]u8 = undefined;
    const input = buffer[0..@intCast(smith.slice(&buffer))];
    if (parseEvery(input)) |ms| {
        try std.testing.expect(ms >= min_every_ms and ms <= max_every_ms);
    } else |_| {}
}

test "a monitor every duration parses or is refused on fuzzed bytes" {
    try std.testing.fuzz({}, fuzzMonitorEvery, .{
        .corpus = &(@import("fuzz_seed").slices(.{
            "30s",
            "5m",
            "2h",
            "30d",
            "0s",
            "29s",
            "31d",
            "999999999999d",
            "-5m",
            "1.5m",
            "",
        }) ++ @import("fuzz_corpus").monitor_every.*),
    });
}

test "every saved input of the monitor_every fuzz target starts with the length of the bytes it holds, within its buffer" {
    try @import("fuzz_seed").expectSavedSlicesWithin(@import("fuzz_corpus").monitor_every, max_every_fuzz_bytes);
}
