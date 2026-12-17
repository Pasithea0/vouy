const std = @import("std");
const Io = std.Io;
const Dir = Io.Dir;
const File = Io.File;
const Handle = std.os.windows.HANDLE;
extern fn vouy_private_handle(handle: Handle) c_int;

var table: Io.VTable = undefined;
var base: *const Io.VTable = undefined;
var ready = false;

pub fn wrap(io: Io) Io {
    if (!ready) {
        base = io.vtable;
        table = base.*;
        table.dirStat = dirStat;
        table.fileStat = fileStat;
        table.dirStatFile = pathStat;
        table.dirSetPermissions = protectDir;
        table.fileSetPermissions = protectFile;
        ready = true;
    }
    return .{ .userdata = io.userdata, .vtable = &table };
}

fn checked(handle: Handle, stat: File.Stat) File.Stat {
    var result = stat;
    result.permissions = @fromBackingInt(@backingInt(stat.permissions) & 0x3fffffff);
    if ((stat.kind == .file or stat.kind == .directory) and vouy_private_handle(handle) != 0) {
        result.permissions = stat.permissions.privateMode(stat.kind == .directory);
    }
    return result;
}

fn dirStat(ctx: ?*anyopaque, dir: Dir) Dir.StatError!Dir.Stat {
    return checked(dir.handle, try base.dirStat(ctx, dir));
}

fn fileStat(ctx: ?*anyopaque, file: File) File.StatError!File.Stat {
    return checked(file.handle, try base.fileStat(ctx, file));
}

fn pathStat(ctx: ?*anyopaque, dir: Dir, path: []const u8, options: Dir.StatFileOptions) Dir.StatFileError!File.Stat {
    const file = try base.dirOpenFile(ctx, dir, path, .{ .follow_symlinks = options.follow_symlinks });
    defer base.fileClose(ctx, &.{file});
    return fileStat(ctx, file);
}

fn protectDir(_: ?*anyopaque, dir: Dir, _: Dir.Permissions) Dir.SetPermissionsError!void {
    if (vouy_private_handle(dir.handle) == 0) return error.AccessDenied;
}

fn protectFile(ctx: ?*anyopaque, file: File, permissions: File.Permissions) File.SetPermissionsError!void {
    if (vouy_private_handle(file.handle) == 0) return error.AccessDenied;
    const stat = base.fileStat(ctx, file) catch return error.AccessDenied;
    if (permissions.readOnly() != stat.permissions.readOnly()) try base.fileSetPermissions(ctx, file, permissions);
}
