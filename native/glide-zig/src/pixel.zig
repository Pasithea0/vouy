const std = @import("std");

pub const Status = enum(i32) {
    ok = 0,
    invalid_arg = 1,
    cancelled = 2,
    out_of_memory = 3,
    unsupported = 4,
    platform = 5,
    stale = 6,
    privilege = 7,
};

pub const Rect = extern struct {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
};

pub const CancelToken = struct {
    flag: std.atomic.Value(u32) = std.atomic.Value(u32).init(0),

    pub fn isCancelled(self: ?*const CancelToken) bool {
        const tok = self orelse return false;
        return tok.flag.load(.acquire) != 0;
    }

    pub fn cancel(self: *CancelToken) void {
        self.flag.store(1, .release);
    }

    pub fn reset(self: *CancelToken) void {
        self.flag.store(0, .release);
    }
};

/// Convert BGRA8 tightly-packed pixels into RGB24. Checks cancellation per row.
pub fn bgraToRgb24(
    src_bgra: []const u8,
    width: u32,
    height: u32,
    dst_rgb: []u8,
    cancel: ?*const CancelToken,
) Status {
    const pixel_count: usize = @as(usize, width) * @as(usize, height);
    if (width == 0 or height == 0) return .invalid_arg;
    if (src_bgra.len < pixel_count * 4 or dst_rgb.len < pixel_count * 3) return .invalid_arg;

    var y: usize = 0;
    const w: usize = @intCast(width);
    const h: usize = @intCast(height);
    while (y < h) : (y += 1) {
        if ((y & 31) == 0 and CancelToken.isCancelled(cancel)) return .cancelled;
        const src_row = y * w * 4;
        const dst_row = y * w * 3;
        var x: usize = 0;
        while (x < w) : (x += 1) {
            const si = src_row + x * 4;
            const di = dst_row + x * 3;
            dst_rgb[di + 0] = src_bgra[si + 2]; // R
            dst_rgb[di + 1] = src_bgra[si + 1]; // G
            dst_rgb[di + 2] = src_bgra[si + 0]; // B
        }
    }
    return .ok;
}

/// Fast bilinear downsample of BGRA8 frames for bounded VLM image uploads.
pub fn downscaleBgra(
    src: []const u8,
    src_w: u32,
    src_h: u32,
    dst: []u8,
    dst_w: u32,
    dst_h: u32,
    cancel: ?*const CancelToken,
) Status {
    if (src_w == 0 or src_h == 0 or dst_w == 0 or dst_h == 0) return .invalid_arg;
    const src_need: usize = @as(usize, src_w) * @as(usize, src_h) * 4;
    const dst_need: usize = @as(usize, dst_w) * @as(usize, dst_h) * 4;
    if (src.len < src_need or dst.len < dst_need) return .invalid_arg;

    if (src_w == dst_w and src_h == dst_h) {
        @memcpy(dst[0..dst_need], src[0..src_need]);
        return .ok;
    }

    const sw: usize = @intCast(src_w);
    const sh: usize = @intCast(src_h);
    const dw: usize = @intCast(dst_w);
    const dh: usize = @intCast(dst_h);

    // 16.16 fixed-point coordinates for zero-float inner loop speed
    const x_step: u64 = (@as(u64, sw) << 16) / @as(u64, dw);
    const y_step: u64 = (@as(u64, sh) << 16) / @as(u64, dh);

    var dy: usize = 0;
    while (dy < dh) : (dy += 1) {
        if ((dy & 15) == 0 and CancelToken.isCancelled(cancel)) return .cancelled;
        const fy: u64 = @as(u64, dy) * y_step;
        const sy0: usize = @min(@as(usize, @intCast(fy >> 16)), sh - 1);
        const sy1: usize = @min(sy0 + 1, sh - 1);
        const wy: u32 = @intCast((fy & 0xFFFF) >> 8); // 0..255
        const iwy: u32 = 256 - wy;

        const row0 = sy0 * sw * 4;
        const row1 = sy1 * sw * 4;
        const drow = dy * dw * 4;

        var dx: usize = 0;
        while (dx < dw) : (dx += 1) {
            const fx: u64 = @as(u64, dx) * x_step;
            const sx0: usize = @min(@as(usize, @intCast(fx >> 16)), sw - 1);
            const sx1: usize = @min(sx0 + 1, sw - 1);
            const wx: u32 = @intCast((fx & 0xFFFF) >> 8);
            const iwx: u32 = 256 - wx;

            const p00 = row0 + sx0 * 4;
            const p10 = row0 + sx1 * 4;
            const p01 = row1 + sx0 * 4;
            const p11 = row1 + sx1 * 4;
            const di = drow + dx * 4;

            inline for (0..4) |c| {
                const top = @as(u32, src[p00 + c]) * iwx + @as(u32, src[p10 + c]) * wx;
                const bot = @as(u32, src[p01 + c]) * iwx + @as(u32, src[p11 + c]) * wx;
                const val = (top * iwy + bot * wy + 32768) >> 16;
                dst[di + c] = @intCast(@min(val, 255));
            }
        }
    }
    return .ok;
}

/// Zero-allocation 64-bit perceptual difference hash directly from BGRA8 pixels.
pub fn computeDhashBgra(bgra: []const u8, width: u32, height: u32) u64 {
    if (width == 0 or height == 0) return 0;
    const w: usize = @intCast(width);
    const h: usize = @intCast(height);
    if (bgra.len < w * h * 4) return 0;

    var gray: [72]u8 = undefined;
    for (0..8) |r| {
        const py = @min((r * h) / 8, h - 1);
        for (0..9) |c| {
            const px = @min((c * w) / 9, w - 1);
            const off = (py * w + px) * 4;
            const b: u16 = bgra[off + 0];
            const g: u16 = bgra[off + 1];
            const rr: u16 = bgra[off + 2];
            gray[r * 9 + c] = @intCast((b + g * 2 + rr) >> 2);
        }
    }

    var hash: u64 = 0;
    var bit: u6 = 0;
    for (0..8) |row| {
        for (0..8) |col| {
            if (gray[row * 9 + col] > gray[row * 9 + col + 1]) {
                hash |= (@as(u64, 1) << bit);
            }
            bit +%= 1;
        }
    }
    return hash;
}

/// Tile-based dirty-rectangle detector between two BGRA8 frames of equal dimensions.
pub fn diffDirtyRectsBgra(
    prev: []const u8,
    curr: []const u8,
    width: u32,
    height: u32,
    tile_size_in: u32,
    threshold: u8,
    out_rects: []Rect,
) struct { status: Status, count: u32, changed_ratio: f32 } {
    if (width == 0 or height == 0) return .{ .status = .invalid_arg, .count = 0, .changed_ratio = 0.0 };
    const w: usize = @intCast(width);
    const h: usize = @intCast(height);
    const bytes = w * h * 4;
    if (prev.len < bytes or curr.len < bytes) return .{ .status = .invalid_arg, .count = 0, .changed_ratio = 0.0 };

    const tile: usize = @max(@as(usize, tile_size_in), 16);
    const thresh: i32 = @intCast(threshold);
    var dirty_tiles: u32 = 0;
    var total_tiles: u32 = 0;
    var written: u32 = 0;

    var ty: usize = 0;
    while (ty < h) : (ty += tile) {
        const th = @min(tile, h - ty);
        var tx: usize = 0;
        while (tx < w) : (tx += tile) {
            const tw = @min(tile, w - tx);
            total_tiles += 1;

            var tile_dirty = false;
            // Stride by 2px inside each tile for 4x faster diff scanning while catching UI changes.
            var y: usize = 0;
            outer: while (y < th) : (y += 2) {
                const row = (ty + y) * w * 4;
                var x: usize = 0;
                while (x < tw) : (x += 2) {
                    const idx = row + (tx + x) * 4;
                    const db = @abs(@as(i32, curr[idx + 0]) - @as(i32, prev[idx + 0]));
                    const dg = @abs(@as(i32, curr[idx + 1]) - @as(i32, prev[idx + 1]));
                    const dr = @abs(@as(i32, curr[idx + 2]) - @as(i32, prev[idx + 2]));
                    if (db > thresh or dg > thresh or dr > thresh) {
                        tile_dirty = true;
                        break :outer;
                    }
                }
            }

            if (tile_dirty) {
                dirty_tiles += 1;
                if (written < out_rects.len) {
                    out_rects[written] = .{
                        .x = @intCast(tx),
                        .y = @intCast(ty),
                        .w = @intCast(tw),
                        .h = @intCast(th),
                    };
                    written += 1;
                }
            }
        }
    }

    const ratio: f32 = if (total_tiles == 0)
        0.0
    else
        @as(f32, @floatFromInt(dirty_tiles)) / @as(f32, @floatFromInt(total_tiles));
    return .{ .status = .ok, .count = written, .changed_ratio = ratio };
}

/// Map normalized image coordinates [0, 1] onto absolute desktop pixels (supporting negative origins).
pub fn imageToDesktopPx(
    norm_x: f64,
    norm_y: f64,
    origin_x: i32,
    origin_y: i32,
    pixel_w: u32,
    pixel_h: u32,
) struct { status: Status, x: i32, y: i32 } {
    if (pixel_w == 0 or pixel_h == 0) return .{ .status = .invalid_arg, .x = origin_x, .y = origin_y };
    if (std.math.isNan(norm_x) or std.math.isNan(norm_y)) return .{ .status = .invalid_arg, .x = origin_x, .y = origin_y };
    const cx = std.math.clamp(norm_x, 0.0, 1.0);
    const cy = std.math.clamp(norm_y, 0.0, 1.0);
    const max_dx: f64 = @floatFromInt(pixel_w - 1);
    const max_dy: f64 = @floatFromInt(pixel_h - 1);
    const dx: i32 = @intFromFloat(@round(cx * max_dx));
    const dy: i32 = @intFromFloat(@round(cy * max_dy));
    return .{ .status = .ok, .x = origin_x + dx, .y = origin_y + dy };
}

/// Convert desktop pixel coordinates (including negative origins) to Win32 SendInput
/// MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK space (0..65535).
pub fn desktopToVirtualDesktopAbs(
    desktop_x: i32,
    desktop_y: i32,
    vdesk_x: i32,
    vdesk_y: i32,
    vdesk_w: i32,
    vdesk_h: i32,
) struct { status: Status, abs_x: i32, abs_y: i32 } {
    if (vdesk_w <= 1 or vdesk_h <= 1) return .{ .status = .invalid_arg, .abs_x = 0, .abs_y = 0 };
    const rel_x: f64 = @as(f64, @floatFromInt(desktop_x - vdesk_x)) / @as(f64, @floatFromInt(vdesk_w - 1));
    const rel_y: f64 = @as(f64, @floatFromInt(desktop_y - vdesk_y)) / @as(f64, @floatFromInt(vdesk_h - 1));
    const ax: i32 = @intFromFloat(@round(std.math.clamp(rel_x, 0.0, 1.0) * 65535.0));
    const ay: i32 = @intFromFloat(@round(std.math.clamp(rel_y, 0.0, 1.0) * 65535.0));
    return .{ .status = .ok, .abs_x = ax, .abs_y = ay };
}
