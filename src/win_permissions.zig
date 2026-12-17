//! File permissions for Windows builds. The engine asks for POSIX modes such as 0o600
//! everywhere; Windows has attributes instead, so modes map to the default attributes.
const std = @import("std");
const windows = std.os.windows;
const readonly_bit: windows.DWORD = 0x1;

pub const Permissions = enum(windows.DWORD) {
    default_file = 0,
    _,

    pub const default_dir: @This() = .default_file;
    pub const executable_file: @This() = .default_file;
    pub const has_executable_bit = false;

    pub fn fromMode(mode: u32) @This() {
        const attrs = Permissions.default_file.setReadOnly(mode & 0o222 == 0);
        return if (mode & 0o077 == 0) attrs.privateMode(mode & 0o100 != 0) else attrs;
    }

    pub fn toMode(self: @This()) u32 {
        const bits = @backingInt(self);
        if (bits & 0x80000000 != 0) return 0o700;
        if (bits & 0x40000000 != 0) return if (self.readOnly()) 0o400 else 0o600;
        return if (self.readOnly()) 0o444 else 0o666;
    }

    pub fn privateMode(self: @This(), directory: bool) @This() {
        const marker: windows.DWORD = if (directory) 0x80000000 else 0x40000000;
        return @fromBackingInt(@backingInt(self) | marker);
    }

    pub fn toAttributes(self: @This()) windows.FILE.ATTRIBUTE {
        return @bitCast(@backingInt(self) & 0x3fffffff);
    }

    pub fn readOnly(self: @This()) bool {
        return @backingInt(self) & readonly_bit != 0;
    }

    pub fn setReadOnly(self: @This(), read_only: bool) @This() {
        const a = @backingInt(self);
        return @fromBackingInt(if (read_only) a | readonly_bit else a & ~@as(windows.DWORD, readonly_bit));
    }
};
