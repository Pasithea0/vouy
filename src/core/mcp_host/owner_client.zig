//! The session's side of the MCP owner (`tests/tla/mcp_host/SharedServers.tla`).
//!
//! One client connects lazily, at the first need or call for a shared server.
//! If no owner answers, it starts one, detached, as `vouy --vouy-internal-mcp-owner
//! <vouy_home>` with stdout piped (`CLOEXEC`). The owner writes one ready byte to
//! stdout once its socket is listening and 0600, or exits (giving EOF) if
//! another owner holds the lock. The client polls that pipe until the ready
//! byte, EOF, or the deadline, closes it, and connects at once; rounds without
//! a fresh spawn wait with short growing pauses (5 ms doubling up to 100 ms)
//! until the server's startup timeout. A reader thread hands whole frames to
//! the runtime, which decodes them on its owner thread and wakes the engine.
//! When the owner cannot be reached at all, `SharingUnavailable` lets the
//! runtime run that server in its own engine.
const std = @import("std");
const builtin = @import("builtin");
const io_mod = @import("../shared/io.zig");
const cond_wait = @import("../shared/cond_wait.zig");
const debug_trace = @import("../shared/debug_trace.zig");
const process_group = @import("../shared/process_group.zig");
const close_latch = @import("../shared/close_latch.zig");
const net_connect = @import("../shared/net_connect.zig");
const poll_once = @import("../shared/poll_once.zig");
const self_exe = @import("../shared/self_exe.zig");
const signal_storm = @import("../shared/testing_signal_storm.zig");
const owner = @import("owner.zig");
const owner_test_controls = @import("owner_test_controls.zig");
const wire = @import("owner_wire.zig");
const share_key = @import("share_key.zig");

const Allocator = std.mem.Allocator;

/// The longest socket path a Unix address takes on macOS. With the owner's
/// 25-byte names under `run/`, an vouy home of up to 73 bytes can share.
pub const max_socket_path = 103;
/// Initial pause between reconnect probes without a fresh owner ready pipe.
pub const initial_retry_ms: u64 = 5;
/// Maximum pause between reconnect probes without a fresh owner ready pipe.
pub const max_retry_ms: u64 = 100;
/// An owner is started at most this often while a session waits for one.
pub const spawn_retry_ms = 1000;
/// The longest a wait for an owner's ready byte goes without looking for a
/// cancel of the connect task.
const cancel_check_ms: i64 = 100;

pub const Error = Allocator.Error || std.Io.net.UnixAddress.InitError || error{
    /// No owner answered within the server's startup timeout, the socket path
    /// is too long, or another owner holds the lock and does not serve.
    SharingUnavailable,
    /// The connection closed; the next need or call connects again.
    Closed,
};

/// How the client wakes the runtime's owner thread.
pub const Wake = struct {
    context: *anyopaque,
    wake: *const fn (context: *anyopaque) void,
};

pub const Client = struct {
    io: std.Io,
    gpa: Allocator,
    vouy_home: []const u8,
    spawn_owner: bool,
    socket_path: []u8,
    wake: Wake,
    mutex: std.Io.Mutex = .init,
    write_mutex: std.Io.Mutex = .init,
    /// Whole frames, owned here until the runtime takes them.
    queue: std.ArrayList([]u8) = .empty,
    /// The bytes those frames take, for the cap below.
    queued_bytes: usize = 0,
    stream: ?std.Io.net.Stream = null,
    /// The task that reads this connection. Closing cancels it and waits:
    /// a read blocked on the socket ends with `error.Canceled`, so the
    /// descriptor is never closed under it.
    reader: ?std.Io.Future(std.Io.Cancelable!void) = null,
    closed: bool = false,
    last_spawn_ms: i64 = 0,
    /// The task that finds or starts an owner and connects, while one runs
    /// (`startConnect`). Only the runtime's thread starts, takes, or cancels
    /// it; it sets `connect_done` and wakes that thread as it ends.
    connecting: ?std.Io.Future(ConnectOutcome) = null,
    connect_done: std.atomic.Value(bool) = .init(false),
    /// The outcome of a connect that ran on the caller's thread, because no
    /// task could start, until the runtime takes it.
    inline_outcome: ?ConnectOutcome = null,
    /// The connection's entry in the process door's list, from the reader's
    /// start until `close`. A close's pass shuts the connection down, as
    /// vouy's end would, so the owner drops this process's calls and stops
    /// each server only it held; a server another session holds runs on
    /// (`process_group.stopEvery`).
    connection_slot: ?process_group.Slot = null,

    pub fn init(io: std.Io, gpa: Allocator, vouy_home: []const u8, spawn_owner: bool, wake: Wake) Error!Client {
        const socket_path = try std.Io.Dir.path.join(gpa, &.{ vouy_home, owner.run_dir_name, &owner.names().socket });
        errdefer gpa.free(socket_path);
        // A Unix address holds this many bytes; a longer path means sharing
        // cannot work here, and the session runs every server itself.
        if (socket_path.len > max_socket_path) {
            debug_trace.logf("mcp-owner", "sharing unavailable reason=socket path over its limit bytes={d} limit={d}", .{ socket_path.len, max_socket_path });
            return error.SharingUnavailable;
        }
        return .{ .io = io, .gpa = gpa, .vouy_home = vouy_home, .spawn_owner = spawn_owner, .socket_path = socket_path, .wake = wake };
    }

    pub fn deinit(c: *Client) void {
        c.close();
        // An owner this session started may have exited since the last check.
        process_group.reapOutliving();
        c.gpa.free(c.socket_path);
        if (c.queue.items.len != 0) {
            // The session ended with frames it had not read: a call's end or a
            // tool page is gone with them, and the next call is the one that
            // asks again.
            debug_trace.logf("mcp-owner", "owner frames dropped reason=client ended frames={d} bytes={d}", .{ c.queue.items.len, c.queued_bytes });
        }
        for (c.queue.items) |frame| c.gpa.free(frame);
        c.queue.deinit(c.gpa);
        c.queued_bytes = 0;
    }

    fn now(c: *const Client) i64 {
        return nowMs(c.io);
    }

    fn sleepBackoff(c: *Client, pause_ms: u64) std.Io.Cancelable!void {
        if (comptime builtin.is_test) {
            if (owner_test_controls.sleep_ms_hook) |hook| {
                hook(pause_ms);
                return;
            }
        }
        try c.io.sleep(.fromMilliseconds(@intCast(pause_ms)), .awake);
    }

    /// Connected, or `SharingUnavailable`: connects, else starts an owner and
    /// waits on its ready pipe (or backs off from 5 ms to 100 ms when no fresh
    /// spawn ran) until the startup timeout.
    pub fn ensureReady(c: *Client, startup_timeout_ms: u32) Error!void {
        if (c.connecting != null or c.inline_outcome != null) {
            return switch (c.awaitConnect().?) {
                .connected => {},
                .unavailable => error.SharingUnavailable,
            };
        }
        if (c.isConnected()) return;
        return c.findOrStart(startup_timeout_ms);
    }

    /// Whether a connection is open, after it closes one that ended. An
    /// owner started before this point may have exited: its process is
    /// reaped here, so a session that outlives many owners leaves no zombies
    /// behind it.
    fn isConnected(c: *Client) bool {
        process_group.reapOutliving();
        if (c.stream == null) return false;
        if (!c.isClosed()) return true;
        // The owner went away: this connection closes, and the next attempt
        // finds or starts the next owner.
        c.close();
        return false;
    }

    /// Starts the task that finds or starts an owner and connects, unless one
    /// runs or a connection is open. It never waits: the task wakes the
    /// runtime's thread as it ends, which takes its outcome with
    /// `takeConnect`. A process that can start no task connects here, on the
    /// caller's thread, as before.
    pub fn startConnect(c: *Client, startup_timeout_ms: u32) void {
        if (c.connecting != null or c.inline_outcome != null) return;
        if (c.isConnected()) return;
        c.connect_done.store(false, .release);
        c.connecting = c.io.concurrent(connectTask, .{ c, startup_timeout_ms }) catch |err| {
            debug_trace.logf("mcp-owner", "owner connect task not started err={s}", .{@errorName(err)});
            c.inline_outcome = if (c.findOrStart(startup_timeout_ms)) .connected else |_| .unavailable;
            return;
        };
    }

    /// The outcome of the connect task once it ended, or null while it runs
    /// or none was started. Taking it ends the task.
    pub fn takeConnect(c: *Client) ?ConnectOutcome {
        if (c.inline_outcome == null and !c.connect_done.load(.acquire)) return null;
        return c.awaitConnect();
    }

    /// Waits for the connect task, which keeps the startup deadline it was
    /// started with, and takes its outcome; null when none was started.
    fn awaitConnect(c: *Client) ?ConnectOutcome {
        if (c.inline_outcome) |outcome| {
            c.inline_outcome = null;
            return outcome;
        }
        var task = c.connecting orelse return null;
        c.connecting = null;
        return task.await(c.io);
    }

    pub fn isConnecting(c: *const Client) bool {
        return c.connecting != null or c.inline_outcome != null;
    }

    /// Finds or starts an owner and connects, until the startup deadline.
    fn findOrStart(c: *Client, startup_timeout_ms: u32) Error!void {
        if (comptime @import("builtin").os.tag == .windows) return error.SharingUnavailable;
        const deadline = c.now() + startup_timeout_ms;
        var backoff_ms: u64 = initial_retry_ms;
        while (true) {
            // A refused or missing socket is expected here: the loop below
            // starts an owner when it may, and tries again until the deadline.
            // A cancel of the connect task ends the loop: the session is closing.
            c.connect(deadline) catch |err| if (err == error.Canceled) return error.SharingUnavailable;
            if (comptime builtin.is_test) {
                if (owner_test_controls.on_connect_attempt) |hook| hook(c.stream != null);
            }
            if (c.stream != null) return;
            var ready_pipe: ?std.Io.File = null;
            defer if (ready_pipe) |pipe| pipe.close(c.io);
            if (c.spawn_owner and c.now() - c.last_spawn_ms >= spawn_retry_ms) {
                c.last_spawn_ms = c.now();
                ready_pipe = c.spawn();
            }
            if (ready_pipe) |pipe| {
                ready_pipe = null;
                const outcome = c.waitReadyPipe(pipe, deadline);
                if (comptime builtin.is_test) {
                    if (owner_test_controls.on_ready_outcome) |hook| hook(outcome);
                }
                switch (outcome) {
                    .ready => {
                        backoff_ms = initial_retry_ms;
                        continue;
                    },
                    .eof, .timeout => {},
                }
            }
            const left = deadline - c.now();
            if (left <= 0) {
                debug_trace.logf("mcp-owner", "sharing unavailable reason=no owner within {d} ms", .{startup_timeout_ms});
                return error.SharingUnavailable;
            }
            const pause_ms: u64 = @min(backoff_ms, @as(u64, @intCast(left)));
            // Another owner may be starting or exiting under the lock without a
            // ready pipe to this session, so back off briefly before probing
            // again. A cancel ends the wait: the session is closing.
            c.sleepBackoff(pause_ms) catch return error.SharingUnavailable;
            backoff_ms = nextRetryMs(backoff_ms);
        }
    }

    const ReadyOutcome = owner_test_controls.ReadyOutcome;

    fn nextRetryMs(current_ms: u64) u64 {
        if (current_ms == 0) return initial_retry_ms;
        return @min(current_ms *| 2, max_retry_ms);
    }

    fn waitReadyPipe(c: *Client, pipe: std.Io.File, deadline: i64) ReadyOutcome {
        if (comptime builtin.os.tag == .windows) {
            pipe.close(c.io);
            return .eof;
        }
        var close_pipe = true;
        defer if (close_pipe) pipe.close(c.io);
        while (true) {
            const left = deadline - c.now();
            if (left <= 0) {
                debug_trace.logf("mcp-owner", "event=owner_ready_dropped reason=timeout", .{});
                return .timeout;
            }
            var fds = [_]std.posix.pollfd{.{
                .fd = pipe.handle,
                .events = std.posix.POLL.IN,
                .revents = 0,
            }};
            // In slices, so a cancel of the connect task is seen between them.
            const slice = @min(left, cancel_check_ms);
            const outcome = poll_once.pollOnce(&fds, slice) catch |err| {
                debug_trace.logf("mcp-owner", "event=owner_ready_dropped reason=poll err={s}", .{@errorName(err)});
                return .eof;
            };
            switch (outcome) {
                .interrupted => {
                    // A cancel of the connect task ends the wait: the session is closing.
                    c.io.checkCancel() catch return .timeout;
                    continue;
                },
                .timed_out => {
                    if (slice < left) {
                        c.io.checkCancel() catch return .timeout;
                        continue;
                    }
                    debug_trace.logf("mcp-owner", "event=owner_ready_dropped reason=timeout", .{});
                    return .timeout;
                },
                .ready => {},
            }
            if (fds[0].revents & (std.posix.POLL.IN | std.posix.POLL.HUP | std.posix.POLL.ERR | std.posix.POLL.NVAL) != 0) {
                if (fds[0].revents & std.posix.POLL.NVAL != 0) {
                    close_pipe = false;
                    debug_trace.logf("mcp-owner", "event=owner_ready_eof reason=nval", .{});
                    return .eof;
                }
                var byte: [1]u8 = undefined;
                const rc = std.c.read(pipe.handle, &byte, 1);
                if (rc == 1) {
                    debug_trace.logf("mcp-owner", "event=owner_ready byte={d}", .{byte[0]});
                    return .ready;
                }
                if (rc < 0 and std.c.errno(rc) == .INTR) continue;
                if (rc == 0) {
                    debug_trace.logf("mcp-owner", "event=owner_ready_eof", .{});
                    return .eof;
                }
                debug_trace.logf("mcp-owner", "event=owner_ready_dropped reason=read errno={d}", .{@backingInt(std.c.errno(rc))});
                return .eof;
            }
        }
    }

    /// Starts an owner, detached, with its stdout piped for the ready signal
    /// and nothing on this session's terminal. Returns the CLOEXEC read end.
    fn spawn(c: *Client) ?std.Io.File {
        if (comptime builtin.is_test) {
            if (owner_test_controls.spawn_hook) |hook| {
                var fds: [2]std.c.fd_t = undefined;
                if (std.c.pipe(&fds) != 0) return null;
                // Best effort: the ready pipe is closed right after `waitReadyPipe` returns.
                net_connect.setCloexec(fds[0]) catch {};
                // Best effort: the test owner closes its write end once done.
                net_connect.setCloexec(fds[1]) catch {};
                hook(c.io, c.vouy_home, fds[1]);
                return .{ .handle = fds[0], .flags = .{ .nonblocking = false } };
            }
        }
        const exe = self_exe.pathForPeerReexec(c.gpa) catch |err| {
            debug_trace.logf("mcp-owner", "owner not started reason=self path err={s}", .{@errorName(err)});
            return null;
        };
        defer c.gpa.free(exe);
        var argv = [_][]const u8{ exe, owner.mode, c.vouy_home };
        // The owner serves every session on the profile, so it outlives this
        // one; it still starts through the process door, which holds from a
        // close's save.
        const child = process_group.spawnOutliving(c.io, .{
            .argv = &argv,
            .stdin = .ignore,
            .stdout = .pipe,
            .stderr = .ignore,
            .pgid = if (@import("builtin").os.tag == .windows) null else 0,
        }, .mcp_owner) catch |err| {
            debug_trace.logf("mcp-owner", "owner not started err={s}", .{@errorName(err)});
            return null;
        };
        const pid = child.id orelse {
            debug_trace.logf("mcp-owner", "owner started without a pid", .{});
            if (child.stdout) |out| out.close(c.io);
            return null;
        };
        debug_trace.logf("mcp-owner", "owner started pid={d}", .{pid});
        if (child.stdout) |out| {
            // Best effort: the ready pipe is closed right after `waitReadyPipe` returns.
            net_connect.setCloexec(out.handle) catch {};
            return out;
        }
        return null;
    }

    /// Connects, sends hello, and checks the owner's welcome version. The
    /// welcome is read as every owner frame is (`readOwnerFrame`): a peer
    /// that accepts the connection and never answers ends as
    /// `SharingUnavailable` at `deadline`, or as `Canceled` once the connect
    /// task is cancelled, instead of holding the session.
    fn connect(c: *Client, deadline: i64) !void {
        const address = std.Io.net.UnixAddress.init(c.socket_path) catch return error.SharingUnavailable;
        // The door holds a connect from a close's save, as it holds a child's
        // start, and refuses it once vouy's end began; a connection it lists
        // after the save is shut down at once
        // (`tests/tla/recovery/HeadlessClose.tla` NoStepAfterClose).
        process_group.beginConnection() catch return error.SharingUnavailable;
        const stream = address.connect(c.io) catch |err| {
            process_group.abandonConnection();
            // A cancel is the connect task's, and must end its loop.
            return if (err == error.Canceled) error.Canceled else error.SharingUnavailable;
        };
        const slot = process_group.listConnection(stream.socket.handle) orelse {
            stream.close(c.io);
            return error.SharingUnavailable;
        };
        errdefer {
            process_group.releaseConnection(slot);
            stream.close(c.io);
        }
        var client = c;
        c.write_mutex.lockUncancelable(c.io);
        const sent = client.sendOn(stream, .{ .hello = .{ .pid = @intCast(@import("../shared/io.zig").processId()) } });
        c.write_mutex.unlock(c.io);
        try sent;
        // The welcome names the owner, and its version must match ours.
        var arena: std.heap.ArenaAllocator = .init(c.gpa);
        defer arena.deinit();
        switch (try readOwnerFrame(c.io, arena.allocator(), stream, deadline)) {
            .welcome => {},
            else => return error.SharingUnavailable,
        }
        // Under the lock: the runtime's thread reads `closed` while the
        // connect task runs.
        c.mutex.lockUncancelable(c.io);
        c.stream = stream;
        c.closed = false;
        c.mutex.unlock(c.io);
        c.reader = c.io.concurrent(readerTask, .{ c, stream }) catch |err| {
            // A connection with no reader could only wait for frames that
            // never come: say so, and let the session run every server itself.
            debug_trace.logf("mcp-owner", "owner reader not started socket={s} err={s}", .{ c.socket_path, @errorName(err) });
            c.mutex.lockUncancelable(c.io);
            c.stream = null;
            c.closed = true;
            c.mutex.unlock(c.io);
            return error.SharingUnavailable;
        };
        c.mutex.lockUncancelable(c.io);
        c.connection_slot = slot;
        c.mutex.unlock(c.io);
        debug_trace.logf("mcp-owner", "owner connected socket={s}", .{c.socket_path});
    }

    /// Writes one message. The caller has called `ensureReady`.
    pub fn send(c: *Client, message: wire.ClientMessage) Error!void {
        c.write_mutex.lockUncancelable(c.io);
        defer c.write_mutex.unlock(c.io);
        // While the connect task runs, the connection is the task's: nothing
        // here reads it. A connection the reader saw end carries nothing
        // more: saying so here lets the session take the close in now, not
        // after a write that never lands.
        if (c.isConnecting() or c.isClosed()) return error.Closed;
        const stream = c.stream orelse return error.Closed;
        return c.sendOn(stream, message) catch |err| switch (err) {
            // The runtime's thread sends, and no task of it is cancelled; a
            // cancel here could only mean the connection is going.
            error.Canceled => error.Closed,
            else => |e| e,
        };
    }

    /// Writes one message on `stream`. A cancel of the connect task that
    /// lands in the write, its hello, stays a cancel, so the task ends at
    /// once; a write that failed otherwise closes the connection.
    fn sendOn(c: *Client, stream: std.Io.net.Stream, message: wire.ClientMessage) (Error || std.Io.Cancelable)!void {
        const frame = wire.encode(c.gpa, message) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.TooLarge => return error.SharingUnavailable,
        };
        defer c.gpa.free(frame);
        writeFrame(c.io, stream, frame) catch |err| switch (err) {
            error.Canceled => return error.Canceled,
            error.Closed => {
                c.markClosed();
                return error.Closed;
            },
        };
    }

    /// The frames that arrived since the last call, owned by `out`.
    pub fn takeFrames(c: *Client, out: *std.ArrayList([]u8)) void {
        c.mutex.lockUncancelable(c.io);
        defer c.mutex.unlock(c.io);
        const taken = c.queue;
        c.queue = out.*;
        out.* = taken;
        c.queued_bytes = 0;
    }

    pub fn isClosed(c: *Client) bool {
        c.mutex.lockUncancelable(c.io);
        defer c.mutex.unlock(c.io);
        return c.closed;
    }

    fn markClosed(c: *Client) void {
        c.mutex.lockUncancelable(c.io);
        c.closed = true;
        c.mutex.unlock(c.io);
        // The runtime's owner thread may be waiting on its engine: a close ends
        // the calls the owner held, so it hears now rather than at its next
        // timer.
        c.wake.wake(c.wake.context);
    }

    /// Closes the connection; the next need or call connects again.
    pub fn close(c: *Client) void {
        // A connect that runs is cancelled and waited for first, so nothing
        // writes the connection while it closes.
        if (c.connecting) |*task| {
            _ = task.cancel(c.io);
            c.connecting = null;
        }
        c.inline_outcome = null;
        c.mutex.lockUncancelable(c.io);
        const stream = c.stream;
        c.stream = null;
        c.closed = true;
        const slot = c.connection_slot;
        c.connection_slot = null;
        c.mutex.unlock(c.io);
        if (c.reader) |*reader| {
            // Cancel ends a read blocked on this socket and waits for the
            // task, so the descriptor is never closed under the read.
            reader.cancel(c.io) catch {};
            c.reader = null;
        }
        // Unlisted before the descriptor closes, so no close's pass shuts
        // down a descriptor that another file took since.
        if (slot) |listed| process_group.releaseConnection(listed);
        if (stream) |open| open.close(c.io);
    }
};

pub const ConnectOutcome = enum { connected, unavailable };

/// The connect task: finds or starts an owner and connects, then wakes the
/// runtime's thread to take the outcome.
fn connectTask(c: *Client, startup_timeout_ms: u32) ConnectOutcome {
    defer {
        c.connect_done.store(true, .release);
        c.wake.wake(c.wake.context);
    }
    c.findOrStart(startup_timeout_ms) catch return .unavailable;
    return .connected;
}

/// The connection's reader, as a task, with its own copy of the stream: a read
/// blocked on the socket ends with `error.Canceled` when the client closes,
/// with no need to shut it down, and the task never reads `Client.stream`,
/// which `close` clears under the client's lock.
fn readerTask(c: *Client, stream: std.Io.net.Stream) std.Io.Cancelable!void {
    var header: [wire.header_bytes]u8 = undefined;
    while (true) {
        readExact(c.io, stream, &header) catch |err| switch (err) {
            error.Canceled => return error.Canceled,
            else => return c.markClosed(),
        };
        const length = wire.readLength(&header) catch return c.markClosed();
        const payload = c.gpa.alloc(u8, length) catch return c.markClosed();
        readExact(c.io, stream, payload) catch |err| {
            c.gpa.free(payload);
            if (err == error.Canceled) return error.Canceled;
            return c.markClosed();
        };
        c.mutex.lockUncancelable(c.io);
        // Past the cap the session is not taking what the owner sends, so it
        // stops sharing: closing ends its calls the way an owner that went
        // away does, and the next need starts an owner or runs the server here.
        if (c.queued_bytes + payload.len > max_queue_bytes) {
            const queued = c.queued_bytes;
            c.mutex.unlock(c.io);
            c.gpa.free(payload);
            debug_trace.logf("mcp-owner", "owner frame dropped reason=queue over its cap bytes={d} queued={d}", .{ length, queued });
            return c.markClosed();
        }
        c.queue.append(c.gpa, payload) catch |err| {
            c.mutex.unlock(c.io);
            c.gpa.free(payload);
            // What this frame carried (a call's end, a tool page) is gone with
            // it, and the session hears nothing more for it.
            debug_trace.logf("mcp-owner", "owner frame dropped reason=queue append bytes={d} err={s}", .{ length, @errorName(err) });
            return c.markClosed();
        };
        c.queued_bytes += payload.len;
        c.mutex.unlock(c.io);
        c.wake.wake(c.wake.context);
    }
}

pub const Peeked = @FieldType(wire.OwnerMessage, "peeked");

/// The most bytes an owner frame that `readOwnerFrame` reads takes: a
/// welcome, a refusal, or one key's answer to a peek.
const max_reply_frame_bytes = 4096;

/// What the owner of this build runs for `keys`, asked on a connection of its
/// own (`vouy mcp list`): it starts no owner, registers nothing, starts no
/// task, and gives up at `timeout_ms`. One answer per key, in any order; past
/// `wire.max_peek_keys` the keys are not asked. The answers live in `arena`.
pub fn peek(io: std.Io, arena: Allocator, vouy_home: []const u8, keys: []const share_key.Key, timeout_ms: u32) (Error || std.Io.Cancelable)![]Peeked {
    const asked = keys[0..@min(keys.len, wire.max_peek_keys)];
    if (asked.len == 0) return &.{};
    const socket_path = try std.Io.Dir.path.join(arena, &.{ vouy_home, owner.run_dir_name, &owner.names().socket });
    if (socket_path.len > max_socket_path) return error.SharingUnavailable;
    const address = std.Io.net.UnixAddress.init(socket_path) catch return error.SharingUnavailable;
    const deadline = nowMs(io) + timeout_ms;
    // Through the door, as every connection to the owner: none opens once
    // vouy's end began, and a close's pass shuts this one down too.
    process_group.beginConnection() catch return error.SharingUnavailable;
    const stream = address.connect(io) catch {
        process_group.abandonConnection();
        return error.SharingUnavailable;
    };
    const slot = process_group.listConnection(stream.socket.handle) orelse {
        stream.close(io);
        return error.SharingUnavailable;
    };
    defer {
        process_group.releaseConnection(slot);
        stream.close(io);
    }
    try sendMessage(io, arena, stream, .{ .hello = .{ .pid = @intCast(@import("../shared/io.zig").processId()) } });
    switch (try readOwnerFrame(io, arena, stream, deadline)) {
        .welcome => {},
        else => return error.SharingUnavailable,
    }
    try sendMessage(io, arena, stream, .{ .peek = .{ .id = 1, .keys = asked } });
    const answers = try arena.alloc(Peeked, asked.len);
    for (answers) |*answer| {
        answer.* = switch (try readOwnerFrame(io, arena, stream, deadline)) {
            .peeked => |peeked| peeked,
            else => return error.SharingUnavailable,
        };
    }
    // Best effort: the owner hears the close either way.
    sendMessage(io, arena, stream, .bye) catch {};
    return answers;
}

fn sendMessage(io: std.Io, arena: Allocator, stream: std.Io.net.Stream, message: wire.ClientMessage) (Error || std.Io.Cancelable)!void {
    const frame = wire.encode(arena, message) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        error.TooLarge => return error.SharingUnavailable,
    };
    writeFrame(io, stream, frame) catch |err| switch (err) {
        error.Canceled => return error.Canceled,
        error.Closed => return error.SharingUnavailable,
    };
}

/// Writes one encoded frame, the one way this file writes to the owner. A
/// cancel stays a cancel; any other failed write means the connection is
/// gone. The writer keeps the cause of a failed write in `err`.
fn writeFrame(io: std.Io, stream: std.Io.net.Stream, frame: []const u8) (error{Closed} || std.Io.Cancelable)!void {
    var buffer: [4096]u8 = undefined;
    var writer = stream.writer(io, &buffer);
    writer.interface.writeAll(frame) catch return writeFailure(&writer);
    writer.interface.flush() catch return writeFailure(&writer);
}

fn writeFailure(writer: *const std.Io.net.Stream.Writer) (error{Closed} || std.Io.Cancelable) {
    const cause = writer.err orelse return error.Closed;
    return switch (cause) {
        error.Canceled => error.Canceled,
        else => error.Closed,
    };
}

/// One small owner frame, the only way this file reads one before a reader
/// task runs: the welcome a connect waits for and each answer to a peek.
/// Each read waits as `waitReadable` does. The message lives in `arena`.
fn readOwnerFrame(io: std.Io, arena: Allocator, stream: std.Io.net.Stream, deadline: i64) (Error || std.Io.Cancelable)!wire.OwnerMessage {
    var header: [wire.header_bytes]u8 = undefined;
    try readReply(io, stream, &header, deadline);
    const length = wire.readLength(&header) catch return error.SharingUnavailable;
    if (length > max_reply_frame_bytes) return error.SharingUnavailable;
    const payload = try arena.alloc(u8, length);
    try readReply(io, stream, payload, deadline);
    const message = wire.decode(arena, payload) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return error.SharingUnavailable,
    };
    return switch (message) {
        .owner => |said| said,
        .client => error.SharingUnavailable,
    };
}

/// Fills `buffer` from an owner's reply. Each chunk waits first, as
/// `waitReadable` does, so a peer that sends part of a frame and stalls ends
/// at `deadline` like one that sends nothing (`RULES.md` R2.3). A cancel
/// stays a cancel, and any other end of the read means the peer is no owner
/// to talk to.
fn readReply(io: std.Io, stream: std.Io.net.Stream, buffer: []u8, deadline: i64) (Error || std.Io.Cancelable)!void {
    var read: usize = 0;
    while (read < buffer.len) {
        try waitReadable(io, stream, deadline);
        var data = [_][]u8{buffer[read..]};
        const result = stream.readWithControl(io, &data, &.{}) catch |err| return if (err == error.Canceled) error.Canceled else error.SharingUnavailable;
        if (result.data_len == 0) return error.SharingUnavailable;
        read += result.data_len;
    }
}

/// Waits until `stream` has bytes to read or `deadline` passes, the one wait
/// for an owner's reply. It polls in slices of `cancel_check_ms` and looks
/// for a cancel before each, so a cancel of the connect task ends it within
/// one slice, and a signal that cuts a slice short never stretches the wait
/// past its deadline. With no task to cancel, as in `peek`, only the
/// deadline ends it.
fn waitReadable(io: std.Io, stream: std.Io.net.Stream, deadline: i64) (Error || std.Io.Cancelable)!void {
    if (comptime builtin.os.tag == .windows) return error.SharingUnavailable;
    while (true) {
        try io.checkCancel();
        const left = deadline - nowMs(io);
        if (left <= 0) return error.SharingUnavailable;
        var fds = [_]std.posix.pollfd{.{ .fd = stream.socket.handle, .events = std.posix.POLL.IN, .revents = 0 }};
        const outcome = poll_once.pollOnce(&fds, @min(left, cancel_check_ms)) catch return error.SharingUnavailable;
        if (outcome == .ready) return;
    }
}

/// The awake clock in milliseconds, which a test may set
/// (`owner_test_controls.now_ms_hook`).
fn nowMs(io: std.Io) i64 {
    if (comptime builtin.is_test) {
        if (owner_test_controls.now_ms_hook) |hook| return hook();
    }
    return std.Io.Clock.awake.now(io).toMilliseconds();
}

fn readExact(io: std.Io, stream: std.Io.net.Stream, buffer: []u8) !void {
    var read: usize = 0;
    while (read < buffer.len) {
        var data = [_][]u8{buffer[read..]};
        const result = try stream.readWithControl(io, &data, &.{});
        if (result.data_len == 0) return error.Closed;
        read += result.data_len;
    }
}

const testing = std.testing;

/// The most a session queues from the owner: two frames of the largest size
/// the owner can send, as the owner's own per-connection queue holds. Past it
/// the session stops sharing and runs every server itself, so one that stops
/// taking frames (in a permission question, say) is not grown without end.
const max_queue_bytes = 2 * wire.max_frame_bytes;

/// Removes a test's folder. Cleanup only: a folder that won't go leaves
/// nothing the test asserts on, and the system clears /tmp.
fn removeTestDir(path: []const u8) void {
    std.Io.Dir.cwd().deleteTree(testing.io, path) catch {}; // Cleanup only: nothing the test asserts on depends on the folder.
}

/// A short vouy home under `/tmp`: a Unix socket path stops at 103 bytes and a
/// test's tmpDir real path is longer than that.
fn shortHome(alloc: Allocator, tag: []const u8) ![]u8 {
    const path = try alloc.print("/tmp/vouy-owner-{s}-{d}", .{ tag, std.c.getpid() });
    removeTestDir(path);
    try std.Io.Dir.cwd().createDir(testing.io, path, .fromMode(0o700));
    return path;
}

fn serveOnThread(io: std.Io, gpa: Allocator, home: []const u8, stop: *std.atomic.Value(bool)) void {
    // An owner that ends with an error is what a test's stop asks for; the
    // test fails on the state it checks, not on this thread.
    owner.serve(io, gpa, home, stop, owner.test_client_version) catch {};
}

fn waitForSocket(path: []const u8) !void {
    const deadline = std.Io.Clock.awake.now(testing.io).toMilliseconds() + 5_000;
    while (std.Io.Clock.awake.now(testing.io).toMilliseconds() < deadline) {
        const address = std.Io.net.UnixAddress.init(path) catch return error.NameTooLong;
        if (address.connect(testing.io)) |stream| {
            stream.close(testing.io);
            return;
        } else |_| {
            // Polls for the socket the test's owner thread is opening.
            testing.io.sleep(.fromMilliseconds(20), .awake) catch {};
        }
    }
    return error.SocketNeverAppeared;
}

fn writeRaw(io: std.Io, fd: std.posix.socket_t, bytes: []const u8) void {
    _ = io;
    var written: usize = 0;
    while (written < bytes.len) {
        const rc = std.c.write(fd, bytes[written..].ptr, bytes.len - written);
        if (rc < 0) return;
        if (rc == 0) return;
        written += @intCast(rc);
    }
}

/// Welcomes the client, then sends two frames of `size` bytes each.
fn floodFrames(io: std.Io, path: []const u8, size: usize) void {
    const address = std.Io.net.UnixAddress.init(path) catch return;
    var server = address.listen(io, .{}) catch return;
    defer server.deinit(io);
    const probe = server.accept(io) catch return;
    probe.close(io);
    const stream = server.accept(io) catch return;
    defer stream.close(io);
    const welcome = "{\"t\":\"welcome\",\"v\":2,\"owner\":1}";
    var buf: [4 + 32]u8 = undefined;
    std.mem.writeInt(u32, buf[0..4], @intCast(welcome.len), .big);
    @memcpy(buf[4 .. 4 + welcome.len], welcome);
    writeRaw(io, stream.socket.handle, buf[0 .. 4 + welcome.len]);
    var header: [4]u8 = undefined;
    std.mem.writeInt(u32, &header, @intCast(size), .big);
    writeRaw(io, stream.socket.handle, &header);
    // A reader takes the bytes and queues them: it reads no JSON.
    var chunk: [4096]u8 = @splat(0);
    var left = size;
    while (left > 0) {
        const n = @min(left, chunk.len);
        writeRaw(io, stream.socket.handle, chunk[0..n]);
        left -= n;
    }
    std.mem.writeInt(u32, &header, @intCast(size), .big);
    writeRaw(io, stream.socket.handle, &header);
    left = size;
    while (left > 0) {
        const n = @min(left, chunk.len);
        writeRaw(io, stream.socket.handle, chunk[0..n]);
        left -= n;
    }
}

/// Answers one connection with a welcome from another wire version.
fn staleWelcome(io: std.Io, path: []const u8) void {
    const address = std.Io.net.UnixAddress.init(path) catch return;
    var server = address.listen(io, .{}) catch return;
    defer server.deinit(io);
    // The first connection is `waitForSocket`'s probe for the socket: it sends
    // nothing and is closed here, so the next one is the client's.
    const probe = server.accept(io) catch return;
    probe.close(io);
    const stream = server.accept(io) catch return;
    defer stream.close(io);
    // Version 1 is another wire version, so a client of this build refuses the
    // owner that answers it.
    const json = "{\"t\":\"welcome\",\"v\":1,\"owner\":1}";
    var framed: [4 + 32]u8 = undefined;
    std.mem.writeInt(u32, framed[0..4], @intCast(json.len), .big);
    @memcpy(framed[4 .. 4 + json.len], json);
    writeRaw(io, stream.socket.handle, framed[0 .. 4 + json.len]);
    // Keeps this connection open while the client reads the welcome; closing
    // under it would make the read a close instead of a version answer.
    io.sleep(.fromMilliseconds(500), .awake) catch {};
}

/// A peer that accepts a client and never writes the welcome it waits for.
/// Holds the connection open past the client's deadline, then goes.
fn silentPeer(io: std.Io, path: []const u8) void {
    const address = std.Io.net.UnixAddress.init(path) catch return;
    var server = address.listen(io, .{}) catch return;
    defer server.deinit(io);
    // The first connection is `waitForSocket`'s probe for the socket: it sends
    // nothing and is closed here, so the next one is the client's.
    const probe = server.accept(io) catch return;
    probe.close(io);
    const stream = server.accept(io) catch return;
    defer stream.close(io);
    io.sleep(.fromMilliseconds(2_000), .awake) catch {};
}

fn wakeNothing(_: *anyopaque) void {}

fn countWake(context: *anyopaque) void {
    const woken: *std.atomic.Value(u32) = @ptrCast(@alignCast(context));
    _ = woken.fetchAdd(1, .acq_rel);
}

/// A peer that takes the client's hello and then says nothing, so the client
/// waits for a welcome that never comes. It sets `listening` once its socket
/// is open and `heard` once the hello came, and holds the connection until
/// the client closes its end. `hello` says the hello really came: on a
/// failure the events are set too, so the test never hangs on them.
const MutePeer = struct {
    listening: std.Io.Event = .unset,
    heard: std.Io.Event = .unset,
    hello: std.atomic.Value(bool) = .init(false),

    fn run(p: *MutePeer, io: std.Io, path: []const u8) void {
        defer {
            p.listening.set(io);
            p.heard.set(io);
        }
        const address = std.Io.net.UnixAddress.init(path) catch return;
        var server = address.listen(io, .{}) catch return;
        defer server.deinit(io);
        p.listening.set(io);
        const stream = server.accept(io) catch return;
        defer stream.close(io);
        var header: [wire.header_bytes]u8 = undefined;
        readExact(io, stream, &header) catch return;
        p.hello.store(true, .release);
        p.heard.set(io);
        var rest: [256]u8 = undefined;
        while (true) {
            var data = [_][]u8{&rest};
            const result = stream.readWithControl(io, &data, &.{}) catch return;
            if (result.data_len == 0) return;
        }
    }
};

/// The longest a close may take while its connect task waits on a peer. The
/// wait looks for a cancel every `cancel_check_ms`, so a close takes about one
/// slice; the bound leaves room for a loaded runner and stays far below the
/// startup deadline that a wait with no cancel check would hold the close for.
const close_budget_ms = 1_000;

/// How long a stalling peer holds its connection: far past each deadline
/// below, so a read that waits for the peer, not its deadline, shows as one
/// of seconds and still ends.
const stall_hold_ms = 5_000;

/// How far past its deadline a read may end on a loaded runner.
const past_deadline_ms = 1_000;

/// A peer that takes the client's hello, sends the first part of a welcome
/// frame and stalls: one byte of its header, or the header and half its
/// payload. It sets `listening` once its socket is open and `stalled` once it
/// sent its part (or failed, with `sent` false), then holds the connection
/// until the client closes it or `stall_hold_ms` pass.
const StallingPeer = struct {
    part: Part,
    listening: std.Io.Event = .unset,
    stalled: std.Io.Event = .unset,
    sent: std.atomic.Value(bool) = .init(false),

    const Part = enum { header_byte, half_payload };

    fn run(p: *StallingPeer, io: std.Io, path: []const u8) void {
        defer {
            p.listening.set(io);
            p.stalled.set(io);
        }
        const address = std.Io.net.UnixAddress.init(path) catch return;
        var server = address.listen(io, .{}) catch return;
        defer server.deinit(io);
        p.listening.set(io);
        const stream = server.accept(io) catch return;
        defer stream.close(io);
        // The client's hello first: from then on the client reads, so a
        // stall below is one in its read of the welcome.
        var hello: [wire.header_bytes]u8 = undefined;
        readExact(io, stream, &hello) catch return;
        var storage: [256]u8 = undefined;
        var fixed: std.heap.FixedBufferAllocator = .init(&storage);
        const frame = wire.encode(fixed.allocator(), @as(wire.OwnerMessage, .{ .welcome = .{ .owner = 1 } })) catch return;
        const bytes = switch (p.part) {
            .header_byte => 1,
            .half_payload => wire.header_bytes + (frame.len - wire.header_bytes) / 2,
        };
        writeRaw(io, stream.socket.handle, frame[0..bytes]);
        p.sent.store(true, .release);
        p.stalled.set(io);
        // Holds the connection until the client closes it, taking in what
        // the client sends meanwhile, such as its hello.
        const until_ms = io_mod.milliTimestamp() + stall_hold_ms;
        var sink: [256]u8 = undefined;
        while (true) {
            const left_ms = until_ms - io_mod.milliTimestamp();
            if (left_ms <= 0) return;
            var fds = [_]std.posix.pollfd{.{ .fd = stream.socket.handle, .events = std.posix.POLL.IN, .revents = 0 }};
            const outcome = poll_once.pollOnce(&fds, left_ms) catch return;
            if (outcome != .ready) continue;
            if (std.c.read(stream.socket.handle, &sink, sink.len) <= 0) return;
        }
    }
};

/// A short vouy home with its run folder, for a peer at the owner's socket.
fn homeWithRunDir(alloc: Allocator, tag: []const u8) ![]u8 {
    const home = try shortHome(alloc, tag);
    errdefer {
        removeTestDir(home);
        alloc.free(home);
    }
    const run = try std.Io.Dir.path.join(alloc, &.{ home, owner.run_dir_name });
    defer alloc.free(run);
    try std.Io.Dir.cwd().createDir(testing.io, run, .fromMode(0o700));
    return home;
}

fn expectEndedBy(started_ms: i64, deadline_ms: i64, what: []const u8) !void {
    const elapsed_ms = io_mod.milliTimestamp() - started_ms;
    testing.expect(elapsed_ms < deadline_ms + past_deadline_ms) catch |err| {
        std.debug.print("the {s} read took {d} ms against its {d} ms deadline\n", .{ what, elapsed_ms, deadline_ms });
        return err;
    };
}

/// A peer that accepts one connection and never reads it, so a large write
/// to it blocks once the socket's buffers are full. It sets `listening` once
/// its socket is open and holds the connection until the client closes it or
/// `stall_hold_ms` pass.
fn deafPeer(io: std.Io, path: []const u8, listening: *std.Io.Event) void {
    defer listening.set(io);
    const address = std.Io.net.UnixAddress.init(path) catch return;
    var server = address.listen(io, .{}) catch return;
    defer server.deinit(io);
    listening.set(io);
    const stream = server.accept(io) catch return;
    defer stream.close(io);
    // No events asked: poll wakes only when the client hangs up.
    const until_ms = io_mod.milliTimestamp() + stall_hold_ms;
    while (true) {
        const left_ms = until_ms - io_mod.milliTimestamp();
        if (left_ms <= 0) return;
        var fds = [_]std.posix.pollfd{.{ .fd = stream.socket.handle, .events = 0, .revents = 0 }};
        const outcome = poll_once.pollOnce(&fds, left_ms) catch return;
        if (outcome == .ready) return;
    }
}

/// Welcomes the first client and holds its connection until the client
/// closes it; sets `listening` once its socket is open.
fn welcomeOnce(io: std.Io, path: []const u8, listening: *std.Io.Event) void {
    defer listening.set(io);
    const address = std.Io.net.UnixAddress.init(path) catch return;
    var server = address.listen(io, .{}) catch return;
    defer server.deinit(io);
    listening.set(io);
    const stream = server.accept(io) catch return;
    defer stream.close(io);
    var storage: [256]u8 = undefined;
    var fixed: std.heap.FixedBufferAllocator = .init(&storage);
    const frame = wire.encode(fixed.allocator(), @as(wire.OwnerMessage, .{ .welcome = .{ .owner = 1 } })) catch return;
    writeRaw(io, stream.socket.handle, frame);
    var rest: [256]u8 = undefined;
    while (true) {
        var data = [_][]u8{&rest};
        const result = stream.readWithControl(io, &data, &.{}) catch return;
        if (result.data_len == 0) return;
    }
}

/// Fails with the time it took when a wait with a 300 ms deadline, under a
/// signal storm, ran for 1 s or more.
fn expectStormWaitEnded(started_ms: i64, what: []const u8) !void {
    const elapsed_ms = io_mod.milliTimestamp() - started_ms;
    testing.expect(elapsed_ms < 1_000) catch |err| {
        std.debug.print("the {s} took {d} ms against its 300 ms deadline\n", .{ what, elapsed_ms });
        return err;
    };
}

