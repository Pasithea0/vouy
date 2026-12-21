//! `update_plan`: the agent's own checklist for a multi-step task. Each call
//! sends the whole plan, every step with its status, and the result shows it
//! back as a checklist the user sees in the transcript. vouy keeps no state:
//! the conversation holds the latest plan, so it survives compaction as any
//! other tool result does, and a resumed session reads it from history.

const std = @import("std");
const text_utils = @import("../../core/shared/text_utils.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");

const Allocator = std.mem.Allocator;
const tool_name = "update_plan";

pub const max_steps: usize = 50;
pub const max_step_bytes: usize = 400;
pub const max_explanation_bytes: usize = 2000;

pub const Status = enum { pending, in_progress, completed };

pub const Step = struct {
    text: []u8,
    status: Status,
};

pub const Input = struct {
    steps: []Step,
    explanation: ?[]u8 = null,

    pub fn deinit(self: *Input, alloc: Allocator) void {
        for (self.steps) |step| alloc.free(step.text);
        alloc.free(self.steps);
        if (self.explanation) |text| alloc.free(text);
        self.* = .{ .steps = &.{} };
    }
};

fn failure(ctx: tool_dispatch.DispatchContext, comptime fmt: []const u8, args: anytype) Allocator.Error!tool_dispatch.DecodeResult {
    return .{ .failure = try ctx.allocator.print(fmt, args) };
}

pub fn decode(ctx: tool_dispatch.DispatchContext, args_json: []const u8) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var parsed = std.json.parseFromSlice(std.json.Value, ctx.scratch_allocator, args_json, .{}) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return failure(ctx, "update_plan arguments must be valid JSON", .{}),
    };
    defer parsed.deinit();
    if (parsed.value != .object) return failure(ctx, "update_plan arguments must be an object", .{});
    const object = parsed.value.object;

    const explanation: ?[]const u8 = switch (object.get("explanation") orelse std.json.Value.null) {
        .null => null,
        .string => |text| if (std.mem.trim(u8, text, " \t\r\n").len == 0) null else text,
        else => return failure(ctx, "update_plan field \"explanation\" must be a string", .{}),
    };
    if (explanation) |text| if (text.len > max_explanation_bytes) {
        return failure(ctx, "update_plan field \"explanation\" must be at most {d} bytes", .{max_explanation_bytes});
    };

    const plan_value = object.get("plan") orelse return failure(ctx, "update_plan requires array field \"plan\"", .{});
    if (plan_value != .array) return failure(ctx, "update_plan field \"plan\" must be an array of {{step, status}}", .{});
    const items = plan_value.array.items;
    if (items.len == 0) return failure(ctx, "update_plan field \"plan\" must list at least one step", .{});
    if (items.len > max_steps) return failure(ctx, "update_plan field \"plan\" must list at most {d} steps; group smaller ones", .{max_steps});

    var in_progress: usize = 0;
    for (items, 1..) |item, number| {
        if (item != .object) return failure(ctx, "update_plan step {d} must be an object with step and status", .{number});
        const step = item.object.get("step") orelse return failure(ctx, "update_plan step {d} needs a \"step\" string", .{number});
        if (step != .string or std.mem.trim(u8, step.string, " \t\r\n").len == 0) {
            return failure(ctx, "update_plan step {d} needs a non-empty \"step\" string", .{number});
        }
        if (step.string.len > max_step_bytes) return failure(ctx, "update_plan step {d} must be at most {d} bytes", .{ number, max_step_bytes });
        const status_value = item.object.get("status") orelse return failure(ctx, "update_plan step {d} needs a \"status\": pending, in_progress, or completed", .{number});
        const status = if (status_value == .string) std.meta.stringToEnum(Status, status_value.string) else null;
        if (status == null) return failure(ctx, "update_plan step {d} \"status\" must be pending, in_progress, or completed", .{number});
        if (status.? == .in_progress) in_progress += 1;
    }
    if (in_progress > 1) return failure(ctx, "update_plan allows at most one step in_progress at a time; {d} are", .{in_progress});

    const steps = try ctx.allocator.alloc(Step, items.len);
    var filled: usize = 0;
    errdefer {
        for (steps[0..filled]) |step| ctx.allocator.free(step.text);
        ctx.allocator.free(steps);
    }
    for (items) |item| {
        steps[filled] = .{
            .text = try ctx.allocator.dupe(u8, std.mem.trim(u8, item.object.get("step").?.string, " \t\r\n")),
            .status = std.meta.stringToEnum(Status, item.object.get("status").?.string).?,
        };
        filled += 1;
    }
    const owned_explanation = if (explanation) |text| try ctx.allocator.dupe(u8, std.mem.trim(u8, text, " \t\r\n")) else null;
    errdefer if (owned_explanation) |text| ctx.allocator.free(text);
    const input = try ctx.allocator.create(Input);
    input.* = .{ .steps = steps, .explanation = owned_explanation };
    return .{ .input = .{ .ptr = input, .deinit_fn = inputDeinit } };
}

fn inputDeinit(ptr: *anyopaque, alloc: Allocator) void {
    const input: *Input = @ptrCast(@alignCast(ptr));
    input.deinit(alloc);
    alloc.destroy(input);
}

pub fn validate(_: tool_dispatch.DispatchContext, _: tool_dispatch.ToolInput) tool_dispatch.DispatchError!?[]u8 {
    return null;
}

pub fn call(ctx: tool_dispatch.DispatchContext, erased: tool_dispatch.ToolInput) tool_dispatch.DispatchError!tool_dispatch.ToolResult {
    const input = erased.as(Input);
    var out: std.Io.Writer.Allocating = .init(ctx.allocator);
    defer out.deinit();
    render(&out.writer, input) catch return error.OutOfMemory;
    return .{ .success = try out.toOwnedSlice() };
}

fn render(writer: *std.Io.Writer, input: *const Input) std.Io.Writer.Error!void {
    var done: usize = 0;
    for (input.steps) |step| done += @intFromBool(step.status == .completed);
    try writer.print("Plan updated: {d}/{d} done\n", .{ done, input.steps.len });
    if (input.explanation) |text| try writer.print("{f}\n", .{text_utils.terminalSafe(text)});
    for (input.steps) |step| {
        const mark = switch (step.status) {
            .completed => "[x]",
            .in_progress => "[>]",
            .pending => "[ ]",
        };
        try writer.print("{s} {f}\n", .{ mark, text_utils.terminalSafe(step.text) });
    }
    if (done == input.steps.len) {
        try writer.writeAll("Every step is done.\n");
    } else {
        var any_active = false;
        for (input.steps) |step| any_active = any_active or step.status == .in_progress;
        if (!any_active) try writer.writeAll("No step is in_progress; mark the one you start next.\n");
    }
}

/// update_plan changes nothing outside the conversation.
pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return true;
}

pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return false;
}

fn run(args_json: []const u8) !tool_dispatch.ToolResult {
    const alloc = std.testing.allocator;
    const ctx = tool_dispatch.DispatchContext{ .allocator = alloc, .scratch_allocator = alloc };
    switch (try decode(ctx, args_json)) {
        .failure => |body| return .{ .failure = body },
        .input => |input| {
            defer input.deinit(alloc);
            return call(ctx, input);
        },
    }
}

test "update_plan shows the plan as a checklist with progress" {
    const result = try run(
        \\{"explanation":"Fix the Windows path bug","plan":[
        \\{"step":"Reproduce on Windows","status":"completed"},
        \\{"step":" Patch pathing.zig ","status":"in_progress"},
        \\{"step":"Add a test","status":"pending"}]}
    );
    defer result.deinit(std.testing.allocator);
    try std.testing.expectEqualStrings(
        \\Plan updated: 1/3 done
        \\Fix the Windows path bug
        \\[x] Reproduce on Windows
        \\[>] Patch pathing.zig
        \\[ ] Add a test
        \\
    , result.success);
}

test "update_plan notes a finished plan and an idle one" {
    const finished = try run("{\"plan\":[{\"step\":\"a\",\"status\":\"completed\"}]}");
    defer finished.deinit(std.testing.allocator);
    try std.testing.expectEqualStrings("Plan updated: 1/1 done\n[x] a\nEvery step is done.\n", finished.success);

    const idle = try run("{\"plan\":[{\"step\":\"a\",\"status\":\"completed\"},{\"step\":\"b\",\"status\":\"pending\"}]}");
    defer idle.deinit(std.testing.allocator);
    try std.testing.expect(std.mem.endsWith(u8, idle.success, "No step is in_progress; mark the one you start next.\n"));
}

test "update_plan refuses malformed plans with readable reasons" {
    const cases = [_]struct { []const u8, []const u8 }{
        .{ "{}", "update_plan requires array field \"plan\"" },
        .{ "{\"plan\":[]}", "update_plan field \"plan\" must list at least one step" },
        .{ "{\"plan\":[{\"step\":\"a\",\"status\":\"done\"}]}", "update_plan step 1 \"status\" must be pending, in_progress, or completed" },
        .{ "{\"plan\":[{\"step\":\"  \",\"status\":\"pending\"}]}", "update_plan step 1 needs a non-empty \"step\" string" },
        .{ "{\"plan\":[{\"step\":\"a\",\"status\":\"in_progress\"},{\"step\":\"b\",\"status\":\"in_progress\"}]}", "update_plan allows at most one step in_progress at a time; 2 are" },
        .{ "{\"plan\":\"a, b\"}", "update_plan field \"plan\" must be an array of {step, status}" },
        .{ "not json", "update_plan arguments must be valid JSON" },
    };
    for (cases) |case| {
        const result = try run(case[0]);
        defer result.deinit(std.testing.allocator);
        try std.testing.expectEqualStrings(case[1], result.failure);
    }
}
