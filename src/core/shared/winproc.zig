//! Process waits and stops for Windows, where a pid is a process HANDLE. Each call mirrors the
//! POSIX one the engine makes elsewhere: a non-blocking or blocking wait, and a forced stop.
const std = @import("std");
const windows = std.os.windows;

pub const Wait = union(enum) { running, exited: u8, failed };

/// Asks whether `handle` has exited, waiting without a bound when `block` is set.
pub fn wait(handle: windows.HANDLE, block: bool) Wait {
    const zero: windows.LARGE_INTEGER = 0;
    while (true) {
        switch (windows.ntdll.NtWaitForSingleObject(handle, .FALSE, if (block) null else &zero)) {
            windows.NTSTATUS.WAIT_0 => break,
            .TIMEOUT => return .running,
            .USER_APC, .ALERTED => continue,
            else => return .failed,
        }
    }
    return .{ .exited = exitCode(handle) orelse return .failed };
}

/// The exit code of a process that has ended, or null if Windows cannot say.
pub fn exitCode(handle: windows.HANDLE) ?u8 {
    var info: windows.PROCESS.BASIC_INFORMATION = undefined;
    return switch (windows.ntdll.NtQueryInformationProcess(handle, .BasicInformation, &info, @sizeOf(windows.PROCESS.BASIC_INFORMATION), null)) {
        .SUCCESS => narrowCode(@bitCast(@backingInt(info.ExitStatus))),
        else => null,
    };
}

/// A 32-bit exit code in the 8 bits the engine keeps. A failure whose low byte is zero, such as 256
/// or 0x80008000, must not read as success.
pub fn narrowCode(code: u32) u8 {
    const low: u8 = @truncate(code);
    return if (low == 0 and code != 0) 1 else low;
}

test "a nonzero exit code never narrows to success" {
    try std.testing.expectEqual(@as(u8, 0), narrowCode(0));
    try std.testing.expectEqual(@as(u8, 3), narrowCode(3));
    try std.testing.expectEqual(@as(u8, 5), narrowCode(0xC0000005));
    try std.testing.expectEqual(@as(u8, 1), narrowCode(256));
    try std.testing.expectEqual(@as(u8, 1), narrowCode(0x80008000));
}

/// Stops `handle` at once, as SIGKILL does. A process that already ended is left as it is.
pub fn terminate(handle: windows.HANDLE) void {
    _ = windows.ntdll.NtTerminateProcess(handle, @enumFromInt(1));
}

/// POSIX-style wait status for an exit code, so code that reads statuses can keep one shape.
pub fn statusOf(code: u8) c_int {
    return @as(c_int, code) << 8;
}

pub fn codeOfStatus(status: c_int) u8 {
    return @truncate(@as(u32, @bitCast(status)) >> 8);
}

const JobLimits = extern struct {
    per_process_user_time_limit: i64 = 0,
    per_job_user_time_limit: i64 = 0,
    limit_flags: u32 = 0,
    minimum_working_set_size: usize = 0,
    maximum_working_set_size: usize = 0,
    active_process_limit: u32 = 0,
    affinity: usize = 0,
    priority_class: u32 = 0,
    scheduling_class: u32 = 0,
};
const IoCounters = extern struct { values: [6]u64 = @splat(0) };
const ExtendedJobLimits = extern struct {
    basic: JobLimits = .{},
    io: IoCounters = .{},
    process_memory_limit: usize = 0,
    job_memory_limit: usize = 0,
    peak_process_memory_used: usize = 0,
    peak_job_memory_used: usize = 0,
};
const job_object_extended_limit_information: u32 = 9;
const job_object_limit_kill_on_job_close: u32 = 0x2000;
extern "kernel32" fn CreateJobObjectW(attributes: ?*anyopaque, name: ?[*:0]const u16) callconv(.winapi) ?windows.HANDLE;
extern "kernel32" fn SetInformationJobObject(job: windows.HANDLE, class: u32, info: *anyopaque, len: u32) callconv(.winapi) windows.BOOL;
extern "kernel32" fn AssignProcessToJobObject(job: windows.HANDLE, process: windows.HANDLE) callconv(.winapi) windows.BOOL;

extern "kernel32" fn TerminateJobObject(job: windows.HANDLE, exit_code: u32) callconv(.winapi) windows.BOOL;

/// A job holding `process` and every process it starts from here on, so a stop reaches the whole
/// tree. Null when Windows refuses; a stop then reaches only `process`. Close it with `closeTree`:
/// that leaves what still runs alone.
pub fn openTree(process: windows.HANDLE) ?windows.HANDLE {
    const job = CreateJobObjectW(null, null) orelse return null;
    if (AssignProcessToJobObject(job, process) == .FALSE) {
        windows.CloseHandle(job);
        return null;
    }
    return job;
}

pub fn terminateTree(tree: ?windows.HANDLE, process: windows.HANDLE) void {
    if (tree) |job| _ = TerminateJobObject(job, 1);
    terminate(process);
}

pub fn closeTree(tree: ?windows.HANDLE) void {
    if (tree) |job| windows.CloseHandle(job);
}

/// Puts this process in a job that ends every process in it when the last handle closes, which is
/// when vouy exits. Children join the job when they start, so none outlives vouy: on Windows this
/// does what killing vouy's process groups does elsewhere.
pub fn killChildrenOnExit() void {
    const job = CreateJobObjectW(null, null) orelse return;
    var info: ExtendedJobLimits = .{ .basic = .{ .limit_flags = job_object_limit_kill_on_job_close } };
    _ = SetInformationJobObject(job, job_object_extended_limit_information, &info, @sizeOf(ExtendedJobLimits));
    _ = AssignProcessToJobObject(job, windows.GetCurrentProcess());
}
