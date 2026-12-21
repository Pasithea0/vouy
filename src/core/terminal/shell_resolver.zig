const std = @import("std");
const cold_blob = @import("../shared/cold_blob.zig");
const testing_allocator = @import("../shared/testing_allocator.zig");
const builtin = @import("builtin");
const contracts = @import("contracts.zig");
const command_environment = @import("../execution/command_environment.zig");
const io_mod = @import("../shared/io.zig");
const child_env = @import("../child_env/child_env.zig");

const Allocator = std.mem.Allocator;

pub const ResolveError = error{
    MissingLoginShell,
    RelativeShellPath,
    UnsupportedShell,
};

pub const Profile = command_environment.Profile;
pub const Environment = command_environment.Environment;

pub const ShellKind = enum { bash, zsh, powershell };

pub fn shellKind(path: []const u8) ?ShellKind {
    const trimmed = std.mem.trimEnd(u8, path, "/\\");
    const sep = std.mem.lastIndexOfAny(u8, trimmed, "/\\");
    const basename = if (sep) |idx| trimmed[idx + 1 ..] else trimmed;
    if (std.mem.eql(u8, basename, "bash")) return .bash;
    if (std.mem.eql(u8, basename, "zsh")) return .zsh;
    // Git for Windows and MSYS2 install bash.exe and zsh.exe.
    if (std.ascii.eqlIgnoreCase(basename, "bash.exe")) return .bash;
    if (std.ascii.eqlIgnoreCase(basename, "zsh.exe")) return .zsh;
    if (std.ascii.eqlIgnoreCase(basename, "powershell.exe") or
        std.ascii.eqlIgnoreCase(basename, "pwsh.exe") or
        std.ascii.eqlIgnoreCase(basename, "powershell") or
        std.ascii.eqlIgnoreCase(basename, "pwsh"))
    {
        return .powershell;
    }
    return null;
}

/// Candidates for the shell that runs when the login shell is neither Bash nor
/// Zsh, in the order vouy tries them. Only fixed system paths belong here: the
/// login shell's directory and `PATH` are never searched (`RULES.md` R4.4).
/// The last entry covers NixOS hosts without `/bin/bash`.
const bash_fallbacks = [_][]const u8{
    "/bin/bash",
    "/usr/bin/bash",
    "/run/current-system/sw/bin/bash",
};
const zsh_fallbacks = [_][]const u8{
    "/bin/zsh",
    "/usr/bin/zsh",
    "/run/current-system/sw/bin/zsh",
};

fn fallbackCandidates() []const []const u8 {
    return if (builtin.target.os.tag == .macos) &zsh_fallbacks else &bash_fallbacks;
}

/// Reports whether `path` names a file that vouy can run as a shell.
const FallbackProbe = *const fn (path: []const u8) bool;

/// Returns the first candidate that `is_executable` accepts. When none does,
/// returns the first candidate, so the failure is the same as before. Windows
/// and WASI never probe the filesystem.
fn fallbackLoginShellFrom(candidates: []const []const u8, is_executable: FallbackProbe) []const u8 {
    if (comptime builtin.target.os.tag == .windows or builtin.target.os.tag == .wasi) return candidates[0];
    for (candidates) |candidate| {
        if (is_executable(candidate)) return candidate;
    }
    return candidates[0];
}

/// A usable candidate is a regular file, following symlinks, that the current
/// user may execute. Any stat or access error means it is not usable.
fn isExecutableRegularFile(path: []const u8) bool {
    if (comptime builtin.target.os.tag == .windows or builtin.target.os.tag == .wasi) return false;
    const io = io_mod.getIo();
    const stat = std.Io.Dir.cwd().statFile(io, path, .{}) catch return false;
    if (stat.kind != .file) return false;
    std.Io.Dir.accessAbsolute(io, path, .{ .execute = true }) catch return false;
    return true;
}

/// The fallback shell on this host.
fn fallbackLoginShell() []const u8 {
    return fallbackLoginShellFrom(fallbackCandidates(), isExecutableRegularFile);
}

fn supportedLoginShell(configured_login_shell: ?[]const u8) ResolveError![]const u8 {
    return supportedLoginShellWithProbe(configured_login_shell, fallbackCandidates(), isExecutableRegularFile);
}

fn supportedLoginShellWithProbe(
    configured_login_shell: ?[]const u8,
    candidates: []const []const u8,
    is_executable: FallbackProbe,
) ResolveError![]const u8 {
    const path = configured_login_shell orelse return error.MissingLoginShell;
    if (!std.Io.Dir.path.isAbsolute(path)) return error.RelativeShellPath;
    if (shellKind(path) != null) return path;
    return fallbackLoginShellFrom(candidates, is_executable);
}

pub const Invocation = struct {
    path: []const u8,
    kind: ShellKind = .bash,
    values: [8][]const u8 = @splat(""),
    len: usize = 0,

    pub fn argv(self: *const Invocation) []const []const u8 {
        return self.values[0..self.len];
    }

    fn append(self: *Invocation, value: []const u8) void {
        self.values[self.len] = value;
        self.len += 1;
    }

    pub fn setCommand(self: *Invocation, command: []const u8) void {
        if (self.kind == .powershell) {
            self.append("-Command");
            self.append(command);
        } else {
            self.append("-c");
            self.append(command);
        }
    }
};

pub fn resolve(
    configured_login_shell: ?[]const u8,
    shell: contracts.ShellSpec,
) ResolveError!Invocation {
    const Selection = struct {
        path: []const u8,
        clean_start: bool,
    };
    const selection: Selection = switch (shell) {
        .user_login => .{
            .path = try supportedLoginShell(configured_login_shell),
            .clean_start = false,
        },
        .executable => |value| .{
            .path = value.path,
            .clean_start = value.clean_start,
        },
    };
    if (!std.Io.Dir.path.isAbsolute(selection.path)) {
        return error.RelativeShellPath;
    }

    const kind = shellKind(selection.path) orelse return error.UnsupportedShell;

    var result = Invocation{ .path = selection.path, .kind = kind };
    result.append(selection.path);
    switch (kind) {
        .bash => {
            if (selection.clean_start) {
                result.append("--noprofile");
                result.append("--norc");
            } else {
                result.append("--login");
            }
            result.append("-i");
        },
        .zsh => {
            if (selection.clean_start) {
                result.append("-f");
            } else {
                result.append("-l");
            }
            result.append("-i");
        },
        .powershell => {
            result.append("-NoLogo");
            result.append("-NoProfile");
            result.append("-NonInteractive");
        },
    }
    return result;
}

/// The Windows shell: PowerShell 7 when it is installed, since it runs the
/// `a && b` and `a || b` lines models write, which Windows PowerShell 5.1
/// refuses as a parse error; else the Windows PowerShell every Windows ships,
/// under the system root rather than a fixed `C:` drive.
fn windowsShellInto(
    buffer: []u8,
    program_files: ?[]const u8,
    system_root: ?[]const u8,
    exists: FallbackProbe,
) ?[]const u8 {
    if (windowsAbsoluteDir(program_files)) |dir| {
        if (std.fmt.bufPrint(buffer, "{s}\\PowerShell\\7\\pwsh.exe", .{dir})) |pwsh| {
            if (exists(pwsh)) return pwsh;
        } else |_| {}
    }
    const root = windowsAbsoluteDir(system_root) orelse "C:\\Windows";
    return std.fmt.bufPrint(buffer, "{s}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", .{root}) catch null;
}

/// `value` without trailing separators when it is a drive-rooted path.
fn windowsAbsoluteDir(value: ?[]const u8) ?[]const u8 {
    const raw = value orelse return null;
    const dir = std.mem.trimEnd(u8, std.mem.trim(u8, raw, " \t"), "\\/");
    if (dir.len < 2 or !std.ascii.isAlphabetic(dir[0]) or dir[1] != ':') return null;
    return dir;
}

fn windowsFileExists(path: []const u8) bool {
    std.Io.Dir.accessAbsolute(io_mod.getIo(), path, .{}) catch return false;
    return true;
}

fn alwaysExists(_: []const u8) bool {
    return true;
}

fn neverExists(_: []const u8) bool {
    return false;
}

test "the Windows shell is PowerShell 7 when installed, else Windows PowerShell under the system root" {
    var buffer: [512]u8 = undefined;
    try std.testing.expectEqualStrings(
        "C:\\Program Files\\PowerShell\\7\\pwsh.exe",
        windowsShellInto(&buffer, "C:\\Program Files\\", "D:\\Windows", alwaysExists).?,
    );
    try std.testing.expectEqualStrings(
        "D:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
        windowsShellInto(&buffer, "C:\\Program Files", "D:\\Windows", neverExists).?,
    );
    try std.testing.expectEqualStrings(
        "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
        windowsShellInto(&buffer, null, "relative", neverExists).?,
    );
}

pub fn configuredLoginShellInto(buffer: []u8) ?[]const u8 {
    if (comptime builtin.target.os.tag == .windows) {
        return windowsShellInto(buffer, io_mod.getenv("ProgramFiles"), io_mod.getenv("SystemRoot"), windowsFileExists);
    }
    if (comptime !builtin.link_libc or builtin.target.os.tag == .wasi) {
        return null;
    }
    var entry: std.c.passwd = undefined;
    var scratch: [4096]u8 = undefined;
    var found: ?*std.c.passwd = null;
    if (std.c.getpwuid_r(
        std.c.getuid(),
        &entry,
        &scratch,
        scratch.len,
        &found,
    ) != 0) return null;
    const record = found orelse return null;
    const shell_ptr = record.shell orelse return null;
    const shell = std.mem.span(shell_ptr);
    if (shell.len == 0 or shell.len > buffer.len) return null;
    @memcpy(buffer[0..shell.len], shell);
    return buffer[0..shell.len];
}

pub fn environment(
    alloc: Allocator,
    configured_login_shell: ?[]const u8,
    profile: ?Profile,
) (ResolveError || Allocator.Error)!Environment {
    const selected = profile orelse .user;
    const path = try supportedLoginShell(configured_login_shell);
    _ = try resolve(null, switch (selected) {
        .clean => .{ .executable = .{ .path = path, .clean_start = true } },
        .user => .{ .executable = .{ .path = path } },
    });
    return switch (selected) {
        .clean => .{ .clean = try alloc.dupe(u8, path) },
        .user => .{ .user = try alloc.dupe(u8, path) },
    };
}

pub fn environmentForShellSpec(
    alloc: Allocator,
    configured_login_shell: ?[]const u8,
    shell: contracts.ShellSpec,
) (ResolveError || Allocator.Error)!Environment {
    const invocation = try resolve(configured_login_shell, shell);
    return switch (shell) {
        .user_login => .{ .user = try alloc.dupe(u8, invocation.path) },
        .executable => |value| if (value.clean_start)
            .{ .clean = try alloc.dupe(u8, invocation.path) }
        else
            .{ .user = try alloc.dupe(u8, invocation.path) },
    };
}

pub fn profileShell(
    alloc: Allocator,
    configured_login_shell: ?[]const u8,
    profile: Profile,
) (ResolveError || Allocator.Error)!contracts.ShellSpec {
    return switch (profile) {
        .clean => blk: {
            const path = try supportedLoginShell(configured_login_shell);
            _ = try resolve(null, .{ .executable = .{ .path = path, .clean_start = true } });
            break :blk .{ .executable = .{
                .path = try alloc.dupe(u8, path),
                .clean_start = true,
            } };
        },
        .user => blk: {
            const configured = configured_login_shell orelse
                break :blk .user_login;
            const path = try supportedLoginShell(configured);
            if (std.mem.eql(u8, path, configured)) break :blk .user_login;
            break :blk .{ .executable = .{
                .path = try alloc.dupe(u8, path),
            } };
        },
    };
}

const captured_zsh_user_prelude = "\\builtin trap - TERM; ";

/// A startup file can define a function named `builtin`, and zsh and bash run
/// a function before a builtin of the same name, so every `\builtin` line vouy
/// adds would run the user's function instead. vouy removes such a function
/// before its own lines. The zsh test runs no command when there is no such
/// function, so it can't fail under `errexit`; bash's `unset -f` succeeds
/// either way.
const zsh_unshadow_builtin = "(( ${+functions[builtin]} )) && \\unfunction builtin; ";
const bash_unshadow_builtin = "\\unset -f builtin; ";

/// zsh's `equals` option expands an unquoted word that starts with `=`, such
/// as a `======` separator or the `==` in `[ a == b ]`, to the path of the
/// command it names, and a word that names no command aborts the rest of the
/// command line. Commands are written for POSIX shells, so every zsh launch
/// turns the option off right before the command, after startup files or a
/// snapshot replay have run.
const zsh_command_prelude = zsh_unshadow_builtin ++ "\\builtin unsetopt equals; ";

/// Windows PowerShell writes a pipe in the console's legacy code page, so
/// any non-ASCII output (file names, compiler messages) reached vouy as
/// mojibake. UTF-8 output, in a `try` since a process without a console can
/// refuse the change.
const powershell_command_prelude = "try { [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); $OutputEncoding = [Console]::OutputEncoding } catch {}; ";

/// `-Command` alone turns every failed program's exit code into 1. This ends
/// the shell with the program's own code when the last command failed. It
/// starts after an empty line, so a trailing comment, here-string or backtick
/// of the command cannot take it in, and the command's text is unchanged.
const powershell_command_suffix = "\n\nif (-not $?) { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }";

fn powershellCommand(alloc: Allocator, command: []const u8) Allocator.Error![]u8 {
    return std.mem.concat(alloc, u8, &.{ powershell_command_prelude, command, powershell_command_suffix });
}

/// Whether `path` is Windows PowerShell 5.1, which rejects `&&` and `||`, and
/// not PowerShell 7 (pwsh.exe).
pub fn isWindowsPowerShell(path: []const u8) bool {
    const start = if (std.mem.lastIndexOfAny(u8, path, "/\\")) |index| index + 1 else 0;
    return std.ascii.eqlIgnoreCase(path[start..], "powershell.exe");
}

/// What the model must know to write a command for the shell at `path`, or
/// null for a shell that takes the usual POSIX syntax.
pub fn syntaxAdvice(path: []const u8) ?[]const u8 {
    if (shellKind(path) != .powershell) return null;
    return if (isWindowsPowerShell(path))
        "Windows PowerShell 5.1, not bash. && and || are errors: use `a; if ($?) { b }`. Use $env:NAME, $null, and single quotes for literal text. " ++
            "stderr is captured already, so do not add 2>&1 to a program. If a .ps1 shim is blocked, call the .cmd (npm.cmd)."
    else
        "PowerShell 7, not bash. && and || work. Use $env:NAME, $null, and single quotes for literal text.";
}

const runner_launch_shell = "/bin/sh";

/// The runner launch kind (spec L3): `/bin/sh -c` without `-l`. A non-interactive
/// POSIX shell reads no startup file, and the runner keeps vouy's own environment, so
/// there is no clean start, no zsh prelude and no snapshot replay.
pub fn runnerLaunch(command: []const u8) Invocation {
    var invocation = Invocation{ .path = runner_launch_shell };
    invocation.append(runner_launch_shell);
    invocation.setCommand(command);
    return invocation;
}

pub fn capturedInvocation(
    alloc: Allocator,
    environment_value: Environment,
    command: []const u8,
) (ResolveError || Allocator.Error)!Invocation {
    switch (environment_value) {
        .legacy, .workspace_clean => return error.UnsupportedShell,
        .clean => |path| {
            var invocation = try resolve(null, .{ .executable = .{
                .path = path,
                .clean_start = true,
            } });
            if (invocation.kind != .powershell) {
                removeInteractiveFlag(&invocation);
            }
            invocation.setCommand(if (shellKind(path) == .zsh)
                try std.mem.concat(alloc, u8, &.{ zsh_command_prelude, command })
            else if (invocation.kind == .powershell)
                try powershellCommand(alloc, command)
            else
                command);
            return invocation;
        },
        .user => |path| {
            var invocation = try resolve(path, .user_login);
            if (std.mem.eql(u8, std.Io.Dir.path.basename(path), "bash")) {
                if (invocation.kind != .powershell) {
                    removeInteractiveFlag(&invocation);
                }
                invocation.append("-O");
                invocation.append("expand_aliases");
            }
            const effective_command = if (shellKind(path) == .zsh)
                try std.mem.concat(alloc, u8, &.{ zsh_command_prelude, captured_zsh_user_prelude, command })
            else if (invocation.kind == .powershell)
                try powershellCommand(alloc, command)
            else
                command;
            invocation.setCommand(effective_command);
            return invocation;
        },
    }
}

/// Stderr marker, followed by a nonce, that a snapshot bootstrap writes with
/// exit status 125 when the replay stopped before the command could start.
pub const snapshot_replay_failure_prefix = "vouy-shell-snapshot-replay-failed:";

/// Builds the clean-shell argv for a snapshot run. The shell sources the
/// replay and the command from stdin, so no snapshot text or command appears
/// in argv. `failure_marker` reaches stderr, with exit status 125, only when
/// the replay stopped before the command started.
///
/// The replay runs with stderr saved on fd 9 and pointed at /dev/null, so
/// its errors never reach the command's output. The command gets stderr back
/// through its own redirection (`snapshotScript`), and the bootstrap restores
/// it once the replay returns, for exit traps and the failure marker.
pub fn snapshotInvocation(
    alloc: Allocator,
    shell_path: []const u8,
    failure_marker: []const u8,
) (ResolveError || Allocator.Error)!Invocation {
    const kind = shellKind(shell_path) orelse return error.UnsupportedShell;
    if (kind == .powershell) return error.UnsupportedShell;
    var invocation = Invocation{ .path = shell_path, .kind = kind };
    invocation.append(shell_path);
    switch (kind) {
        .zsh => invocation.append("-f"),
        .bash => {
            invocation.append("--noprofile");
            invocation.append("--norc");
            invocation.append("-O");
            invocation.append("expand_aliases");
        },
        .powershell => unreachable,
    }
    // bash's `builtin exec` drops its redirections when it returns, and bash
    // 3.2 hangs on a `command exec`, so bash uses plain `exec`. Nothing is
    // replayed before the first one, and the second runs after the command, so
    // removing a replayed function named `exec` there changes nothing it uses.
    const park_stderr: []const u8, const restore_stderr: []const u8 = switch (kind) {
        .zsh => .{ "\\builtin exec 9>&2 2>/dev/null; ", "\\builtin exec 2>&9 9>&-; " },
        .bash => .{ "exec 9>&2 2>/dev/null; ", "\\builtin unset -f exec; exec 2>&9 9>&-; " },
        .powershell => unreachable,
    };
    // bash 3.2, macOS's /bin/bash, sources a pipe only as far as the bytes it
    // holds at that moment, about 64 KB, so a larger replay would lose its
    // end. That bash reads the whole script with a command substitution and
    // evaluates it. bash 4 and later read a pipe to its end.
    const load_replay: []const u8 = switch (kind) {
        .zsh => "\\builtin source /dev/fd/0; ",
        .bash => "if (( BASH_VERSINFO[0] < 4 )); then \\builtin eval -- \"$(< /dev/fd/0)\"; " ++
            "else \\builtin source /dev/fd/0; fi; ",
        .powershell => unreachable,
    };
    var bootstrap: std.ArrayList(u8) = .empty;
    errdefer bootstrap.deinit(alloc);
    try bootstrap.appendSlice(alloc, park_stderr);
    try bootstrap.appendSlice(alloc, load_replay);
    try bootstrap.appendSlice(alloc, "__vouy_snapshot_status=$?; ");
    try bootstrap.appendSlice(alloc, restore_stderr);
    try bootstrap.appendSlice(
        alloc,
        "if [[ -z ${__vouy_snapshot_restored-} ]]; then \\builtin printf '%s' ",
    );
    try appendShellWord(&bootstrap, alloc, failure_marker);
    // Re-raise the common termination signals so the supervisor reports a
    // signal, as it does when the shell runs the command directly.
    try bootstrap.appendSlice(
        alloc,
        " >&2; \\builtin exit 125; fi; " ++
            "case $__vouy_snapshot_status in 129|130|137|143) " ++
            "\\builtin kill -$((__vouy_snapshot_status - 128)) $$;; esac; " ++
            "\\builtin exit $__vouy_snapshot_status",
    );
    invocation.setCommand(try bootstrap.toOwnedSlice(alloc));
    return invocation;
}

/// Builds the stdin script for a snapshot run: the replay, the restored flag
/// the bootstrap checks, and the command. The command is single-quoted so it
/// is parsed only when `eval` runs, after the replayed aliases exist, and it
/// runs with stdin from /dev/null so it cannot read the rest of the script.
/// Its stderr is the one `snapshotInvocation` saved on fd 9, which it does
/// not inherit. A redirection, unlike an `exec`, cannot be replaced by a
/// replayed function or alias.
pub fn snapshotScript(
    alloc: Allocator,
    kind: ShellKind,
    replay: []const u8,
    command: []const u8,
) Allocator.Error![]u8 {
    var output: std.ArrayList(u8) = .empty;
    errdefer output.deinit(alloc);
    try output.appendSlice(alloc, replay);
    if (replay.len != 0 and replay[replay.len - 1] != '\n') try output.append(alloc, '\n');
    try output.appendSlice(alloc, "__vouy_snapshot_restored=1\n");
    if (kind == .zsh) try output.appendSlice(alloc, zsh_command_prelude);
    try output.appendSlice(alloc, "\\builtin eval -- ");
    try appendShellWord(&output, alloc, command);
    try output.appendSlice(alloc, " </dev/null 2>&9 9>&-\n");
    return output.toOwnedSlice(alloc);
}

/// Payload section markers written by `snapshotCaptureScript`. Each marker is
/// followed by `:` and the capture nonce.
pub const snapshot_marker_prefix = "FXSNAP:";

// The replay starts by removing every alias. zsh starts with default aliases
// such as `run-help`, and a startup file that replaces one with a function,
// as Debian's and Ubuntu's global zshrc does, would otherwise make the
// replayed `run-help () {` a parse error that stops the whole replay. The
// captured `alias -L` lines then restore exactly the user's aliases.
//
// Completion functions start with `_`, a setup often has a thousand of them,
// and a command never uses them, so the replay leaves them out. zsh autoloads
// each one from a file of the same name, as compinit does for every
// `#compdef` file, so a `_` function is left out only when
// `functions_source` names no file or a file with the function's name. A `_`
// helper that a startup file defines, such as the one a `pnpm` wrapper
// calls, is replayed. zsh before 5.4 has no `functions_source`, so it leaves
// out every `_` function.
/// Builds the script a login shell runs once to capture its state as a
/// NUL-delimited payload: exported environment, alias and function names, and
/// a replay of functions, aliases, and selected options. Every section marker
/// carries `nonce`, so output printed by the user's startup files cannot be
/// mistaken for the payload. `nonce` must be ASCII hex.
pub fn snapshotCaptureScript(
    alloc: Allocator,
    kind: ShellKind,
    nonce: []const u8,
) Allocator.Error![]u8 {
    for (nonce) |byte| std.debug.assert(std.ascii.isHex(byte));
    const template = cold_blob.shell_capture.slice(switch (kind) {
        .zsh => 0,
        .bash => 1,
        .powershell => return alloc.dupe(u8, ""),
    });
    return std.mem.replaceOwned(u8, alloc, template, "@NONCE@", nonce);
}

pub fn formatInvocationCommand(
    alloc: Allocator,
    invocation: *const Invocation,
) Allocator.Error![]u8 {
    var output: std.ArrayList(u8) = .empty;
    errdefer output.deinit(alloc);
    for (invocation.argv(), 0..) |word, index| {
        if (index != 0) try output.append(alloc, ' ');
        try appendShellWord(&output, alloc, word);
    }
    return output.toOwnedSlice(alloc);
}

fn removeInteractiveFlag(invocation: *Invocation) void {
    std.debug.assert(invocation.len > 0);
    std.debug.assert(std.mem.eql(u8, invocation.values[invocation.len - 1], "-i"));
    invocation.len -= 1;
}

pub fn buildBootstrap(
    alloc: Allocator,
    kind: ShellKind,
    executable: []const u8,
    control_path: []const u8,
    nonce: []const u8,
    command_path: ?[]const u8,
    identity: child_env.Identity,
    variables: []const contracts.EnvironmentVariable,
) Allocator.Error![]u8 {
    var output: std.ArrayList(u8) = .empty;
    errdefer output.deinit(alloc);

    // Its own first line: a shell echoes each line it reads under `set -v`, so
    // the line that holds the values is read only after verbose and xtrace
    // are off, and no value, such as the `vouy mcp call` token, reaches the
    // terminal (`tests/e2e/mcp-stdio.test.ts` "a tty command's vouy mcp call
    // token never shows, even when the shell's startup files set -v").
    try output.appendSlice(alloc, "set +x +v\n");
    // The shell's startup files run before this text, so each value here
    // wins over one they set, and a value vouy has none for is unset.
    for (child_env.variables(identity)) |variable| {
        // vouy has no value of its own, so the shell's own stands.
        if (variable.keep_inherited) continue;
        if (variable.value) |value| {
            try appendExport(&output, alloc, variable.name, value);
        } else {
            try output.appendSlice(alloc, "unset ");
            try output.appendSlice(alloc, variable.name);
            try output.appendSlice(alloc, "; ");
        }
    }
    for (variables) |variable| try appendExport(&output, alloc, variable.name, variable.value);
    if (command_path) |path| {
        try output.appendSlice(alloc, "vouy_terminal_command=$(< ");
        try appendShellWord(&output, alloc, path);
        try output.appendSlice(alloc, ") || exit 125; ");
    }
    try appendMarker(&output, alloc, executable, control_path, nonce, "shell-ready");
    if (command_path) |_| {
        try output.appendSlice(alloc, " || exit 125; ");
        try appendMarker(
            &output,
            alloc,
            executable,
            control_path,
            nonce,
            "command-started",
        );
        try output.appendSlice(alloc, " || exit 125; ");
        try output.appendSlice(alloc, switch (kind) {
            .zsh => zsh_command_prelude,
            .bash => bash_unshadow_builtin,
            .powershell => "",
        });
        try output.appendSlice(
            alloc,
            "builtin eval -- \"$vouy_terminal_command\"; " ++
                "vouy_terminal_status=$?; exit \"$vouy_terminal_status\"\n",
        );
    } else {
        try output.appendSlice(alloc, " || exit 125\n");
    }
    return output.toOwnedSlice(alloc);
}

fn appendExport(
    output: *std.ArrayList(u8),
    alloc: Allocator,
    name: []const u8,
    value: []const u8,
) Allocator.Error!void {
    try output.appendSlice(alloc, "export ");
    try output.appendSlice(alloc, name);
    try output.append(alloc, '=');
    try appendShellWord(output, alloc, value);
    try output.appendSlice(alloc, "; ");
}

pub fn buildSourceCommand(
    alloc: Allocator,
    bootstrap_path: []const u8,
) Allocator.Error![]u8 {
    var output: std.ArrayList(u8) = .empty;
    errdefer output.deinit(alloc);
    try output.appendSlice(alloc, ". ");
    try appendShellWord(&output, alloc, bootstrap_path);
    try output.append(alloc, '\n');
    return output.toOwnedSlice(alloc);
}

fn appendMarker(
    output: *std.ArrayList(u8),
    alloc: Allocator,
    executable: []const u8,
    control_path: []const u8,
    nonce: []const u8,
    event: []const u8,
) Allocator.Error!void {
    try appendShellWord(output, alloc, executable);
    inline for (.{
        "--vouy-internal-terminal-control",
        control_path,
        nonce,
        event,
    }) |word| {
        try output.append(alloc, ' ');
        try appendShellWord(output, alloc, word);
    }
}

fn appendShellWord(
    output: *std.ArrayList(u8),
    alloc: Allocator,
    word: []const u8,
) Allocator.Error!void {
    try output.append(alloc, '\'');
    for (word) |byte| {
        if (byte == '\'') {
            try output.appendSlice(alloc, "'\"'\"'");
        } else {
            try output.append(alloc, byte);
        }
    }
    try output.append(alloc, '\'');
}

fn skipWithoutProbing() !void {
    if (comptime builtin.target.os.tag == .windows or builtin.target.os.tag == .wasi) return error.SkipZigTest;
}

fn isOneOf(path: []const u8, candidates: []const []const u8) bool {
    for (candidates) |candidate| {
        if (std.mem.eql(u8, candidate, path)) return true;
    }
    return false;
}

/// Test double for a `FallbackProbe`: `executable` lists the paths it accepts,
/// and `asked` records each path it was asked about, in order. Tests run one
/// at a time, so the state is reset at the start of each test.
const FakeProbe = struct {
    var executable: []const []const u8 = &.{};
    var asked: [8][]const u8 = undefined;
    var asked_count: usize = 0;

    fn reset(executable_paths: []const []const u8) void {
        executable = executable_paths;
        asked_count = 0;
    }

    fn probe(path: []const u8) bool {
        if (asked_count < asked.len) asked[asked_count] = path;
        asked_count += 1;
        return isOneOf(path, executable);
    }

    fn askedPaths() []const []const u8 {
        return asked[0..@min(asked_count, asked.len)];
    }
};

fn expectOnlyFixedCandidates(candidates: []const []const u8, asked_paths: []const []const u8) !void {
    for (asked_paths) |asked_path| {
        try std.testing.expect(isOneOf(asked_path, candidates));
    }
}

fn writeTestFile(dir: std.Io.Dir, io: std.Io, name: []const u8, mode: std.posix.mode_t) !void {
    const file = try dir.createFile(io, name, .{});
    defer file.close(io);
    try file.setPermissions(io, std.Io.File.Permissions.fromMode(mode));
}

test "shell fallback keeps the platform default when it is executable" {
    try skipWithoutProbing();
    const platform_default = fallbackCandidates()[0];
    const executable = [_][]const u8{platform_default};
    FakeProbe.reset(&executable);
    try std.testing.expectEqualStrings(platform_default, fallbackLoginShellFrom(fallbackCandidates(), FakeProbe.probe));
    try std.testing.expectEqual(@as(usize, 1), FakeProbe.asked_count);
    try std.testing.expectEqualStrings(platform_default, FakeProbe.askedPaths()[0]);
}

test "shell fallback picks the next executable when the default is missing" {
    try skipWithoutProbing();
    const executable = [_][]const u8{"/usr/bin/bash"};
    FakeProbe.reset(&executable);
    try std.testing.expectEqualStrings("/usr/bin/bash", fallbackLoginShellFrom(&bash_fallbacks, FakeProbe.probe));
    try std.testing.expectEqual(@as(usize, 2), FakeProbe.asked_count);
    try std.testing.expectEqualStrings("/bin/bash", FakeProbe.askedPaths()[0]);
}

test "shell fallback finds NixOS system bash for store and profile nushell" {
    try skipWithoutProbing();
    const executable = [_][]const u8{"/run/current-system/sw/bin/bash"};
    const logins = [_][]const u8{
        "/run/current-system/sw/bin/nu",
        "/nix/store/abc123-nushell-0.1/bin/nu",
    };
    for (logins) |login| {
        FakeProbe.reset(&executable);
        const picked = try supportedLoginShellWithProbe(login, &bash_fallbacks, FakeProbe.probe);
        try std.testing.expectEqualStrings("/run/current-system/sw/bin/bash", picked);
        try expectOnlyFixedCandidates(&bash_fallbacks, FakeProbe.askedPaths());
    }
}

test "shell fallback skips candidates that are not executable" {
    try skipWithoutProbing();
    const executable = [_][]const u8{"/run/current-system/sw/bin/bash"};
    FakeProbe.reset(&executable);
    try std.testing.expectEqualStrings(
        "/run/current-system/sw/bin/bash",
        fallbackLoginShellFrom(&bash_fallbacks, FakeProbe.probe),
    );
    try std.testing.expectEqual(@as(usize, 3), FakeProbe.asked_count);
}

test "shell fallback returns the default when no candidate is executable" {
    try skipWithoutProbing();
    FakeProbe.reset(&.{});
    try std.testing.expectEqualStrings("/bin/bash", fallbackLoginShellFrom(&bash_fallbacks, FakeProbe.probe));
    try std.testing.expectEqual(bash_fallbacks.len, FakeProbe.asked_count);
}

test "shell fallback never probes for bash, zsh, or relative login shells" {
    try skipWithoutProbing();
    FakeProbe.reset(&.{});
    try std.testing.expectEqualStrings(
        "/bin/bash",
        try supportedLoginShellWithProbe("/bin/bash", &bash_fallbacks, FakeProbe.probe),
    );
    try std.testing.expectEqualStrings(
        "/run/current-system/sw/bin/bash",
        try supportedLoginShellWithProbe("/run/current-system/sw/bin/bash", &bash_fallbacks, FakeProbe.probe),
    );
    try std.testing.expectEqualStrings(
        "/nix/profile/bin/zsh",
        try supportedLoginShellWithProbe("/nix/profile/bin/zsh", &bash_fallbacks, FakeProbe.probe),
    );
    try std.testing.expectError(
        error.RelativeShellPath,
        supportedLoginShellWithProbe("nu", &bash_fallbacks, FakeProbe.probe),
    );
    try std.testing.expectError(
        error.MissingLoginShell,
        supportedLoginShellWithProbe(null, &bash_fallbacks, FakeProbe.probe),
    );
    try std.testing.expectEqual(@as(usize, 0), FakeProbe.asked_count);
}

test "shell fallback orders macOS zsh candidates" {
    try skipWithoutProbing();
    const system_zsh = [_][]const u8{ "/usr/bin/zsh", "/run/current-system/sw/bin/zsh" };
    FakeProbe.reset(&system_zsh);
    try std.testing.expectEqualStrings("/usr/bin/zsh", fallbackLoginShellFrom(&zsh_fallbacks, FakeProbe.probe));

    const nixos_zsh = [_][]const u8{"/run/current-system/sw/bin/zsh"};
    FakeProbe.reset(&nixos_zsh);
    try std.testing.expectEqualStrings(
        "/run/current-system/sw/bin/zsh",
        fallbackLoginShellFrom(&zsh_fallbacks, FakeProbe.probe),
    );

    FakeProbe.reset(&.{});
    try std.testing.expectEqualStrings("/bin/zsh", fallbackLoginShellFrom(&zsh_fallbacks, FakeProbe.probe));
}

test "isExecutableRegularFile accepts only executable regular files" {
    try skipWithoutProbing();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const alloc = arena_state.allocator();
    const io = std.testing.io;
    const root = try io_mod.dirRealpathAlloc(alloc, tmp.dir, ".");

    try tmp.dir.createDirPath(io, "dir");
    try writeTestFile(tmp.dir, io, "plain", 0o644);
    try writeTestFile(tmp.dir, io, "exec", 0o755);
    try tmp.dir.symLink(io, "exec", "link", .{});
    try tmp.dir.symLink(io, "missing", "dangling", .{});
    try tmp.dir.symLink(io, "loop_b", "loop_a", .{});
    try tmp.dir.symLink(io, "loop_a", "loop_b", .{});

    const expectations = [_]struct { name: []const u8, usable: bool }{
        .{ .name = "missing", .usable = false },
        .{ .name = "dir", .usable = false },
        .{ .name = "plain", .usable = false },
        .{ .name = "exec", .usable = true },
        .{ .name = "link", .usable = true },
        .{ .name = "dangling", .usable = false },
        .{ .name = "loop_a", .usable = false },
    };
    for (expectations) |expectation| {
        const path = try alloc.print("{s}/{s}", .{ root, expectation.name });
        try std.testing.expectEqual(expectation.usable, isExecutableRegularFile(path));
    }
}

test "resolver builds Bash and zsh interactive argv" {
    const bash = try resolve("/bin/bash", .user_login);
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/bin/bash", "--login", "-i" },
        bash.argv(),
    );

    const zsh = try resolve(
        null,
        .{ .executable = .{ .path = "/bin/zsh" } },
    );
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/bin/zsh", "-l", "-i" },
        zsh.argv(),
    );
}

test "resolver makes clean startup explicit" {
    const bash = try resolve(
        null,
        .{ .executable = .{ .path = "/usr/local/bin/bash", .clean_start = true } },
    );
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/usr/local/bin/bash", "--noprofile", "--norc", "-i" },
        bash.argv(),
    );

    const zsh = try resolve(
        null,
        .{ .executable = .{ .path = "/bin/zsh", .clean_start = true } },
    );
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/bin/zsh", "-f", "-i" },
        zsh.argv(),
    );
}

test "shell environments bind executable path and startup mode" {
    const alloc = std.testing.allocator;
    const clean = try environmentForShellSpec(
        alloc,
        null,
        .{ .executable = .{ .path = "/bin/bash", .clean_start = true } },
    );
    defer switch (clean) {
        .clean => |path| alloc.free(@constCast(path)),
        else => {},
    };
    try std.testing.expectEqualStrings("/bin/bash", clean.clean);

    const user = try environmentForShellSpec(
        alloc,
        null,
        .{ .executable = .{ .path = "/bin/bash" } },
    );
    defer switch (user) {
        .user => |path| alloc.free(@constCast(path)),
        else => {},
    };
    try std.testing.expectEqualStrings("/bin/bash", user.user);
    try std.testing.expect(!clean.eql(user));
}

test "resolver rejects missing relative and unsupported shells" {
    try std.testing.expectError(
        error.MissingLoginShell,
        resolve(null, .user_login),
    );
    try std.testing.expectError(
        error.RelativeShellPath,
        resolve(null, .{ .executable = .{ .path = "zsh" } }),
    );
    try std.testing.expectError(
        error.UnsupportedShell,
        resolve(null, .{ .executable = .{ .path = "/bin/fish" } }),
    );
}

test "login shell resolution falls back without accepting explicit unsupported shells" {
    const fallback = try resolve("/opt/homebrew/bin/fish", .user_login);
    try std.testing.expectEqualStrings(fallbackLoginShell(), fallback.path);
    if (builtin.target.os.tag == .macos) {
        try std.testing.expectEqualSlices(
            []const u8,
            &.{ "/bin/zsh", "-l", "-i" },
            fallback.argv(),
        );
    } else {
        try std.testing.expectEqualSlices(
            []const u8,
            &.{ fallbackLoginShell(), "--login", "-i" },
            fallback.argv(),
        );
    }

    try std.testing.expectError(
        error.UnsupportedShell,
        resolve(null, .{ .executable = .{ .path = "/opt/homebrew/bin/fish" } }),
    );
}

test "captured profiles use exact non-PTY argv" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    const bash_clean = try capturedInvocation(arena, .{ .clean = "/bin/bash" }, "printf clean");
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/bin/bash", "--noprofile", "--norc", "-c", "printf clean" },
        bash_clean.argv(),
    );
    const bash_user = try capturedInvocation(arena, .{ .user = "/bin/bash" }, "printf user");
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/bin/bash", "--login", "-O", "expand_aliases", "-c", "printf user" },
        bash_user.argv(),
    );
    const zsh_clean = try capturedInvocation(arena, .{ .clean = "/bin/zsh" }, "printf clean");
    const expected_zsh_clean = [_][]const u8{
        "/bin/zsh",
        "-f",
        "-c",
        "(( ${+functions[builtin]} )) && \\unfunction builtin; \\builtin unsetopt equals; printf clean",
    };
    try std.testing.expectEqual(expected_zsh_clean.len, zsh_clean.argv().len);
    for (&expected_zsh_clean, zsh_clean.argv()) |expected, actual| {
        try std.testing.expectEqualStrings(expected, actual);
    }
    const zsh_user = try capturedInvocation(arena, .{ .user = "/bin/zsh" }, "printf user");
    const expected_zsh_user = [_][]const u8{
        "/bin/zsh",
        "-l",
        "-i",
        "-c",
        "(( ${+functions[builtin]} )) && \\unfunction builtin; \\builtin unsetopt equals; \\builtin trap - TERM; printf user",
    };
    try std.testing.expectEqual(expected_zsh_user.len, zsh_user.argv().len);
    for (&expected_zsh_user, zsh_user.argv()) |expected, actual| {
        try std.testing.expectEqualStrings(expected, actual);
    }
}

test "captured invocation provider projection shell-quotes every argv word" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const invocation = try capturedInvocation(arena, .{ .clean = "/bin/zsh" }, "printf '%s' ok");
    const command = try formatInvocationCommand(arena, &invocation);
    try std.testing.expectEqualStrings(
        "'/bin/zsh' '-f' '-c' '(( ${+functions[builtin]} )) && \\unfunction builtin; \\builtin unsetopt equals; printf '\"'\"'%s'\"'\"' ok'",
        command,
    );
}

test "snapshot script turns off zsh equals expansion after the replay" {
    const zsh = try snapshotScript(std.testing.allocator, .zsh, "builtin setopt equals", "echo ======");
    defer std.testing.allocator.free(zsh);
    try std.testing.expectEqualStrings(
        "builtin setopt equals\n__vouy_snapshot_restored=1\n" ++
            "(( ${+functions[builtin]} )) && \\unfunction builtin; \\builtin unsetopt equals; \\builtin eval -- 'echo ======' </dev/null 2>&9 9>&-\n",
        zsh,
    );

    const bash = try snapshotScript(std.testing.allocator, .bash, "", "echo ======");
    defer std.testing.allocator.free(bash);
    try std.testing.expectEqualStrings(
        "__vouy_snapshot_restored=1\n\\builtin eval -- 'echo ======' </dev/null 2>&9 9>&-\n",
        bash,
    );
}

test "snapshot bootstrap hides replay errors and restores stderr afterwards" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const tail = "if [[ -z ${__vouy_snapshot_restored-} ]]; then \\builtin printf '%s' 'marker' >&2; " ++
        "\\builtin exit 125; fi; case $__vouy_snapshot_status in 129|130|137|143) " ++
        "\\builtin kill -$((__vouy_snapshot_status - 128)) $$;; esac; \\builtin exit $__vouy_snapshot_status";

    const zsh = try snapshotInvocation(arena, "/bin/zsh", "marker");
    try std.testing.expectEqualStrings(
        "\\builtin exec 9>&2 2>/dev/null; \\builtin source /dev/fd/0; __vouy_snapshot_status=$?; " ++
            "\\builtin exec 2>&9 9>&-; " ++ tail,
        zsh.argv()[zsh.argv().len - 1],
    );

    const bash = try snapshotInvocation(arena, "/bin/bash", "marker");
    try std.testing.expectEqualStrings(
        "exec 9>&2 2>/dev/null; if (( BASH_VERSINFO[0] < 4 )); then \\builtin eval -- \"$(< /dev/fd/0)\"; " ++
            "else \\builtin source /dev/fd/0; fi; __vouy_snapshot_status=$?; " ++
            "\\builtin unset -f exec; exec 2>&9 9>&-; " ++ tail,
        bash.argv()[bash.argv().len - 1],
    );
}

test "profile normalization defaults captured and persistent execution to user" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    try std.testing.expect((try environment(arena, "/bin/bash", null)).eql(.{ .user = "/bin/bash" }));
    try std.testing.expect((try environment(arena, "/bin/zsh", null)).eql(.{ .user = "/bin/zsh" }));
    try std.testing.expect((try environment(arena, "/bin/zsh", .clean)).eql(.{ .clean = "/bin/zsh" }));
    try std.testing.expect((try environment(arena, "/bin/zsh", .user)).eql(.{ .user = "/bin/zsh" }));
    try std.testing.expectEqual(contracts.ShellSpec.user_login, try profileShell(arena, "/bin/zsh", .user));
    try std.testing.expectEqualStrings(
        "/bin/zsh",
        (try profileShell(arena, "/bin/zsh", .clean)).executable.path,
    );
}

test "unsupported login shell profiles fall back for captured and persistent execution" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    const fallback = fallbackLoginShell();
    const user_environment = try environment(arena, "/opt/homebrew/bin/fish", .user);
    const clean_environment = try environment(arena, "/opt/homebrew/bin/fish", .clean);
    try std.testing.expect(user_environment.eql(.{ .user = fallback }));
    try std.testing.expect(clean_environment.eql(.{ .clean = fallback }));

    const user_invocation = try capturedInvocation(arena, user_environment, "printf user");
    const clean_invocation = try capturedInvocation(arena, clean_environment, "printf clean");
    try std.testing.expectEqualStrings(fallback, user_invocation.path);
    try std.testing.expectEqualStrings(fallback, clean_invocation.path);

    try std.testing.expectEqualStrings(
        fallback,
        (try profileShell(arena, "/opt/homebrew/bin/fish", .user)).executable.path,
    );
    try std.testing.expectEqualStrings(
        fallback,
        (try profileShell(arena, "/opt/homebrew/bin/fish", .clean)).executable.path,
    );
}

test "bootstrap quotes private paths and separates command completion" {
    const commandless = try buildBootstrap(
        std.testing.allocator,
        .zsh,
        "/tmp/vouy'bin",
        "/tmp/control",
        "nonce",
        null,
        .{},
        &.{},
    );
    defer std.testing.allocator.free(commandless);
    try std.testing.expectEqualStrings(
        "set +x +v\nexport AI_AGENT='vouy'; unset VOUY_SESSION_ID; unset VOUY_AGENT; unset VOUY_PARENT_SESSION_ID; unset VOUY_BIN; unset VOUY_MCP_CALL_SOCKET; unset VOUY_MCP_CALL_TOKEN; '/tmp/vouy'\"'\"'bin' '--vouy-internal-terminal-control' " ++
            "'/tmp/control' 'nonce' 'shell-ready' || exit 125\n",
        commandless,
    );

    const empty_session = try buildBootstrap(
        std.testing.allocator,
        .bash,
        "/tmp/vouy",
        "/tmp/control",
        "nonce",
        null,
        .{ .session_id = "" },
        &.{},
    );
    defer std.testing.allocator.free(empty_session);
    try std.testing.expectEqualStrings(
        "set +x +v\nexport AI_AGENT='vouy'; unset VOUY_SESSION_ID; unset VOUY_AGENT; unset VOUY_PARENT_SESSION_ID; unset VOUY_BIN; unset VOUY_MCP_CALL_SOCKET; unset VOUY_MCP_CALL_TOKEN; '/tmp/vouy' '--vouy-internal-terminal-control' " ++
            "'/tmp/control' 'nonce' 'shell-ready' || exit 125\n",
        empty_session,
    );

    const with_session = try buildBootstrap(
        std.testing.allocator,
        .zsh,
        "/tmp/vouy",
        "/tmp/control",
        "nonce",
        null,
        .{ .session_id = "chat'1", .agent = "reviewer/helper", .parent_session_id = "outer'chat", .executable = "/opt/vouy'bin" },
        &.{},
    );
    defer std.testing.allocator.free(with_session);
    try std.testing.expectEqualStrings(
        "set +x +v\nexport AI_AGENT='vouy'; export VOUY_SESSION_ID='chat'\"'\"'1'; export VOUY_AGENT='reviewer/helper'; " ++
            "export VOUY_PARENT_SESSION_ID='outer'\"'\"'chat'; export VOUY_BIN='/opt/vouy'\"'\"'bin'; unset VOUY_MCP_CALL_SOCKET; unset VOUY_MCP_CALL_TOKEN; '/tmp/vouy' '--vouy-internal-terminal-control' " ++
            "'/tmp/control' 'nonce' 'shell-ready' || exit 125\n",
        with_session,
    );

    const command = try buildBootstrap(
        std.testing.allocator,
        .zsh,
        "/tmp/vouy",
        "/tmp/control",
        "nonce",
        "/tmp/command",
        .{},
        &.{},
    );
    defer std.testing.allocator.free(command);
    try std.testing.expect(
        std.mem.find(u8, command, "'command-started'") != null,
    );
    try std.testing.expect(
        std.mem.find(u8, command, "|| exit 125; (( ${+functions[builtin]} )) && \\unfunction builtin; \\builtin unsetopt equals; builtin eval --") != null,
    );
    try std.testing.expect(
        std.mem.find(u8, command, "exit \"$vouy_terminal_status\"") != null,
    );

    const bash_command = try buildBootstrap(
        std.testing.allocator,
        .bash,
        "/tmp/vouy",
        "/tmp/control",
        "nonce",
        "/tmp/command",
        .{},
        &.{},
    );
    defer std.testing.allocator.free(bash_command);
    try std.testing.expect(
        std.mem.find(u8, bash_command, "|| exit 125; \\unset -f builtin; builtin eval --") != null,
    );
    try std.testing.expect(std.mem.find(u8, bash_command, "unsetopt") == null);

    const source = try buildSourceCommand(
        std.testing.allocator,
        "/tmp/bootstrap'file",
    );
    defer std.testing.allocator.free(source);
    try std.testing.expectEqualStrings(
        ". '/tmp/bootstrap'\"'\"'file'\n",
        source,
    );
}

test "bootstrap exports the start's own variables, quoted, after the agent's, so a command in the terminal can reach the vouy mcp call bridge" {
    const bootstrap = try buildBootstrap(
        std.testing.allocator,
        .bash,
        "/tmp/vouy",
        "/tmp/control",
        "nonce",
        null,
        .{ .session_id = "chat-1" },
        &.{
            .{ .name = "VOUY_MCP_CALL_SOCKET", .value = "/tmp/vouy-mcp call'1/sock" },
            .{ .name = "VOUY_MCP_CALL_TOKEN", .value = "00ff" },
        },
    );
    defer std.testing.allocator.free(bootstrap);
    try std.testing.expectEqualStrings(
        "set +x +v\nexport AI_AGENT='vouy'; export VOUY_SESSION_ID='chat-1'; unset VOUY_AGENT; unset VOUY_PARENT_SESSION_ID; unset VOUY_BIN; unset VOUY_MCP_CALL_SOCKET; unset VOUY_MCP_CALL_TOKEN; " ++
            "export VOUY_MCP_CALL_SOCKET='/tmp/vouy-mcp call'\"'\"'1/sock'; export VOUY_MCP_CALL_TOKEN='00ff'; " ++
            "'/tmp/vouy' '--vouy-internal-terminal-control' '/tmp/control' 'nonce' 'shell-ready' || exit 125\n",
        bootstrap,
    );
}

fn checkBootstrapAllocationFailures(alloc: Allocator) !void {
    const bootstrap = try buildBootstrap(
        alloc,
        .zsh,
        "/tmp/vouy",
        "/tmp/control",
        "nonce",
        "/tmp/command",
        .{ .session_id = "child-session-1" },
        &.{.{ .name = "VOUY_MCP_CALL_TOKEN", .value = "00ff" }},
    );
    defer alloc.free(bootstrap);
    const source = try buildSourceCommand(alloc, "/tmp/bootstrap");
    defer alloc.free(source);
}

test "bootstrap construction cleans every allocation failure" {
    try std.testing.checkAllAllocationFailures(
        testing_allocator.no_resize,
        checkBootstrapAllocationFailures,
        .{},
    );
}

test "the runner launch is /bin/sh -c with the exec text unchanged, without a login flag" {
    // The text `launch.invocation` writes for a runner whose root has a space, a single
    // quote and a dollar, and whose command has a quote and a dollar.
    const text = "exec /opt/vouy/vouy __vouy_runner__ run --root '/Users/example/my repo'\\''s $x' -- 'echo '\\''a b'\\'' $HOME'";
    const invocation = runnerLaunch(text);
    try std.testing.expectEqualStrings("/bin/sh", invocation.path);
    const argv = invocation.argv();
    try std.testing.expectEqual(@as(usize, 3), argv.len);
    try std.testing.expectEqualStrings("/bin/sh", argv[0]);
    try std.testing.expectEqualStrings("-c", argv[1]);
    try std.testing.expectEqualStrings(text, argv[2]);
    for (argv) |word| try std.testing.expect(!std.mem.eql(u8, word, "-l"));
}

test "shell_resolver capture scripts inflate byte for byte" {
    try std.testing.expectEqualStrings(@embedFile("capture_zsh_script.txt"), cold_blob.shell_capture.slice(0));
    try std.testing.expectEqualStrings(@embedFile("capture_bash_script.txt"), cold_blob.shell_capture.slice(1));
}

test "shell_resolver recognizes powershell and builds -Command argv" {
    try std.testing.expectEqual(@as(?ShellKind, .powershell), shellKind("C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"));
    try std.testing.expectEqual(@as(?ShellKind, .powershell), shellKind("C:\\Program Files\\PowerShell\\7\\PWSH.EXE"));
    try std.testing.expectEqual(@as(?ShellKind, .powershell), shellKind("/usr/local/bin/pwsh"));
    try std.testing.expectEqual(@as(?ShellKind, .powershell), shellKind("/usr/bin/PowerShell"));
    try std.testing.expectEqual(@as(?ShellKind, .bash), shellKind("C:\\Program Files\\Git\\bin\\bash.exe"));
    try std.testing.expectEqual(@as(?ShellKind, .zsh), shellKind("C:\\msys64\\usr\\bin\\ZSH.EXE"));

    var ps = try resolve("/usr/local/bin/pwsh", .user_login);
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/usr/local/bin/pwsh", "-NoLogo", "-NoProfile", "-NonInteractive" },
        ps.argv(),
    );
    ps.setCommand("Write-Output ok");
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/usr/local/bin/pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "Write-Output ok" },
        ps.argv(),
    );

    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const clean = try capturedInvocation(arena, .{ .clean = "/usr/local/bin/pwsh" }, "Write-Output clean");
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/usr/local/bin/pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command" },
        clean.argv()[0..5],
    );
    try std.testing.expectEqualStrings(powershell_command_prelude ++ "Write-Output clean" ++ powershell_command_suffix, clean.argv()[5]);
    const user = try capturedInvocation(arena, .{ .user = "/usr/local/bin/pwsh" }, "Write-Output user");
    try std.testing.expectEqualSlices(
        []const u8,
        &.{ "/usr/local/bin/pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command" },
        user.argv()[0..5],
    );
    try std.testing.expectEqualStrings(powershell_command_prelude ++ "Write-Output user" ++ powershell_command_suffix, user.argv()[5]);
}

test "shell_resolver tells Windows PowerShell 5.1 from PowerShell 7" {
    const old = "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\PowerShell.exe";
    const new = "C:\\Program Files\\PowerShell\\7\\pwsh.exe";
    try std.testing.expect(isWindowsPowerShell(old));
    try std.testing.expect(!isWindowsPowerShell(new));
    try std.testing.expect(std.mem.find(u8, syntaxAdvice(old).?, "&& and || are errors") != null);
    try std.testing.expect(std.mem.find(u8, syntaxAdvice(new).?, "&& and || work") != null);
    try std.testing.expect(syntaxAdvice("/bin/zsh") == null);
}
