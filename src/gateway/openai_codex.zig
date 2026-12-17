const std = @import("std");
const text_utils = @import("../core/shared/text_utils.zig");
const debug_trace = @import("../core/shared/debug_trace.zig");
const chatgpt_oauth = @import("../core/auth/chatgpt_oauth.zig");
const image_attachments = @import("../core/images/image_attachments.zig");
const secret = @import("../core/auth/secret.zig");
const stream_provider = @import("../core/agent/stream_provider.zig");
const io_mod = @import("../core/shared/io.zig");
const types = @import("../core/shared/types.zig");
const durable_model = @import("../core/shared/durable_model.zig");
const gateway_client = @import("client.zig");
const chat_completions_protocol = @import("chat_completions_protocol.zig");
const responses_protocol = @import("responses_protocol.zig");
const woozlit_model_policy = @import("woozlit_model_policy.zig");
const tool_call_ids = @import("tool_call_ids.zig");
const sse_stream = @import("sse.zig");
const model_tool_schema = @import("../core/tooling/model_tool_schema.zig");
const provider_set = @import("../core/gateway/provider_set.zig");

const Allocator = std.mem.Allocator;
const endpoint = "https://chatgpt.com/backend-api/codex/responses";
const e2e_endpoint_env = "VOUY_TEST_OPENAI_CODEX_RESPONSES_URL";
const max_error_body_bytes: usize = 1024 * 1024;
const max_sse_line_bytes: usize = 32 * 1024 * 1024;
const max_sse_aggregate_bytes: usize = 64 * 1024 * 1024;
const max_sse_events: usize = 100_000;
const max_tool_calls: usize = 128;
const max_tool_identity_bytes: usize = 1024;
const max_tool_arguments_bytes: usize = 4 * 1024 * 1024;
const max_provider_state_bytes: usize = 4 * 1024 * 1024;
const transfer_buffer_bytes: usize = 256 * 1024;
const connect_timeout_ms: i64 = 30_000;

const CodexLimits = struct {
    aggregate_bytes: usize = max_sse_aggregate_bytes,
    events: usize = max_sse_events,
    tool_calls: usize = max_tool_calls,
    tool_identity_bytes: usize = max_tool_identity_bytes,
    tool_arguments_bytes: usize = max_tool_arguments_bytes,
    provider_state_bytes: usize = max_provider_state_bytes,
};

pub const agent_stream_provider = stream_provider.Provider{
    .stream_fn = streamCompletion,
    .build_request_fn = buildRequestForProvider,
    .project_replay_fn = responses_protocol.selectReplayParts,
    // Codex sends its replies' encrypted reasoning back, and GPT-6 and later
    // keep it only after the exact messages it was written after.
    .binds_reasoning_fn = woozlit_model_policy.bindsReasoningAnyForm,
    .from_openai_or_anthropic_fn = woozlit_model_policy.fromOpenAIOrAnthropic,
};

fn validateModel(model: []const u8) !void {
    if (model.len == 0 or model.len > durable_model.max_bytes) return error.InvalidOpenAICodexModel;
    for (model) |byte| {
        if (byte <= 0x20 or byte == 0x7f) return error.InvalidOpenAICodexModel;
    }
}

/// The capabilities every Codex provider bundle declares, in the CLI and in
/// libvouy. `buildRequest` never writes an output limit, so a resend that only
/// raises the limit would repeat the request. The Codex models catalog lists
/// every model the account can use, so it checks subagent overrides.
pub const bundle_capabilities: provider_set.Bundle.Capabilities = .{
    .sends_output_limit = false,
    .authoritative_model_catalog = true,
};

pub fn buildRequest(
    alloc: Allocator,
    request: stream_provider.RequestData,
) ![]u8 {
    try request.validatePrompt();
    try validateModel(request.model);
    const budget: image_attachments.CaptureBudget = if (request.budget) |value|
        .{ .deadline = value.deadline, .cancel_flag = value.cancel_flag }
    else
        .{};
    try budget.check();
    const projected = try types.projectProviderReplay(alloc, request.messages, .{ .provider = .codex, .model = request.model });
    defer if (projected) |messages| alloc.free(messages);
    if (projected != null) debug_trace.logf("gateway", "provider_replay_omitted provider=codex reason=source_mismatch", .{});

    var instructions: std.Io.Writer.Allocating = .init(alloc);
    defer instructions.deinit();
    for (request.instructions) |instruction| {
        const text = instruction.content.?;
        if (text.len == 0) continue;
        if (instructions.written().len > 0) try instructions.writer.writeAll("\n\n");
        try instructions.writer.writeAll(text);
    }
    if (instructions.written().len == 0) try instructions.writer.writeAll("You are a helpful assistant.");

    var out: std.Io.Writer.Allocating = .init(alloc);
    errdefer out.deinit();
    const writer = &out.writer;
    try writer.writeAll("{\"model\":");
    try text_utils.writeJsonCompact(request.model, writer);
    try writer.writeAll(",\"store\":false,\"stream\":true,\"input\":[");
    // The stable prompt leads `input`, so later requests share its bytes as a cached prefix.
    try writer.writeAll("{\"role\":\"developer\",\"content\":[{\"type\":\"input_text\",\"text\":");
    try text_utils.writeJsonCompact(instructions.written(), writer);
    try writer.writeAll("}]}");
    const developer_end = out.written().len;
    try writer.writeByte(',');
    const items_start = out.written().len;
    try writeResponsesInput(writer, std.heap.c_allocator, projected orelse request.messages, request.verified_images, budget);
    // No message wrote an item, so drop the separator: JSON has no trailing comma.
    if (out.written().len == items_start) out.shrinkRetainingCapacity(developer_end);
    try writer.writeByte(']');

    _ = try responses_protocol.writeTools(writer, alloc, request.tools);
    try writer.writeAll(",\"tool_choice\":");
    try text_utils.writeJsonCompact(request.tool_choice.label(), writer);
    try writer.writeAll(",\"parallel_tool_calls\":true,\"include\":[\"reasoning.encrypted_content\"]");
    // Codex exposes Fast mode as its priority service tier for supported
    // ChatGPT subscription models.
    if (request.provider_options.fast) try writer.writeAll(",\"service_tier\":\"priority\"");

    try writer.writeAll(",\"text\":{\"verbosity\":\"low\"");
    if (request.response_format) |format| {
        if (format.schema != .object) return error.InvalidStructuredResponseSchema;
        try writer.writeAll(",\"format\":{\"type\":\"json_schema\",\"name\":");
        try text_utils.writeJsonCompact(format.name, writer);
        try writer.writeAll(",\"description\":");
        try text_utils.writeJsonCompact(format.description, writer);
        try writer.writeAll(",\"schema\":");
        try text_utils.writeJsonCompact(format.schema, writer);
        try writer.writeAll(",\"strict\":true}");
    }
    try writer.writeByte('}');

    if (request.provider_options.reasoning) |effort| {
        const label = if (std.mem.eql(u8, effort.label(), "minimal")) "low" else effort.label();
        try writer.writeAll(",\"reasoning\":{\"effort\":");
        try text_utils.writeJsonCompact(label, writer);
        try writer.writeAll(",\"summary\":\"auto\"}");
    }
    // The ChatGPT Codex endpoint chooses the model's output limit and rejects
    // the public Responses API max_output_tokens parameter.
    try writer.writeByte('}');
    return out.toOwnedSlice();
}

fn buildRequestForProvider(
    _: ?*anyopaque,
    alloc: Allocator,
    request: stream_provider.RequestData,
) anyerror![]u8 {
    return buildRequest(alloc, request);
}

fn writeResponsesInput(
    writer: *std.Io.Writer,
    alloc: Allocator,
    messages: []const types.ChatMessage,
    images: ?[]const image_attachments.VerifiedSnapshot,
    budget: image_attachments.CaptureBudget,
) !void {
    return responses_protocol.writeInput(writer, alloc, messages, images, .{
        .tool_calls = max_tool_calls,
        .tool_identity_bytes = max_tool_identity_bytes,
        .tool_arguments_bytes = max_tool_arguments_bytes,
        .provider_state_bytes = max_provider_state_bytes,
    }, budget) catch |err| switch (err) {
        error.ProviderStateTooLarge => error.OpenAICodexProviderStateTooLarge,
        error.InvalidProviderState => error.InvalidOpenAICodexProviderState,
        error.ToolCallLimitExceeded => error.OpenAICodexToolCallLimitExceeded,
        error.ToolArgumentsTooLarge => error.OpenAICodexToolArgumentsTooLarge,
        else => err,
    };
}

fn streamCompletion(
    _: ?*anyopaque,
    alloc: Allocator,
    request: stream_provider.ModelRequest,
) !stream_provider.Result {
    if (request.cancel_flag.load(.seq_cst)) return stream_provider.failResult(error.Cancelled);
    if (!acceptsCredential(request.credential)) {
        return stream_provider.failResult(error.CodexSubscriptionCredentialRequired);
    }
    try validateModel(request.model);
    const payload = request.prepared_request_body orelse
        try buildRequest(alloc, request.data());
    defer if (request.prepared_request_body == null) alloc.free(payload);
    var operation = PreparedStreamOperation{
        .alloc = alloc,
        .request = request,
        .payload = payload,
    };
    return (if (request.deadline) |deadline|
        gateway_client.runBoundedHttpOperation(
            stream_provider.Result,
            alloc,
            request.cancel_flag,
            deadline,
            &operation,
        )
    else
        operation.run()) catch |err| {
        if (request.cancel_flag.load(.seq_cst)) return stream_provider.failResult(error.Cancelled);
        request.attempt_evidence.network_failure = gateway_client.networkFailureEvidence(err, request.delivery.load());
        return err;
    };
}

const PreparedStreamOperation = struct {
    alloc: Allocator,
    request: stream_provider.ModelRequest,
    payload: []const u8,

    pub fn run(self: *@This()) !stream_provider.Result {
        return streamPrepared(self.alloc, self.request, self.payload);
    }
};

/// True for the credentials a Codex request may use: a ChatGPT subscription,
/// or a host that authorizes the request itself.
pub fn acceptsCredential(lease: stream_provider.CredentialLease) bool {
    const source = lease.credentialSource() orelse return false;
    return source == .chatgpt_subscription or source == .host_managed;
}

/// The Responses endpoint, or a loopback test endpoint from the environment.
/// Borrowed; static or environment-owned.
pub fn responsesEndpoint() error{InvalidE2EOpenAICodexEndpoint}![]const u8 {
    const override = io_mod.getenv(e2e_endpoint_env) orelse return endpoint;
    if (!gateway_client.isLoopbackHttpUrl(override)) return error.InvalidE2EOpenAICodexEndpoint;
    return override;
}

pub const max_extra_headers = 6;

/// Writes the Codex headers other than authorization and content type into
/// `buf` and returns the used prefix. Values are borrowed from the arguments.
pub fn extraHeaders(
    buf: *[max_extra_headers]std.http.Header,
    account_id: ?[]const u8,
    session_id: ?[]const u8,
) []std.http.Header {
    var count: usize = 0;
    if (account_id) |value| {
        buf[count] = .{ .name = "chatgpt-account-id", .value = value };
        count += 1;
    }
    buf[count] = .{ .name = "originator", .value = "vouy" };
    count += 1;
    buf[count] = .{ .name = "OpenAI-Beta", .value = "responses=experimental" };
    count += 1;
    buf[count] = .{ .name = "accept", .value = "text/event-stream" };
    count += 1;
    if (session_id) |value| if (value.len > 0) {
        buf[count] = .{ .name = "session-id", .value = value };
        count += 1;
        buf[count] = .{ .name = "x-client-request-id", .value = value };
        count += 1;
    };
    return buf[0..count];
}

pub const RequestAuthHeaders = struct {
    authorization: ?[]u8 = null,
    account_id: ?[]u8 = null,

    pub fn deinit(self: *RequestAuthHeaders, alloc: Allocator) void {
        if (self.authorization) |value| secret.zeroAndFree(alloc, value);
        if (self.account_id) |value| alloc.free(value);
        self.* = .{};
    }
};

/// Authorization for a direct ChatGPT credential; empty for a host-managed one,
/// whose host adds its own. The caller owns the result.
pub fn requestAuthHeaders(alloc: Allocator, auth: stream_provider.CredentialLease) !RequestAuthHeaders {
    return switch (auth) {
        .host_managed => .{},
        .direct => |direct| blk: {
            const authorization = try secret.allocPrint(alloc, "Bearer {s}", .{direct.secret_bytes});
            errdefer secret.zeroAndFree(alloc, authorization);
            const account_id = if (direct.account_id) |account|
                try alloc.dupe(u8, account)
            else
                try chatgpt_oauth.extractAccountId(alloc, direct.secret_bytes);
            errdefer alloc.free(account_id);
            if (!types.validCredentialAccountId(account_id)) {
                return error.InvalidChatGptSubscriptionAccount;
            }
            break :blk .{
                .authorization = authorization,
                .account_id = account_id,
            };
        },
    };
}

pub fn streamPrepared(
    alloc: Allocator,
    request: stream_provider.ModelRequest,
    payload: []const u8,
) !stream_provider.Result {
    if (request.cancel_flag.load(.seq_cst)) return stream_provider.failResult(error.Cancelled);
    var auth_headers = try requestAuthHeaders(alloc, request.credential);
    defer auth_headers.deinit(alloc);
    const request_endpoint = responsesEndpoint() catch |err| return stream_provider.failResult(err);
    const uri = try std.Uri.parse(request_endpoint);

    var extra_headers_buf: [max_extra_headers]std.http.Header = undefined;
    const extra_headers = extraHeaders(&extra_headers_buf, auth_headers.account_id, request.session_id);

    const connect_deadline = std.Io.Clock.Timestamp.fromNow(io_mod.getIo(), .{
        .clock = .awake,
        .raw = .fromMilliseconds(connect_timeout_ms),
    });
    try request.admission.admit();
    var opened = try gateway_client.openBoundedPost(request.cancel_flag, connect_deadline, .{
        .uri = uri,
        .authorization = auth_headers.authorization,
        .extra_headers = extra_headers,
    });
    defer opened.deinit();
    const http_request = &opened.request;
    var watch: gateway_client.ConnectionWatch = .init(.{
        .patient = true,
        .stall_timeout_ms = gateway_client.ConnectionWatch.bodyStallTimeoutMs(request.deadline),
    });
    defer watch.stop();
    if (http_request.connection) |connection|
        try watch.start(request.cancel_flag, null, connection.stream_writer.stream);
    if (request.cancel_flag.load(.seq_cst)) return error.Cancelled;

    http_request.transfer_encoding = .{ .content_length = payload.len };
    var send_buffer: [8192]u8 = undefined;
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
        // Read before the body, whose reads reuse the buffer the head's
        // header bytes live in.
        const retry_after = gateway_client.retryAfterSeconds(response.head);
        var transfer: [16 * 1024]u8 = undefined;
        defer std.crypto.secureZero(u8, &transfer);
        const reader = response.reader(&transfer);
        const body = secret.allocRemaining(alloc, reader, .limited(max_error_body_bytes)) catch |err| switch (err) {
            error.StreamTooLong => try alloc.dupe(u8, "OpenAI Codex error response exceeded the local limit"),
            else => return err,
        };
        const kind = gateway_client.httpFailureKind(alloc, .fromHttpStatus(response.head.status), body);
        return .{
            .failed = .{
                .kind = kind,
                .http_status = response.head.status,
                // The body can quote the token this request sent, and the detail
                // reaches the transcript and the trace.
                .detail = try chat_completions_protocol.redactOwnedErrorBody(alloc, body, request.credential.secret()),
                .retry_after_seconds = retry_after,
                .ownership = .owned,
            },
        };
    }

    // Its frames, an error event's too, can quote the token.
    var transfer_buffer: [transfer_buffer_bytes]u8 = undefined;
    defer std.crypto.secureZero(u8, &transfer_buffer);
    var result = completeFromStream(alloc, request, response.reader(&transfer_buffer), watch.progress()) catch |err| return watch.failure(err);
    if (watch.finish()) |err| {
        result.deinit(alloc);
        return err;
    }
    return result;
}

/// Parses one successful Codex event stream into a completion with its
/// subscription usage. The result owns the completion.
pub fn completeFromStream(
    alloc: Allocator,
    request: stream_provider.ModelRequest,
    reader: *std.Io.Reader,
    progress: ?sse_stream.Progress,
) !stream_provider.Result {
    var events = request.events;
    var key_slot: [1][]const u8 = undefined;
    var completion = try consumeSse(
        alloc,
        reader,
        &events,
        stream_provider.EventSink.onContentChunk,
        stream_provider.EventSink.onToolStart,
        stream_provider.EventSink.onReasoningChunk,
        stream_provider.EventSink.onReasoningStart,
        stream_provider.EventSink.onToolInputChunk,
        request.cancel_flag,
        request.content_capture_limit,
        .{},
        progress,
        .{ .messages = request.messages, .current_turn_messages = request.current_turn_messages },
        chat_completions_protocol.secretList(&key_slot, request.credential.secret()),
    );
    errdefer {
        var owned = stream_provider.Result{ .completed = .{
            .completion = completion,
            .ownership = .owned,
        } };
        owned.deinit(alloc);
    }
    // An error event can quote the token this request sent, as an error body can.
    try chat_completions_protocol.redactCompletionFailureDetail(alloc, &completion, request.credential.secret());
    return .{ .completed = .{
        .completion = completion,
        .ownership = .owned,
    } };
}

fn consumeSse(
    alloc: Allocator,
    reader: *std.Io.Reader,
    callback_ctx: *anyopaque,
    on_content_chunk: stream_provider.StreamCallback,
    on_tool_start: ?stream_provider.ToolStartCallback,
    on_reasoning_chunk: ?stream_provider.StreamCallback,
    on_reasoning_start: ?stream_provider.ReasoningStartCallback,
    on_tool_input_chunk: ?stream_provider.StreamCallback,
    cancel_flag: *std.atomic.Value(bool),
    content_capture_limit: ?usize,
    limits: CodexLimits,
    progress: ?sse_stream.Progress,
    conversation: tool_call_ids.Conversation,
    /// The token the request sent, which the failure detail masks.
    secrets: []const []const u8,
) !types.ModelCompletion {
    var reducer = try responses_protocol.Reducer.init(alloc, conversation);
    defer reducer.deinit(alloc);
    reducer.secrets = secrets;
    var sse: sse_stream.Reader = .{ .max_event_bytes = max_sse_line_bytes, .progress = progress };
    defer sse.deinit(alloc);
    const callbacks = responses_protocol.StreamCallbacks{
        .context = callback_ctx,
        .on_content = on_content_chunk,
        .on_tool_start = on_tool_start,
        .on_reasoning = on_reasoning_chunk,
        .on_reasoning_start = on_reasoning_start,
        .on_tool_input = on_tool_input_chunk,
    };
    const stream_limits = responses_protocol.StreamLimits{
        .aggregate_bytes = limits.aggregate_bytes,
        .events = limits.events,
        .tool_calls = limits.tool_calls,
        .tool_identity_bytes = limits.tool_identity_bytes,
        .tool_arguments_bytes = limits.tool_arguments_bytes,
        .provider_state_bytes = limits.provider_state_bytes,
    };
    while (sse.next(alloc, reader, cancel_flag) catch |err| return mapReducerError(err)) |json_text| {
        if (std.mem.eql(u8, json_text, "[DONE]")) break;
        if (reducer.applyJson(
            alloc,
            json_text,
            callbacks,
            cancel_flag,
            content_capture_limit,
            stream_limits,
        ) catch |err| return mapReducerError(err)) break;
    }
    return reducer.finish(alloc, cancel_flag, stream_limits) catch |err|
        return mapReducerError(err);
}

fn mapReducerError(err: anyerror) anyerror {
    return switch (err) {
        error.EventTooLarge => error.OpenAICodexSseEventTooLarge,
        error.InvalidEvent => error.InvalidOpenAICodexSseEvent,
        error.MalformedEvent => error.MalformedOpenAICodexSseEvent,
        error.StreamIncomplete => error.OpenAICodexStreamIncomplete,
        error.ToolCallLimitExceeded => error.OpenAICodexToolCallLimitExceeded,
        error.ToolArgumentsTooLarge => error.OpenAICodexToolArgumentsTooLarge,
        error.ResourceLimitExceeded => error.OpenAICodexResourceLimitExceeded,
        else => err,
    };
}

fn makeSizedProviderState(alloc: Allocator, size: usize) ![]u8 {
    const prefix = "[{\"type\":\"reasoning\",\"encrypted_content\":\"";
    const suffix = "\"}]";
    if (size < prefix.len + suffix.len) return error.TestProviderStateSizeTooSmall;
    const state = try alloc.alloc(u8, size);
    @memcpy(state[0..prefix.len], prefix);
    @memset(state[prefix.len .. size - suffix.len], 'x');
    @memcpy(state[size - suffix.len ..], suffix);
    return state;
}

fn makeSizedToolArguments(alloc: Allocator, size: usize) ![]u8 {
    const prefix = "{\"value\":\"";
    const suffix = "\"}";
    if (size < prefix.len + suffix.len) return error.TestToolArgumentsSizeTooSmall;
    const arguments = try alloc.alloc(u8, size);
    @memcpy(arguments[0..prefix.len], prefix);
    @memset(arguments[prefix.len .. size - suffix.len], 'x');
    @memcpy(arguments[size - suffix.len ..], suffix);
    return arguments;
}

fn buildOpenAICodexReplay(messages: []const types.ChatMessage) ![]u8 {
    return buildRequest(std.testing.allocator, .{
        .model = "gpt-5.6-sol",
        .messages = messages,
        .tool_choice = .none,
        .provider_options = .{},
    });
}

fn expectOpenAICodexReplaySuccess(messages: []const types.ChatMessage) !void {
    const body = try buildOpenAICodexReplay(messages);
    std.testing.allocator.free(body);
}

fn expectOpenAICodexReplayError(expected: anyerror, messages: []const types.ChatMessage) !void {
    const result = buildOpenAICodexReplay(messages);
    if (result) |body| {
        std.testing.allocator.free(body);
        return error.TestExpectedOpenAICodexReplayError;
    } else |err| {
        try std.testing.expectEqual(expected, err);
    }
}

/// The failure detail a Codex reply of `wire` hands out to a request that
/// sent `token`. The caller frees it.
fn testCodexDetail(alloc: Allocator, wire: []const u8, token: []const u8) ![]u8 {
    const raw_answer_testing = @import("raw_answer_testing.zig");
    const answer = try raw_answer_testing.httpAnswer(alloc, "200 OK", wire);
    defer alloc.free(answer);
    var server = try raw_answer_testing.AnswerServer.start(alloc, answer);
    const url = try server.url(alloc, "/responses");
    defer alloc.free(url);
    const environment = try raw_answer_testing.Env.install(alloc, &.{.{ e2e_endpoint_env, url }});
    defer environment.deinit();
    var cancelled = std.atomic.Value(bool).init(false);
    var delivery = stream_provider.DeliveryCertainty.init();
    var evidence: stream_provider.AttemptEvidence = .{};
    var callback_context: u8 = 0;
    const messages = [_]types.ChatMessage{.{ .role = .user, .content = "Hello." }};
    const streamed = agent_stream_provider.stream(alloc, .{
        .credential = .{ .direct = .{ .secret_bytes = token, .source = .chatgpt_subscription, .account_id = "acct_codex_test" } },
        .model = "gpt-5.6-sol",
        .retry_count = 1,
        .messages = &messages,
        .tool_choice = .none,
        .provider_options = .{},
        .trace_ctx = .{},
        .content_capture_limit = null,
        .delivery = &delivery,
        .attempt_evidence = &evidence,
        .events = .{ .context = &callback_context, .emit_fn = struct {
            fn ignore(_: *anyopaque, _: stream_provider.Event) void {}
        }.ignore },
        .admission = .{ .context = &callback_context, .admit_fn = struct {
            fn admit(_: *anyopaque) anyerror!void {}
        }.admit },
        .cancel_flag = &cancelled,
    });
    if (streamed) |_| try server.finish() else |_| server.abandon();
    var result = try streamed;
    defer result.deinit(alloc);
    return alloc.dupe(u8, result.completed.completion.provider_failure_detail.?);
}

fn consumeOpenAICodexTestSse(sse_text: []const u8, limits: CodexLimits) !types.ModelCompletion {
    var reader: std.Io.Reader = .fixed(sse_text);
    var cancelled = std.atomic.Value(bool).init(false);
    var callback_context: u8 = 0;
    return consumeSse(
        std.testing.allocator,
        &reader,
        &callback_context,
        struct {
            fn ignore(_: *anyopaque, _: []const u8) void {}
        }.ignore,
        null,
        null,
        null,
        null,
        &cancelled,
        null,
        limits,
        null,
        .{},
        &.{},
    );
}

fn freeOpenAICodexTestCompletion(completion: types.ModelCompletion) void {
    if (completion.content) |value| std.testing.allocator.free(@constCast(value));
    types.freeToolCallSlice(std.testing.allocator, @constCast(completion.tool_calls));
    if (completion.generation_id) |value| std.testing.allocator.free(@constCast(value));
    if (completion.provider_state_json) |value| std.testing.allocator.free(@constCast(value));
}

fn expectOpenAICodexSseError(expected: anyerror, sse_text: []const u8, limits: CodexLimits) !void {
    const result = consumeOpenAICodexTestSse(sse_text, limits);
    if (result) |completion| {
        freeOpenAICodexTestCompletion(completion);
        return error.TestExpectedOpenAICodexSseError;
    } else |err| {
        try std.testing.expectEqual(expected, err);
    }
}

const stream_fuzz = @import("stream_fuzz_testing.zig");

fn fuzzResponsesChunkedStream(_: void, smith: *std.testing.Smith) !void {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    var reasoning: stream_fuzz.Text = .{};
    try reasoning.generate(arena, smith, "", "", false);
    var content: stream_fuzz.Text = .{};
    try content.generate(arena, smith, "", "", false);
    const with_tool = smith.boolWeighted(1, 1);
    var arguments: stream_fuzz.Text = .{};
    try arguments.generate(arena, smith, "{\"path\":\"", "\"}", true);

    // Each output item has its own index. Its closing `output_item.done`
    // event is optional, and when sent it repeats the complete text.
    var wire_buffer: std.Io.Writer.Allocating = .init(arena);
    const wire = &wire_buffer.writer;
    var index: usize = 0;
    if (reasoning.text.items.len > 0) {
        try wire.print("data: {{\"type\":\"response.output_item.added\",\"output_index\":{d},\"item\":{{\"type\":\"reasoning\"}}}}\n\n", .{index});
        for (try reasoning.pieces(arena)) |piece| {
            try wire.print("data: {{\"type\":\"response.reasoning_summary_text.delta\",\"output_index\":{d},\"delta\":{f}}}\n\n", .{ index, std.json.fmt(piece, .{}) });
        }
        if (smith.boolWeighted(1, 1)) {
            try wire.print("data: {{\"type\":\"response.output_item.done\",\"output_index\":{d},\"item\":{{\"id\":\"rs_1\",\"type\":\"reasoning\",\"summary\":[],\"encrypted_content\":\"opaque\"}}}}\n\n", .{index});
        }
        index += 1;
    }
    if (content.text.items.len > 0) {
        try wire.print("data: {{\"type\":\"response.output_item.added\",\"output_index\":{d},\"item\":{{\"type\":\"message\"}}}}\n\n", .{index});
        for (try content.pieces(arena)) |piece| {
            if (smith.boolWeighted(1, 7)) try wire.writeAll(": ping\n\n");
            try wire.print("data: {{\"type\":\"response.output_text.delta\",\"output_index\":{d},\"delta\":{f}}}\n\n", .{ index, std.json.fmt(piece, .{}) });
        }
        if (smith.boolWeighted(1, 1)) {
            try wire.print("data: {{\"type\":\"response.output_item.done\",\"output_index\":{d},\"item\":{{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":{f}}}]}}}}\n\n", .{ index, std.json.fmt(content.text.items, .{}) });
        }
        index += 1;
    }
    if (with_tool) {
        try wire.print("data: {{\"type\":\"response.output_item.added\",\"output_index\":{d},\"item\":{{\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"read_file\"}}}}\n\n", .{index});
        for (try arguments.pieces(arena)) |piece| {
            try wire.print("data: {{\"type\":\"response.function_call_arguments.delta\",\"output_index\":{d},\"delta\":{f}}}\n\n", .{ index, std.json.fmt(piece, .{}) });
        }
        if (smith.boolWeighted(1, 1)) {
            try wire.print("data: {{\"type\":\"response.output_item.done\",\"output_index\":{d},\"item\":{{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"read_file\",\"arguments\":{f}}}}}\n\n", .{ index, std.json.fmt(arguments.text.items, .{}) });
        }
    }
    try wire.writeAll("data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":10,\"output_tokens\":4}}}\n\n");

    const read_buffer = try stream_fuzz.readBuffer(arena, smith);
    var fixed = std.Io.Reader.fixed(wire_buffer.written());
    var source = fixed.limited(.unlimited, read_buffer);
    var deltas: stream_fuzz.Deltas = .{ .alloc = arena };
    var cancelled = std.atomic.Value(bool).init(false);
    const completion = try consumeSse(std.testing.allocator, &source.interface, &deltas, stream_fuzz.Deltas.onContent, null, stream_fuzz.Deltas.onReasoning, null, null, &cancelled, null, .{}, null, .{}, &.{stream_fuzz.held_key});
    defer {
        if (completion.content) |value| std.testing.allocator.free(@constCast(value));
        types.freeToolCallSlice(std.testing.allocator, @constCast(completion.tool_calls));
        if (completion.provider_state_json) |value| std.testing.allocator.free(@constCast(value));
    }

    try std.testing.expectEqualStrings(content.text.items, completion.content orelse "");
    try deltas.expectEqual(content.text.items, reasoning.text.items);
    try stream_fuzz.expectToolCall(completion.tool_calls, with_tool, "call_1", arguments.text.items);
}

/// The completion of a Responses stream read from `reader` by a request that
/// sent `secrets`. Free it with `freeCodexFailedCompletion`.
fn consumeCodexTestSseSending(reader: *std.Io.Reader, secrets: []const []const u8) !types.ModelCompletion {
    var cancelled = std.atomic.Value(bool).init(false);
    var callback_context: u8 = 0;
    const ignore = struct {
        fn chunk(_: *anyopaque, _: []const u8) void {}
    }.chunk;
    return consumeSse(std.testing.allocator, reader, &callback_context, ignore, null, null, null, null, &cancelled, null, .{}, null, .{}, secrets);
}

fn freeCodexFailedCompletion(completion: types.ModelCompletion) void {
    if (completion.provider_failure_detail) |value| std.testing.allocator.free(@constCast(value));
    freeOpenAICodexTestCompletion(completion);
}

fn fuzzResponsesErrorShowsNoKeyPiece(_: void, smith: *std.testing.Smith) !void {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const code = try stream_fuzz.heldKeyText(arena, smith, 64);
    const message = try stream_fuzz.heldKeyText(arena, smith, 2 * types.ModelFailureDiagnostic.max_bytes);
    // A custom connection also sends a header value, which can sit inside the key.
    const secrets: []const []const u8 = if (smith.boolWeighted(1, 1)) &.{ stream_fuzz.inner_key, stream_fuzz.held_key } else &.{stream_fuzz.held_key};
    const wire = try arena.print("data: {{\"type\":\"error\",\"code\":{f},\"message\":{f}}}\n\n", .{ std.json.fmt(code, .{}), std.json.fmt(message, .{}) });
    const read_buffer = try stream_fuzz.readBuffer(arena, smith);
    var fixed = std.Io.Reader.fixed(wire);
    var source = fixed.limited(.unlimited, read_buffer);
    const completion = try consumeCodexTestSseSending(&source.interface, secrets);
    defer freeCodexFailedCompletion(completion);
    try stream_fuzz.expectNoPieceOf(completion.provider_failure_detail orelse "", stream_fuzz.held_key);
}

