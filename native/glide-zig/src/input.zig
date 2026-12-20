const std = @import("std");
const builtin = @import("builtin");
const pixel = @import("pixel.zig");

/// Mouse buttons: 0 = left, 1 = right, 2 = middle.
pub const BUTTON_LEFT: u32 = 0;
pub const BUTTON_RIGHT: u32 = 1;
pub const BUTTON_MIDDLE: u32 = 2;

const MAX_TRACKED_KEYS: usize = 32;

/// Lock-free atomic tracker for held mouse buttons and virtual keys so
/// `releaseAll()` can ALWAYS clean up stuck inputs on error, cancel, or takeover.
var held_buttons: std.atomic.Value(u32) = std.atomic.Value(u32).init(0);
var held_keys: [MAX_TRACKED_KEYS]std.atomic.Value(u16) = blk: {
    var arr: [MAX_TRACKED_KEYS]std.atomic.Value(u16) = undefined;
    for (&arr) |*slot| {
        slot.* = std.atomic.Value(u16).init(0);
    }
    break :blk arr;
};

fn trackButton(button: u32, down: bool) void {
    if (button > 2) return;
    const bit: u32 = @as(u32, 1) << @intCast(button);
    if (down) {
        _ = held_buttons.fetchOr(bit, .acq_rel);
    } else {
        _ = held_buttons.fetchAnd(~bit, .acq_rel);
    }
}

fn trackKey(vk: u16, down: bool) void {
    if (vk == 0) return;
    if (down) {
        for (&held_keys) |*slot| {
            if (slot.load(.acquire) == vk) return;
        }
        for (&held_keys) |*slot| {
            if (slot.cmpxchgStrong(0, vk, .acq_rel, .acquire) == null) return;
        }
    } else {
        for (&held_keys) |*slot| {
            _ = slot.cmpxchgStrong(vk, 0, .acq_rel, .acquire);
        }
    }
}

pub fn heldCount() u32 {
    var n: u32 = @popCount(held_buttons.load(.acquire));
    for (&held_keys) |*slot| {
        if (slot.load(.acquire) != 0) n += 1;
    }
    return n;
}

/// Test-only helper to simulate a held key/button without sending OS input.
pub fn debugTrackHeld(button: ?u32, vk: ?u16) void {
    if (button) |b| trackButton(b, true);
    if (vk) |k| trackKey(k, true);
}

const WinInput = if (builtin.os.tag == .windows) struct {
    const INPUT_MOUSE: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;
    const MOUSEEVENTF_MOVE: u32 = 0x0001;
    const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
    const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
    const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
    const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
    const MOUSEEVENTF_WHEEL: u32 = 0x0800;
    const MOUSEEVENTF_VIRTUALDESK: u32 = 0x4000;
    const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;

    const MOUSEINPUT = extern struct {
        dx: i32,
        dy: i32,
        mouseData: u32,
        dwFlags: u32,
        time: u32,
        dwExtraInfo: usize,
    };

    const KEYBDINPUT = extern struct {
        wVk: u16,
        wScan: u16,
        dwFlags: u32,
        time: u32,
        dwExtraInfo: usize,
    };

    const HARDWAREINPUT = extern struct {
        uMsg: u32,
        wParamL: u16,
        wParamH: u16,
    };

    const InputUnion = extern union {
        mi: MOUSEINPUT,
        ki: KEYBDINPUT,
        hi: HARDWAREINPUT,
    };

    const INPUT = extern struct {
        type: u32,
        u: InputUnion,
    };

    extern "user32" fn SendInput(cInputs: u32, pInputs: [*]const INPUT, cbSize: i32) callconv(.winapi) u32;
    extern "user32" fn GetSystemMetrics(index: i32) callconv(.winapi) i32;

    fn sendOne(inp: INPUT) pixel.Status {
        const sent = SendInput(1, @ptrCast(&inp), @sizeOf(INPUT));
        return if (sent == 1) .ok else .platform;
    }

    fn movePx(desktop_x: i32, desktop_y: i32) pixel.Status {
        const vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        const vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        const vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        const vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        const mapped = pixel.desktopToVirtualDesktopAbs(desktop_x, desktop_y, vx, vy, vw, vh);
        if (mapped.status != .ok) return mapped.status;
        return sendOne(.{
            .type = INPUT_MOUSE,
            .u = .{ .mi = .{
                .dx = mapped.abs_x,
                .dy = mapped.abs_y,
                .mouseData = 0,
                .dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                .time = 0,
                .dwExtraInfo = 0,
            } },
        });
    }

    fn mouseButton(button: u32, down: bool) pixel.Status {
        const flag: u32 = switch (button) {
            BUTTON_LEFT => if (down) MOUSEEVENTF_LEFTDOWN else MOUSEEVENTF_LEFTUP,
            BUTTON_RIGHT => if (down) MOUSEEVENTF_RIGHTDOWN else MOUSEEVENTF_RIGHTUP,
            BUTTON_MIDDLE => if (down) MOUSEEVENTF_MIDDLEDOWN else MOUSEEVENTF_MIDDLEUP,
            else => return .invalid_arg,
        };
        const st = sendOne(.{
            .type = INPUT_MOUSE,
            .u = .{ .mi = .{
                .dx = 0,
                .dy = 0,
                .mouseData = 0,
                .dwFlags = flag,
                .time = 0,
                .dwExtraInfo = 0,
            } },
        });
        if (st == .ok) trackButton(button, down);
        return st;
    }

    fn wheel(delta_y: i32) pixel.Status {
        return sendOne(.{
            .type = INPUT_MOUSE,
            .u = .{ .mi = .{
                .dx = 0,
                .dy = 0,
                .mouseData = @bitCast(delta_y),
                .dwFlags = MOUSEEVENTF_WHEEL,
                .time = 0,
                .dwExtraInfo = 0,
            } },
        });
    }

    fn key(vk: u16, down: bool) pixel.Status {
        if (vk == 0) return .invalid_arg;
        const st = sendOne(.{
            .type = INPUT_KEYBOARD,
            .u = .{ .ki = .{
                .wVk = vk,
                .wScan = 0,
                .dwFlags = if (down) 0 else KEYEVENTF_KEYUP,
                .time = 0,
                .dwExtraInfo = 0,
            } },
        });
        if (st == .ok) trackKey(vk, down);
        return st;
    }
} else struct {};

pub fn movePx(desktop_x: i32, desktop_y: i32, cancel: ?*const pixel.CancelToken) pixel.Status {
    if (pixel.CancelToken.isCancelled(cancel)) return .cancelled;
    if (comptime builtin.os.tag != .windows) return .unsupported;
    return WinInput.movePx(desktop_x, desktop_y);
}

pub fn mouseButton(button: u32, down: bool, cancel: ?*const pixel.CancelToken) pixel.Status {
    if (down and pixel.CancelToken.isCancelled(cancel)) return .cancelled;
    if (comptime builtin.os.tag != .windows) {
        trackButton(button, down);
        return .unsupported;
    }
    return WinInput.mouseButton(button, down);
}

pub fn clickPx(desktop_x: i32, desktop_y: i32, button: u32, double_click: bool, cancel: ?*const pixel.CancelToken) pixel.Status {
    if (pixel.CancelToken.isCancelled(cancel)) return .cancelled;
    const mv = movePx(desktop_x, desktop_y, cancel);
    if (mv != .ok) return mv;
    const count: usize = if (double_click) 2 else 1;
    for (0..count) |_| {
        if (pixel.CancelToken.isCancelled(cancel)) {
            _ = releaseAll();
            return .cancelled;
        }
        const d = mouseButton(button, true, cancel);
        if (d != .ok) {
            _ = releaseAll();
            return d;
        }
        const u = mouseButton(button, false, null);
        if (u != .ok) {
            _ = releaseAll();
            return u;
        }
    }
    return .ok;
}

pub fn wheel(delta_y: i32, cancel: ?*const pixel.CancelToken) pixel.Status {
    if (pixel.CancelToken.isCancelled(cancel)) return .cancelled;
    if (comptime builtin.os.tag != .windows) return .unsupported;
    return WinInput.wheel(delta_y);
}

pub fn key(vk: u16, down: bool, cancel: ?*const pixel.CancelToken) pixel.Status {
    if (down and pixel.CancelToken.isCancelled(cancel)) return .cancelled;
    if (comptime builtin.os.tag != .windows) {
        trackKey(vk, down);
        return .unsupported;
    }
    return WinInput.key(vk, down);
}

/// Guaranteed release of EVERY tracked mouse button and keyboard key.
pub fn releaseAll() pixel.Status {
    const btns = held_buttons.swap(0, .acq_rel);
    if (comptime builtin.os.tag == .windows) {
        for (0..3) |b| {
            const bit: u32 = @as(u32, 1) << @intCast(b);
            if ((btns & bit) != 0) {
                _ = WinInput.mouseButton(@intCast(b), false);
            }
        }
    }
    for (&held_keys) |*slot| {
        const vk = slot.swap(0, .acq_rel);
        if (vk != 0 and comptime builtin.os.tag == .windows) {
            _ = WinInput.key(vk, false);
        }
    }
    return .ok;
}
