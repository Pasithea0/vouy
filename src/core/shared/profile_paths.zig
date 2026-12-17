const std = @import("std");

const Allocator = std.mem.Allocator;

pub const root_dir_name = ".vouy";
pub const auth_file_name = "auth.json";
pub const chatgpt_auth_file_name = "chatgpt-auth.json";
pub const grok_auth_file_name = "grok-auth.json";
pub const google_auth_file_name = "google-auth.json";
pub const api_key_file_name = "api-key";
pub const gemini_api_key_file_name = "gemini-api-key";
pub const sessions_dir_name = "sessions";
const hosts_dir_name = "hosts";
/// Side folders older v2 sessions kept (D27): v1's per-session layout, one
/// folder per session id. A session moves out on its first open (D47).
pub const session_files_dir_name = "session-files";
/// Hosted terminal state of v2 sessions, one folder per session id (D45).
pub const terminal_dir_name = "terminal";
pub const prompt_history_file_name = "history.jsonl";
pub const backups_dir_name = "backups";
/// Workspace file index snapshots, one `<sha256>.idx` per listing.
pub const file_index_dir_name = "file-index";
pub const mcp_credentials_dir_name = "mcp-credentials";
pub const mcp_credentials_file_name = "credentials.json";

const settings_file_name = "settings.json";
const mcp_config_file_name = "mcp.json";
const managed_skills_dir_name = "skills";
const mods_dir_name = "mods";
const logs_dir_name = "logs";
const trace_log_file_name = "trace.log";
const recordings_dir_name = "recordings";
const review_records_dir_name = "review-records";

/// The folder `VOUY_HOME` names, set once at startup by `useVouyHome` before any
/// other thread runs. Null means vouy keeps its files in `~/.vouy`.
var vouy_home: ?[]const u8 = null;

pub const VouyHomeError = error{ VouyHomeNotAbsolute, VouyHomeIsRoot, VouyHomeIsHome };

/// Points every profile path at `value`, which must be an absolute path
/// other than `/` and other than `home`: vouy keeps its folder private, which
/// would close the home folder to everyone else. Trailing slashes are
/// ignored, and an empty value leaves the default. `value` must outlive the
/// process, as an environment string does.
pub fn useVouyHome(value: []const u8, home: ?[]const u8) VouyHomeError!void {
    const trimmed = std.mem.trimEnd(u8, value, "/");
    if (value.len == 0) return;
    if (!std.Io.Dir.path.isAbsolute(value)) return error.VouyHomeNotAbsolute;
    if (trimmed.len == 0) return error.VouyHomeIsRoot;
    if (home) |path| if (std.mem.eql(u8, trimmed, std.mem.trimEnd(u8, path, "/"))) return error.VouyHomeIsHome;
    vouy_home = trimmed;
}

/// Clears the VOUY_HOME override for tests, which must restore the default.
pub fn resetVouyHomeForTest() void {
    vouy_home = null;
}

/// The folder that holds `$VOUY_HOME`, or null when it isn't set. vouy uses it
/// as the home folder when `HOME` is unset, since profile paths then come
/// from `VOUY_HOME` alone.
pub fn vouyHomeParent() ?[]const u8 {
    const root = vouy_home orelse return null;
    return std.Io.Dir.path.dirname(root) orelse "/";
}

/// Whether `VOUY_HOME` moved vouy's folder for this process.
pub fn vouyHomeActive() bool {
    return vouy_home != null;
}

const display_default = "~/" ++ root_dir_name;
const display_moved = "$VOUY_HOME";

/// How messages name vouy's folder: `~/.vouy`, or `$VOUY_HOME` when it is set.
pub fn displayRoot() []const u8 {
    return if (vouy_home != null) display_moved else display_default;
}

/// `text` as written, with each `~/.vouy` read as `$VOUY_HOME` when it is set.
/// Both versions are built at compile time.
pub fn displayText(comptime text: []const u8) []const u8 {
    const moved = comptime movedText(text);
    return if (vouy_home != null) moved else text;
}

fn movedText(comptime text: []const u8) []const u8 {
    comptime {
        @setEvalBranchQuota(20_000);
        var out: []const u8 = "";
        var rest: []const u8 = text;
        while (std.mem.find(u8, rest, display_default)) |at| {
            out = out ++ rest[0..at] ++ display_moved;
            rest = rest[at + display_default.len ..];
        }
        return out ++ rest;
    }
}

/// Writes runtime `text` the way `displayText` reads it.
pub fn writeDisplayText(writer: *std.Io.Writer, text: []const u8) std.Io.Writer.Error!void {
    if (vouy_home == null) return writer.writeAll(text);
    var rest = text;
    while (std.mem.find(u8, rest, display_default)) |at| {
        try writer.writeAll(rest[0..at]);
        try writer.writeAll(display_moved);
        rest = rest[at + display_default.len ..];
    }
    try writer.writeAll(rest);
}

/// The folder that holds vouy's folder: `home`, or the parent of `$VOUY_HOME`.
/// Code that opens vouy's folder without following symlinks opens this, then
/// `rootName()` inside it.
pub fn rootParent(home: []const u8) []const u8 {
    const root = vouy_home orelse return home;
    return std.Io.Dir.path.dirname(root) orelse "/";
}

/// The name of vouy's folder inside `rootParent`: `.vouy`, or the last part of
/// `$VOUY_HOME`.
pub fn rootName() []const u8 {
    const root = vouy_home orelse return root_dir_name;
    return std.Io.Dir.path.basename(root);
}

/// Joins `parts` under vouy's folder. The caller owns the result.
pub fn rootPath(alloc: Allocator, home: []const u8, parts: []const []const u8) ![]u8 {
    var all: std.ArrayList([]const u8) = .empty;
    defer all.deinit(alloc);
    try all.appendSlice(alloc, &.{ rootParent(home), rootName() });
    try all.appendSlice(alloc, parts);
    return std.Io.Dir.path.join(alloc, all.items);
}

pub fn rootDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{});
}

/// vouy's folder as `vouy status` shows it, or null when neither `VOUY_HOME` nor
/// `home` names one. The caller owns the result.
pub fn activeRoot(alloc: Allocator, home: ?[]const u8) !?[]u8 {
    if (vouy_home == null and home == null) return null;
    return try rootDir(alloc, home orelse "");
}

pub fn settingsPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{settings_file_name});
}

pub fn mcpConfigPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{mcp_config_file_name});
}

pub fn mcpCredentialsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{mcp_credentials_dir_name});
}

pub fn mcpCredentialsPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{ mcp_credentials_dir_name, mcp_credentials_file_name });
}

pub fn managedSkillsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{managed_skills_dir_name});
}

pub fn modsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{mods_dir_name});
}

/// The mods folder that sits beside a managed skills folder under the same
/// vouy folder (`rootPath` joins both). Null when the path has no parent.
pub fn modsDirBesideSkills(alloc: Allocator, managed_skills_dir: []const u8) !?[]u8 {
    const vouy_folder = std.Io.Dir.path.dirname(managed_skills_dir) orelse return null;
    return try std.Io.Dir.path.join(alloc, &.{ vouy_folder, mods_dir_name });
}

/// `managedSkillsDir` inside `root_parent`, the folder that holds vouy's
/// folder, such as the real path of `rootParent`. The caller owns the result.
pub fn managedSkillsDirIn(alloc: Allocator, root_parent: []const u8) ![]u8 {
    return std.Io.Dir.path.join(alloc, &.{ root_parent, rootName(), managed_skills_dir_name });
}

/// Agent profiles, one folder each. A repository keeps its own under
/// `<workspace>/.vouy/agents`.
pub const agents_dir_name = "agents";

pub fn agentsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{agents_dir_name});
}

pub fn authPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{auth_file_name});
}

pub fn chatgptAuthPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{chatgpt_auth_file_name});
}

pub fn googleAuthPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{google_auth_file_name});
}

pub fn apiKeyPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{api_key_file_name});
}

pub fn geminiApiKeyPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{gemini_api_key_file_name});
}

pub fn sessionsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{sessions_dir_name});
}

/// The host records, which list the sessions that ran together in one vouy
/// process.
pub fn hostsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{hosts_dir_name});
}

pub fn promptHistoryPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{prompt_history_file_name});
}

pub fn backupsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{backups_dir_name});
}

/// Workspace file index snapshots. Follows `VOUY_HOME` like every vouy folder.
pub fn fileIndexDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{file_index_dir_name});
}

pub fn logsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{logs_dir_name});
}

pub fn traceLogPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{ logs_dir_name, trace_log_file_name });
}

pub const diagnostics_dir_name = "diagnostics";
pub const last_shutdown_report_file_name = "last-shutdown.json";
pub const last_crash_report_file_name = "last-crash.jsonl";

pub fn lastShutdownReportPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{ diagnostics_dir_name, last_shutdown_report_file_name });
}

pub fn lastCrashReportPath(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{ diagnostics_dir_name, last_crash_report_file_name });
}

pub fn recordingsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{recordings_dir_name});
}

/// The folder where `VOUY_DEBUG_REVIEW_RECORD=1` saves each auto-mode review
/// request and the reviewer's answer. It sits under the profile folder.
pub fn reviewRecordsDir(alloc: Allocator, home: []const u8) ![]u8 {
    return rootPath(alloc, home, &.{review_records_dir_name});
}

test "profile path helpers preserve current default locations" {
    const alloc = std.testing.allocator;

    const root = try rootDir(alloc, "/tmp/fake-home");
    defer alloc.free(root);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy", root);

    const settings = try settingsPath(alloc, "/tmp/fake-home");
    defer alloc.free(settings);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/settings.json", settings);

    const mcp = try mcpConfigPath(alloc, "/tmp/fake-home");
    defer alloc.free(mcp);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/mcp.json", mcp);

    const mcp_credentials_dir = try mcpCredentialsDir(alloc, "/tmp/fake-home");
    defer alloc.free(mcp_credentials_dir);
    try std.testing.expectEqualStrings(
        "/tmp/fake-home/.vouy/mcp-credentials",
        mcp_credentials_dir,
    );

    const mcp_credentials = try mcpCredentialsPath(alloc, "/tmp/fake-home");
    defer alloc.free(mcp_credentials);
    try std.testing.expectEqualStrings(
        "/tmp/fake-home/.vouy/mcp-credentials/credentials.json",
        mcp_credentials,
    );

    const skills = try managedSkillsDir(alloc, "/tmp/fake-home");
    defer alloc.free(skills);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/skills", skills);

    const mods = try modsDir(alloc, "/tmp/fake-home");
    defer alloc.free(mods);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/mods", mods);

    const auth = try authPath(alloc, "/tmp/fake-home");
    defer alloc.free(auth);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/auth.json", auth);

    const chatgpt_auth = try chatgptAuthPath(alloc, "/tmp/fake-home");
    defer alloc.free(chatgpt_auth);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/chatgpt-auth.json", chatgpt_auth);

    const google_auth = try googleAuthPath(alloc, "/tmp/fake-home");
    defer alloc.free(google_auth);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/google-auth.json", google_auth);

    const api_key = try apiKeyPath(alloc, "/tmp/fake-home");
    defer alloc.free(api_key);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/api-key", api_key);

    const gemini_api_key = try geminiApiKeyPath(alloc, "/tmp/fake-home");
    defer alloc.free(gemini_api_key);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/gemini-api-key", gemini_api_key);

    const sessions = try sessionsDir(alloc, "/tmp/fake-home");
    defer alloc.free(sessions);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/sessions", sessions);

    const history = try promptHistoryPath(alloc, "/tmp/fake-home");
    defer alloc.free(history);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/history.jsonl", history);

    const backups = try backupsDir(alloc, "/tmp/fake-home");
    defer alloc.free(backups);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/backups", backups);

    const logs = try logsDir(alloc, "/tmp/fake-home");
    defer alloc.free(logs);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/logs", logs);

    const trace = try traceLogPath(alloc, "/tmp/fake-home");
    defer alloc.free(trace);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/logs/trace.log", trace);

    const recordings = try recordingsDir(alloc, "/tmp/fake-home");
    defer alloc.free(recordings);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/recordings", recordings);

    const review_records = try reviewRecordsDir(alloc, "/tmp/fake-home");
    defer alloc.free(review_records);
    try std.testing.expectEqualStrings("/tmp/fake-home/.vouy/review-records", review_records);
}

test "VOUY_HOME moves every profile path and how messages name it" {
    const alloc = std.testing.allocator;
    defer vouy_home = null;

    try std.testing.expectEqualStrings("~/.vouy", displayRoot());
    try std.testing.expectEqualStrings("/tmp/fake-home", rootParent("/tmp/fake-home"));
    try std.testing.expectEqualStrings(".vouy", rootName());
    try std.testing.expectEqualStrings("back up ~/.vouy/sessions", displayText("back up ~/.vouy/sessions"));
    try useVouyHome("", null);
    try std.testing.expect(!vouyHomeActive());
    try std.testing.expectError(error.VouyHomeNotAbsolute, useVouyHome("profiles/work", null));
    try std.testing.expectError(error.VouyHomeIsRoot, useVouyHome("///", null));
    try std.testing.expectError(error.VouyHomeIsHome, useVouyHome("/Users/me/", "/Users/me"));
    try std.testing.expect(!vouyHomeActive());

    try useVouyHome("/tmp/vouy-profile/", "/Users/me");
    try std.testing.expectEqualStrings("/tmp", vouyHomeParent().?);
    try std.testing.expect(vouyHomeActive());
    try std.testing.expectEqualStrings("$VOUY_HOME", displayRoot());
    try std.testing.expectEqualStrings(
        "back up $VOUY_HOME/sessions, or $VOUY_HOME/backups",
        displayText("back up ~/.vouy/sessions, or ~/.vouy/backups"),
    );
    var buffer: [64]u8 = undefined;
    var writer: std.Io.Writer = .fixed(&buffer);
    try writeDisplayText(&writer, "edit ~/.vouy/settings.json");
    try std.testing.expectEqualStrings("edit $VOUY_HOME/settings.json", writer.buffered());
    try std.testing.expectEqualStrings("/tmp", rootParent("/tmp/fake-home"));
    try std.testing.expectEqualStrings("vouy-profile", rootName());

    const root = try rootDir(alloc, "/tmp/fake-home");
    defer alloc.free(root);
    try std.testing.expectEqualStrings("/tmp/vouy-profile", root);
    const settings = try settingsPath(alloc, "/tmp/fake-home");
    defer alloc.free(settings);
    try std.testing.expectEqualStrings("/tmp/vouy-profile/settings.json", settings);
    const trace = try traceLogPath(alloc, "/tmp/fake-home");
    defer alloc.free(trace);
    try std.testing.expectEqualStrings("/tmp/vouy-profile/logs/trace.log", trace);
    const mods = try modsDir(alloc, "/tmp/fake-home");
    defer alloc.free(mods);
    try std.testing.expectEqualStrings("/tmp/vouy-profile/mods", mods);

    try useVouyHome("/vouy", null);
    try std.testing.expectEqualStrings("/", rootParent("/tmp/fake-home"));
    try std.testing.expectEqualStrings("vouy", rootName());
}

test "file index folder follows VOUY_HOME" {
    const alloc = std.testing.allocator;
    defer resetVouyHomeForTest();

    resetVouyHomeForTest();
    const default_dir = try fileIndexDir(alloc, "/home/u");
    defer alloc.free(default_dir);
    try std.testing.expectEqualStrings("/home/u/.vouy/file-index", default_dir);

    try useVouyHome("/tmp/vouy-profile", "/home/u");
    const moved_dir = try fileIndexDir(alloc, "/home/u");
    defer alloc.free(moved_dir);
    try std.testing.expectEqualStrings("/tmp/vouy-profile/file-index", moved_dir);
}

test "agent profiles and host records follow VOUY_HOME" {
    const alloc = std.testing.allocator;
    defer resetVouyHomeForTest();

    resetVouyHomeForTest();
    const default_agents = try agentsDir(alloc, "/h");
    defer alloc.free(default_agents);
    try std.testing.expectEqualStrings("/h/.vouy/agents", default_agents);
    const default_hosts = try hostsDir(alloc, "/h");
    defer alloc.free(default_hosts);
    try std.testing.expectEqualStrings("/h/.vouy/hosts", default_hosts);

    try useVouyHome("/tmp/vouy-profile", "/h");
    const moved_agents = try agentsDir(alloc, "/h");
    defer alloc.free(moved_agents);
    try std.testing.expectEqualStrings("/tmp/vouy-profile/agents", moved_agents);
    const moved_hosts = try hostsDir(alloc, "/h");
    defer alloc.free(moved_hosts);
    try std.testing.expectEqualStrings("/tmp/vouy-profile/hosts", moved_hosts);
}
