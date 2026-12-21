const std = @import("std");
const file_mutation_contract = @import("../../core/tooling/file_mutation_contract.zig");
const tool_dispatch = @import("../../core/tooling/tool_dispatch.zig");
const tool_args = @import("../../core/tooling/tool_args.zig");
const tool_repair = @import("../../core/tool_repair/tool_repair.zig");
const testing_allocator = @import("../../core/shared/testing_allocator.zig");
const text_utils = @import("../../core/shared/text_utils.zig");

const Allocator = std.mem.Allocator;
const max_content_bytes: usize = 4 * 1024 * 1024;

/// Typed input for the core edit_file tool.
pub const Input = struct {
    path: []u8,
    old_string: []u8,
    new_string: []u8,
    replace_all: bool = false,
    edits: []file_mutation_contract.EditReplacement = &.{},

    pub fn deinit(self: *Input, alloc: Allocator) void {
        alloc.free(self.path);
        if (self.old_string.len > 0) alloc.free(self.old_string);
        if (self.new_string.len > 0) alloc.free(self.new_string);
        for (self.edits) |item| {
            alloc.free(item.old_string);
            alloc.free(item.new_string);
        }
        if (self.edits.len > 0) alloc.free(self.edits);
        self.* = .{ .path = &.{}, .old_string = &.{}, .new_string = &.{}, .replace_all = false, .edits = &.{} };
    }
};

/// Decodes edit_file JSON into an owned Input released by ToolInput.deinit.
pub fn decode(
    ctx: tool_dispatch.DispatchContext,
    args_json: []const u8,
) tool_dispatch.DispatchError!tool_dispatch.DecodeResult {
    var args: tool_args.ArgsDecoder = .{ .alloc = ctx.allocator, .scratch = ctx.scratch_allocator, .tool = "edit_file" };
    var parsed = args.parse(args_json) catch |err| return .{ .failure = try args.takeFailure(err) };
    defer parsed.deinit();
    const obj = parsed.value.object;
    const path = args.requiredString(obj, "path") catch |err| return .{ .failure = try args.takeFailure(err) };

    // An empty list beside a single replacement is a placeholder for it.
    const single = if (obj.get("old_string")) |old| old == .string and old.string.len != 0 else false;
    const placeholder = if (obj.get("edits")) |value| single and value == .array and value.array.items.len == 0 else false;
    if (!placeholder) if (obj.get("edits")) |edits_val| {
        // Running only the list would drop the other replacement and still report success.
        if (single) {
            return .{ .failure = try ctx.allocator.dupe(u8, "edit_file takes either old_string and new_string, or edits, not both. Put every replacement in edits.") };
        }
        if (edits_val != .array or edits_val.array.items.len == 0) {
            return .{ .failure = try ctx.allocator.dupe(u8, "edit_file field \"edits\" must be a non-empty array") };
        }
        if (edits_val.array.items.len > 64) {
            return .{ .failure = try ctx.allocator.dupe(u8, "edit_file field \"edits\" supports at most 64 replacements per call") };
        }
        var items = try ctx.allocator.alloc(file_mutation_contract.EditReplacement, edits_val.array.items.len);
        var filled: usize = 0;
        var committed = false;
        defer if (!committed) {
            for (items[0..filled]) |item| {
                ctx.allocator.free(item.old_string);
                ctx.allocator.free(item.new_string);
            }
            ctx.allocator.free(items);
        };
        for (edits_val.array.items, 0..) |entry, idx| {
            if (entry != .object) {
                return .{ .failure = try ctx.allocator.dupe(u8, "edit_file each entry in \"edits\" must be an object") };
            }
            const item_old = args.requiredString(entry.object, "old_string") catch |err| return .{ .failure = try args.takeFailure(err) };
            const item_new = args.requiredString(entry.object, "new_string") catch |err| return .{ .failure = try args.takeFailure(err) };
            const item_all = if (entry.object.get("replace_all")) |ra| switch (ra) {
                .bool => |b| b,
                else => return .{ .failure = try ctx.allocator.dupe(u8, "edit_file field \"replace_all\" must be a boolean") },
            } else false;
            const dup_old = try ctx.allocator.dupe(u8, item_old);
            errdefer ctx.allocator.free(dup_old);
            const dup_new = try ctx.allocator.dupe(u8, item_new);
            items[idx] = .{ .old_string = dup_old, .new_string = dup_new, .replace_all = item_all };
            filled += 1;
        }
        const input = try ctx.allocator.create(Input);
        errdefer ctx.allocator.destroy(input);
        const owned_path = try ctx.allocator.dupe(u8, path);
        input.* = .{
            .path = owned_path,
            .old_string = &.{},
            .new_string = &.{},
            .replace_all = false,
            .edits = items,
        };
        committed = true;
        return .{ .input = .{ .ptr = input, .deinit_fn = inputDeinit } };
    };

    const old = args.requiredString(obj, "old_string") catch |err| return .{ .failure = try args.takeFailure(err) };
    const new = args.requiredString(obj, "new_string") catch |err| return .{ .failure = try args.takeFailure(err) };
    const replace_all = if (obj.get("replace_all")) |ra| switch (ra) {
        .bool => |b| b,
        else => return .{ .failure = try ctx.allocator.dupe(u8, "edit_file field \"replace_all\" must be a boolean") },
    } else false;

    const input = try ctx.allocator.create(Input);
    errdefer ctx.allocator.destroy(input);
    const owned_path = try ctx.allocator.dupe(u8, path);
    errdefer ctx.allocator.free(owned_path);
    const owned_old = try ctx.allocator.dupe(u8, old);
    errdefer ctx.allocator.free(owned_old);
    const owned_new = try ctx.allocator.dupe(u8, new);
    errdefer ctx.allocator.free(owned_new);
    input.* = .{
        .path = owned_path,
        .old_string = owned_old,
        .new_string = owned_new,
        .replace_all = replace_all,
        .edits = &.{},
    };
    return .{ .input = .{ .ptr = input, .deinit_fn = inputDeinit } };
}

/// Repairs the items of `edits` as the shared layer repairs the flat fields.
pub const input_rules: tool_repair.ToolRules = .{ .repair_fn = repairEdits };

const item_contract: tool_repair.Contract = .{ .fields = &.{
    .{ .name = "old_string", .expected = .string, .required = true },
    .{ .name = "new_string", .expected = .string, .required = true },
    .{ .name = "replace_all", .expected = .boolean },
} };

fn repairEdits(_: ?*const anyopaque, arena: Allocator, object: *std.json.ObjectMap) Allocator.Error!?[]const u8 {
    const edits = object.getPtr("edits") orelse return null;
    if (edits.* != .array) return null;
    var changed = false;
    for (edits.array.items) |*item| {
        if (item.* != .object) continue;
        if (try tool_repair.repairItem(arena, item_contract, &item.object)) changed = true;
    }
    return if (changed) "edits" else null;
}

fn inputDeinit(ptr: *anyopaque, alloc: Allocator) void {
    const input: *Input = @ptrCast(@alignCast(ptr));
    input.deinit(alloc);
    alloc.destroy(input);
}

pub fn takeFileMutationInput(
    tool_input: tool_dispatch.ToolInput,
    alloc: Allocator,
) file_mutation_contract.FileMutationInput {
    const input = tool_input.as(Input);
    const moved = file_mutation_contract.EditInput{
        .path = input.path,
        .old_string = input.old_string,
        .new_string = input.new_string,
        .replace_all = input.replace_all,
        .edits = input.edits,
    };
    alloc.destroy(input);
    return .{ .edit = moved };
}

pub fn validate(
    ctx: tool_dispatch.DispatchContext,
    tool_input: tool_dispatch.ToolInput,
) tool_dispatch.DispatchError!?[]u8 {
    const input = tool_input.as(Input);
    if (input.path.len > std.Io.Dir.max_path_bytes) {
        return try ctx.allocator.dupe(
            u8,
            "file mutation preparation failed: path exceeds the preparation limit",
        );
    }
    if (input.old_string.len > max_content_bytes) {
        return try ctx.allocator.dupe(
            u8,
            "edit_file failed: old_string exceeds the 4 MiB preparation limit",
        );
    }
    if (input.new_string.len > max_content_bytes) {
        return try ctx.allocator.dupe(
            u8,
            "edit_file failed: new_string exceeds the 4 MiB preparation limit",
        );
    }
    for (input.edits) |item| {
        if (item.old_string.len > max_content_bytes) {
            return try ctx.allocator.dupe(u8, "edit_file failed: old_string exceeds the 4 MiB preparation limit");
        }
        if (item.new_string.len > max_content_bytes) {
            return try ctx.allocator.dupe(u8, "edit_file failed: new_string exceeds the 4 MiB preparation limit");
        }
    }
    return null;
}

pub fn call(
    ctx: tool_dispatch.DispatchContext,
    _: tool_dispatch.ToolInput,
) tool_dispatch.DispatchError!tool_dispatch.ToolResult {
    return .{ .failure = try ctx.allocator.dupe(
        u8,
        "edit_file execution requires canonical tool runtime authorization",
    ) };
}

/// Reports that edit_file mutates filesystem state.
pub fn readsOnly(_: tool_dispatch.ToolInput) bool {
    return false;
}

/// Reports that edit_file can destroy prior file content.
pub fn isIrreversible(_: tool_dispatch.ToolInput) bool {
    return true;
}

fn noopInputDeinit(_: *anyopaque, _: Allocator) void {}

test "edit_file decode parses its arguments in the scratch allocator and leaves only the input in the turn" {
    const arguments = "{\"path\":\"notes.txt\",\"old_string\":\"old\",\"new_string\":\"new\",\"pad\":[" ++ text_utils.repeat("1,", 16 * 1024) ++ "0]}";
    var turn: testing_allocator.TurnArena = .init();
    defer turn.deinit();
    const input = switch (try decode(.{ .allocator = turn.allocator(), .scratch_allocator = std.testing.allocator }, arguments)) {
        .input => |value| value.as(Input),
        .failure => return error.TestUnexpectedResult,
    };
    try std.testing.expectEqualStrings("notes.txt", input.path);
    try std.testing.expectEqualStrings("old", input.old_string);
    try std.testing.expectEqualStrings("new", input.new_string);
    try std.testing.expect(turn.requested_bytes < 4096);
}

test "edit_file decodes invalid argument shapes as failures" {
    const cases = [_]struct {
        json: []const u8,
        reason: []const u8,
    }{
        .{ .json = "{", .reason = "edit_file arguments must be valid JSON" },
        .{ .json = "[]", .reason = "edit_file arguments must be an object" },
        .{ .json = "{\"old_string\":\"a\",\"new_string\":\"b\"}", .reason = "edit_file requires string field \"path\"" },
        .{ .json = "{\"path\":1,\"old_string\":\"a\",\"new_string\":\"b\"}", .reason = "edit_file field \"path\" must be a string" },
        .{ .json = "{\"path\":\"/tmp/x\",\"new_string\":\"b\"}", .reason = "edit_file requires string field \"old_string\"" },
        .{ .json = "{\"path\":\"/tmp/x\",\"old_string\":1,\"new_string\":\"b\"}", .reason = "edit_file field \"old_string\" must be a string" },
        .{ .json = "{\"path\":\"/tmp/x\",\"old_string\":\"a\"}", .reason = "edit_file requires string field \"new_string\"" },
        .{ .json = "{\"path\":\"/tmp/x\",\"old_string\":\"a\",\"new_string\":1}", .reason = "edit_file field \"new_string\" must be a string" },
    };

    for (cases) |case| {
        const decoded = try decode(
            .{ .allocator = std.testing.allocator },
            case.json,
        );
        switch (decoded) {
            .failure => |reason| {
                defer std.testing.allocator.free(reason);
                try std.testing.expectEqualStrings(case.reason, reason);
            },
            .input => |input| {
                input.deinit(std.testing.allocator);
                return error.TestExpectedDecodeFailure;
            },
        }
    }
}

test "edit_file decodes owned typed input" {
    const decoded = try decode(
        .{ .allocator = std.testing.allocator },
        "{\"path\":\"file.txt\",\"old_string\":\"old\",\"new_string\":\"new\"}",
    );
    const erased = switch (decoded) {
        .input => |input| input,
        .failure => |reason| {
            defer std.testing.allocator.free(reason);
            return error.TestExpectedDecodedInput;
        },
    };
    defer erased.deinit(std.testing.allocator);
    const input = erased.as(Input);
    try std.testing.expectEqualStrings("file.txt", input.path);
    try std.testing.expectEqualStrings("old", input.old_string);
    try std.testing.expectEqualStrings("new", input.new_string);
    try std.testing.expect(
        try validate(.{ .allocator = std.testing.allocator }, erased) == null,
    );
}

test "edit_file validation enforces independent preparation limits" {
    const alloc = std.testing.allocator;
    const oversized_path = try alloc.alloc(u8, std.Io.Dir.max_path_bytes + 1);
    defer alloc.free(oversized_path);
    @memset(oversized_path, 'p');
    const oversized_value = try alloc.alloc(u8, 4 * 1024 * 1024 + 1);
    defer alloc.free(oversized_value);
    @memset(oversized_value, 'x');

    const cases = [_]struct {
        input: Input,
        reason: []const u8,
    }{
        .{
            .input = .{
                .path = oversized_path,
                .old_string = @constCast("old"),
                .new_string = @constCast("new"),
            },
            .reason = "file mutation preparation failed: path exceeds the preparation limit",
        },
        .{
            .input = .{
                .path = @constCast("file.txt"),
                .old_string = oversized_value,
                .new_string = @constCast("new"),
            },
            .reason = "edit_file failed: old_string exceeds the 4 MiB preparation limit",
        },
        .{
            .input = .{
                .path = @constCast("file.txt"),
                .old_string = @constCast("old"),
                .new_string = oversized_value,
            },
            .reason = "edit_file failed: new_string exceeds the 4 MiB preparation limit",
        },
    };

    for (cases) |case| {
        var input = case.input;
        const erased = tool_dispatch.ToolInput{
            .ptr = &input,
            .deinit_fn = noopInputDeinit,
        };
        const reason = try validate(.{ .allocator = alloc }, erased) orelse
            return error.TestExpectedValidationFailure;
        defer alloc.free(reason);
        try std.testing.expectEqualStrings(case.reason, reason);
    }
}
