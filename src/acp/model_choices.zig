//! The models the `model` config option offers: every model of every provider
//! the person is connected to, grouped by provider. A value is
//! `<provider>/<model>`; a bare model id still names a model of the session's
//! own provider.

const std = @import("std");
const jsonrpc = @import("jsonrpc.zig");
const host_target = @import("../core/hosts/target.zig");
const io_mod = @import("../core/shared/io.zig");
const model_provider = @import("../core/config/model_provider.zig");
const types = @import("../core/shared/types.zig");
const model_catalog = @import("../core/gateway/model_catalog.zig");
const configured_provider = @import("../core/config/configured_provider.zig");
const provider_catalog = @import("../core/auth/provider_catalog.zig");
const provider_picker_catalog = @import("../core/auth/provider_picker_catalog.zig");

const Allocator = std.mem.Allocator;
const ProviderId = model_provider.ProviderId;
const writeJsonStr = jsonrpc.writeJsonStr;

pub const connected_ttl_ms: i64 = 5 * 60 * 1000;
pub const disconnected_ttl_ms: i64 = 60 * 1000;

/// What the last look at one provider that is not the session's found.
pub const Peer = struct {
    provider: ProviderId,
    connected: bool,
    ids: [][]u8,
    fetched_ms: i64,
};

pub const Peers = struct {
    entries: std.ArrayList(Peer) = .empty,

    pub fn deinit(self: *Peers, alloc: Allocator) void {
        for (self.entries.items) |*peer| freeIds(alloc, peer.ids);
        self.entries.deinit(alloc);
    }

    pub fn find(self: *const Peers, provider: ProviderId) ?*const Peer {
        for (self.entries.items) |*peer| if (peer.provider.eql(provider)) return peer;
        return null;
    }

    pub fn fresh(self: *const Peers, provider: ProviderId, now_ms: i64) bool {
        const peer = self.find(provider) orelse return false;
        const ttl = if (peer.connected) connected_ttl_ms else disconnected_ttl_ms;
        return now_ms - peer.fetched_ms < ttl;
    }

    /// Returns whether the ids or the connection differ from what was held.
    pub fn put(
        self: *Peers,
        alloc: Allocator,
        provider: ProviderId,
        connected: bool,
        ids: []const []const u8,
        now_ms: i64,
    ) Allocator.Error!bool {
        const copy = try alloc.alloc([]u8, ids.len);
        var made: usize = 0;
        errdefer {
            for (copy[0..made]) |id| alloc.free(id);
            alloc.free(copy);
        }
        for (ids, 0..) |id, index| {
            copy[index] = try alloc.dupe(u8, id);
            made += 1;
        }
        for (self.entries.items) |*peer| {
            if (!peer.provider.eql(provider)) continue;
            const changed = peer.connected != connected or !sameIds(peer.ids, ids);
            freeIds(alloc, peer.ids);
            peer.ids = copy;
            peer.connected = connected;
            peer.fetched_ms = now_ms;
            return changed;
        }
        try self.entries.append(alloc, .{ .provider = provider, .connected = connected, .ids = copy, .fetched_ms = now_ms });
        return connected;
    }
};

fn freeIds(alloc: Allocator, ids: [][]u8) void {
    for (ids) |id| alloc.free(id);
    alloc.free(ids);
}

fn sameIds(held: []const []u8, ids: []const []const u8) bool {
    if (held.len != ids.len) return false;
    for (held, ids) |a, b| if (!std.mem.eql(u8, a, b)) return false;
    return true;
}

/// One provider's models in the option.
pub const Group = struct {
    provider: ProviderId,
    name: []const u8,
    ids: []const []const u8,
};

/// Whether the connection can be used without a helper or a prompt: no
/// credential needed, a helper that runs at request time, or its key variable set.
pub fn definitionConnected(definition: *const configured_provider.Definition) bool {
    return switch (definition.auth) {
        .none, .command => true,
        .bearer => |env| blk: {
            const value = io_mod.getenv(env) orelse break :blk false;
            break :blk std.mem.trim(u8, value, " \t\r\n").len > 0;
        },
    };
}

/// The model ids a connection declares, in the settings' order.
pub fn declaredIds(alloc: Allocator, definition: *const configured_provider.Definition) Allocator.Error![]const []const u8 {
    var ids: std.ArrayList([]const u8) = .empty;
    for (definition.model_metadata) |metadata| {
        if (metadata.id.len > 0) try ids.append(alloc, metadata.id);
    }
    return ids.toOwnedSlice(alloc);
}

/// Builds the groups for the option: the session's provider first with its
/// loaded models and the chosen model, then every other connected provider.
/// Everything is allocated from `arena`.
pub fn collect(
    arena: Allocator,
    peers: ?*const Peers,
    definitions: []const configured_provider.Definition,
    active: ProviderId,
    current_model: []const u8,
    active_catalog: ?[]const model_catalog.ModelCatalogEntry,
) Allocator.Error![]const Group {
    var groups: std.ArrayList(Group) = .empty;
    var wrote_active = false;
    if (comptime !host_target.is_wasm) {
        for (provider_picker_catalog.visible_providers) |id| {
            if (id.eql(active)) {
                try groups.append(arena, try activeGroup(arena, id, definitions, current_model, active_catalog));
                wrote_active = true;
            } else if (peers) |held| {
                const peer = held.find(id) orelse continue;
                if (!peer.connected or peer.ids.len == 0) continue;
                const ids = try arena.alloc([]const u8, peer.ids.len);
                for (peer.ids, ids) |source, *target| target.* = source;
                try groups.append(arena, .{ .provider = id, .name = provider_catalog.label(id), .ids = ids });
            }
        }
        for (definitions) |*definition| {
            const id = model_provider.parse(definition.id) orelse continue;
            if (id.eql(active)) {
                try groups.append(arena, try activeGroup(arena, id, definitions, current_model, active_catalog));
                wrote_active = true;
            } else if (definitionConnected(definition)) {
                const ids = try declaredIds(arena, definition);
                if (ids.len == 0) continue;
                try groups.append(arena, .{ .provider = id, .name = definition.id, .ids = ids });
            }
        }
    }
    if (!wrote_active) {
        const front = try activeGroup(arena, active, definitions, current_model, active_catalog);
        try groups.insert(arena, 0, front);
    }
    return groups.toOwnedSlice(arena);
}

fn activeGroup(
    arena: Allocator,
    provider: ProviderId,
    definitions: []const configured_provider.Definition,
    current_model: []const u8,
    catalog: ?[]const model_catalog.ModelCatalogEntry,
) Allocator.Error!Group {
    var ids: std.ArrayList([]const u8) = .empty;
    var name: []const u8 = provider_catalog.label(provider);
    if (provider == .configured) {
        for (definitions) |*definition| {
            if (!std.mem.eql(u8, definition.id, provider.label())) continue;
            name = definition.id;
            try ids.appendSlice(arena, try declaredIds(arena, definition));
        }
        name = try arena.dupe(u8, provider.label());
    }
    for (catalog orelse &.{}) |entry| {
        if (!contains(ids.items, entry.id)) try ids.append(arena, entry.id);
    }
    if (current_model.len > 0 and !contains(ids.items, current_model)) try ids.append(arena, current_model);
    return .{ .provider = provider, .name = name, .ids = try ids.toOwnedSlice(arena) };
}

fn contains(ids: []const []const u8, id: []const u8) bool {
    for (ids) |held| if (std.mem.eql(u8, held, id)) return true;
    return false;
}

/// What a `model` option value names.
pub const Resolved = struct {
    /// Null: the model belongs to the session's own provider.
    provider: ?ProviderId,
    model: []const u8,
};

/// Reads `value` as `<provider>/<model>` when its first segment names a
/// provider in `groups` other than `active`, unless the whole value is a model
/// of the session's own provider (a Gateway id such as `google/gemini-2.5-pro`).
/// Whether any listed group offers `value` as one of its model ids.
pub fn isListed(groups: []const Group, value: []const u8) bool {
    for (groups) |group| if (contains(group.ids, value)) return true;
    return false;
}

pub fn resolve(groups: []const Group, active: ProviderId, value: []const u8) Resolved {
    const slash = std.mem.findScalar(u8, value, '/') orelse return .{ .provider = null, .model = value };
    const prefix = value[0..slash];
    const rest = value[slash + 1 ..];
    if (rest.len == 0) return .{ .provider = null, .model = value };
    for (groups) |group| {
        if (!std.mem.eql(u8, group.provider.label(), prefix)) continue;
        if (group.provider.eql(active)) return .{ .provider = null, .model = rest };
        for (groups) |own| {
            if (own.provider.eql(active) and contains(own.ids, value)) return .{ .provider = null, .model = value };
        }
        return .{ .provider = group.provider, .model = rest };
    }
    return .{ .provider = null, .model = value };
}

fn writeValue(w: *std.Io.Writer, scratch: *std.Io.Writer.Allocating, provider: ProviderId, id: []const u8) !void {
    scratch.clearRetainingCapacity();
    try scratch.writer.writeAll(provider.label());
    try scratch.writer.writeByte('/');
    try scratch.writer.writeAll(id);
    try writeJsonStr(scratch.written(), w);
}

/// Writes the `model` config option as grouped select options.
/// Looks up the reasoning efforts one listed model offers, so each model
/// option can carry its own levels.
pub const EffortLookup = struct {
    ctx: *anyopaque,
    get: *const fn (ctx: *anyopaque, provider: ProviderId, id: []const u8, out: *[types.ReasoningEffort.max_options]types.ReasoningEffort) usize,
};

pub fn writeOption(
    alloc: Allocator,
    w: *std.Io.Writer,
    active: ProviderId,
    current_model: []const u8,
    groups: []const Group,
) !void {
    return writeOptionWithEfforts(alloc, w, active, current_model, groups, null);
}

pub fn writeOptionWithEfforts(
    alloc: Allocator,
    w: *std.Io.Writer,
    active: ProviderId,
    current_model: []const u8,
    groups: []const Group,
    efforts: ?EffortLookup,
) !void {
    var scratch: std.Io.Writer.Allocating = .init(alloc);
    defer scratch.deinit();
    try w.writeAll("{\"id\":\"model\",\"name\":\"Model\",\"category\":\"model\",\"type\":\"select\",\"currentValue\":");
    try writeValue(w, &scratch, active, current_model);
    try w.writeAll(",\"options\":[");
    for (groups, 0..) |group, group_index| {
        if (group_index > 0) try w.writeAll(",");
        try w.writeAll("{\"group\":");
        try writeJsonStr(group.provider.label(), w);
        try w.writeAll(",\"name\":");
        try writeJsonStr(group.name, w);
        try w.writeAll(",\"options\":[");
        for (group.ids, 0..) |id, index| {
            if (index > 0) try w.writeAll(",");
            try w.writeAll("{\"value\":");
            try writeValue(w, &scratch, group.provider, id);
            try w.writeAll(",\"name\":");
            try writeJsonStr(id, w);
            if (efforts) |lookup| {
                var buffer: [types.ReasoningEffort.max_options]types.ReasoningEffort = undefined;
                const count = lookup.get(lookup.ctx, group.provider, id, &buffer);
                if (count > 0) try w.writeAll(",\"_meta\":{\"vouy\":{\"efforts\":[");
                for (buffer[0..count], 0..) |effort, effort_index| {
                    if (effort_index > 0) try w.writeAll(",");
                    try w.writeAll("{\"value\":");
                    try writeJsonStr(effort.label(), w);
                    try w.writeAll(",\"name\":");
                    try writeJsonStr(effort.displayLabel(), w);
                    try w.writeAll("}");
                }
                if (count > 0) try w.writeAll("]}}");
            }
            try w.writeAll("}");
        }
        try w.writeAll("]}");
    }
    try w.writeAll("]}");
}

fn testGroup(provider: ProviderId, name: []const u8, ids: []const []const u8) Group {
    return .{ .provider = provider, .name = name, .ids = ids };
}

test "model option groups every connected provider and prefixes each value" {
    const alloc = std.testing.allocator;
    const groups = [_]Group{
        testGroup(.codex, "Codex subscription", &.{ "gpt-6-luna", "gpt-5.6-luna" }),
        testGroup(model_provider.parse("deepseek").?, "deepseek", &.{"deepseek-chat"}),
    };
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    try writeOption(alloc, &out.writer, .codex, "gpt-6-luna", &groups);
    const parsed = try std.json.parseFromSlice(std.json.Value, alloc, out.written(), .{});
    defer parsed.deinit();
    const option = parsed.value.object;
    try std.testing.expectEqualStrings("model", option.get("category").?.string);
    try std.testing.expectEqualStrings("codex/gpt-6-luna", option.get("currentValue").?.string);
    const listed = option.get("options").?.array.items;
    try std.testing.expectEqual(@as(usize, 2), listed.len);
    try std.testing.expectEqualStrings("codex", listed[0].object.get("group").?.string);
    try std.testing.expectEqualStrings("Codex subscription", listed[0].object.get("name").?.string);
    const first = listed[0].object.get("options").?.array.items;
    try std.testing.expectEqualStrings("codex/gpt-5.6-luna", first[1].object.get("value").?.string);
    try std.testing.expectEqualStrings("gpt-5.6-luna", first[1].object.get("name").?.string);
    const second = listed[1].object.get("options").?.array.items;
    try std.testing.expectEqualStrings("deepseek/deepseek-chat", second[0].object.get("value").?.string);
}

test "collect lists the session's provider first and only connected peers" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var peers: Peers = .{};
    defer peers.deinit(std.testing.allocator);
    _ = try peers.put(std.testing.allocator, .grok, true, &.{"grok-4.7"}, 0);
    _ = try peers.put(std.testing.allocator, .google, false, &.{}, 0);
    const metadata = [_]configured_provider.ModelMetadata{ .{ .id = "local-a" }, .{ .id = "local-b" } };
    const definitions = [_]configured_provider.Definition{
        .{ .id = "local", .protocol = .@"openai-chat-completions", .base_url = "http://127.0.0.1:1", .auth = .none, .model_metadata = &metadata },
        .{ .id = "keyed", .protocol = .@"openai-chat-completions", .base_url = "http://127.0.0.1:2", .auth = .{ .bearer = "VOUY_TEST_KEY_THAT_IS_NOT_SET" }, .model_metadata = &metadata },
    };
    const groups = try collect(arena, &peers, &definitions, .codex, "gpt-6-luna", null);
    if (comptime host_target.is_wasm) return;
    try std.testing.expectEqual(@as(usize, 3), groups.len);
    try std.testing.expect(groups[0].provider.eql(.codex));
    try std.testing.expectEqualStrings("gpt-6-luna", groups[0].ids[0]);
    try std.testing.expect(groups[1].provider.eql(.grok));
    try std.testing.expectEqualStrings("local", groups[2].name);
    try std.testing.expectEqual(@as(usize, 2), groups[2].ids.len);
}

test "resolve reads a provider prefix and keeps bare ids on the session's provider" {
    const groups = [_]Group{
        testGroup(.gateway, "Gateway", &.{ "google/gemini-2.5-pro", "openai/gpt-4o" }),
        testGroup(.google, "Google", &.{"gemini-2.5-pro"}),
        testGroup(.codex, "Codex", &.{"gpt-6-luna"}),
    };
    const other = resolve(&groups, .gateway, "codex/gpt-6-luna");
    try std.testing.expect(other.provider.?.eql(.codex));
    try std.testing.expectEqualStrings("gpt-6-luna", other.model);

    const bare_gateway = resolve(&groups, .gateway, "google/gemini-2.5-pro");
    try std.testing.expect(bare_gateway.provider == null);
    try std.testing.expectEqualStrings("google/gemini-2.5-pro", bare_gateway.model);

    const own = resolve(&groups, .gateway, "gateway/openai/gpt-4o");
    try std.testing.expect(own.provider == null);
    try std.testing.expectEqualStrings("openai/gpt-4o", own.model);

    const plain = resolve(&groups, .codex, "gpt-6-luna");
    try std.testing.expect(plain.provider == null);
    try std.testing.expectEqualStrings("gpt-6-luna", plain.model);
}

test "peers report a change only when the models or the connection differ" {
    const alloc = std.testing.allocator;
    var peers: Peers = .{};
    defer peers.deinit(alloc);
    try std.testing.expect(try peers.put(alloc, .grok, true, &.{"a"}, 10));
    try std.testing.expect(!try peers.put(alloc, .grok, true, &.{"a"}, 20));
    try std.testing.expect(try peers.put(alloc, .grok, true, &.{ "a", "b" }, 30));
    try std.testing.expect(peers.fresh(.grok, 30 + connected_ttl_ms - 1));
    try std.testing.expect(!peers.fresh(.grok, 30 + connected_ttl_ms));
    try std.testing.expect(!peers.fresh(.codex, 0));
}
