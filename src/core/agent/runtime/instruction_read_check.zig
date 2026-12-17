const std = @import("std");
const context_contract = @import("../../workspace/context_contract.zig");
const debug_trace = @import("../../shared/debug_trace.zig");
const types = @import("../../shared/types.zig");
const tool_admission = @import("../../tooling/tool_admission.zig");
const deps_mod = @import("deps.zig");

const Allocator = std.mem.Allocator;

/// The read policy a turn's context selections ask before they touch an
/// `AGENTS.md` outside the workspace. It judges the file as this agent's own
/// `read_file` call of it, as the agent loop admits that call: the agent's
/// tool set must hold vouy's read, a child's live authority must not refuse it,
/// and the host admits it under the child's or the root's mode and grants,
/// with no prompt and no review. It must outlive every selection that holds
/// its policy.
pub const InstructionReadCheck = struct {
    deps: *const deps_mod.AgentRuntimeDeps,
    arena: Allocator,
    workspace_root: []const u8,
    captured_permission_mode: types.PermissionMode,
    local_grants: *const std.ArrayList(types.PermissionGrant),

    /// Null when the host cannot check a read, so no file outside the
    /// workspace loads.
    pub fn policy(self: *InstructionReadCheck) ?context_contract.InstructionReadPolicy {
        if (self.deps.instruction_read_allowed == null) return null;
        return .{ .context = self, .allows = allows };
    }

    fn allows(context: *anyopaque, path: []const u8) bool {
        const self: *InstructionReadCheck = @ptrCast(@alignCast(context));
        return self.readAllowed(path) catch |err| {
            // A check that cannot finish leaves the file out, as a refusal does.
            debug_trace.logf("context", "instruction read check failed err={s}", .{@errorName(err)});
            return false;
        };
    }

    fn readAllowed(self: *InstructionReadCheck, path: []const u8) !bool {
        const host_check = self.deps.instruction_read_allowed orelse return false;
        const read_tool = self.deps.tool_registry.lookup("read_file") orelse return false;
        if (read_tool.executor_kind != .read_file) return false;
        const call = try tool_admission.instructionReadCall(self.arena, path);
        var live_authority: ?deps_mod.LiveToolAuthority = null;
        if (self.deps.live_tool_authority) |provider| {
            const target = self.deps.permission_target_for_call(self.deps.ctx, self.arena, call, &.{}) catch return false;
            const resolved = try provider.resolve(self.arena, call, self.workspace_root, target, read_tool.permission_target_kind);
            if (resolved.decision == .deny or resolved.decision == .unavailable) return false;
            live_authority = resolved.authority;
        }
        const root_live: ?types.PermissionMode = if (self.deps.snapshot_root_permission_mode) |snapshot| snapshot(self.deps.ctx) else null;
        const mode = deps_mod.permissionModeForAction(
            self.captured_permission_mode,
            root_live,
            if (live_authority) |authority| authority.permission_mode else null,
        );
        const grants = if (live_authority) |authority| authority.grants else self.local_grants.items;
        return host_check(self.deps.ctx, self.arena, path, mode, grants, live_authority);
    }
};

const builtin = @import("builtin");

const tool_dispatch = @import("../../tooling/tool_dispatch.zig");

/// The host check as the agent loop calls it: what it was asked, how often.
const TestHost = struct {
    var calls: usize = 0;
    var mode: ?types.PermissionMode = null;
    var grants: []const types.PermissionGrant = &.{};
    var had_live_authority = false;

    fn reset() void {
        calls = 0;
        mode = null;
        grants = &.{};
        had_live_authority = false;
    }

    fn check(
        _: *anyopaque,
        _: Allocator,
        _: []const u8,
        permission_mode: types.PermissionMode,
        granted: []const types.PermissionGrant,
        live_authority: ?deps_mod.LiveToolAuthority,
    ) anyerror!bool {
        calls += 1;
        mode = permission_mode;
        grants = granted;
        had_live_authority = live_authority != null;
        return true;
    }
};

/// A child's live authority, as a subagent host resolves it.
const TestChildAuthority = struct {
    decision: deps_mod.LiveToolAuthorityDecision,
    permission_mode: types.PermissionMode,
    grants: []const types.PermissionGrant,

    fn provider(self: *TestChildAuthority) deps_mod.LiveToolAuthorityProvider {
        return .{ .context = self, .resolve_fn = resolve };
    }

    fn resolve(
        raw: *anyopaque,
        _: Allocator,
        _: types.ToolCall,
        _: []const u8,
        _: []const u8,
        _: tool_dispatch.PermissionTargetKind,
    ) anyerror!deps_mod.ResolvedLiveToolAuthority {
        const self: *TestChildAuthority = @ptrCast(@alignCast(raw));
        return .{
            .authority = .{
                .generation = 1,
                .root_id = "root",
                .tools = &.{"glob_files"},
                .integrations = &.{},
                .rules = .{},
                .grants = self.grants,
                .permission_mode = self.permission_mode,
            },
            .decision = self.decision,
        };
    }
};

const rules_path_for_test = "/Users/example/code/front/AGENTS.md";

fn testCheck(
    deps: *const deps_mod.AgentRuntimeDeps,
    arena: Allocator,
    local_grants: *const std.ArrayList(types.PermissionGrant),
) InstructionReadCheck {
    return .{
        .deps = deps,
        .arena = arena,
        .workspace_root = "/Users/example/code/api",
        .captured_permission_mode = .auto,
        .local_grants = local_grants,
    };
}

