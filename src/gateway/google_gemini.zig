const std = @import("std");
const builtin = @import("builtin");
const debug_trace = @import("../core/shared/debug_trace.zig");
const secret = @import("../core/auth/secret.zig");
const stream_provider = @import("../core/agent/stream_provider.zig");
const provider_set = @import("../core/gateway/provider_set.zig");
const io_mod = @import("../core/shared/io.zig");
const testing_event = @import("../core/shared/testing_event.zig");
const testing_listener = @import("../core/shared/testing_listener.zig");
const types = @import("../core/shared/types.zig");
const gateway_client = @import("client.zig");
const chat_completions_protocol = @import("chat_completions_protocol.zig");
const gemini_errors = @import("gemini_errors.zig");
const google_oauth = @import("../core/auth/google_oauth.zig");
const google_plan_pause = @import("../core/auth/google_plan_pause.zig");
const gemini_interactions_protocol = @import("gemini_interactions_protocol.zig");
const google_gemini_models = @import("google_gemini_models.zig");
const model_tool_schema = @import("../core/tooling/model_tool_schema.zig");
const text_utils = @import("../core/shared/text_utils.zig");
const woozlit_model_policy = @import("woozlit_model_policy.zig");

const Allocator = std.mem.Allocator;

const default_base_url = "https://generativelanguage.googleapis.com";
const api_key_path = "/v1beta/interactions";
const plan_path = "/v1beta/interactions:createPerUserQuota";
const models_path = "/v1beta/models";
/// Google returns at most 1000 models a page; one page holds the whole list.
const models_page_size: u32 = 1000;
pub const base_url_env = "VOUY_TEST_GEMINI_BASE_URL";

pub const max_error_body_bytes: usize = 256 * 1024;
const connect_timeout_ms: i64 = 30_000;
const stream_stall_timeout_seconds: i64 = 3_600;
const stream_stall_timeout_ms: i64 = stream_stall_timeout_seconds * std.time.ms_per_s;

const send_buffer_bytes: usize = 8 * 1024;
const error_transfer_buffer_bytes: usize = 16 * 1024;
const stream_transfer_buffer_bytes: usize = 256 * 1024;
const max_refusal_detail_bytes: usize = 256;
const max_refusal_parse_bytes: usize = 8 * 1024;
const refused_api_key_cli_message = "Google refused this Gemini API key. Paste a valid key: vouy login google --api-key.";
const refused_api_key_tui_message = "Google refused this Gemini API key. Paste a valid key: /provider google api-key";
const plan_not_entitled_text = "Your Google account needs an active Google AI Ultra subscription to use your plan in vouy. Upgrade to Google AI Ultra: " ++ google_oauth.plan_upgrade_url;
const plan_not_entitled_cli_message = plan_not_entitled_text ++ ". Or use a Gemini API key: vouy login google --api-key.";
const plan_not_entitled_tui_message = plan_not_entitled_text ++ " \u{00b7} Use a Gemini API key: /provider google api-key";
const plan_allowance_used_up = "Monthly Google AI Ultra plan allowance used up";
const plan_allowance_shared = ". All Gemini models share it";
const plan_allowance_cli_suffix = plan_allowance_shared ++ ". Use a Gemini API key: vouy login google --api-key. Help: " ++ google_oauth.plan_help_url;
const plan_allowance_tui_suffix = plan_allowance_shared ++ " \u{00b7} Use a Gemini API key: /provider google api-key \u{00b7} Help: " ++ google_oauth.plan_help_url;
/// Google's rule for the plan's 503 and 504: wait 2 s, then 4 s, and resend at
/// most twice, since every resend spends the per-minute burst quota.
const plan_unavailable_resend_waits_ms = [_]u32{ 2_000, 4_000 };

pub const bundle_capabilities: provider_set.Bundle.Capabilities = .{ .sends_output_limit = false };

pub const agent_stream_provider = stream_provider.Provider{
    .stream_fn = streamCompletion,
    .build_request_fn = buildRequestForProvider,
    .project_replay_fn = gemini_interactions_protocol.project_replay,
    // Gemini's own replies bind nothing, but a session can keep Claude's or
    // GPT's from before a switch, and vouy's own summary here keeps none of them.
    .binds_reasoning_fn = woozlit_model_policy.bindsReasoningAnyForm,
    .from_openai_or_anthropic_fn = woozlit_model_policy.fromOpenAIOrAnthropic,
};

pub fn validApiKey(key: []const u8) bool {
    if (key.len == 0) return false;
    for (key) |byte| {
        if (byte < 0x20 or byte == 0x7f) return false;
    }
    return true;
}

pub fn resolveThinkingLevel(
    model_id: []const u8,
    reasoning: ?types.ReasoningEffort,
) error{UnsupportedGoogleThinkingLevel}!?gemini_interactions_protocol.ThinkingLevel {
    const effort = reasoning orelse return null;
    // Auto names no level, on every model, so Google uses the model's own
    // default; vouy keeps no default level of its own.
    if (effort == .auto) return null;
    return google_gemini_models.thinkingLevel(model_id, effort) orelse error.UnsupportedGoogleThinkingLevel;
}

/// Caller owns the returned slice.
fn unsupportedThinkingLevelMessage(
    alloc: Allocator,
    model_id: []const u8,
    effort: types.ReasoningEffort,
) Allocator.Error![]u8 {
    var out: std.Io.Writer.Allocating = .init(alloc);
    errdefer out.deinit();
    writeUnsupportedThinkingLevelMessage(&out.writer, model_id, effort) catch return error.OutOfMemory;
    return out.toOwnedSlice();
}

fn writeUnsupportedThinkingLevelMessage(
    writer: *std.Io.Writer,
    model_id: []const u8,
    effort: types.ReasoningEffort,
) std.Io.Writer.Error!void {
    try writer.print("{s} does not support reasoning effort \"{s}\"", .{ model_id, effort.label() });
    var count: usize = 0;
    for (std.meta.tags(gemini_interactions_protocol.ThinkingLevel)) |level| {
        const parsed = types.ReasoningEffort.parse(@tagName(level)) orelse continue;
        if (google_gemini_models.thinkingLevel(model_id, parsed) == null) continue;
        try writer.writeAll(if (count == 0) "; supported levels: " else ", ");
        try writer.writeAll(@tagName(level));
        count += 1;
    }
    if (count == 0) {
        try writer.writeAll("; model has no known thinking levels");
    }
}

fn traceUnsupportedThinkingLevel(alloc: Allocator, model_id: []const u8, effort: types.ReasoningEffort) void {
    if (!debug_trace.isScopeEnabled("gateway")) return;
    const detail = unsupportedThinkingLevelMessage(alloc, model_id, effort) catch return;
    defer alloc.free(detail);
    debug_trace.logf("gateway", "google_gemini_preflight_rejected detail={s}", .{detail});
}

fn resolveThinkingLevelOrTrace(
    alloc: Allocator,
    model_id: []const u8,
    reasoning: ?types.ReasoningEffort,
) error{UnsupportedGoogleThinkingLevel}!?gemini_interactions_protocol.ThinkingLevel {
    return resolveThinkingLevel(model_id, reasoning) catch |err| {
        if (reasoning) |effort| traceUnsupportedThinkingLevel(alloc, model_id, effort);
        return err;
    };
}

/// Caller owns the returned request body.
pub fn buildRequest(
    alloc: Allocator,
    request: stream_provider.RequestData,
) ![]u8 {
    const thinking_level = try resolveThinkingLevelOrTrace(alloc, request.model, request.provider_options.reasoning);
    var outbound = request;
    // Only auto resolves to no level: the request leaves the level to Google,
    // so it asks for no reasoning option.
    if (thinking_level == null) outbound.provider_options.reasoning = null;
    if (outbound.max_output_tokens) |limit| {
        if (limit != 0) outbound.max_output_tokens = null;
    }
    return gemini_interactions_protocol.build_request(alloc, outbound, .{
        .provider = .google,
        .thinking_level = thinking_level,
    });
}

fn buildRequestForProvider(
    _: ?*anyopaque,
    alloc: Allocator,
    request: stream_provider.RequestData,
) anyerror![]u8 {
    return buildRequest(alloc, request);
}

fn selectBaseUrl(override_url: ?[]const u8) ![]const u8 {
    const base = if (override_url) |override| blk: {
        if (!gateway_client.isLoopbackHttpUrl(override)) return error.InvalidE2EGeminiBaseUrl;
        const uri = std.Uri.parse(override) catch return error.InvalidE2EGeminiBaseUrl;
        if (uri.query != null or uri.fragment != null) return error.InvalidE2EGeminiBaseUrl;
        break :blk override;
    } else default_base_url;
    return std.mem.trimEnd(u8, base, "/");
}

/// Caller owns the returned endpoint URL.
fn selectEndpointForRoute(alloc: Allocator, route: Route, override_url: ?[]const u8) ![]u8 {
    const path = switch (route) {
        .api_key => api_key_path,
        .plan => plan_path,
    };
    return std.mem.concat(alloc, u8, &.{ try selectBaseUrl(override_url), path });
}

/// The model list URL for one page; both routes list models at the same
/// path. `page_token` is percent-encoded. Caller owns the returned URL.
fn selectModelsUrl(alloc: Allocator, override_url: ?[]const u8, page_token: ?[]const u8) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(alloc);
    errdefer out.deinit();
    out.writer.print("{s}{s}?pageSize={d}", .{ try selectBaseUrl(override_url), models_path, models_page_size }) catch return error.OutOfMemory;
    if (page_token) |token| {
        out.writer.writeAll("&pageToken=") catch return error.OutOfMemory;
        for (token) |byte| {
            const unreserved = std.ascii.isAlphanumeric(byte) or byte == '-' or byte == '_' or byte == '.' or byte == '~';
            if (unreserved) {
                out.writer.writeByte(byte) catch return error.OutOfMemory;
            } else {
                out.writer.print("%{X:0>2}", .{byte}) catch return error.OutOfMemory;
            }
        }
    }
    return out.toOwnedSlice();
}

/// Caller owns the returned URL.
pub fn modelsUrl(alloc: Allocator, page_token: ?[]const u8) ![]u8 {
    return selectModelsUrl(alloc, io_mod.getenv(base_url_env), page_token);
}

/// Caller owns the returned endpoint URL.
fn selectInteractionsEndpoint(alloc: Allocator, override_url: ?[]const u8) ![]u8 {
    return selectEndpointForRoute(alloc, .api_key, override_url);
}

/// Caller owns the returned endpoint URL.
fn endpointForRoute(alloc: Allocator, route: Route) ![]u8 {
    return selectEndpointForRoute(alloc, route, io_mod.getenv(base_url_env));
}

/// Caller owns the returned endpoint URL.
pub fn interactionsEndpoint(alloc: Allocator) ![]u8 {
    return endpointForRoute(alloc, .api_key);
}

pub const max_extra_headers = 2;

/// Writes Google Gemini API key headers into `buf` and returns the used prefix.
/// Values borrow from `api_key`. Never writes Authorization, DPoP, or X-Goog-User-Project.
pub fn extraHeaders(buf: *[max_extra_headers]std.http.Header, api_key: ?[]const u8) []std.http.Header {
    var count: usize = 0;
    buf[count] = .{ .name = "accept", .value = "text/event-stream" };
    count += 1;
    if (api_key) |key| {
        buf[count] = .{ .name = "x-goog-api-key", .value = key };
        count += 1;
    }
    return buf[0..count];
}

fn bodyStallTimeoutMs(deadline: ?std.Io.Clock.Timestamp) i64 {
    if (deadline != null) return std.math.maxInt(i64);
    if (comptime builtin.is_test) {
        if (gateway_client.test_body_stall_timeout_ms) |ms| return ms;
    }
    return stream_stall_timeout_ms;
}

pub const Route = enum {
    api_key,
    plan,
};

pub fn routeForCredential(source: ?types.CredentialSource) ?Route {
    const kind = source orelse return null;
    return switch (kind) {
        .gemini_api_key, .host_managed => .api_key,
        .google_subscription => .plan,
        .woozlit_oidc_token,
        .ai_gateway_api_key,
        .vouy_login,
        .stored_key,
        .chatgpt_subscription,
        .grok_subscription,
        .configured,
        => null,
    };
}

fn validatedRoute(lease: stream_provider.CredentialLease) !Route {
    const route = routeForCredential(lease.credentialSource()) orelse return error.GeminiCredentialRequired;
    switch (route) {
        .api_key => {
            if (lease.credentialSource() == .host_managed) return .api_key;
            const key = lease.secret() orelse return error.GeminiCredentialRequired;
            if (!validApiKey(key)) return error.InvalidGeminiApiKey;
        },
        .plan => {
            const key = switch (lease) {
                .direct => |direct| direct.secret_bytes,
                .host_managed => return error.GeminiCredentialRequired,
            };
            if (!validApiKey(key)) return error.GeminiCredentialRequired;
        },
    }
    return route;
}

/// Formats a reset duration in whole days and hours, or hours and minutes
/// under a day. Caller owns the slice.
fn formatResetDuration(alloc: Allocator, seconds: u64) Allocator.Error![]u8 {
    if (seconds < 60) return alloc.dupe(u8, "under a minute");
    const days = seconds / std.time.s_per_day;
    const hours = (seconds % std.time.s_per_day) / std.time.s_per_hour;
    if (days > 0 and hours > 0) return alloc.print("{d} d {d} h", .{ days, hours });
    if (days > 0) return alloc.print("{d} d", .{days});
    const minutes = (seconds % std.time.s_per_hour) / std.time.s_per_min;
    if (hours > 0 and minutes > 0) {
        return alloc.print("{d} h {d} min", .{ hours, minutes });
    }
    if (hours > 0) {
        return alloc.print("{d} h", .{hours});
    }
    return alloc.print("{d} min", .{minutes});
}

pub const HttpFailurePlan = struct {
    kind: stream_provider.FailureKind,
    daily_limit: bool = false,
    needs_account_change: bool = false,
    message: []u8,
    interactive_message: ?[]u8 = null,
    retry_after_seconds: ?u64,
    resend_waits_ms: ?[]const u32 = null,
};

/// The plan's own resend waits for a 503 or 504, or null to keep vouy's backoff.
fn resendWaitsForServerError(route: Route, status: std.http.Status) ?[]const u32 {
    if (route != .plan) return null;
    return switch (status) {
        .service_unavailable, .gateway_timeout => &plan_unavailable_resend_waits_ms,
        else => null,
    };
}

/// Maps an HTTP error response through `gemini_errors.classify` to vouy's
/// `FailureKind`, a route-appropriate short user message, and preserved `Retry-After`.
/// Caller owns `message` and `interactive_message`. Both can quote the body,
/// as a model name or a plan link, so the caller frees them with
/// `secret.zeroAndFree`.
pub fn classifyHttpFailure(
    alloc: Allocator,
    route: Route,
    status: std.http.Status,
    body: []const u8,
    retry_after_header: ?[]const u8,
    credential_secret: ?[]const u8,
) Allocator.Error!HttpFailurePlan {
    const status_code = @backingInt(status);
    const parsed_retry_after = if (retry_after_header) |raw|
        std.fmt.parseInt(u64, std.mem.trim(u8, raw, " \t\r\n"), 10) catch null
    else
        null;
    const classification = gemini_errors.classify(status_code, body, retry_after_header);
    return switch (classification) {
        .rate_limited => |limited| .{
            .kind = .rate_limited,
            .message = try alloc.print("Rate limited by Gemini; retry in {d} s.", .{limited.retry_after_s}),
            .retry_after_seconds = parsed_retry_after orelse @as(u64, limited.retry_after_s),
        },
        .allowance_limit => |limit| blk: {
            // Only the classifier's reset counts: a short Retry-After here is
            // Google's default wait, not when the allowance resets.
            const reset_s: ?u64 = if (limit.reset_after_s) |secs| @as(u64, secs) else null;
            const message = try formatAllowanceLimitMessage(alloc, route, limit.model, reset_s, false);
            errdefer secret.zeroAndFree(alloc, message);
            const interactive_message: ?[]u8 = if (route == .plan)
                try formatAllowanceLimitMessage(alloc, route, limit.model, reset_s, true)
            else
                null;
            break :blk .{
                .kind = .quota_exhausted,
                .daily_limit = true,
                .message = message,
                .interactive_message = interactive_message,
                .retry_after_seconds = reset_s,
            };
        },
        .model_unavailable => |unavail| .{
            .kind = .invalid_request,
            .message = if (unavail.model) |model|
                try secret.allocPrint(alloc, "Gemini model {s} is unavailable on this route. Switch to a supported Gemini model.", .{model})
            else
                try alloc.dupe(u8, "This Gemini model is unavailable on this route. Switch to a supported Gemini model."),
            .retry_after_seconds = parsed_retry_after,
        },
        .not_entitled => blk: {
            if (route == .api_key) {
                break :blk .{
                    .kind = .forbidden,
                    .message = try formatRefusedApiKeyMessage(alloc, status_code, body, credential_secret),
                    .retry_after_seconds = parsed_retry_after,
                };
            }
            break :blk try planRouteNotEntitledFailure(alloc, parsed_retry_after);
        },
        .api_key_invalid => blk: {
            if (route == .api_key) break :blk try refusedApiKeyFailure(alloc, parsed_retry_after);
            break :blk try planRouteNotEntitledFailure(alloc, parsed_retry_after);
        },
        .server_error => .{
            .kind = stream_provider.FailureKind.fromHttpStatus(status),
            .message = try alloc.print("Gemini service error (HTTP {d}); please retry.", .{status_code}),
            .retry_after_seconds = parsed_retry_after,
            .resend_waits_ms = resendWaitsForServerError(route, status),
        },
        .other => |other| blk: {
            const kind = stream_provider.FailureKind.fromHttpStatus(status);
            const message = if (kind == .invalid_request and
                stream_provider.isContextOverflow(.{ .kind = .invalid_request, .detail = @constCast(body) }))
                try alloc.dupe(u8, "Gemini request exceeds the context window.")
            else
                try alloc.print("Gemini request failed (HTTP {d}).", .{other.status});
            break :blk .{
                .kind = kind,
                .message = message,
                .retry_after_seconds = parsed_retry_after,
            };
        },
        .scope_missing,
        .unauthenticated,
        .client_not_authorized,
        .plan_setup_pending,
        .service_disabled,
        .project_not_allowlisted,
        .unsupported_location,
        .stateless_required,
        => try simpleFailurePlan(
            alloc,
            std.meta.activeTag(classification),
            route,
            status_code,
            body,
            parsed_retry_after,
            credential_secret,
        ),
    };
}

fn simpleFailurePlan(
    alloc: Allocator,
    tag: std.meta.Tag(gemini_errors.Classification),
    route: Route,
    status_code: u16,
    body: []const u8,
    retry_after_seconds: ?u64,
    credential_secret: ?[]const u8,
) Allocator.Error!HttpFailurePlan {
    const spec: struct {
        kind: stream_provider.FailureKind,
        message: []const u8,
        refused_on_api_key: bool = false,
    } = switch (tag) {
        .scope_missing => .{ .kind = .forbidden, .message = "Sign in with Google again.", .refused_on_api_key = true },
        .unauthenticated => .{ .kind = .unauthorized, .message = "Google authentication failed. Sign in with Google again.", .refused_on_api_key = true },
        .client_not_authorized => .{ .kind = .forbidden, .message = "Google has turned off sign-in for vouy. Use a Gemini API key, or update vouy." },
        .plan_setup_pending => .{ .kind = .forbidden, .message = "Google is still setting up your plan for vouy. Try again in a few minutes.", .refused_on_api_key = true },
        .service_disabled => .{ .kind = .forbidden, .message = "Generative Language API is disabled for this Google project." },
        .project_not_allowlisted => .{ .kind = .provider_error, .message = "Gemini endpoint or project is not allowlisted (HTTP 404)." },
        .unsupported_location => .{ .kind = .invalid_request, .message = "Gemini API is not available in your current location." },
        .stateless_required => .{ .kind = .invalid_request, .message = "Gemini rejected stored interaction state; stateless mode is required." },
        else => unreachable,
    };
    return .{
        .kind = spec.kind,
        .message = if (spec.refused_on_api_key and route == .api_key)
            try formatRefusedApiKeyMessage(alloc, status_code, body, credential_secret)
        else
            try alloc.dupe(u8, spec.message),
        .retry_after_seconds = retry_after_seconds,
    };
}

fn planRouteNotEntitledFailure(alloc: Allocator, retry_after_seconds: ?u64) Allocator.Error!HttpFailurePlan {
    const message = try alloc.dupe(u8, plan_not_entitled_cli_message);
    errdefer alloc.free(message);
    const interactive_message = try alloc.dupe(u8, plan_not_entitled_tui_message);
    return .{
        .kind = .forbidden,
        .needs_account_change = true,
        .message = message,
        .interactive_message = interactive_message,
        .retry_after_seconds = retry_after_seconds,
    };
}

fn refusedApiKeyFailure(alloc: Allocator, retry_after_seconds: ?u64) Allocator.Error!HttpFailurePlan {
    const message = try alloc.dupe(u8, refused_api_key_cli_message);
    errdefer alloc.free(message);
    const interactive_message = try alloc.dupe(u8, refused_api_key_tui_message);
    return .{
        .kind = .forbidden,
        .needs_account_change = true,
        .message = message,
        .interactive_message = interactive_message,
        .retry_after_seconds = retry_after_seconds,
    };
}

fn formatRefusedApiKeyMessage(
    alloc: Allocator,
    status_code: u16,
    body: []const u8,
    credential_secret: ?[]const u8,
) Allocator.Error![]u8 {
    // With a key only the host holds, nothing masks the detail, so the copy
    // and the growing print go back wiped.
    const detail = try extractRedactedRefusalDetail(alloc, body, credential_secret);
    defer if (detail) |text| secret.zeroAndFree(alloc, text);
    if (detail) |text| {
        return secret.allocPrint(alloc, "Google refused this Gemini API key (HTTP {d}). {s}", .{ status_code, text });
    }
    return alloc.print("Google refused this Gemini API key (HTTP {d}).", .{status_code});
}

fn extractRedactedRefusalDetail(
    alloc: Allocator,
    body: []const u8,
    credential_secret: ?[]const u8,
) Allocator.Error!?[]u8 {
    var key_slot: [1][]const u8 = undefined;
    const secrets = chat_completions_protocol.secretList(&key_slot, credential_secret);
    // The whole body is masked before the parse bound, the trim and the cut,
    // so none of them can split the key and leave its first bytes.
    const masked_body = try chat_completions_protocol.maskedForCut(alloc, body, secrets);
    defer secret.zeroAndFree(alloc, masked_body);
    const bounded = masked_body[0..@min(masked_body.len, max_refusal_parse_bytes)];
    // The parse decodes escapes, so it and the message it copies out can
    // still spell the key.
    var wiping: secret.Wiping = .init(alloc);
    const extracted = try extractErrorMessage(wiping.allocator(), bounded);
    defer if (extracted) |text| secret.zeroAndFree(alloc, text);
    const candidate = extracted orelse std.mem.trim(u8, bounded, " \t\r\n");
    if (candidate.len == 0) return null;
    // The decoded message is masked whole before its cut.
    const masked = try chat_completions_protocol.maskedForCut(alloc, candidate, secrets);
    defer secret.zeroAndFree(alloc, masked);
    const prefix = text_utils.utf8PrefixByBytes(masked, max_refusal_detail_bytes);
    if (prefix.len == 0) return null;
    const owned = try alloc.dupe(u8, prefix);
    const redacted = try chat_completions_protocol.redactOwnedErrorBody(alloc, owned, credential_secret);
    if (redacted.len == 0) {
        alloc.free(redacted);
        return null;
    }
    return redacted;
}

fn extractErrorMessage(alloc: Allocator, body: []const u8) Allocator.Error!?[]u8 {
    var parsed = std.json.parseFromSlice(std.json.Value, alloc, body, .{}) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return null,
    };
    defer parsed.deinit();
    if (parsed.value != .object) return null;
    const err_val = parsed.value.object.get("error") orelse return null;
    if (err_val != .object) return null;
    const msg_val = err_val.object.get("message") orelse return null;
    if (msg_val != .string) return null;
    const trimmed = std.mem.trim(u8, msg_val.string, " \t\r\n");
    if (trimmed.len == 0) return null;
    return try alloc.dupe(u8, trimmed);
}

/// The plan's allowance is one monthly pool for every Gemini model, so its
/// message names no model and offers no other model. An API key's quota is
/// daily and per model. Caller owns the slice and frees it wiped.
fn formatAllowanceLimitMessage(
    alloc: Allocator,
    route: Route,
    model: ?[]const u8,
    reset_after_s: ?u64,
    interactive: bool,
) Allocator.Error![]u8 {
    const reset_duration: ?[]u8 = if (reset_after_s) |secs| try formatResetDuration(alloc, secs) else null;
    defer if (reset_duration) |text| alloc.free(text);
    const reset_prefix = if (reset_duration != null) "; resets in " else "";
    const reset_text = reset_duration orelse "";
    switch (route) {
        .plan => return alloc.print("{s}{s}{s}{s}", .{
            plan_allowance_used_up,
            reset_prefix,
            reset_text,
            if (interactive) plan_allowance_tui_suffix else plan_allowance_cli_suffix,
        }),
        // The model name comes from the body, which can quote the credential.
        .api_key => return secret.allocPrint(alloc, "Daily limit reached for {s}{s}{s}. Switch models or try again after reset.", .{
            model orelse "Gemini",
            reset_prefix,
            reset_text,
        }),
    }
}

/// While the plan's monthly allowance is paused, a request vouy sends on its
/// own fails here with the allowance message, and nothing goes to Google
/// (`google_plan_pause.zig`). Null sends the request. Caller owns the result.
fn failureWhileAllowancePaused(
    alloc: Allocator,
    request: stream_provider.ModelRequest,
) Allocator.Error!?stream_provider.Result {
    const now_ms = io_mod.milliTimestamp();
    const pause = google_plan_pause.current();
    const sender: google_plan_pause.Sender = if (request.starts_user_turn) .person else .automatic;
    const agent = if (request.agent_trace) |trace| @tagName(trace.kind) else "none";
    const reset_s = google_plan_pause.secondsUntilReset(pause, now_ms);
    switch (google_plan_pause.decide(pause, sender, now_ms)) {
        .send => {
            if (pause.paused and sender == .person) {
                debug_trace.logf("gateway", "google_plan_request_sent_while_paused reason=person_retry purpose={s} agent={s} reset_in_s={?d}", .{ @tagName(request.purpose), agent, reset_s });
            }
            return null;
        },
        .skip => {},
    }
    debug_trace.logf("gateway", "google_plan_request_skipped reason=monthly_allowance_paused purpose={s} agent={s} reset_in_s={?d}", .{ @tagName(request.purpose), agent, reset_s });
    const message = try formatAllowanceLimitMessage(alloc, .plan, null, reset_s, false);
    errdefer secret.zeroAndFree(alloc, message);
    const interactive_message = try formatAllowanceLimitMessage(alloc, .plan, null, reset_s, true);
    return .{ .failed = .{
        .kind = .quota_exhausted,
        .daily_limit = true,
        .detail = message,
        .interactive_detail = interactive_message,
        .retry_after_seconds = reset_s,
        .ownership = .owned,
    } };
}

fn streamCompletion(
    _: ?*anyopaque,
    alloc: Allocator,
    request: stream_provider.ModelRequest,
) !stream_provider.Result {
    if (request.cancel_flag.load(.seq_cst)) return stream_provider.failResult(error.Cancelled);
    _ = validatedRoute(request.credential) catch |err| return stream_provider.failResult(err);
    _ = resolveThinkingLevelOrTrace(alloc, request.model, request.provider_options.reasoning) catch |err| {
        return stream_provider.failResult(err);
    };
    const payload = request.prepared_request_body orelse
        try buildRequest(alloc, request.data());
    defer if (request.prepared_request_body == null) alloc.free(payload);

    var result = streamPrepared(alloc, request, payload) catch |err| {
        if (request.cancel_flag.load(.seq_cst)) return stream_provider.failResult(error.Cancelled);
        if (requestDeadlineExpired(request)) return stream_provider.failResult(error.Timeout);
        request.attempt_evidence.network_failure = gateway_client.networkFailureEvidence(err, request.delivery.load());
        return err;
    };
    if (requestDeadlineExpired(request)) {
        result.deinit(alloc);
        return stream_provider.failResult(error.Timeout);
    }
    return result;
}

fn requestDeadlineExpired(request: stream_provider.ModelRequest) bool {
    const deadline = request.deadline orelse return false;
    const now = std.Io.Clock.Timestamp.now(io_mod.getIo(), .awake);
    return !std.Io.Clock.Timestamp.compare(now, .lt, deadline);
}

pub fn streamPrepared(
    alloc: Allocator,
    request: stream_provider.ModelRequest,
    payload: []const u8,
) !stream_provider.Result {
    if (request.cancel_flag.load(.seq_cst)) return stream_provider.failResult(error.Cancelled);
    const route = validatedRoute(request.credential) catch |err| return stream_provider.failResult(err);
    const request_endpoint = endpointForRoute(alloc, route) catch |err| return stream_provider.failResult(err);
    defer alloc.free(request_endpoint);
    const uri = try std.Uri.parse(request_endpoint);

    const authorization: ?[]u8 = if (route == .plan)
        try secret.allocPrint(alloc, "Bearer {s}", .{request.credential.direct.secret_bytes})
    else
        null;
    defer if (authorization) |value| secret.zeroAndFree(alloc, value);

    var extra_headers_buf: [max_extra_headers]std.http.Header = undefined;
    const api_key: ?[]const u8 = if (route == .api_key) request.credential.secret() else null;
    const extra_headers = extraHeaders(&extra_headers_buf, api_key);

    if (route == .plan) {
        if (try failureWhileAllowancePaused(alloc, request)) |paused| {
            var result = paused;
            // A failed result is always an admitted one (`gateway_step.zig`
            // streamModelCompletion), as Google's own answer would be; the
            // request stays definitely unsent.
            request.admission.admit() catch |err| {
                result.deinit(alloc);
                return err;
            };
            return result;
        }
    }

    var connect_deadline = std.Io.Clock.Timestamp.fromNow(io_mod.getIo(), .{
        .clock = .awake,
        .raw = .fromMilliseconds(connect_timeout_ms),
    });
    if (request.deadline) |deadline| {
        if (std.Io.Clock.Timestamp.compare(deadline, .lt, connect_deadline)) {
            connect_deadline = deadline;
        }
    }
    try request.admission.admit();
    var opened = try gateway_client.openBoundedPost(request.cancel_flag, connect_deadline, .{
        .uri = uri,
        .authorization = authorization,
        .extra_headers = extra_headers,
    });
    defer opened.deinit();
    const http_request = &opened.request;
    var watch: gateway_client.ConnectionWatch = .init(.{
        .patient = true,
        .stall_timeout_ms = bodyStallTimeoutMs(request.deadline),
    });
    defer watch.stop();
    if (http_request.connection) |connection| {
        try watch.start(request.cancel_flag, request.deadline, connection.stream_writer.stream);
    }
    if (request.cancel_flag.load(.seq_cst)) return error.Cancelled;

    http_request.transfer_encoding = .{ .content_length = payload.len };
    var send_buffer: [send_buffer_bytes]u8 = undefined;
    request.delivery.markPossiblySent();
    var body_writer = try http_request.sendBodyUnflushed(&send_buffer);
    try body_writer.writer.writeAll(payload);
    try body_writer.end();
    if (http_request.connection) |connection| try connection.flush();
    if (request.cancel_flag.load(.seq_cst)) return error.Cancelled;

    if (watch.armHead()) |err| return err;
    var response = http_request.receiveHead(&.{}) catch |err| return watch.failure(err);
    if (watch.commitHead()) |err| return err;

    if (response.head.status != .ok) {
        // Read Retry-After before reading the body, which reuses the head's buffer.
        const retry_after = gateway_client.retryAfterSeconds(response.head);
        var retry_after_buf: [32]u8 = undefined;
        const retry_after_str: ?[]const u8 = if (retry_after) |secs|
            std.mem.print(&retry_after_buf, "{d}", .{secs}) catch null
        else
            null;
        var transfer: [error_transfer_buffer_bytes]u8 = undefined;
        defer std.crypto.secureZero(u8, &transfer);
        const reader = response.reader(&transfer);
        const body: ?[]u8 = secret.allocRemaining(alloc, reader, .limited(max_error_body_bytes)) catch |err| switch (err) {
            error.StreamTooLong => null,
            else => return watch.failure(err),
        };
        defer if (body) |bytes| secret.zeroAndFree(alloc, bytes);
        const plan = try classifyHttpFailure(
            alloc,
            route,
            response.head.status,
            body orelse "",
            retry_after_str,
            request.credential.secret(),
        );
        if (route == .plan and plan.daily_limit) {
            google_plan_pause.pause(io_mod.milliTimestamp(), plan.retry_after_seconds);
            debug_trace.logf("gateway", "google_plan_paused reason=monthly_allowance reset_after_s={?d}", .{plan.retry_after_seconds});
        }
        var pending_interactive = plan.interactive_message;
        errdefer if (pending_interactive) |msg| secret.zeroAndFree(alloc, msg);
        const detail = try chat_completions_protocol.redactOwnedErrorBody(
            alloc,
            plan.message,
            request.credential.secret(),
        );
        errdefer secret.zeroAndFree(alloc, detail);
        const interactive_detail: ?[]u8 = if (pending_interactive) |msg| blk: {
            pending_interactive = null;
            break :blk try chat_completions_protocol.redactOwnedErrorBody(
                alloc,
                msg,
                request.credential.secret(),
            );
        } else null;
        return .{
            .failed = .{
                .kind = plan.kind,
                .daily_limit = plan.daily_limit,
                .needs_account_change = plan.needs_account_change,
                .http_status = response.head.status,
                .detail = detail,
                .interactive_detail = interactive_detail,
                .retry_after_seconds = plan.retry_after_seconds,
                .resend_waits_ms = plan.resend_waits_ms,
                .ownership = .owned,
            },
        };
    }
    // Google checks the allowance before it answers 200, so it is back.
    if (route == .plan) google_plan_pause.clear();

    // Its frames, an error event's too, can quote the key.
    var transfer_buffer: [stream_transfer_buffer_bytes]u8 = undefined;
    defer std.crypto.secureZero(u8, &transfer_buffer);
    const consumed = gemini_interactions_protocol.consume_stream(
        alloc,
        response.reader(&transfer_buffer),
        request.data(),
        .{},
        request.events,
        request.cancel_flag,
        watch.progress(),
    ) catch |err| return watch.failure(err);
    return finishConsumedStream(alloc, consumed, watch.finish(), request.credential.secret());
}

/// Ends a stream that `consume_stream` read whole. `watch_error`, the watch's
/// cause when it closed the connection first, wins over the stream's own
/// result. A failure the stream reported is masked before it leaves. Takes
/// ownership of `consumed`; caller owns the result.
fn finishConsumedStream(
    alloc: Allocator,
    consumed: stream_provider.Result,
    watch_error: ?anyerror,
    credential: ?[]const u8,
) anyerror!stream_provider.Result {
    var result = consumed;
    if (watch_error) |err| {
        // The failure is not masked yet; `deinit` frees its detail wiped.
        result.deinit(alloc);
        return err;
    }
    if (result == .failed) {
        if (result.failed.detail) |detail| {
            result.failed.detail = null;
            result.failed.detail = chat_completions_protocol.redactOwnedErrorBody(alloc, detail, credential) catch |err| {
                result.deinit(alloc);
                return err;
            };
        }
    }
    return result;
}

// Tests.

fn ignoreTestEvent(_: *anyopaque, _: stream_provider.Event) void {}

const AdmissionTracker = struct {
    calls: usize = 0,

    fn admit(raw: *anyopaque) !void {
        const self: *@This() = @ptrCast(@alignCast(raw));
        self.calls += 1;
    }
};

const TestRequestState = struct {
    cancelled: std.atomic.Value(bool) = .init(false),
    delivery: stream_provider.DeliveryCertainty = stream_provider.DeliveryCertainty.init(),
    evidence: stream_provider.AttemptEvidence = .{},
    callback_ctx: u8 = 0,
    admission: AdmissionTracker = .{},

    fn request(
        self: *@This(),
        secret_value: []const u8,
        source: types.CredentialSource,
    ) stream_provider.ModelRequest {
        return .{
            .credential = .{ .direct = .{
                .secret_bytes = secret_value,
                .source = source,
            } },
            .model = google_gemini_models.default_model,
            .retry_count = 1,
            .messages = &.{.{ .role = .user, .content = "hi" }},
            .tool_choice = .none,
            .provider_options = .{},
            .trace_ctx = .{},
            .content_capture_limit = null,
            .delivery = &self.delivery,
            .attempt_evidence = &self.evidence,
            .events = .{ .context = &self.callback_ctx, .emit_fn = ignoreTestEvent },
            .admission = .{ .context = &self.admission, .admit_fn = AdmissionTracker.admit },
            .cancel_flag = &self.cancelled,
        };
    }
};

const TestResponseMode = union(enum) {
    ok_sse: []const u8,
    stalled_sse,
    http_error: struct {
        status_line: []const u8,
        retry_after: ?[]const u8 = null,
        body: []const u8,
    },
    error_body_splat: usize,
};

const CapturedRequest = struct {
    method: []u8 = &.{},
    target: []u8 = &.{},
    headers_raw: []u8 = &.{},
    body: []u8 = &.{},

    fn deinit(self: *CapturedRequest, alloc: Allocator) void {
        alloc.free(self.method);
        alloc.free(self.target);
        alloc.free(self.headers_raw);
        alloc.free(self.body);
        self.* = .{};
    }

    fn headerValue(self: *const CapturedRequest, name: []const u8) ?[]const u8 {
        var lines = std.mem.splitSequence(u8, self.headers_raw, "\r\n");
        while (lines.next()) |line| {
            const colon = std.mem.findScalar(u8, line, ':') orelse continue;
            if (std.ascii.eqlIgnoreCase(std.mem.trim(u8, line[0..colon], " \t"), name)) {
                return std.mem.trim(u8, line[colon + 1 ..], " \t");
            }
        }
        return null;
    }
};

const TestResponseFixture = struct {
    io_backend: std.Io.Threaded = .init_single_threaded,
    server: std.Io.net.Server,
    mode: TestResponseMode,
    thread: ?std.Thread = null,
    server_open: bool = true,
    stopping: std.atomic.Value(bool) = .init(false),
    reached_stage: std.atomic.Value(bool) = .init(false),
    stage_reached_event: std.Io.Event = .unset,
    stop_event: std.Io.Event = .unset,
    failure: ?anyerror = null,
    captured: CapturedRequest = .{},

    fn init(mode: TestResponseMode) !@This() {
        var fixture: @This() = .{
            .server = undefined,
            .mode = mode,
        };
        var address = try std.Io.net.IpAddress.parse("127.0.0.1", 0);
        fixture.server = try address.listen(fixture.io(), .{ .reuse_address = true });
        return fixture;
    }

    fn start(self: *@This()) !void {
        self.thread = try std.Thread.spawn(.{}, run, .{self});
    }

    fn stop(self: *@This()) void {
        if (!self.server_open) return;
        self.stopping.store(true, .seq_cst);
        self.stop_event.set(io_mod.getIo());
        if (self.thread) |thread| {
            thread.join();
            self.thread = null;
        }
        self.server.deinit(self.io());
        self.server_open = false;
    }

    fn deinit(self: *@This(), alloc: Allocator) void {
        self.stop();
        self.captured.deinit(alloc);
    }

    fn io(self: *@This()) std.Io {
        return self.io_backend.io();
    }

    fn port(self: *@This()) u16 {
        return self.server.socket.address.getPort();
    }

    fn run(self: *@This()) void {
        self.runFallible() catch |err| {
            if (self.stopping.load(.seq_cst) and
                (err == error.BrokenPipe or err == error.ConnectionResetByPeer))
            {
                return;
            }
            self.failure = err;
        };
    }

    fn runFallible(self: *@This()) !void {
        const zio = self.io();
        var stream = (try testing_listener.acceptUnlessStopping(&self.server, zio, &self.stopping)) orelse return;
        defer stream.close(zio);
        self.captured = try readCapturedRequest(std.heap.c_allocator, zio, stream);
        var buffer: [16 * 1024]u8 = undefined;
        var writer = stream.writer(zio, &buffer);
        switch (self.mode) {
            .ok_sse => |sse_payload| {
                try writer.interface.print(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {d}\r\nConnection: close\r\n\r\n",
                    .{sse_payload.len},
                );
                try writer.interface.writeAll(sse_payload);
                try writer.interface.flush();
                self.reached_stage.store(true, .seq_cst);
                self.stage_reached_event.set(io_mod.getIo());
                return;
            },
            .stalled_sse => {
                try writer.interface.writeAll(
                    "HTTP/1.1 200 OK\r\n" ++
                        "Content-Type: text/event-stream\r\n" ++
                        "Connection: close\r\n\r\n" ++
                        "data: {\"event_type\":\"interaction.created\",\"interaction\":{\"id\":\"int_1\",\"status\":\"in_progress\"}}\n\n",
                );
                try writer.interface.flush();
            },
            .http_error => |resp| {
                try writer.interface.print("HTTP/1.1 {s}\r\nContent-Type: application/json\r\n", .{resp.status_line});
                if (resp.retry_after) |ra| {
                    try writer.interface.print("Retry-After: {s}\r\n", .{ra});
                }
                try writer.interface.print("Content-Length: {d}\r\nConnection: close\r\n\r\n", .{resp.body.len});
                try writer.interface.writeAll(resp.body);
                try writer.interface.flush();
                self.reached_stage.store(true, .seq_cst);
                self.stage_reached_event.set(io_mod.getIo());
                return;
            },
            .error_body_splat => |body_bytes| {
                try writer.interface.print(
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {d}\r\nConnection: close\r\n\r\n",
                    .{body_bytes},
                );
                try writer.interface.splatByteAll('e', body_bytes);
                try writer.interface.flush();
                self.reached_stage.store(true, .seq_cst);
                self.stage_reached_event.set(io_mod.getIo());
                return;
            },
        }
        self.reached_stage.store(true, .seq_cst);
        self.stage_reached_event.set(io_mod.getIo());
        while (!self.stopping.load(.seq_cst)) {
            self.stop_event.waitTimeout(io_mod.getIo(), .{ .duration = .{
                .clock = .awake,
                .raw = .fromSeconds(5),
            } }) catch |err| switch (err) {
                error.Timeout => break,
                error.Canceled => break,
            };
        }
    }
};

fn readCapturedRequest(alloc: Allocator, zio: std.Io, stream: std.Io.net.Stream) !CapturedRequest {
    var socket_buffer: [4096]u8 = undefined;
    var reader = stream.reader(zio, &socket_buffer);
    var head_buf: [16 * 1024]u8 = undefined;
    var head_len: usize = 0;
    while (head_len < head_buf.len) {
        head_buf[head_len] = try reader.interface.takeByte();
        head_len += 1;
        if (!std.mem.endsWith(u8, head_buf[0..head_len], "\r\n\r\n")) continue;
        const raw_head = head_buf[0 .. head_len - 4];
        const line_end = std.mem.find(u8, raw_head, "\r\n") orelse raw_head.len;
        const request_line = raw_head[0..line_end];
        var parts = std.mem.splitScalar(u8, request_line, ' ');
        const method = parts.next() orelse "";
        const target = parts.next() orelse "";
        const headers_slice = if (line_end + 2 <= raw_head.len) raw_head[line_end + 2 ..] else "";

        var content_length: usize = 0;
        var lines = std.mem.splitSequence(u8, headers_slice, "\r\n");
        while (lines.next()) |line| {
            const prefix = "content-length:";
            if (line.len < prefix.len or !std.ascii.eqlIgnoreCase(line[0..prefix.len], prefix)) continue;
            content_length = try std.fmt.parseInt(usize, std.mem.trim(u8, line[prefix.len..], " \t"), 10);
            break;
        }
        const body = try alloc.alloc(u8, content_length);
        errdefer alloc.free(body);
        if (content_length > 0) try reader.interface.readSliceAll(body);

        const owned_method = try alloc.dupe(u8, method);
        errdefer alloc.free(owned_method);
        const owned_target = try alloc.dupe(u8, target);
        errdefer alloc.free(owned_target);
        const owned_headers = try alloc.dupe(u8, headers_slice);
        return .{
            .method = owned_method,
            .target = owned_target,
            .headers_raw = owned_headers,
            .body = body,
        };
    }
    return error.TestRequestTooLarge;
}

const raw_answer_testing = @import("raw_answer_testing.zig");

const TestServerRun = struct {
    alloc: Allocator,
    fixture: TestResponseFixture,
    base_url: []u8,
    env: *raw_answer_testing.Env,
    state: TestRequestState = .{},

    fn start(alloc: Allocator, mode: TestResponseMode) !*@This() {
        const self = try alloc.create(@This());
        errdefer alloc.destroy(self);
        self.* = .{
            .alloc = alloc,
            .fixture = try TestResponseFixture.init(mode),
            .base_url = undefined,
            .env = undefined,
        };
        errdefer self.fixture.deinit(std.heap.c_allocator);
        try self.fixture.start();
        self.base_url = try alloc.print("http://127.0.0.1:{d}", .{self.fixture.port()});
        errdefer alloc.free(self.base_url);
        self.env = try raw_answer_testing.Env.install(alloc, &.{.{ base_url_env, self.base_url }});
        return self;
    }

    fn stream(self: *@This(), secret_value: []const u8, source: types.CredentialSource) !stream_provider.Result {
        var result = try agent_stream_provider.stream(self.alloc, self.state.request(secret_value, source));
        errdefer result.deinit(self.alloc);
        self.fixture.stop();
        if (self.fixture.failure) |err| return err;
        return result;
    }

    fn deinit(self: *@This()) void {
        self.env.deinit();
        self.alloc.free(self.base_url);
        self.fixture.deinit(std.heap.c_allocator);
        const alloc = self.alloc;
        alloc.destroy(self);
    }
};

fn testInteractionSse(
    comptime id: []const u8,
    comptime text: []const u8,
    comptime output_tokens: []const u8,
) []const u8 {
    return "event: interaction.created\n" ++
        "data: {\"event_type\":\"interaction.created\",\"interaction\":{\"id\":\"" ++ id ++ "\",\"status\":\"in_progress\",\"object\":\"interaction\",\"model\":\"gemini-4-hydrogen\"}}\n\n" ++
        "event: step.start\n" ++
        "data: {\"event_type\":\"step.start\",\"index\":0,\"step\":{\"type\":\"model_output\"}}\n\n" ++
        "event: step.delta\n" ++
        "data: {\"event_type\":\"step.delta\",\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"" ++ text ++ "\"}}\n\n" ++
        "event: step.stop\n" ++
        "data: {\"event_type\":\"step.stop\",\"index\":0}\n\n" ++
        "event: interaction.completed\n" ++
        "data: {\"event_type\":\"interaction.completed\",\"interaction\":{\"id\":\"" ++ id ++ "\",\"status\":\"completed\",\"usage\":{\"total_input_tokens\":5,\"total_output_tokens\":" ++ output_tokens ++ "}}}\n\n" ++
        "event: done\n" ++
        "data: [DONE]\n\n";
}

const monthly_allowance_body = "{\"error\":{\"code\":\"too_many_requests\",\"message\":\"You have reached your monthly allowance.\"}}";

const stream_fuzz = @import("stream_fuzz_testing.zig");

fn fuzzRefusalShowsNoKeyPiece(_: void, smith: *std.testing.Smith) !void {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const text = try stream_fuzz.heldKeyText(arena, smith, max_refusal_parse_bytes + 512);
    const body = if (smith.boolWeighted(1, 1))
        try arena.print("{{\"error\":{{\"code\":403,\"message\":{f},\"status\":\"PERMISSION_DENIED\"}}}}", .{std.json.fmt(text, .{})})
    else
        text;
    const message = try formatRefusedApiKeyMessage(std.testing.allocator, 403, body, stream_fuzz.held_key);
    defer secret.zeroAndFree(std.testing.allocator, message);
    try stream_fuzz.expectNoPieceOf(message, stream_fuzz.held_key);
}

const quota_body_prefix = "{\"error\":{\"code\":429,\"message\":\"Quota exceeded.\",\"details\":[{\"@type\":\"type.googleapis.com/google.rpc.QuotaFailure\",\"violations\":[{\"quotaId\":\"GenerateContentRequestsPerDayPerUserPerProjectPerModel\",\"quotaDimensions\":{\"model\":\"SECRET_MARK\"},\"quotaValue\":\"";
const daily_limit_quoting_body = quota_body_prefix ++ "250\"}]}]}}";
const zero_quota_quoting_body = quota_body_prefix ++ "0\"}]}]}}";
const plan_link_quoting_body = "{\"error\":{\"code\":402,\"message\":\"Upgrade at https://one.google.com/ai?u=SECRET_MARK to continue.\"}}";

fn expectStreamErrorWiped(comptime error_sse: []const u8) !void {
    const testing_allocator = @import("../core/shared/testing_allocator.zig");
    var scan: testing_allocator.ReleaseScan = .{ .needle = "SECRET_MARK" };
    const run = try TestServerRun.start(scan.allocator(), .{ .ok_sse = interaction_created_sse ++ error_sse });
    defer run.deinit();

    var result = try run.stream("SECRET_MARK", .gemini_api_key);
    try std.testing.expectEqual(stream_provider.FailureKind.unauthorized, result.failed.kind);
    try std.testing.expect(std.mem.find(u8, result.failed.detail.?, "SECRET_MARK") == null);
    result.deinit(scan.allocator());
    try scan.expectWiped();
}

const interaction_created_sse = "event: interaction.created\n" ++
    "data: {\"event_type\":\"interaction.created\",\"interaction\":{\"id\":\"int_1\",\"status\":\"in_progress\"}}\n\n";

const plan_allowance_429_body =
    \\{"error":{"code":"too_many_requests","message":"You've reached your monthly Google AI Ultra allowance in third-party apps. Switch to a Gemini API key (https://aistudio.google.com/apikey) or wait for it to reset."}}
;

