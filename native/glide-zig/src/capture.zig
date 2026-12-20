const std = @import("std");
const builtin = @import("builtin");
const pixel = @import("pixel.zig");

pub const DisplayInfo = extern struct {
    display_id: u64,
    origin_x: i32,
    origin_y: i32,
    pixel_w: i32,
    pixel_h: i32,
    dpi_x: u32,
    dpi_y: u32,
    is_primary: u8,
    _pad: [7]u8 = .{ 0, 0, 0, 0, 0, 0, 0 },
};

pub const FrameMeta = extern struct {
    frame_id: u64,
    timestamp_ms: u64,
    display_id: u64,
    origin_x: i32,
    origin_y: i32,
    pixel_w: u32,
    pixel_h: u32,
    encoded_w: u32,
    encoded_h: u32,
    dpi_x: u32,
    dpi_y: u32,
    dhash: u64,
    changed_ratio: f32,
    dirty_count: u32,
};

pub const CapturePool = struct {
    allocator: std.mem.Allocator,
    next_frame_id: u64 = 1,
    prev_bgra: []u8 = &.{},
    curr_bgra: []u8 = &.{},
    prev_w: u32 = 0,
    prev_h: u32 = 0,
    prev_display: u64 = 0,

    pub fn init(allocator: std.mem.Allocator) !*CapturePool {
        const self = try allocator.create(CapturePool);
        self.* = .{ .allocator = allocator };
        return self;
    }

    pub fn deinit(self: *CapturePool) void {
        if (self.prev_bgra.len > 0) self.allocator.free(self.prev_bgra);
        if (self.curr_bgra.len > 0) self.allocator.free(self.curr_bgra);
        self.allocator.destroy(self);
    }

    fn ensureBuffers(self: *CapturePool, bytes: usize) !void {
        if (self.curr_bgra.len < bytes) {
            if (self.curr_bgra.len > 0) self.allocator.free(self.curr_bgra);
            self.curr_bgra = try self.allocator.alloc(u8, bytes);
        }
        if (self.prev_bgra.len < bytes) {
            if (self.prev_bgra.len > 0) self.allocator.free(self.prev_bgra);
            self.prev_bgra = try self.allocator.alloc(u8, bytes);
            self.prev_w = 0;
            self.prev_h = 0;
        }
    }
};

fn nowMs() u64 {
    if (comptime builtin.os.tag == .windows) {
        const WinKernel = struct {
            extern "kernel32" fn GetTickCount64() callconv(.winapi) u64;
        };
        return WinKernel.GetTickCount64();
    }
    return 0;
}

pub fn enumDisplays(out: []DisplayInfo) struct { status: pixel.Status, count: u32 } {
    if (out.len == 0) return .{ .status = .invalid_arg, .count = 0 };
    if (comptime builtin.os.tag != .windows) {
        return .{ .status = .unsupported, .count = 0 };
    }

    const Win = struct {
        const RECT = extern struct { left: i32, top: i32, right: i32, bottom: i32 };
        const MONITORINFO = extern struct {
            cbSize: u32,
            rcMonitor: RECT,
            rcWork: RECT,
            dwFlags: u32,
        };
        const EnumCtx = struct {
            buf: []DisplayInfo,
            count: u32,
        };
        const EnumProc = *const fn (?*anyopaque, ?*anyopaque, *const RECT, isize) callconv(.winapi) i32;

        extern "user32" fn EnumDisplayMonitors(hdc: ?*anyopaque, lprcClip: ?*const RECT, lpfnEnum: EnumProc, dwData: isize) callconv(.winapi) i32;
        extern "user32" fn GetMonitorInfoW(hMonitor: ?*anyopaque, lpmi: *MONITORINFO) callconv(.winapi) i32;
        extern "shcore" fn GetDpiForMonitor(hMonitor: ?*anyopaque, dpiType: u32, dpiX: *u32, dpiY: *u32) callconv(.winapi) i32;

        fn callback(hmon: ?*anyopaque, _: ?*anyopaque, rect: *const RECT, data: isize) callconv(.winapi) i32 {
            const ctx: *EnumCtx = @ptrFromInt(@as(usize, @bitCast(data)));
            if (ctx.count >= ctx.buf.len) return 0;
            var mi = MONITORINFO{
                .cbSize = @sizeOf(MONITORINFO),
                .rcMonitor = .{ .left = 0, .top = 0, .right = 0, .bottom = 0 },
                .rcWork = .{ .left = 0, .top = 0, .right = 0, .bottom = 0 },
                .dwFlags = 0,
            };
            var is_primary: u8 = 0;
            if (GetMonitorInfoW(hmon, &mi) != 0) {
                is_primary = if ((mi.dwFlags & 1) != 0) 1 else 0;
            }
            var dx: u32 = 96;
            var dy: u32 = 96;
            if (GetDpiForMonitor(hmon, 0, &dx, &dy) != 0 or dx == 0 or dy == 0) {
                dx = 96;
                dy = 96;
            }
            ctx.buf[ctx.count] = .{
                .display_id = @intFromPtr(hmon),
                .origin_x = rect.left,
                .origin_y = rect.top,
                .pixel_w = @max(rect.right - rect.left, 1),
                .pixel_h = @max(rect.bottom - rect.top, 1),
                .dpi_x = dx,
                .dpi_y = dy,
                .is_primary = is_primary,
            };
            ctx.count += 1;
            return 1;
        }
    };

    var ctx = Win.EnumCtx{ .buf = out, .count = 0 };
    _ = Win.EnumDisplayMonitors(null, null, Win.callback, @bitCast(@intFromPtr(&ctx)));
    return .{ .status = .ok, .count = ctx.count };
}

pub fn grabFrame(
    pool: *CapturePool,
    requested_display_id: u64,
    max_width: u32,
    cancel: ?*const pixel.CancelToken,
    out_meta: *FrameMeta,
    out_dirty: []pixel.Rect,
    allocator: std.mem.Allocator,
) struct { status: pixel.Status, copy: ?[]u8 } {
    if (pixel.CancelToken.isCancelled(cancel)) return .{ .status = .cancelled, .copy = null };
    if (comptime builtin.os.tag != .windows) {
        return .{ .status = .unsupported, .copy = null };
    }

    var displays: [16]DisplayInfo = undefined;
    const listed = enumDisplays(&displays);
    if (listed.status != .ok or listed.count == 0) {
        return .{ .status = .platform, .copy = null };
    }

    var target = displays[0];
    if (requested_display_id != 0) {
        for (displays[0..listed.count]) |d| {
            if (d.display_id == requested_display_id) {
                target = d;
                break;
            }
        }
    } else {
        for (displays[0..listed.count]) |d| {
            if (d.is_primary != 0) {
                target = d;
                break;
            }
        }
    }

    const src_w: u32 = @intCast(@max(target.pixel_w, 1));
    const src_h: u32 = @intCast(@max(target.pixel_h, 1));
    const clamped_max = std.math.clamp(if (max_width == 0) src_w else max_width, 320, 2560);
    const dst_w: u32 = @min(clamped_max, src_w);
    const dst_h: u32 = @max(@as(u32, @intFromFloat(@round(@as(f64, @floatFromInt(src_h)) * @as(f64, @floatFromInt(dst_w)) / @as(f64, @floatFromInt(src_w))))), 1);

    const bytes: usize = @as(usize, dst_w) * @as(usize, dst_h) * 4;
    pool.ensureBuffers(bytes) catch return .{ .status = .out_of_memory, .copy = null };

    const Gdi = struct {
        const SRCCOPY: u32 = 0x00CC0020;
        const HALFTONE: i32 = 4;
        const BI_RGB: u32 = 0;
        const DIB_RGB_COLORS: u32 = 0;

        const BITMAPINFOHEADER = extern struct {
            biSize: u32,
            biWidth: i32,
            biHeight: i32,
            biPlanes: u16,
            biBitCount: u16,
            biCompression: u32,
            biSizeImage: u32,
            biXPelsPerMeter: i32,
            biYPelsPerMeter: i32,
            biClrUsed: u32,
            biClrImportant: u32,
        };
        const BITMAPINFO = extern struct {
            bmiHeader: BITMAPINFOHEADER,
            bmiColors: [1]u32,
        };

        extern "user32" fn GetDC(hwnd: ?*anyopaque) callconv(.winapi) ?*anyopaque;
        extern "user32" fn ReleaseDC(hwnd: ?*anyopaque, hdc: ?*anyopaque) callconv(.winapi) i32;
        extern "gdi32" fn CreateCompatibleDC(hdc: ?*anyopaque) callconv(.winapi) ?*anyopaque;
        extern "gdi32" fn CreateCompatibleBitmap(hdc: ?*anyopaque, w: i32, h: i32) callconv(.winapi) ?*anyopaque;
        extern "gdi32" fn SelectObject(hdc: ?*anyopaque, obj: ?*anyopaque) callconv(.winapi) ?*anyopaque;
        extern "gdi32" fn DeleteObject(obj: ?*anyopaque) callconv(.winapi) i32;
        extern "gdi32" fn DeleteDC(hdc: ?*anyopaque) callconv(.winapi) i32;
        extern "gdi32" fn SetStretchBltMode(hdc: ?*anyopaque, mode: i32) callconv(.winapi) i32;
        extern "gdi32" fn StretchBlt(
            hdcDest: ?*anyopaque, xDest: i32, yDest: i32, wDest: i32, hDest: i32,
            hdcSrc: ?*anyopaque, xSrc: i32, ySrc: i32, wSrc: i32, hSrc: i32, rop: u32,
        ) callconv(.winapi) i32;
        extern "gdi32" fn GetDIBits(
            hdc: ?*anyopaque, hbm: ?*anyopaque, start: u32, lines: u32,
            bits: [*]u8, bmi: *BITMAPINFO, usage: u32,
        ) callconv(.winapi) i32;
    };

    const screen_dc = Gdi.GetDC(null) orelse return .{ .status = .platform, .copy = null };
    defer _ = Gdi.ReleaseDC(null, screen_dc);

    const mem_dc = Gdi.CreateCompatibleDC(screen_dc) orelse return .{ .status = .platform, .copy = null };
    defer _ = Gdi.DeleteDC(mem_dc);

    const bmp = Gdi.CreateCompatibleBitmap(screen_dc, @intCast(dst_w), @intCast(dst_h)) orelse return .{ .status = .platform, .copy = null };
    defer _ = Gdi.DeleteObject(bmp);

    const old = Gdi.SelectObject(mem_dc, bmp);
    defer _ = Gdi.SelectObject(mem_dc, old);

    _ = Gdi.SetStretchBltMode(mem_dc, Gdi.HALFTONE);
    const blt_ok = Gdi.StretchBlt(
        mem_dc,
        0,
        0,
        @intCast(dst_w),
        @intCast(dst_h),
        screen_dc,
        target.origin_x,
        target.origin_y,
        target.pixel_w,
        target.pixel_h,
        Gdi.SRCCOPY,
    ) != 0;
    if (!blt_ok) return .{ .status = .platform, .copy = null };

    if (pixel.CancelToken.isCancelled(cancel)) return .{ .status = .cancelled, .copy = null };

    var bmi = Gdi.BITMAPINFO{
        .bmiHeader = .{
            .biSize = @sizeOf(Gdi.BITMAPINFOHEADER),
            .biWidth = @intCast(dst_w),
            .biHeight = -@as(i32, @intCast(dst_h)), // top-down BGRA32
            .biPlanes = 1,
            .biBitCount = 32,
            .biCompression = Gdi.BI_RGB,
            .biSizeImage = @intCast(bytes),
            .biXPelsPerMeter = 0,
            .biYPelsPerMeter = 0,
            .biClrUsed = 0,
            .biClrImportant = 0,
        },
        .bmiColors = .{0},
    };
    const lines = Gdi.GetDIBits(mem_dc, bmp, 0, dst_h, pool.curr_bgra.ptr, &bmi, Gdi.DIB_RGB_COLORS);
    if (lines == 0) return .{ .status = .platform, .copy = null };

    const dhash = pixel.computeDhashBgra(pool.curr_bgra[0..bytes], dst_w, dst_h);
    var changed_ratio: f32 = 1.0;
    var dirty_count: u32 = 0;

    if (pool.prev_w == dst_w and pool.prev_h == dst_h and pool.prev_display == target.display_id) {
        const diff = pixel.diffDirtyRectsBgra(
            pool.prev_bgra[0..bytes],
            pool.curr_bgra[0..bytes],
            dst_w,
            dst_h,
            64,
            12,
            out_dirty,
        );
        if (diff.status == .ok) {
            changed_ratio = diff.changed_ratio;
            dirty_count = diff.count;
        }
    }

    // Swap current into previous for next frame's diff
    @memcpy(pool.prev_bgra[0..bytes], pool.curr_bgra[0..bytes]);
    pool.prev_w = dst_w;
    pool.prev_h = dst_h;
    pool.prev_display = target.display_id;

    const frame_id = pool.next_frame_id;
    pool.next_frame_id += 1;

    out_meta.* = .{
        .frame_id = frame_id,
        .timestamp_ms = nowMs(),
        .display_id = target.display_id,
        .origin_x = target.origin_x,
        .origin_y = target.origin_y,
        .pixel_w = src_w,
        .pixel_h = src_h,
        .encoded_w = dst_w,
        .encoded_h = dst_h,
        .dpi_x = target.dpi_x,
        .dpi_y = target.dpi_y,
        .dhash = dhash,
        .changed_ratio = changed_ratio,
        .dirty_count = dirty_count,
    };

    const copy = allocator.alloc(u8, bytes) catch return .{ .status = .out_of_memory, .copy = null };
    @memcpy(copy, pool.curr_bgra[0..bytes]);
    return .{ .status = .ok, .copy = copy };
}
