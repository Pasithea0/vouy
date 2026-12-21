//! The engine functions the desktop app calls in its own process, through a
//! small C ABI (`app/src/engine_ffi.rs`). Only pure functions belong here:
//! no I/O, no engine state, no threads, no signal handlers, and nothing the
//! caller must free. Agent turns stay behind the `acp` process, so a crash or
//! a runaway tool there cannot take the window down.

const std = @import("std");
const builtin = @import("builtin");
const diff_files = @import("tools/code/diff_files.zig");
const version = @import("version.zig").version;

/// The engine's version, such as `0.0.20`. Static memory: never freed.
export fn vouy_engine_version(len: *usize) [*]const u8 {
    len.* = version.len;
    return version.ptr;
}

/// Counts the lines added and removed between two texts. The texts are only
/// read, and only during the call. Returns false, with both counts 0, when
/// memory runs out. Safe to call from any thread.
export fn vouy_diff_counts(old: [*]const u8, old_len: usize, new: [*]const u8, new_len: usize, added: *usize, removed: *usize) bool {
    added.* = 0;
    removed.* = 0;
    const gpa = if (builtin.is_test) std.testing.allocator else std.heap.c_allocator;
    const counts = diff_files.countChanges(gpa, old[0..old_len], new[0..new_len]) catch return false;
    added.* = counts.added;
    removed.* = counts.removed;
    return true;
}

test "the app's C functions report the version and count real line changes" {
    var len: usize = 0;
    const text = vouy_engine_version(&len);
    try std.testing.expectEqualStrings(version, text[0..len]);

    const Case = struct { old: []const u8, new: []const u8, added: usize, removed: usize };
    for ([_]Case{
        .{ .old = "", .new = "", .added = 0, .removed = 0 },
        .{ .old = "", .new = "a\nb\n", .added = 2, .removed = 0 },
        .{ .old = "a\nb\n", .new = "", .added = 0, .removed = 2 },
        .{ .old = "a\nb\nc\n", .new = "a\nX\nc\n", .added = 1, .removed = 1 },
        // Another copy of a line that is already there is still a change.
        .{ .old = "}\n", .new = "}\n}\n", .added = 1, .removed = 0 },
        // So is a line that moved.
        .{ .old = "a\nb\nc\n", .new = "b\nc\na\n", .added = 1, .removed = 1 },
    }) |case| {
        var added: usize = 9;
        var removed: usize = 9;
        try std.testing.expect(vouy_diff_counts(case.old.ptr, case.old.len, case.new.ptr, case.new.len, &added, &removed));
        try std.testing.expectEqual(case.added, added);
        try std.testing.expectEqual(case.removed, removed);
    }
}
