//! Adaptive turn complexity router, six-tier effort execution policy,
//! per-turn fixed-request token cache, and read-only tool result cache.
//!
//! Primary goals:
//! 1. Prevent trivial conversational messages ("hi", "thanks", "hello") from
//!    shipping megabytes of coding-agent prompts, tool schemas, AGENTS.md,
//!    cold prompt-cache writes, background cache warmers, and extended thinking.
//! 2. Map Vouy's six user-facing effort levels (Low, Medium, High, Extra, Max,
//!    Ultracode) to concrete backend behavior: wire reasoning effort, step
//!    budgets, planning/verification overlays, and multi-agent orchestration.
//! 3. Eliminate redundant fixed-request re-serialization and duplicate
//!    read-only tool calls within a turn.

const std = @import("std");
const types = @import("../../shared/types.zig");
const model_capabilities = @import("../../config/model_capabilities.zig");

pub const TurnMode = enum {
    trivial_chat,
    standard,
};

pub const EffortTier = enum {
    low,
    medium,
    high,
    extra,
    max,
    ultracode,
    auto,

    pub fn parse(effort: types.ReasoningEffort) EffortTier {
        if (effort.isDefault()) return .auto;
        const label = effort.label();
        if (std.ascii.eqlIgnoreCase(label, "none") or
            std.ascii.eqlIgnoreCase(label, "minimal") or
            std.ascii.eqlIgnoreCase(label, "low") or
            std.ascii.eqlIgnoreCase(label, "instant"))
        {
            return .low;
        }
        if (std.ascii.eqlIgnoreCase(label, "medium") or
            std.ascii.eqlIgnoreCase(label, "med") or
            std.ascii.eqlIgnoreCase(label, "balanced"))
        {
            return .medium;
        }
        if (std.ascii.eqlIgnoreCase(label, "high")) {
            return .high;
        }
        if (std.ascii.eqlIgnoreCase(label, "extra") or
            std.ascii.eqlIgnoreCase(label, "xhigh") or
            std.ascii.eqlIgnoreCase(label, "extra_high") or
            std.ascii.eqlIgnoreCase(label, "extra-high"))
        {
            return .extra;
        }
        if (std.ascii.eqlIgnoreCase(label, "max")) {
            return .max;
        }
        if (std.ascii.eqlIgnoreCase(label, "ultracode") or
            std.ascii.eqlIgnoreCase(label, "ultra") or
            std.ascii.eqlIgnoreCase(label, "swarm"))
        {
            return .ultracode;
        }
        return .auto;
    }

    pub fn canonicalName(self: EffortTier) []const u8 {
        return switch (self) {
            .low => "low",
            .medium => "medium",
            .high => "high",
            .extra => "extra",
            .max => "max",
            .ultracode => "ultracode",
            .auto => "auto",
        };
    }

    /// Concrete backend step budget adjusted by effort tier.
    /// `base_limit == 0` means unlimited in Vouy's agent_steps convention —
    /// NEVER artificially cap an unlimited session on any effort level.
    pub fn effectiveStepLimit(self: EffortTier, base_limit: usize) usize {
        if (base_limit == 0) return 0;
        return switch (self) {
            .low => base_limit,
            .medium => base_limit,
            .high => @max(base_limit, 48),
            .extra => @max(base_limit, 72),
            .max => @max(base_limit, 112),
            .ultracode => @max(base_limit, 180),
            .auto => base_limit,
        };
    }

    /// Whether the agent should verify builds/tests before completing mutating work.
    pub fn requiresVerification(self: EffortTier) bool {
        return switch (self) {
            .high, .extra, .max, .ultracode => true,
            .low, .medium, .auto => false,
        };
    }

    /// Whether multi-agent / Crew delegation is actively encouraged.
    pub fn enablesOrchestration(self: EffortTier) bool {
        return switch (self) {
            .extra, .max, .ultracode => true,
            else => false,
        };
    }

    /// Compact runtime behavioral overlay that keeps reasoning tight and
    /// proportional to task size so simple apps finish fast instead of
    /// sprawling into 20-minute over-engineered rewrites.
    pub fn runtimeGuidance(self: EffortTier) ?[]const u8 {
        return switch (self) {
            .low => "[Effort: Low] Be fast, minimal, and direct. Write clean, compact code without unnecessary probe scripts or extra files, and finish immediately once it works.",
            .medium, .auto => "[Execution] Match your scope to the request — keep simple apps concise and fast to build instead of over-engineering thousands of lines or running redundant probe scripts. Keep thinking brief, batch independent tool calls, write each file cleanly once, and verify once.",
            .high => "[Effort: High] Stay focused and avoid over-engineering or circular thinking. Batch reads/searches in parallel, write clean targeted edits without endless re-edits, and verify with a single focused build or test run.",
            .extra => "[Effort: Extra] Plan once into clean phases proportional to task size, parallelize independent reads/searches, write clean edits without churning the same files repeatedly, and verify with builds/tests before finishing.",
            .max => "[Effort: Max] Plan cleanly once, execute end-to-end with high momentum, avoid redundant probe scripts or re-reading unchanged files, recover automatically from errors, and verify before finishing.",
            .ultracode => "[Effort: Ultracode] Autonomous engineering mode: decompose large work once, parallelize independent exploration and implementation via subagents or crew_delegate without duplicating work, keep reasoning tight and action-focused, avoid unnecessary boilerplate, and verify builds and tests before completing.",
        };
    }
};

pub const trivial_system_prompt: []const u8 =
    "You are Vouy, a fast, helpful autonomous AI coding and workspace assistant. " ++
    "Reply naturally and concisely to this brief conversational message. " ++
    "Do not invent tool runs or fake file edits. If the user asks for code, files, commands, or workspace work next, full agent tools activate automatically.";

pub const trivial_max_output_tokens: u32 = 512;

pub const TurnClassificationInput = struct {
    prompt: []const u8,
    is_root_agent: bool,
    history_has_tools: bool,
    has_images: bool,
    has_attached_files: bool,
    is_resumed: bool,
    fast_path_enabled: bool = true,
};

pub fn isTrivialFastPathEnvEnabled() bool {
    return envBoolDefaultTrue("VOUY_TRIVIAL_FAST_PATH");
}

pub fn isPromptCachingEnvEnabled() bool {
    return envBoolDefaultTrue("VOUY_PROMPT_CACHING");
}

pub fn isCacheWarmingEnvEnabled() bool {
    return envBoolDefaultTrue("VOUY_CACHE_WARMING");
}

fn envBoolDefaultTrue(name: [:0]const u8) bool {
    const raw = std.c.getenv(name) orelse return true;
    const slice = std.mem.span(raw);
    if (slice.len == 0) return true;
    return !(std.mem.eql(u8, slice, "0") or
        std.ascii.eqlIgnoreCase(slice, "false") or
        std.ascii.eqlIgnoreCase(slice, "off") or
        std.ascii.eqlIgnoreCase(slice, "no"));
}

/// Conservative classifier that detects brief greetings, pleasantries, and
/// simple conversational check-ins so Vouy never burns dollars of coding-agent
/// context on `"hi"`. Any technical cue, path, code marker, URL, attachment,
/// or active tool history immediately takes the full `.standard` agent path.
pub fn classifyTurn(input: TurnClassificationInput) TurnMode {
    if (!input.fast_path_enabled) return .standard;
    if (!input.is_root_agent) return .standard;
    if (input.history_has_tools) return .standard;
    if (input.has_images or input.has_attached_files) return .standard;
    if (input.is_resumed) return .standard;

    const trimmed = std.mem.trim(u8, input.prompt, " \t\r\n");
    if (trimmed.len == 0 or trimmed.len > 80) return .standard;

    // Any code/path/flag/symbol cue immediately disables the trivial fast-path.
    for (trimmed) |ch| {
        if (ch == '/' or ch == '\\' or ch == '`' or ch == '{' or ch == '}' or
            ch == '[' or ch == ']' or ch == '(' or ch == ')' or ch == '$' or
            ch == '=' or ch == '<' or ch == '>' or ch == '@' or ch == '#' or
            ch == '|' or ch == ';' or ch == '\n')
        {
            return .standard;
        }
    }

    var norm_buf: [96]u8 = undefined;
    const normalized = normalizeConversational(trimmed, &norm_buf);
    if (normalized.len == 0) return .standard;

    const exact_matches = [_][]const u8{
        "hi",
        "hey",
        "hello",
        "yo",
        "sup",
        "hola",
        "bonjour",
        "salut",
        "salam",
        "marhaba",
        "hi there",
        "hey there",
        "hello there",
        "hi vouy",
        "hey vouy",
        "hello vouy",
        "good morning",
        "good afternoon",
        "good evening",
        "good night",
        "gm",
        "gn",
        "how are you",
        "how are you doing",
        "how r u",
        "whats up",
        "what is up",
        "hows it going",
        "how is it going",
        "thanks",
        "thank you",
        "thank you so much",
        "thx",
        "ty",
        "ok",
        "okay",
        "k",
        "cool",
        "nice",
        "great",
        "awesome",
        "got it",
        "sounds good",
        "makes sense",
        "are you there",
        "u there",
        "you there",
        "bye",
        "goodbye",
        "see ya",
        "see you",
    };

    for (exact_matches) |candidate| {
        if (std.mem.eql(u8, normalized, candidate)) return .trivial_chat;
    }

    // Short greeting prefix ("hi ...", "hey ...", "hello ...") only if
    // it contains zero task/engineering verbs or nouns.
    if (normalized.len <= 48 and
        (std.mem.startsWith(u8, normalized, "hi ") or
            std.mem.startsWith(u8, normalized, "hey ") or
            std.mem.startsWith(u8, normalized, "hello ")))
    {
        if (!containsTaskCue(normalized)) return .trivial_chat;
    }

    return .standard;
}

fn normalizeConversational(input: []const u8, buf: []u8) []const u8 {
    var len: usize = 0;
    var prev_space = true;
    for (input) |raw| {
        if (std.ascii.isAlphanumeric(raw)) {
            if (len >= buf.len) break;
            buf[len] = std.ascii.toLower(raw);
            len += 1;
            prev_space = false;
        } else if (raw == '\'' or raw == '!' or raw == '?' or raw == '.' or raw == ',' or raw == '-') {
            // Strip punctuation; keep word separation if needed via whitespace.
            if (raw == '-') {
                if (!prev_space and len < buf.len) {
                    buf[len] = ' ';
                    len += 1;
                    prev_space = true;
                }
            }
        } else if (std.ascii.isWhitespace(raw)) {
            if (!prev_space and len < buf.len) {
                buf[len] = ' ';
                len += 1;
                prev_space = true;
            }
        }
    }
    while (len > 0 and buf[len - 1] == ' ') len -= 1;
    return buf[0..len];
}

fn containsTaskCue(normalized: []const u8) bool {
    const task_words = [_][]const u8{
        "fix",       "bug",       "code",     "file",      "files",
        "run",       "build",     "test",     "tests",     "edit",
        "create",    "make",      "write",    "delete",    "remove",
        "check",     "search",    "read",     "open",      "install",
        "deploy",    "git",       "commit",   "push",      "pull",
        "sql",       "api",       "app",      "repo",      "project",
        "src",       "crew",      "folio",    "browser",   "screen",
        "click",     "summarize", "analyze",  "explain",   "refactor",
        "debug",     "implement", "upgrade",  "update",    "add",
        "change",    "help",      "http",     "https",     "www",
        "server",    "database",  "error",    "crash",     "compile",
        "rust",      "zig",       "python",   "react",     "typescript",
        "script",    "command",   "terminal", "shell",     "docker",
    };
    var iter = std.mem.tokenizeScalar(u8, normalized, ' ');
    while (iter.next()) |word| {
        for (task_words) |cue| {
            if (std.mem.eql(u8, word, cue)) return true;
        }
    }
    return false;
}

/// Picks the cheapest supported reasoning effort for trivial conversational
/// turns so models with extended/adaptive thinking don't burn reasoning tokens
/// on `"hi"`.
pub fn lowestEffortForTrivial(capabilities: model_capabilities.Capabilities) types.ReasoningEffort {
    const listed = capabilities.reasoning_efforts.slice();
    if (listed.len == 0) return .auto;
    const preferred = [_][]const u8{ "none", "minimal", "low" };
    for (preferred) |want| {
        for (listed) |opt| {
            if (std.ascii.eqlIgnoreCase(opt.label(), want)) return opt;
        }
    }
    return listed[0];
}

/// Caches the fixed-overhead token measurement (`messages = &.{}`) across steps
/// in a turn so Vouy does not build and serialize a second full request on every
/// loop iteration when the route, instructions, and tool counts have not changed.
pub const FixedRequestTokenCache = struct {
    route_hash: u64 = 0,
    instructions_hash: u64 = 0,
    tool_count: usize = 0,
    cached_tokens: ?u64 = null,

    pub fn fingerprint(route: []const u8, instructions: []const types.ChatMessage, tool_count: usize) struct { route: u64, instructions: u64, tools: usize } {
        var rh = std.hash.Wyhash.init(0x564f5559);
        rh.update(route);
        var ih = std.hash.Wyhash.init(0x494e5354);
        for (instructions) |msg| {
            ih.update(@tagName(msg.role));
            if (msg.content) |content| ih.update(content);
            ih.update(&.{0xff});
        }
        return .{ .route = rh.final(), .instructions = ih.final(), .tools = tool_count };
    }

    pub fn get(self: *const FixedRequestTokenCache, route: []const u8, instructions: []const types.ChatMessage, tool_count: usize) ?u64 {
        const fp = fingerprint(route, instructions, tool_count);
        if (self.cached_tokens != null and
            self.route_hash == fp.route and
            self.instructions_hash == fp.instructions and
            self.tool_count == fp.tools)
        {
            return self.cached_tokens;
        }
        return null;
    }

    pub fn put(self: *FixedRequestTokenCache, route: []const u8, instructions: []const types.ChatMessage, tool_count: usize, tokens: ?u64) void {
        const fp = fingerprint(route, instructions, tool_count);
        self.route_hash = fp.route;
        self.instructions_hash = fp.instructions;
        self.tool_count = fp.tools;
        self.cached_tokens = tokens;
    }
};

/// Lightweight per-turn deduplication cache for pure read-only workspace tools.
/// Automatically cleared whenever any mutating tool runs so stale reads are
/// never served after an edit, write, or shell command.
pub const ReadOnlyToolCache = struct {
    const Entry = struct {
        key: u64,
        output: []const u8,
    };

    entries: std.ArrayList(Entry) = .empty,
    hits: usize = 0,
    saved_bytes: usize = 0,

    pub fn deinit(self: *ReadOnlyToolCache, alloc: std.mem.Allocator) void {
        self.entries.deinit(alloc);
    }

    pub fn isReadOnlyTool(name: []const u8) bool {
        return std.mem.eql(u8, name, "read_file") or
            std.mem.eql(u8, name, "glob_files") or
            std.mem.eql(u8, name, "grep_files");
    }

    pub fn isMutatingTool(name: []const u8) bool {
        return std.mem.eql(u8, name, "edit_file") or
            std.mem.eql(u8, name, "write_file") or
            std.mem.eql(u8, name, "shell") or
            std.mem.eql(u8, name, "bg_task") or
            std.mem.eql(u8, name, "computer_use") or
            std.mem.eql(u8, name, "crew_delegate");
    }

    fn hashKey(name: []const u8, args: []const u8) u64 {
        var h = std.hash.Wyhash.init(0x52454144);
        h.update(name);
        h.update(&.{0});
        h.update(args);
        return h.final();
    }

    pub fn lookup(self: *ReadOnlyToolCache, name: []const u8, args: []const u8) ?[]const u8 {
        if (!isReadOnlyTool(name)) return null;
        const key = hashKey(name, args);
        for (self.entries.items) |entry| {
            if (entry.key == key) {
                self.hits += 1;
                self.saved_bytes += entry.output.len;
                return entry.output;
            }
        }
        return null;
    }

    pub fn store(self: *ReadOnlyToolCache, alloc: std.mem.Allocator, name: []const u8, args: []const u8, output: []const u8) !void {
        if (!isReadOnlyTool(name)) return;
        // Keep cache bounded so memory stays predictable on giant turns.
        if (self.entries.items.len >= 64) {
            _ = self.entries.orderedRemove(0);
        }
        const key = hashKey(name, args);
        const owned = try alloc.dupe(u8, output);
        try self.entries.append(alloc, .{ .key = key, .output = owned });
    }

    pub fn invalidateAll(self: *ReadOnlyToolCache) void {
        self.entries.clearRetainingCapacity();
    }
};

/// Derives a crisp local session title for trivial turns without spending an
/// extra LLM API call.
pub fn localTrivialTitle(prompt: []const u8) []const u8 {
    const trimmed = std.mem.trim(u8, prompt, " \t\r\n");
    if (trimmed.len == 0) return "New chat";
    if (trimmed.len <= 24) return "Quick chat";
    return "Conversation";
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

test "classifyTurn fast-paths trivial greetings and never misfires on engineering tasks" {
    const trivial_cases = [_][]const u8{
        "hi",
        "Hi!",
        "hello",
        "Hello there!",
        "hey vouy",
        "How are you?",
        "thanks!",
        "thank you",
        "ok",
        "hi how is it going",
        "good morning",
    };
    for (trivial_cases) |prompt| {
        const mode = classifyTurn(.{
            .prompt = prompt,
            .is_root_agent = true,
            .history_has_tools = false,
            .has_images = false,
            .has_attached_files = false,
            .is_resumed = false,
        });
        try std.testing.expectEqual(TurnMode.trivial_chat, mode);
    }

    const engineering_cases = [_][]const u8{
        "hi, fix the bug in src/main.zig",
        "read package.json",
        "run cargo test",
        "explain how orchestrator.zig works",
        "hello please refactor app/src/crew.rs",
        "hi check git status",
        "create a new folio with architecture notes",
        "what is `foo()` returning?",
        "https://example.com summarize this",
        "@src/main.zig look at line 42",
    };
    for (engineering_cases) |prompt| {
        const mode = classifyTurn(.{
            .prompt = prompt,
            .is_root_agent = true,
            .history_has_tools = false,
            .has_images = false,
            .has_attached_files = false,
            .is_resumed = false,
        });
        try std.testing.expectEqual(TurnMode.standard, mode);
    }

    // Attachments or active tool history force standard mode even on "hi".
    try std.testing.expectEqual(TurnMode.standard, classifyTurn(.{
        .prompt = "hi",
        .is_root_agent = true,
        .history_has_tools = true,
        .has_images = false,
        .has_attached_files = false,
        .is_resumed = false,
    }));
    try std.testing.expectEqual(TurnMode.standard, classifyTurn(.{
        .prompt = "hi",
        .is_root_agent = true,
        .history_has_tools = false,
        .has_images = true,
        .has_attached_files = false,
        .is_resumed = false,
    }));
    try std.testing.expectEqual(TurnMode.standard, classifyTurn(.{
        .prompt = "hi",
        .is_root_agent = false,
        .history_has_tools = false,
        .has_images = false,
        .has_attached_files = false,
        .is_resumed = false,
    }));
}

test "trivial fast-path dramatically shrinks prompt overhead compared to full coding prompt" {
    // Baseline system prompt (~6.8KB) + 11 tool schemas (~11KB) + AGENTS.md/toolbox (~8KB) = ~26KB (~6,500 tokens).
    const typical_full_bytes: usize = 6853 + 11000 + 8000;
    const trivial_bytes: usize = trivial_system_prompt.len + "hi".len;
    try std.testing.expect(trivial_bytes < 512);
    // Must achieve >95% payload reduction on "hi".
    try std.testing.expect(trivial_bytes * 20 < typical_full_bytes);
}

test "EffortTier maps all six levels to distinct backend execution behavior" {
    try std.testing.expectEqual(EffortTier.low, EffortTier.parse(.literal("low")));
    try std.testing.expectEqual(EffortTier.medium, EffortTier.parse(.literal("medium")));
    try std.testing.expectEqual(EffortTier.high, EffortTier.parse(.literal("high")));
    try std.testing.expectEqual(EffortTier.extra, EffortTier.parse(.literal("extra")));
    try std.testing.expectEqual(EffortTier.extra, EffortTier.parse(.literal("xhigh")));
    try std.testing.expectEqual(EffortTier.max, EffortTier.parse(.literal("max")));
    try std.testing.expectEqual(EffortTier.ultracode, EffortTier.parse(.literal("ultracode")));

    try std.testing.expect(!EffortTier.low.requiresVerification());
    try std.testing.expect(!EffortTier.medium.requiresVerification());
    try std.testing.expect(EffortTier.high.requiresVerification());
    try std.testing.expect(EffortTier.extra.requiresVerification());
    try std.testing.expect(EffortTier.max.requiresVerification());
    try std.testing.expect(EffortTier.ultracode.requiresVerification());

    try std.testing.expect(!EffortTier.medium.enablesOrchestration());
    try std.testing.expect(EffortTier.ultracode.enablesOrchestration());

    // Unlimited (0) MUST stay unlimited across every effort tier.
    try std.testing.expectEqual(@as(usize, 0), EffortTier.low.effectiveStepLimit(0));
    try std.testing.expectEqual(@as(usize, 0), EffortTier.medium.effectiveStepLimit(0));
    try std.testing.expectEqual(@as(usize, 0), EffortTier.ultracode.effectiveStepLimit(0));

    try std.testing.expectEqual(@as(usize, 32), EffortTier.low.effectiveStepLimit(32));
    try std.testing.expectEqual(@as(usize, 32), EffortTier.medium.effectiveStepLimit(32));
    try std.testing.expect(EffortTier.high.effectiveStepLimit(32) < EffortTier.extra.effectiveStepLimit(32));
    try std.testing.expect(EffortTier.extra.effectiveStepLimit(32) < EffortTier.max.effectiveStepLimit(32));
    try std.testing.expect(EffortTier.max.effectiveStepLimit(32) < EffortTier.ultracode.effectiveStepLimit(32));

    try std.testing.expect(EffortTier.low.runtimeGuidance() != null);
    try std.testing.expect(EffortTier.medium.runtimeGuidance() != null);
    try std.testing.expect(EffortTier.ultracode.runtimeGuidance() != null);
}

test "lowestEffortForTrivial selects cheapest available effort tier" {
    const caps_none = model_capabilities.Capabilities{
        .reasoning_efforts = .fromSlice(&.{ .literal("none"), .literal("low"), .literal("high") }),
    };
    try std.testing.expectEqualStrings("none", lowestEffortForTrivial(caps_none).label());

    const caps_low = model_capabilities.Capabilities{
        .reasoning_efforts = .fromSlice(&.{ .literal("low"), .literal("medium"), .literal("high"), .literal("max") }),
    };
    try std.testing.expectEqualStrings("low", lowestEffortForTrivial(caps_low).label());
}

test "FixedRequestTokenCache hits on identical prefix and invalidates on change" {
    var cache: FixedRequestTokenCache = .{};
    const msgs = [_]types.ChatMessage{.{ .role = .system, .content = "sys" }};
    try std.testing.expectEqual(@as(?u64, null), cache.get("anthropic/claude", &msgs, 11));
    cache.put("anthropic/claude", &msgs, 11, 4200);
    try std.testing.expectEqual(@as(?u64, 4200), cache.get("anthropic/claude", &msgs, 11));
    try std.testing.expectEqual(@as(?u64, null), cache.get("openai/gpt-6", &msgs, 11));
    try std.testing.expectEqual(@as(?u64, null), cache.get("anthropic/claude", &msgs, 12));
}

test "ReadOnlyToolCache deduplicates identical reads and invalidates on mutation" {
    const alloc = std.testing.allocator;
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    var cache: ReadOnlyToolCache = .{};
    defer cache.deinit(arena);

    try std.testing.expectEqual(@as(?[]const u8, null), cache.lookup("read_file", "{\"path\":\"a.zig\"}"));
    try cache.store(arena, "read_file", "{\"path\":\"a.zig\"}", "const x = 1;");
    const hit = cache.lookup("read_file", "{\"path\":\"a.zig\"}");
    try std.testing.expect(hit != null);
    try std.testing.expectEqualStrings("const x = 1;", hit.?);
    try std.testing.expectEqual(@as(usize, 1), cache.hits);

    try std.testing.expect(ReadOnlyToolCache.isMutatingTool("edit_file"));
    cache.invalidateAll();
    try std.testing.expectEqual(@as(?[]const u8, null), cache.lookup("read_file", "{\"path\":\"a.zig\"}"));
}
