const std = @import("std");
const pixel = @import("pixel.zig");
const capture = @import("capture.zig");
const input = @import("input.zig");

pub const ABI_VERSION: u32 = 1;
const BUFFER_OWNER_TAG: u32 = 0x474C_4944; // "GLID"

const ffi_alloc = std.heap.c_allocator;

pub const GlideBuffer = extern struct {
    ptr: ?[*]u8,
    len: usize,
    cap: usize,
    owner_tag: u32,
};

export fn glide_native_abi_version() callconv(.c) u32 {
    return ABI_VERSION;
}

export fn glide_buffer_free(buf: ?*GlideBuffer) callconv(.c) void {
    const b = buf orelse return;
    if (b.owner_tag != BUFFER_OWNER_TAG) return;
    if (b.ptr) |p| {
        if (b.cap > 0) {
            ffi_alloc.free(p[0..b.cap]);
        }
    }
    b.* = .{ .ptr = null, .len = 0, .cap = 0, .owner_tag = 0 };
}

export fn glide_cancel_token_create() callconv(.c) ?*pixel.CancelToken {
    const tok = ffi_alloc.create(pixel.CancelToken) catch return null;
    tok.* = .{};
    return tok;
}

export fn glide_cancel_token_cancel(tok: ?*pixel.CancelToken) callconv(.c) void {
    if (tok) |t| t.cancel();
}

export fn glide_cancel_token_reset(tok: ?*pixel.CancelToken) callconv(.c) void {
    if (tok) |t| t.reset();
}

export fn glide_cancel_token_is_cancelled(tok: ?*const pixel.CancelToken) callconv(.c) i32 {
    return if (pixel.CancelToken.isCancelled(tok)) 1 else 0;
}

export fn glide_cancel_token_destroy(tok: ?*pixel.CancelToken) callconv(.c) void {
    if (tok) |t| ffi_alloc.destroy(t);
}

export fn glide_bgra_to_rgb24(
    src_bgra: ?[*]const u8,
    width: u32,
    height: u32,
    dst_rgb: ?[*]u8,
    dst_cap: usize,
    cancel: ?*const pixel.CancelToken,
) callconv(.c) i32 {
    const s = src_bgra orelse return @intFromEnum(pixel.Status.invalid_arg);
    const d = dst_rgb orelse return @intFromEnum(pixel.Status.invalid_arg);
    const src_len = @as(usize, width) * @as(usize, height) * 4;
    return @intFromEnum(pixel.bgraToRgb24(s[0..src_len], width, height, d[0..dst_cap], cancel));
}

export fn glide_downscale_bgra(
    src_bgra: ?[*]const u8,
    src_w: u32,
    src_h: u32,
    dst_bgra: ?[*]u8,
    dst_w: u32,
    dst_h: u32,
    cancel: ?*const pixel.CancelToken,
) callconv(.c) i32 {
    const s = src_bgra orelse return @intFromEnum(pixel.Status.invalid_arg);
    const d = dst_bgra orelse return @intFromEnum(pixel.Status.invalid_arg);
    const src_len = @as(usize, src_w) * @as(usize, src_h) * 4;
    const dst_len = @as(usize, dst_w) * @as(usize, dst_h) * 4;
    return @intFromEnum(pixel.downscaleBgra(s[0..src_len], src_w, src_h, d[0..dst_len], dst_w, dst_h, cancel));
}

export fn glide_compute_dhash_bgra(
    bgra: ?[*]const u8,
    width: u32,
    height: u32,
) callconv(.c) u64 {
    const s = bgra orelse return 0;
    const len = @as(usize, width) * @as(usize, height) * 4;
    return pixel.computeDhashBgra(s[0..len], width, height);
}

export fn glide_diff_dirty_rects_bgra(
    prev_bgra: ?[*]const u8,
    curr_bgra: ?[*]const u8,
    width: u32,
    height: u32,
    tile_size: u32,
    channel_threshold: u8,
    out_rects: ?[*]pixel.Rect,
    max_rects: u32,
    out_count: ?*u32,
    out_changed_ratio: ?*f32,
) callconv(.c) i32 {
    const p = prev_bgra orelse return @intFromEnum(pixel.Status.invalid_arg);
    const c = curr_bgra orelse return @intFromEnum(pixel.Status.invalid_arg);
    const len = @as(usize, width) * @as(usize, height) * 4;
    const rect_slice: []pixel.Rect = if (out_rects) |r| r[0..max_rects] else &.{};
    const res = pixel.diffDirtyRectsBgra(p[0..len], c[0..len], width, height, tile_size, channel_threshold, rect_slice);
    if (out_count) |oc| oc.* = res.count;
    if (out_changed_ratio) |oratio| oratio.* = res.changed_ratio;
    return @intFromEnum(res.status);
}

export fn glide_image_to_desktop_px(
    norm_x: f64,
    norm_y: f64,
    origin_x: i32,
    origin_y: i32,
    pixel_w: u32,
    pixel_h: u32,
    out_x: ?*i32,
    out_y: ?*i32,
) callconv(.c) i32 {
    const res = pixel.imageToDesktopPx(norm_x, norm_y, origin_x, origin_y, pixel_w, pixel_h);
    if (out_x) |ox| ox.* = res.x;
    if (out_y) |oy| oy.* = res.y;
    return @intFromEnum(res.status);
}

export fn glide_desktop_to_vdesk_abs(
    desktop_x: i32,
    desktop_y: i32,
    vdesk_x: i32,
    vdesk_y: i32,
    vdesk_w: i32,
    vdesk_h: i32,
    out_abs_x: ?*i32,
    out_abs_y: ?*i32,
) callconv(.c) i32 {
    const res = pixel.desktopToVirtualDesktopAbs(desktop_x, desktop_y, vdesk_x, vdesk_y, vdesk_w, vdesk_h);
    if (out_abs_x) |ox| ox.* = res.abs_x;
    if (out_abs_y) |oy| oy.* = res.abs_y;
    return @intFromEnum(res.status);
}

export fn glide_enum_displays(
    out_displays: ?[*]capture.DisplayInfo,
    max_displays: u32,
    out_count: ?*u32,
) callconv(.c) i32 {
    const d = out_displays orelse return @intFromEnum(pixel.Status.invalid_arg);
    const res = capture.enumDisplays(d[0..max_displays]);
    if (out_count) |oc| oc.* = res.count;
    return @intFromEnum(res.status);
}

export fn glide_capture_pool_create() callconv(.c) ?*capture.CapturePool {
    return capture.CapturePool.init(ffi_alloc) catch null;
}

export fn glide_capture_pool_destroy(pool: ?*capture.CapturePool) callconv(.c) void {
    if (pool) |p| p.deinit();
}

export fn glide_capture_pool_grab(
    pool: ?*capture.CapturePool,
    display_id: u64,
    max_width: u32,
    cancel: ?*const pixel.CancelToken,
    out_meta: ?*capture.FrameMeta,
    out_dirty_rects: ?[*]pixel.Rect,
    max_dirty_rects: u32,
    out_bgra_copy: ?*GlideBuffer,
) callconv(.c) i32 {
    const p = pool orelse return @intFromEnum(pixel.Status.invalid_arg);
    const meta = out_meta orelse return @intFromEnum(pixel.Status.invalid_arg);
    const dirty_slice: []pixel.Rect = if (out_dirty_rects) |r| r[0..max_dirty_rects] else &.{};
    const res = capture.grabFrame(p, display_id, max_width, cancel, meta, dirty_slice, ffi_alloc);
    if (res.status != .ok) {
        if (out_bgra_copy) |ob| ob.* = .{ .ptr = null, .len = 0, .cap = 0, .owner_tag = 0 };
        return @intFromEnum(res.status);
    }
    if (res.copy) |copy| {
        if (out_bgra_copy) |ob| {
            ob.* = .{
                .ptr = copy.ptr,
                .len = copy.len,
                .cap = copy.len,
                .owner_tag = BUFFER_OWNER_TAG,
            };
        } else {
            ffi_alloc.free(copy);
        }
    }
    return @intFromEnum(pixel.Status.ok);
}

export fn glide_input_move_px(desktop_x: i32, desktop_y: i32, cancel: ?*const pixel.CancelToken) callconv(.c) i32 {
    return @intFromEnum(input.movePx(desktop_x, desktop_y, cancel));
}

export fn glide_input_mouse_button(button: u32, down: i32, cancel: ?*const pixel.CancelToken) callconv(.c) i32 {
    return @intFromEnum(input.mouseButton(button, down != 0, cancel));
}

export fn glide_input_click_px(
    desktop_x: i32,
    desktop_y: i32,
    button: u32,
    double_click: i32,
    cancel: ?*const pixel.CancelToken,
) callconv(.c) i32 {
    return @intFromEnum(input.clickPx(desktop_x, desktop_y, button, double_click != 0, cancel));
}

export fn glide_input_wheel(delta_y: i32, cancel: ?*const pixel.CancelToken) callconv(.c) i32 {
    return @intFromEnum(input.wheel(delta_y, cancel));
}

export fn glide_input_key(vk: u16, down: i32, cancel: ?*const pixel.CancelToken) callconv(.c) i32 {
    return @intFromEnum(input.key(vk, down != 0, cancel));
}

export fn glide_input_held_count() callconv(.c) u32 {
    return input.heldCount();
}

export fn glide_input_release_all() callconv(.c) i32 {
    return @intFromEnum(input.releaseAll());
}

// ---------- Zig Native Unit Tests ----------

test "ABI version and cancel token lifecycle" {
    try std.testing.expectEqual(@as(u32, 1), glide_native_abi_version());
    const tok = glide_cancel_token_create().?;
    defer glide_cancel_token_destroy(tok);
    try std.testing.expectEqual(@as(i32, 0), glide_cancel_token_is_cancelled(tok));
    glide_cancel_token_cancel(tok);
    try std.testing.expectEqual(@as(i32, 1), glide_cancel_token_is_cancelled(tok));
    glide_cancel_token_reset(tok);
    try std.testing.expectEqual(@as(i32, 0), glide_cancel_token_is_cancelled(tok));
}

test "BGRA to RGB24, downscale, dHash, and dirty-rect detection" {
    const src = [_]u8{
        10, 20, 30, 255, 40, 50, 60, 255,
        70, 80, 90, 255, 100, 110, 120, 255,
    };
    var rgb: [12]u8 = undefined;
    try std.testing.expectEqual(@as(i32, 0), glide_bgra_to_rgb24(&src, 2, 2, &rgb, rgb.len, null));
    try std.testing.expectEqualSlices(u8, &[_]u8{ 30, 20, 10, 60, 50, 40, 90, 80, 70, 120, 110, 100 }, &rgb);

    // Cancelled conversion returns GLIDE_ERR_CANCELLED (2)
    var tok = pixel.CancelToken{};
    tok.cancel();
    try std.testing.expectEqual(@as(i32, 2), glide_bgra_to_rgb24(&src, 2, 2, &rgb, rgb.len, &tok));

    // Downscale 4x4 -> 2x2
    var img4: [4 * 4 * 4]u8 = undefined;
    for (0..16) |i| {
        img4[i * 4 + 0] = @intCast(i * 15);
        img4[i * 4 + 1] = @intCast(255 - i * 15);
        img4[i * 4 + 2] = 128;
        img4[i * 4 + 3] = 255;
    }
    var dst2: [2 * 2 * 4]u8 = undefined;
    try std.testing.expectEqual(@as(i32, 0), glide_downscale_bgra(&img4, 4, 4, &dst2, 2, 2, null));
    const h1 = glide_compute_dhash_bgra(&img4, 4, 4);
    try std.testing.expect(h1 != 0);

    // Dirty rects: identical = 0, mutated tile > 0
    var frame_a: [64 * 64 * 4]u8 = @splat(42);
    var frame_b = frame_a;
    var rects: [16]pixel.Rect = undefined;
    var count: u32 = 99;
    var ratio: f32 = -1.0;
    try std.testing.expectEqual(
        @as(i32, 0),
        glide_diff_dirty_rects_bgra(&frame_a, &frame_b, 64, 64, 32, 8, &rects, rects.len, &count, &ratio),
    );
    try std.testing.expectEqual(@as(u32, 0), count);
    try std.testing.expectEqual(@as(f32, 0.0), ratio);

    // Mutate one pixel in bottom-right tile (32..64, 32..64)
    frame_b[(40 * 64 + 40) * 4 + 2] = 250;
    try std.testing.expectEqual(
        @as(i32, 0),
        glide_diff_dirty_rects_bgra(&frame_a, &frame_b, 64, 64, 32, 8, &rects, rects.len, &count, &ratio),
    );
    try std.testing.expectEqual(@as(u32, 1), count);
    try std.testing.expectEqual(@as(i32, 32), rects[0].x);
    try std.testing.expectEqual(@as(i32, 32), rects[0].y);
    try std.testing.expectApproxEqAbs(@as(f32, 0.25), ratio, 0.001);
}

test "negative-origin multi-monitor and virtual desktop transforms" {
    var dx: i32 = 0;
    var dy: i32 = 0;
    // Left monitor at (-1920, -120) with 1920x1080
    try std.testing.expectEqual(@as(i32, 0), glide_image_to_desktop_px(0.5, 0.5, -1920, -120, 1920, 1080, &dx, &dy));
    try std.testing.expectEqual(@as(i32, -960), dx);
    try std.testing.expectEqual(@as(i32, 420), dy);

    var ax: i32 = 0;
    var ay: i32 = 0;
    // Virtual desktop spans (-1920, 0) width 3840 height 1080
    try std.testing.expectEqual(@as(i32, 0), glide_desktop_to_vdesk_abs(-1920, 0, -1920, 0, 3840, 1080, &ax, &ay));
    try std.testing.expectEqual(@as(i32, 0), ax);
    try std.testing.expectEqual(@as(i32, 0), ay);

    try std.testing.expectEqual(@as(i32, 0), glide_desktop_to_vdesk_abs(1919, 1079, -1920, 0, 3840, 1080, &ax, &ay));
    try std.testing.expectEqual(@as(i32, 65535), ax);
    try std.testing.expectEqual(@as(i32, 65535), ay);
}

test "held input tracker releases every key and button on releaseAll" {
    input.debugTrackHeld(input.BUTTON_LEFT, 0x10); // VK_SHIFT
    input.debugTrackHeld(input.BUTTON_RIGHT, 0x11); // VK_CONTROL
    try std.testing.expect(glide_input_held_count() >= 4);
    try std.testing.expectEqual(@as(i32, 0), glide_input_release_all());
    try std.testing.expectEqual(@as(u32, 0), glide_input_held_count());
}
