const std = @import("std");
const text_utils = @import("../shared/text_utils.zig");
const builtin = @import("builtin");
const chatgpt_oauth = @import("chatgpt_oauth.zig");
const chatgpt_session = @import("chatgpt_session.zig");
const gemini_api_key = @import("gemini_api_key.zig");
const google_oauth = @import("google_oauth.zig");
const google_session = @import("google_session.zig");
const grok_oauth = @import("grok_oauth.zig");
const grok_session = @import("grok_session.zig");
const debug_trace = @import("../shared/debug_trace.zig");
const gateway_endpoint = @import("../gateway_endpoint/gateway_endpoint.zig");
const host = @import("../hosts/host.zig");
const io_mod = @import("../shared/io.zig");
const native_keychain = @import("../hosts/native_keychain.zig");
const model_provider = @import("../config/model_provider.zig");
const provider_catalog = @import("provider_catalog.zig");
const oauth = @import("oauth.zig");
const oauth_session = @import("oauth_session.zig");
const oauth_transport = @import("oauth_transport.zig");
const profile_paths = @import("../shared/profile_paths.zig");
const secret = @import("secret.zig");
const sign_in_trace = @import("sign_in_trace.zig");
const types = @import("../shared/types.zig");

pub const Source = types.CredentialSource;

pub const AuthMode = enum {
    local,
    host_managed,
};

pub const AuthModeError = error{InvalidAuthMode};

pub fn parseAuthMode(value: ?[]const u8) AuthModeError!AuthMode {
    const raw = value orelse return .local;
    if (std.mem.eql(u8, raw, "local")) return .local;
    if (std.mem.eql(u8, raw, "host-managed")) return .host_managed;
    return error.InvalidAuthMode;
}

pub const CatalogPublicOnly = union(enum) {
    no_credential,
    vouy_login_team_required,
    vouy_login_refresh_required,
    credential_refresh_required: Source,
    credential_refresh_failed: Source,
    authenticated_credential_rejected: Source,
    chatgpt_subscription,
    grok_subscription,

    fn credentialSource(self: CatalogPublicOnly) ?Source {
        return switch (self) {
            .no_credential => null,
            .vouy_login_team_required, .vouy_login_refresh_required => .vouy_login,
            .credential_refresh_required => |source| source,
            .credential_refresh_failed => |source| source,
            .authenticated_credential_rejected => |source| source,
            .chatgpt_subscription => .chatgpt_subscription,
            .grok_subscription => .grok_subscription,
        };
    }
};

pub const CatalogPublicOnlyReason = std.meta.Tag(CatalogPublicOnly);

pub const CatalogAuthenticatedSource = enum {
    woozlit_oidc_token,
    ai_gateway_api_key,
    vouy_login,
    stored_key,
    chatgpt_subscription,
    grok_subscription,
    gemini_api_key,
    google_subscription,

    fn credentialSource(self: CatalogAuthenticatedSource) Source {
        return switch (self) {
            .woozlit_oidc_token => .woozlit_oidc_token,
            .ai_gateway_api_key => .ai_gateway_api_key,
            .vouy_login => .vouy_login,
            .stored_key => .stored_key,
            .chatgpt_subscription => .chatgpt_subscription,
            .grok_subscription => .grok_subscription,
            .gemini_api_key => .gemini_api_key,
            .google_subscription => .google_subscription,
        };
    }
};

const CatalogAuthority = enum {
    automatic,
    explicit,
};

/// A borrowed authorization decision for one model-catalog request. Public-only
/// states cannot carry credential or team bytes; authenticated states carry the
/// only values the request is allowed to send.
pub const CatalogAccess = union(enum) {
    public_only: CatalogPublicOnly,
    authenticated: struct {
        source: CatalogAuthenticatedSource,
        credential: []const u8,
        team_context: ?[]const u8,
        account_id: ?[]const u8 = null,
        authority: CatalogAuthority = .automatic,
    },
    host_managed,

    pub fn credentialSource(self: CatalogAccess) ?Source {
        return switch (self) {
            .public_only => |access| access.credentialSource(),
            .authenticated => |access| access.source.credentialSource(),
            .host_managed => .host_managed,
        };
    }

    pub fn publicOnlyReason(self: CatalogAccess) ?CatalogPublicOnlyReason {
        const access = self.publicOnly() orelse return null;
        return std.meta.activeTag(access);
    }

    pub fn publicOnly(self: CatalogAccess) ?CatalogPublicOnly {
        return switch (self) {
            .public_only => |access| access,
            .authenticated, .host_managed => null,
        };
    }

    pub fn publicFallbackAfterRejection(self: CatalogAccess) ?CatalogAccess {
        return switch (self) {
            .public_only => null,
            .authenticated => |access| if (access.authority == .explicit or
                access.source == .chatgpt_subscription or
                access.source == .grok_subscription or
                access.source == .gemini_api_key or
                access.source == .google_subscription)
                null
            else
                .{
                    .public_only = .{
                        .authenticated_credential_rejected = access.source.credentialSource(),
                    },
                },
            .host_managed => null,
        };
    }

    /// The same access with another token for the same sign-in, such as one
    /// renewed after the first was rejected. Public access is unchanged.
    pub fn withCredential(self: CatalogAccess, credential: []const u8) CatalogAccess {
        return switch (self) {
            .authenticated => |access| blk: {
                var renewed = access;
                renewed.credential = credential;
                break :blk .{ .authenticated = renewed };
            },
            .public_only, .host_managed => self,
        };
    }

    pub fn withExplicitAuthority(self: CatalogAccess) CatalogAccess {
        return switch (self) {
            .public_only => |access| .{ .public_only = access },
            .authenticated => |access| .{ .authenticated = .{
                .source = access.source,
                .credential = access.credential,
                .team_context = access.team_context,
                .account_id = access.account_id,
                .authority = .explicit,
            } },
            .host_managed => .host_managed,
        };
    }

    pub fn authorizationCredential(self: CatalogAccess) ?[]const u8 {
        return switch (self) {
            .public_only => null,
            .authenticated => |access| access.credential,
            .host_managed => null,
        };
    }

    pub fn teamContext(self: CatalogAccess) ?[]const u8 {
        const team = switch (self) {
            .public_only => return null,
            .authenticated => |access| access.team_context orelse return null,
            .host_managed => return null,
        };
        return if (team.len > 0) team else null;
    }

    pub fn accountId(self: CatalogAccess) ?[]const u8 {
        const account_id = switch (self) {
            .public_only => return null,
            .authenticated => |access| access.account_id orelse return null,
            .host_managed => return null,
        };
        return if (account_id.len > 0) account_id else null;
    }
};

pub fn catalogAccessAt(credential: ?Credential, now_ms: i64) CatalogAccess {
    const selected = credential orelse return .{ .public_only = .no_credential };
    if (selected.source == .vouy_login and selected.needsRefreshAt(now_ms)) {
        return .{ .public_only = .vouy_login_refresh_required };
    }
    if (sourceRefreshable(selected.source) and selected.needsRefreshAt(now_ms)) {
        return .{ .public_only = .{ .credential_refresh_required = selected.source } };
    }
    return catalogAccessForCredentialAndAccount(
        selected.source,
        selected.token,
        selected.gatewayTeam(),
        selected.accountId(),
    );
}

pub fn catalogAccessAfterRefreshFailure(source: Source) CatalogAccess {
    return .{
        .public_only = .{
            .credential_refresh_failed = source,
        },
    };
}

pub fn catalogAccessForCredential(
    source: ?Source,
    credential: []const u8,
    team_context: ?[]const u8,
) CatalogAccess {
    return catalogAccessForCredentialAndAccount(source, credential, team_context, null);
}

pub fn catalogAccessForCredentialAndAccount(
    source: ?Source,
    credential: []const u8,
    team_context: ?[]const u8,
    account_id: ?[]const u8,
) CatalogAccess {
    const selected_source = source orelse return .{ .public_only = .no_credential };
    if (selected_source == .host_managed) return .host_managed;
    const authenticated_source: CatalogAuthenticatedSource = switch (selected_source) {
        .woozlit_oidc_token => .woozlit_oidc_token,
        .ai_gateway_api_key => .ai_gateway_api_key,
        .stored_key => .stored_key,
        .chatgpt_subscription => .chatgpt_subscription,
        .grok_subscription => .grok_subscription,
        .gemini_api_key => .gemini_api_key,
        .google_subscription => .google_subscription,
        .host_managed => unreachable,
        .configured => return .{ .public_only = .no_credential },
        .vouy_login => blk: {
            const team = team_context orelse
                return .{ .public_only = .vouy_login_team_required };
            if (!types.validGatewayTeam(team))
                return .{ .public_only = .vouy_login_team_required };
            break :blk .vouy_login;
        },
    };
    return .{
        .authenticated = .{
            .source = authenticated_source,
            .credential = credential,
            .team_context = if (authenticated_source == .chatgpt_subscription or
                authenticated_source == .grok_subscription or
                authenticated_source == .gemini_api_key or
                authenticated_source == .google_subscription)
                null
            else
                team_context,
            .account_id = if (authenticated_source == .grok_subscription or
                authenticated_source == .google_subscription) account_id else null,
        },
    };
}

pub const keychain_backend_label = "macOS Keychain";
pub const profile_file_backend_label = "profile file";

/// Platform default backend label for struct defaults where no runtime env is read.
pub const stored_key_backend_label = if (builtin.target.os.tag == .macos) keychain_backend_label else profile_file_backend_label;

pub fn storedKeyBackendLabel() []const u8 {
    return storedKeyBackendLabelFor(native_keychain.mayUseKeychain());
}

pub fn storedKeyBackendLabelFor(uses_keychain: bool) []const u8 {
    return if (uses_keychain) keychain_backend_label else profile_file_backend_label;
}

pub fn unreadableStoreMessage() []const u8 {
    return if (native_keychain.mayUseKeychain())
        "vouy could not read the stored API key from " ++ keychain_backend_label ++ ". A key may be saved but unreadable. Set VOUY_TRACE_LOG for the failing step, or set AI_GATEWAY_API_KEY."
    else
        "vouy could not read the stored API key from " ++ profile_file_backend_label ++ ". A key may be saved but unreadable. Set VOUY_TRACE_LOG for the failing step, or set AI_GATEWAY_API_KEY.";
}

const keychain_prompt_limit_text = std.fmt.comptimePrint("{d}", .{native_keychain.max_prompt_value_bytes});

pub const keychain_gateway_key_unsupported_message =
    "That API key can't be saved in the " ++ keychain_backend_label ++ " this way: it takes at most " ++ keychain_prompt_limit_text ++ " bytes on one line. Set AI_GATEWAY_API_KEY, or set VOUY_DISABLE_KEYCHAIN=1 to keep it in ~/.vouy/. Nothing was stored.";
pub const keychain_gemini_key_unsupported_message =
    "That Gemini API key can't be saved in the " ++ keychain_backend_label ++ " this way: it takes at most " ++ keychain_prompt_limit_text ++ " bytes on one line. Set GEMINI_API_KEY, or set VOUY_DISABLE_KEYCHAIN=1 to keep it in ~/.vouy/. Nothing was stored.";

/// Both modes resolve the same source set; the mode selects only whether an expired
/// vouy login session is refreshed first.
pub const LoadMode = enum { stored, refresh_if_needed };

/// When `refreshVouyLoginCredentialLocked` rotates the saved vouy login.
const VouyLoginRefreshMode = union(enum) {
    /// Only when the saved login is past its refresh deadline.
    if_needed,
    /// Whatever the saved login holds.
    force,
    /// The gateway rejected this access token: as `oauth.rejectedLoginRotates`
    /// decides.
    replace_rejected: []const u8,
};

pub const missing_credential_message = "vouy needs access to Woozlit AI Gateway. Run vouy login to sign in, vouy login woozlit --api-key to use an API key, or set AI_GATEWAY_API_KEY.";
pub const missing_interactive_credential_message = "vouy needs access to Woozlit AI Gateway. Run /login to sign in, /provider to use an API key, or set AI_GATEWAY_API_KEY.";
pub const missing_chatgpt_credential_message = "vouy needs a Codex subscription login for this model. Run vouy login codex.";
pub const missing_chatgpt_interactive_credential_message = "Codex needs a subscription login. Run /login, open Connections, then choose Codex subscription.";
pub const missing_grok_credential_message = "vouy needs a Grok subscription login for this model. Run vouy login grok.";
pub const missing_grok_interactive_credential_message = "Grok needs a subscription login. Run /login, open Connections, then choose Grok subscription.";
pub const missing_google_credential_message = "vouy needs a Google login or Gemini API key for this model. Run vouy login google, vouy login google --api-key, or set GEMINI_API_KEY.";
pub const google_sign_in_required_message = "Sign in with Google again: run vouy login google.";
pub const google_session_damaged_message = "Your saved Google sign-in is damaged. Run vouy login google to sign in again.";
pub const host_managed_auth_message = "Authentication is managed by the host.";

pub const Credential = struct {
    token: []u8,
    source: Source,
    account_id: ?[]u8 = null,
    team_id: ?[]u8 = null,
    team_slug: ?[]u8 = null,
    refresh_after_ms: ?i64 = null,

    pub fn clone(self: Credential, alloc: std.mem.Allocator) !Credential {
        const token = try alloc.dupe(u8, self.token);
        errdefer secret.zeroAndFree(alloc, token);
        const account_id = if (self.account_id) |value| try alloc.dupe(u8, value) else null;
        errdefer if (account_id) |value| alloc.free(value);
        const team_id = if (self.team_id) |value| try alloc.dupe(u8, value) else null;
        errdefer if (team_id) |value| alloc.free(value);
        const team_slug = if (self.team_slug) |value| try alloc.dupe(u8, value) else null;
        errdefer if (team_slug) |value| alloc.free(value);
        return .{
            .token = token,
            .source = self.source,
            .account_id = account_id,
            .team_id = team_id,
            .team_slug = team_slug,
            .refresh_after_ms = self.refresh_after_ms,
        };
    }

    pub fn deinit(self: *Credential, alloc: std.mem.Allocator) void {
        secret.zeroAndFree(alloc, self.token);
        if (self.account_id) |account_id| alloc.free(account_id);
        if (self.team_id) |team| alloc.free(team);
        if (self.team_slug) |team| alloc.free(team);
        self.* = undefined;
    }

    pub fn gatewayTeam(self: Credential) ?[]const u8 {
        if (self.team_id) |team| return team;
        return self.team_slug;
    }

    pub fn accountId(self: Credential) ?[]const u8 {
        return self.account_id;
    }

    pub fn needsRefreshAt(self: Credential, now_ms: i64) bool {
        const refresh_after_ms = self.refresh_after_ms orelse return false;
        return refresh_after_ms <= now_ms;
    }
};

pub const StoredKeyReadStatus = enum {
    not_attempted,
    not_found,
    unavailable,
};

/// Why the vouy login produced no credential. Only meaningful once resolution has
/// reached the vouy-login step and it stayed silent. `unavailable` means the
/// session could not be loaded or its refresh failed, which is different from
/// having no session at all: the login exists and may still be repairable.
pub const VouyLoginReadStatus = enum {
    not_attempted,
    absent,
    unavailable,
};

pub const LoadFailure = struct {
    source: Source,
    err: anyerror,
};

pub const Resolution = struct {
    credential: ?Credential = null,
    stored_key_status: StoredKeyReadStatus = .not_attempted,
    vouy_login_status: VouyLoginReadStatus = .not_attempted,
    failure: ?LoadFailure = null,
};

/// The single credential resolution method. Walks source precedence, then falls back to
/// the stored key, reporting why that store was silent when it produced nothing.
pub fn resolve(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    secret_store: host.SecretStore,
    mode: LoadMode,
) !Resolution {
    return resolvePreferring(alloc, transport, secret_store, mode, null);
}

pub fn resolveForProvider(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    secret_store: host.SecretStore,
    mode: LoadMode,
    provider: model_provider.ProviderId,
    preferred: ?Source,
) !Resolution {
    if (provider == .configured) {
        var registry = try @import("../config/config_runtime.zig").loadConfiguredProviders(alloc);
        defer registry.deinit(alloc);
        const bound = try provider.bind(registry);
        const definition = registry.get(bound.label()).?;
        return switch (definition.auth) {
            .none => .{ .credential = .{ .token = try alloc.dupe(u8, ""), .source = .configured } },
            .bearer => |env| .{ .credential = try loadEnvCredential(alloc, env, .configured) },
            // Startup never runs the helper (RULES.md R2.2); the transport asks
            // `command_auth` at request time.
            .command => .{ .credential = .{ .token = try alloc.dupe(u8, ""), .source = .configured } },
        };
    }
    if (provider == .google) {
        if (effectivePreferred(.google, preferred)) |explicit| {
            const chosen = loadPreferredSource(alloc, transport, secret_store, mode, explicit) catch |err| {
                if (err == error.OutOfMemory or err == error.Cancelled) return err;
                debug_trace.logf("auth", "provider source load failed source={t} err={t}", .{ explicit, err });
                return .{ .failure = .{ .source = explicit, .err = err } };
            };
            return .{ .credential = chosen };
        }
        // Prefer the Google AI Ultra plan login over a Gemini API key when both exist,
        // and never fall back between sources once the plan login fails (SEC-31).
        const plan = loadPreferredSource(alloc, transport, secret_store, mode, .google_subscription) catch |err| {
            if (err == error.OutOfMemory or err == error.Cancelled) return err;
            debug_trace.logf("auth", "provider source load failed source=google_subscription err={t}", .{err});
            return .{ .failure = .{ .source = .google_subscription, .err = err } };
        };
        if (plan) |credential| return .{ .credential = credential };

        const api_key = loadPreferredSource(alloc, transport, secret_store, mode, .gemini_api_key) catch |err| {
            if (err == error.OutOfMemory or err == error.Cancelled) return err;
            debug_trace.logf("auth", "provider source load failed source=gemini_api_key err={t}", .{err});
            return .{ .failure = .{ .source = .gemini_api_key, .err = err } };
        };
        return .{ .credential = api_key };
    }
    if (provider != .gateway) {
        const source = provider_catalog.find(provider).login_source;
        const credential = loadPreferredSource(alloc, transport, secret_store, mode, source) catch |err| {
            if (err == error.OutOfMemory or err == error.Cancelled) return err;
            debug_trace.logf("auth", "provider source load failed source={t} err={t}", .{ source, err });
            return .{ .failure = .{ .source = source, .err = err } };
        };
        return .{ .credential = credential };
    }
    return resolvePreferring(alloc, transport, secret_store, mode, effectivePreferred(.gateway, preferred));
}

/// The source preference `resolveForProvider` acts on for `provider`: null
/// where it reads as none, such as a Codex login preferred for the Gateway
/// or any preference for a provider with one login source.
pub fn effectivePreferred(provider: model_provider.ProviderId, preferred: ?Source) ?Source {
    const source = preferred orelse return null;
    return switch (provider) {
        .gateway => switch (source) {
            .chatgpt_subscription, .grok_subscription, .gemini_api_key, .google_subscription => null,
            else => source,
        },
        .google => if (model_provider.authorizesCredential(.google, source) and source != .host_managed) source else null,
        .codex, .grok, .configured => null,
    };
}

/// `preferred` is the source the user last chose in the hub. It is an exact
/// authority choice, not a precedence hint: absence or refresh failure must not
/// silently select a different billing, account, or team boundary. Only null
/// runs automatic precedence.
pub fn resolvePreferring(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    secret_store: host.SecretStore,
    mode: LoadMode,
    preferred: ?Source,
) !Resolution {
    // The setting beats every saved or environment source, and nothing
    // stands in for it when it cannot be used.
    if (gateway_endpoint.isSet()) {
        const credential = loadGatewayEndpointCredential(alloc) catch |err| {
            if (err == error.OutOfMemory) return err;
            debug_trace.logf("auth", "gateway endpoint load failed err={t}", .{err});
            return .{ .failure = .{ .source = gateway_endpoint_source, .err = err } };
        };
        return .{ .credential = credential };
    }
    if (preferred) |source| {
        const chosen = loadPreferredSource(alloc, transport, secret_store, mode, source) catch |err| {
            if (err == error.OutOfMemory or err == error.Cancelled) return err;
            debug_trace.logf("auth", "explicit source load failed source={t} err={t}", .{ source, err });
            return unavailableExplicitResolution(source, err);
        };
        if (chosen) |credential| return .{ .credential = credential };
        debug_trace.logf("auth", "explicit source unavailable source={t}", .{source});
        return missingExplicitResolution(source);
    }

    if (try loadSource(alloc, transport, secret_store, .woozlit_oidc_token)) |credential| return .{ .credential = credential };
    if (try loadSource(alloc, transport, secret_store, .ai_gateway_api_key)) |credential| return .{ .credential = credential };

    // A login that cannot be loaded or refreshed is one silent source, not a
    // reason to abandon resolution: the sources on either side of it already
    // fall through on failure, and a rejected refresh token must not hide a
    // stored key that works. OutOfMemory stays fatal, as it does for them,
    // and a cancel ends resolution, so a stopped vouy reads no stored key.
    var vouy_login_status: VouyLoginReadStatus = .absent;
    var failure: ?LoadFailure = null;
    const vouy_login = loadVouyLoginForPrecedence(alloc, transport, mode) catch |err| blk: {
        if (err == error.OutOfMemory or err == error.Cancelled) return err;
        vouy_login_status = .unavailable;
        failure = .{ .source = .vouy_login, .err = err };
        debug_trace.logf("auth", "vouy login load failed mode={t} err={t}; using precedence", .{ mode, err });
        break :blk null;
    };
    if (vouy_login) |credential| return .{ .credential = credential };

    var status: StoredKeyReadStatus = .not_found;
    const stored = loadSource(alloc, transport, secret_store, .stored_key) catch |err| blk: {
        if (err == error.OutOfMemory) return err;
        status = .unavailable;
        failure = .{ .source = .stored_key, .err = err };
        debug_trace.logf("auth", "stored key load failed err={t} status={t}", .{ err, status });
        break :blk null;
    };
    if (stored) |credential| return .{ .credential = credential, .vouy_login_status = vouy_login_status };
    return .{ .stored_key_status = status, .vouy_login_status = vouy_login_status, .failure = failure };
}

fn missingExplicitResolution(source: Source) Resolution {
    return switch (source) {
        .vouy_login => .{ .vouy_login_status = .absent },
        .stored_key => .{ .stored_key_status = .not_found },
        .woozlit_oidc_token,
        .ai_gateway_api_key,
        .chatgpt_subscription,
        .grok_subscription,
        .gemini_api_key,
        .google_subscription,
        .host_managed,
        .configured,
        => .{},
    };
}

fn unavailableExplicitResolution(source: Source, err: anyerror) Resolution {
    var resolution: Resolution = switch (source) {
        .vouy_login => .{ .vouy_login_status = .unavailable },
        .stored_key => .{ .stored_key_status = .unavailable },
        .woozlit_oidc_token,
        .ai_gateway_api_key,
        .chatgpt_subscription,
        .grok_subscription,
        .gemini_api_key,
        .google_subscription,
        .host_managed,
        .configured,
        => .{},
    };
    resolution.failure = .{ .source = source, .err = err };
    return resolution;
}

fn loadVouyLoginForPrecedence(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mode: LoadMode,
) !?Credential {
    return switch (mode) {
        .stored => loadStoredVouyLoginCredential(alloc),
        .refresh_if_needed => loadVouyLoginCredential(alloc, transport),
    };
}

/// `loadSource` always refreshes an expired vouy login, which `.stored` mode
/// forbids: a diagnostic must not rewrite the session file or make an OAuth
/// request. Honour the mode for the preferred source too.
fn loadPreferredSource(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    secret_store: host.SecretStore,
    mode: LoadMode,
    source: Source,
) !?Credential {
    return switch (source) {
        .vouy_login => switch (mode) {
            .stored => loadStoredVouyLoginCredential(alloc),
            .refresh_if_needed => loadVouyLoginCredential(alloc, transport),
        },
        .chatgpt_subscription => switch (mode) {
            .stored => loadStoredChatGptCredential(alloc),
            .refresh_if_needed => loadChatGptCredential(alloc, transport, .if_needed),
        },
        .grok_subscription => switch (mode) {
            .stored => loadStoredGrokCredential(alloc),
            .refresh_if_needed => loadGrokCredential(alloc, transport, .if_needed),
        },
        .google_subscription => switch (mode) {
            .stored => loadStoredGoogleCredential(alloc),
            .refresh_if_needed => loadGoogleCredential(alloc, transport, .if_needed),
        },
        .woozlit_oidc_token,
        .ai_gateway_api_key,
        .stored_key,
        .gemini_api_key,
        .host_managed,
        .configured,
        => loadSource(alloc, transport, secret_store, source),
    };
}

pub fn loadSource(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    secret_store: host.SecretStore,
    source: Source,
) !?Credential {
    if (isGatewaySource(source) and gateway_endpoint.isSet()) return try loadGatewayEndpointCredential(alloc);
    return switch (source) {
        .woozlit_oidc_token => loadEnvCredential(alloc, "WOOZLIT_OIDC_TOKEN", source),
        .ai_gateway_api_key => loadEnvCredential(alloc, "AI_GATEWAY_API_KEY", source),
        .vouy_login => loadVouyLoginCredential(alloc, transport),
        .stored_key => loadStoredKeyCredential(alloc, secret_store),
        .chatgpt_subscription => loadChatGptCredential(alloc, transport, .if_needed),
        .grok_subscription => loadGrokCredential(alloc, transport, .if_needed),
        .gemini_api_key => loadGeminiApiKeyCredential(alloc),
        .google_subscription => loadGoogleCredential(alloc, transport, .if_needed),
        .host_managed, .configured => null,
    };
}

/// The source the `gateway_endpoint` key loads as. It holds an API key for
/// the Gateway, never refreshes and names no team, as an
/// `AI_GATEWAY_API_KEY` key does; while the setting is there, no other key
/// loads as this source.
pub const gateway_endpoint_source: Source = .ai_gateway_api_key;

/// A source that signs in to AI Gateway.
pub fn isGatewaySource(source: Source) bool {
    return switch (source) {
        .woozlit_oidc_token, .ai_gateway_api_key, .vouy_login, .stored_key => true,
        .chatgpt_subscription, .grok_subscription, .gemini_api_key, .google_subscription, .host_managed, .configured => false,
    };
}

/// The key `gateway_endpoint` names, as the Gateway credential, while the
/// setting is there; its error while it cannot be used.
fn loadGatewayEndpointCredential(alloc: std.mem.Allocator) !Credential {
    const key = (try gateway_endpoint.loadKey(alloc)) orelse return error.GatewayEndpointInvalid;
    return .{ .token = key, .source = gateway_endpoint_source };
}

pub fn sourceExists(
    alloc: std.mem.Allocator,
    secret_store: host.SecretStore,
    source: Source,
) !bool {
    try requireSourceStorage(source);
    return switch (source) {
        .woozlit_oidc_token => nonEmptyEnvValue("WOOZLIT_OIDC_TOKEN") != null,
        .ai_gateway_api_key => nonEmptyEnvValue("AI_GATEWAY_API_KEY") != null,
        .vouy_login => blk: {
            const loaded = oauth_session.load(alloc) catch |err| switch (err) {
                error.OutOfMemory => return err,
                else => {
                    debug_trace.logf("auth", "source probe failed source=vouy_login err={t}", .{err});
                    break :blk false;
                },
            };
            var session = loaded orelse break :blk false;
            defer session.deinit(alloc);
            break :blk true;
        },
        .chatgpt_subscription => chatgpt_oauth.sourceExists(alloc) catch |err| switch (err) {
            error.OutOfMemory => return err,
            else => blk: {
                debug_trace.logf("auth", "source probe failed source=chatgpt err={t}", .{err});
                break :blk false;
            },
        },
        .grok_subscription => grok_oauth.sourceExists(alloc) catch |err| switch (err) {
            error.OutOfMemory => return err,
            else => blk: {
                debug_trace.logf("auth", "source probe failed source=grok err={t}", .{err});
                break :blk false;
            },
        },
        .stored_key => switch (secret_store.presence()) {
            .present => true,
            .missing => false,
            .unavailable => {
                debug_trace.logf(
                    "auth",
                    "source probe failed source=stored_key err=StoredKeyUnreadable",
                    .{},
                );
                return error.StoredKeyUnreadable;
            },
        },
        .gemini_api_key => blk: {
            if (nonEmptyEnvValue("GEMINI_API_KEY") != null) break :blk true;
            break :blk switch (gemini_api_key.presence()) {
                .present => true,
                .missing => false,
                .unavailable => {
                    debug_trace.logf(
                        "auth",
                        "source probe failed source=gemini_api_key err=StoredKeyUnreadable",
                        .{},
                    );
                    return error.StoredKeyUnreadable;
                },
            };
        },
        .google_subscription => google_oauth.sourceExists(alloc) catch |err| switch (err) {
            error.OutOfMemory => return err,
            else => blk: {
                debug_trace.logf("auth", "source probe failed source=google err={t}", .{err});
                break :blk false;
            },
        },
        .host_managed, .configured => false,
    };
}

pub fn sourcePresence(
    secret_store: host.SecretStore,
    source: Source,
) host.SecretStorePresence {
    return switch (source) {
        .woozlit_oidc_token => if (nonEmptyEnvValue("WOOZLIT_OIDC_TOKEN") != null)
            .present
        else
            .missing,
        .ai_gateway_api_key => if (nonEmptyEnvValue("AI_GATEWAY_API_KEY") != null)
            .present
        else
            .missing,
        .vouy_login => oauth_session.presence(),
        .stored_key => secret_store.presence(),
        .chatgpt_subscription => chatgpt_session.presence(),
        .grok_subscription => grok_session.presence(),
        .gemini_api_key => if (nonEmptyEnvValue("GEMINI_API_KEY") != null)
            .present
        else
            gemini_api_key.presence(),
        .google_subscription => google_session.presence(),
        .host_managed, .configured => .missing,
    };
}

pub fn geminiApiKeyEnvPresent() bool {
    return nonEmptyEnvValue("GEMINI_API_KEY") != null;
}

/// Whether reading `provider`'s credential with `preferred` can find a saved
/// one, from presence alone: no secret is read and nothing asks the person,
/// so a run can answer before its read ends. False only when each source the
/// read would try is missing; storage that cannot tell may hold one.
pub fn savedCredentialMayExist(
    secret_store: host.SecretStore,
    provider: model_provider.ProviderId,
    preferred: ?Source,
) bool {
    const sources: []const Source = switch (provider) {
        .gateway => if (effectivePreferred(.gateway, preferred)) |source| &.{source} else &.{ .vouy_login, .stored_key },
        .google => if (effectivePreferred(.google, preferred)) |source| &.{source} else &.{ .google_subscription, .gemini_api_key },
        .codex, .grok, .configured => return true,
    };
    for (sources) |source| {
        switch (source) {
            .vouy_login, .stored_key, .google_subscription, .gemini_api_key => if (sourcePresence(secret_store, source) != .missing) return true,
            else => return true,
        }
    }
    return false;
}

/// Shared admission for reading a saved OAuth credential.
pub fn requireSourceStorage(source: Source) error{CredentialStorageUnavailable}!void {
    if (!sourceRefreshable(source)) return;
    if (sourcePresence(host.unavailable_secret_store, source) == .unavailable) {
        debug_trace.logf("auth", "credential storage unavailable source={t}", .{source});
        return error.CredentialStorageUnavailable;
    }
}

pub fn requireSignInStorage(source: Source) error{CredentialStorageUnavailable}!void {
    switch (source) {
        .vouy_login => try oauth_session.requireSignInStorage(),
        .chatgpt_subscription => try chatgpt_session.requireSignInStorage(),
        .grok_subscription => try grok_session.requireSignInStorage(),
        .google_subscription => try google_session.requireSignInStorage(),
        .woozlit_oidc_token,
        .ai_gateway_api_key,
        .stored_key,
        .gemini_api_key,
        .host_managed,
        .configured,
        => {},
    }
}

fn loadEnvCredential(
    alloc: std.mem.Allocator,
    name: []const u8,
    source: Source,
) !?Credential {
    const value = nonEmptyEnvValue(name) orelse return null;
    return .{
        .token = try alloc.dupe(u8, value),
        .source = source,
    };
}

fn loadStoredKeyCredential(
    alloc: std.mem.Allocator,
    secret_store: host.SecretStore,
) !?Credential {
    const value = (try secret_store.load(alloc)) orelse return null;
    return .{ .token = value, .source = .stored_key };
}

fn loadGeminiApiKeyCredential(alloc: std.mem.Allocator) !?Credential {
    if (try loadEnvCredential(alloc, "GEMINI_API_KEY", .gemini_api_key)) |env_credential| {
        return env_credential;
    }
    const value = (try gemini_api_key.load(alloc)) orelse return null;
    return .{ .token = value, .source = .gemini_api_key };
}

fn loadChatGptCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mode: chatgpt_oauth.RefreshMode,
) !?Credential {
    try requireSourceStorage(.chatgpt_subscription);
    var access = (try chatgpt_oauth.loadAccess(alloc, transport, mode)) orelse return null;
    defer access.deinit(alloc);
    const token = access.access_token;
    access.access_token = &.{};
    const account_id = access.account_id;
    access.account_id = &.{};
    return .{
        .token = token,
        .source = .chatgpt_subscription,
        .account_id = account_id,
        .refresh_after_ms = access.refresh_after_ms,
    };
}

fn loadStoredChatGptCredential(alloc: std.mem.Allocator) !?Credential {
    return loadChatGptCredential(alloc, oauth_transport.unavailable_provider, .stored);
}

fn loadGrokCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mode: grok_oauth.RefreshMode,
) !?Credential {
    try requireSourceStorage(.grok_subscription);
    var access = (try grok_oauth.loadAccess(alloc, transport, mode)) orelse return null;
    defer access.deinit(alloc);
    const token = access.access_token;
    access.access_token = &.{};
    const account_id = access.account_id;
    access.account_id = &.{};
    return .{
        .token = token,
        .source = .grok_subscription,
        .account_id = account_id,
        .refresh_after_ms = access.refresh_after_ms,
    };
}

fn loadStoredGrokCredential(alloc: std.mem.Allocator) !?Credential {
    return loadGrokCredential(alloc, oauth_transport.unavailable_provider, .stored);
}

fn loadGoogleCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mode: google_oauth.RefreshMode,
) !?Credential {
    try requireSourceStorage(.google_subscription);
    var access = (try google_oauth.loadAccess(alloc, transport, mode)) orelse return null;
    defer access.deinit(alloc);
    const token = access.access_token;
    access.access_token = &.{};
    const account_id = access.account_id;
    access.account_id = &.{};
    return .{
        .token = token,
        .source = .google_subscription,
        .account_id = account_id,
        .refresh_after_ms = access.refresh_after_ms,
    };
}

fn loadStoredGoogleCredential(alloc: std.mem.Allocator) !?Credential {
    return loadGoogleCredential(alloc, oauth_transport.unavailable_provider, .stored);
}

fn nonEmptyEnvValue(name: []const u8) ?[]const u8 {
    return nonEmptyValue(io_mod.getenv(name));
}

fn nonEmptyValue(value: ?[]const u8) ?[]const u8 {
    const raw = value orelse return null;
    if (std.mem.trim(u8, raw, " \t\r\n").len == 0) return null;
    return raw;
}

pub fn loadVouyLoginCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
) !?Credential {
    try requireSourceStorage(.vouy_login);
    var session = (try oauth_session.load(alloc)) orelse return null;
    defer session.deinit(alloc);

    if (session.expired(io_mod.milliTimestamp())) {
        return refreshVouyLoginCredentialLocked(alloc, transport, .if_needed);
    }

    return takeCredentialFromSession(&session, null);
}

fn loadStoredVouyLoginCredential(alloc: std.mem.Allocator) !?Credential {
    try requireSourceStorage(.vouy_login);
    var session = (try oauth_session.load(alloc)) orelse return null;
    defer session.deinit(alloc);
    return takeCredentialFromSession(&session, null);
}

/// Reads the stored credential of a source vouy can refresh, as saved, and
/// never calls the issuer, even for an expired one. Null for every other
/// source and when nothing is stored. The caller owns the result.
pub fn loadStoredSource(alloc: std.mem.Allocator, source: Source) !?Credential {
    if (isGatewaySource(source) and gateway_endpoint.isSet()) return null;
    return switch (source) {
        .vouy_login => loadStoredVouyLoginCredential(alloc),
        .chatgpt_subscription => loadStoredChatGptCredential(alloc),
        .grok_subscription => loadStoredGrokCredential(alloc),
        .google_subscription => loadStoredGoogleCredential(alloc),
        .woozlit_oidc_token, .ai_gateway_api_key, .stored_key, .gemini_api_key, .host_managed, .configured => null,
    };
}

/// Refreshes the saved vouy login after the gateway rejected `rejected_token`.
/// The login rotates only while it still holds that token or is past its
/// refresh deadline; when another vouy already replaced it, the saved login is
/// returned as it is. Null rotates it whatever it holds.
pub fn refreshVouyLoginCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    rejected_token: ?[]const u8,
) !?Credential {
    const mode: VouyLoginRefreshMode = if (rejected_token) |token| .{ .replace_rejected = token } else .force;
    return refreshVouyLoginCredentialLocked(alloc, transport, mode);
}

/// Refreshes the saved Codex login after OpenAI rejected `rejected_token`,
/// as `refreshVouyLoginCredential` does for the vouy login. Null rotates it
/// whatever it holds.
pub fn refreshChatGptCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    rejected_token: ?[]const u8,
) !?Credential {
    const mode: chatgpt_oauth.RefreshMode = if (rejected_token) |token| .{ .replace_rejected = token } else .force;
    return loadChatGptCredential(alloc, transport, mode);
}

/// Refreshes the saved Grok login after xAI rejected `rejected_token`, as
/// `refreshVouyLoginCredential` does for the vouy login. Null rotates it
/// whatever it holds.
pub fn refreshGrokCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    rejected_token: ?[]const u8,
) !?Credential {
    const mode: grok_oauth.RefreshMode = if (rejected_token) |token| .{ .replace_rejected = token } else .force;
    return loadGrokCredential(alloc, transport, mode);
}

/// Refreshes the saved Google plan login after Gemini rejected `rejected_token`.
/// Null forces a refresh of the active account regardless of its current token.
pub fn refreshGoogleCredential(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    rejected_token: ?[]const u8,
) !?Credential {
    const mode: google_oauth.RefreshMode = if (rejected_token) |token| .{ .replace_rejected = token } else .force;
    return loadGoogleCredential(alloc, transport, mode);
}

fn refreshVouyLoginCredentialLocked(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mode: VouyLoginRefreshMode,
) !?Credential {
    const started = io_mod.awakeMilliTimestamp();
    var step: VouyLoginRefreshStep = .storage;
    return refreshVouyLoginCredentialSteps(alloc, transport, mode, started, &step) catch |err| {
        const cancelled = err == error.Cancelled;
        sign_in_trace.record(.refresh, !cancelled, "mode={t} outcome={s} step={t} err={s} ms={d}", .{
            mode,
            if (cancelled) "cancelled" else "failed",
            step,
            @errorName(err),
            io_mod.awakeMilliTimestamp() - started,
        });
        return err;
    };
}

/// `refreshVouyLoginCredentialLocked`'s work, which keeps `step` at the step
/// it reached so a failure's record names it.
fn refreshVouyLoginCredentialSteps(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mode: VouyLoginRefreshMode,
    started: i64,
    step: *VouyLoginRefreshStep,
) !?Credential {
    try requireSourceStorage(.vouy_login);
    step.* = .lock;
    var mutation = (try oauth_session.beginExistingMutation()) orelse {
        sign_in_trace.record(.refresh, true, "mode={t} outcome=no_saved_login step=lock", .{mode});
        return null;
    };
    defer mutation.deinit();

    step.* = .load;
    var session = (try mutation.load(alloc)) orelse {
        sign_in_trace.record(.refresh, true, "mode={t} outcome=no_saved_login step=load", .{mode});
        return null;
    };
    defer session.deinit(alloc);

    var refreshed_at_ms: ?i64 = null;
    const saved_expired = session.expired(io_mod.milliTimestamp());
    if (vouyLoginNeedsRotation(mode, session.access_token, saved_expired)) {
        step.* = .issuer;
        try refreshVouySession(alloc, transport, &mutation, &session);
        refreshed_at_ms = io_mod.milliTimestamp();
    } else if (mode == .replace_rejected) {
        debug_trace.logf("auth", "vouy login refresh skipped reason=saved_login_replaced", .{});
    }
    sign_in_trace.record(.refresh, false, "mode={t} outcome={s} saved_expired={} ms={d}", .{
        mode,
        if (refreshed_at_ms != null) "rotated" else "saved_login_used",
        saved_expired,
        io_mod.awakeMilliTimestamp() - started,
    });
    return takeCredentialFromSession(&session, refreshed_at_ms);
}

/// How far a refresh of the saved vouy login got, for its `/trace` record.
const VouyLoginRefreshStep = enum { storage, lock, load, issuer };

/// Whether a refresh in `mode` rotates the saved login, which holds
/// `saved_access_token` and is `saved_expired` when past its refresh deadline.
fn vouyLoginNeedsRotation(mode: VouyLoginRefreshMode, saved_access_token: []const u8, saved_expired: bool) bool {
    return switch (mode) {
        .if_needed => saved_expired,
        .force => true,
        .replace_rejected => |rejected| oauth.rejectedLoginRotates(saved_access_token, rejected, saved_expired),
    };
}

pub fn refreshVouySession(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mutation: *oauth_session.Mutation,
    session: *oauth_session.Session,
) !void {
    try mutation.requireWritable();
    const started = io_mod.awakeMilliTimestamp();
    var progress: IssuerProgress = .{};
    refreshVouySessionSteps(alloc, transport, mutation, session, &progress) catch |err| {
        const cancelled = err == error.Cancelled;
        sign_in_trace.record(.issuer, !cancelled, "outcome={s} step={t} err={s} ms={d} login_deleted={}", .{
            if (cancelled) "cancelled" else "failed",
            progress.step,
            @errorName(err),
            io_mod.awakeMilliTimestamp() - started,
            progress.login_deleted,
        });
        return err;
    };
    sign_in_trace.record(.issuer, false, "outcome=rotated ms={d}", .{io_mod.awakeMilliTimestamp() - started});
}

/// `refreshVouySession`'s work, which keeps `progress` at the step it reached
/// and notes when it deleted the saved login.
fn refreshVouySessionSteps(
    alloc: std.mem.Allocator,
    transport: oauth_transport.Provider,
    mutation: *oauth_session.Mutation,
    session: *oauth_session.Session,
    progress: *IssuerProgress,
) !void {
    const issuer_url = session.issuer;
    // Each request to the issuer has its whole budget from a fresh stamp, so
    // another vouy waits for this one however slowly the issuer answers.
    mutation.restamp();
    var metadata = try oauth.discover(alloc, transport, issuer_url);
    defer metadata.deinit(alloc);
    try oauth_session.validateE2EEndpoint(issuer_url, metadata.token_endpoint);

    progress.step = .token;
    mutation.restamp();
    var refreshed = oauth.refreshToken(
        alloc,
        transport,
        metadata,
        session.client_id,
        session.refresh_token,
    ) catch |err| {
        if (err == error.InvalidOAuthResponse) {
            debug_trace.logf("auth", "retiring vouy login session reason={s}", .{@errorName(err)});
            try retire_vouy_session(alloc, mutation, session);
            progress.login_deleted = true;
            return error.NoRefreshToken;
        }
        if (refresh_rejection_requires_sign_in(err)) {
            debug_trace.logf("auth", "retiring terminal vouy login session reason={s}", .{@errorName(err)});
            try retire_vouy_session(alloc, mutation, session);
            progress.login_deleted = true;
        }
        return err;
    };
    defer refreshed.deinit(alloc);
    progress.step = .save;

    const rotated_refresh_token = refreshed.refresh_token orelse {
        debug_trace.logf("auth", "retiring vouy login session reason=NoRefreshToken", .{});
        try retire_vouy_session(alloc, mutation, session);
        progress.login_deleted = true;
        return error.NoRefreshToken;
    };
    const expires_at_ms = oauth.expiryTimestampMs(
        io_mod.milliTimestamp(),
        refreshed.expires_in,
    ) catch |err| {
        debug_trace.logf("auth", "retiring vouy login session reason={s}", .{@errorName(err)});
        try retire_vouy_session(alloc, mutation, session);
        progress.login_deleted = true;
        return error.NoRefreshToken;
    };

    const replacement = oauth_session.Session{
        .issuer = session.issuer,
        .client_id = session.client_id,
        .access_token = refreshed.access_token,
        .refresh_token = rotated_refresh_token,
        .expires_at_ms = expires_at_ms,
        .scope = refreshed.scope,
        .token_type = refreshed.token_type,
        .team_slug = session.team_slug,
        .team_id = session.team_id,
    };
    mutation.save(alloc, replacement) catch |err| {
        debug_trace.logf("auth", "retiring vouy login session after refresh save failed err={s}", .{@errorName(err)});
        if (retire_vouy_session(alloc, mutation, session)) |_| {
            progress.login_deleted = true;
        } else |cleanup_err| {
            debug_trace.logf("auth", "vouy login session retirement failed err={s}", .{@errorName(cleanup_err)});
        }
        return error.OAuthSessionCleanupUncertain;
    };

    secret.zeroAndFree(alloc, session.access_token);
    session.access_token = refreshed.access_token;
    refreshed.access_token = &.{};

    secret.zeroAndFree(alloc, session.refresh_token);
    session.refresh_token = rotated_refresh_token;
    refreshed.refresh_token = null;

    alloc.free(session.scope);
    session.scope = refreshed.scope;
    refreshed.scope = &.{};

    alloc.free(session.token_type);
    session.token_type = refreshed.token_type;
    refreshed.token_type = &.{};

    session.expires_at_ms = expires_at_ms;
}

/// How far a request to the issuer got, for its `/trace` record.
const IssuerProgress = struct {
    step: enum { discover, token, save } = .discover,
    login_deleted: bool = false,
};

fn refresh_rejection_requires_sign_in(err: anyerror) bool {
    return switch (err) {
        error.InvalidGrant,
        error.AccessDenied,
        error.ExpiredToken,
        error.InvalidClient,
        => true,
        else => false,
    };
}

fn retire_vouy_session(
    alloc: std.mem.Allocator,
    mutation: *oauth_session.Mutation,
    session: *const oauth_session.Session,
) !void {
    keepRetiredTeam(alloc, mutation, session);
    const result = mutation.delete(alloc) catch return error.OAuthSessionCleanupUncertain;
    if (result.local_cleanup_failed) return error.OAuthSessionCleanupUncertain;
}

/// A later sign-in, in this vouy process or another, starts on the retired
/// login's team; a login without one leaves no older team behind. A failure
/// only changes which team that sign-in starts on, so it is traced, not
/// returned.
fn keepRetiredTeam(
    alloc: std.mem.Allocator,
    mutation: *oauth_session.Mutation,
    session: *const oauth_session.Session,
) void {
    if (oauth_session.hasKeepableTeam(session.team_id, session.team_slug)) {
        mutation.keepTeam(alloc, session.team_id, session.team_slug) catch |err| {
            debug_trace.logf("auth", "retired vouy login team not kept err={s}", .{@errorName(err)});
            return;
        };
        debug_trace.logf("auth", "retired vouy login team kept", .{});
        return;
    }
    const forgotten = mutation.forgetTeam() catch |err| {
        debug_trace.logf("auth", "kept team not forgotten reason=retired_login_has_no_team err={s}", .{@errorName(err)});
        return;
    };
    if (forgotten) debug_trace.logf("auth", "kept team forgotten reason=retired_login_has_no_team", .{});
}

fn takeCredentialFromSession(session: *oauth_session.Session, refreshed_at_ms: ?i64) Credential {
    const token = session.access_token;
    session.access_token = &.{};
    const team_id = session.team_id;
    session.team_id = null;
    const team_slug = session.team_slug;
    session.team_slug = null;
    return .{
        .token = token,
        .source = .vouy_login,
        .team_id = team_id,
        .team_slug = team_slug,
        .refresh_after_ms = credentialRefreshAfterMs(session.expires_at_ms, refreshed_at_ms),
    };
}

fn credentialRefreshAfterMs(expires_at_ms: i64, refreshed_at_ms: ?i64) i64 {
    const refresh_after_ms = oauth_session.refresh_deadline_ms(expires_at_ms);
    const refreshed_at = refreshed_at_ms orelse return refresh_after_ms;
    if (refresh_after_ms > refreshed_at) return refresh_after_ms;
    return expires_at_ms;
}

pub fn sourceLabel(source: Source) []const u8 {
    return switch (source) {
        .woozlit_oidc_token => "WOOZLIT_OIDC_TOKEN",
        .ai_gateway_api_key => if (gateway_endpoint.isSet()) gateway_endpoint.source_label else "AI_GATEWAY_API_KEY",
        .vouy_login => "vouy login",
        .stored_key => if (native_keychain.mayUseKeychain())
            "stored API key (" ++ keychain_backend_label ++ ")"
        else
            "stored API key (" ++ profile_file_backend_label ++ ")",
        .chatgpt_subscription => "Codex subscription",
        .grok_subscription => "Grok subscription",
        .gemini_api_key => "Gemini API key",
        .google_subscription => "Google AI Ultra plan",
        .host_managed => "host managed",
        .configured => "configured provider",
    };
}

pub fn sourceRefreshable(source: Source) bool {
    return switch (source) {
        .vouy_login, .chatgpt_subscription, .grok_subscription, .google_subscription => true,
        .woozlit_oidc_token,
        .ai_gateway_api_key,
        .stored_key,
        .gemini_api_key,
        .host_managed,
        .configured,
        => false,
    };
}

/// Whether a Gateway request must not carry a credential of `source`: while
/// the gateway endpoint setting is there, only the key it names, which loads
/// as `gateway_endpoint_source`, goes to the Gateway. A sign-in saved
/// meanwhile, such as a login's team, waits until the setting is removed.
pub fn gatewayEndpointRefuses(source: ?Source) bool {
    return gateway_endpoint.isSet() and source != gateway_endpoint_source;
}

/// Whether vouy reads `source` again after the provider refused it with 401: a
/// source it can refresh, and the gateway endpoint's key, which the gateway's
/// owner can replace in the key file at any time.
pub fn sourceRenewsAfterRejection(source: Source) bool {
    return sourceRefreshable(source) or (source == gateway_endpoint_source and gateway_endpoint.isSet());
}

const CredentialTestEnv = struct {
    alloc: std.mem.Allocator,
    map: std.process.Environ.Map,

    /// Installs exactly `entries`, so anything the resolver reads from the real
    /// environment, `HOME` included, is absent for the duration of the test.
    /// The Keychain is force-disabled: it is keyed by service and account, not
    /// by `HOME`, so without this a fixture session written under a tmp HOME
    /// migrates into the developer's real `VOUY_OAUTH_SESSION_V1` item and
    /// destroys their vouy login.
    fn install(alloc: std.mem.Allocator, entries: []const [2][]const u8) !*CredentialTestEnv {
        const self = try alloc.create(CredentialTestEnv);
        errdefer alloc.destroy(self);
        self.* = .{
            .alloc = alloc,
            .map = std.process.Environ.Map.init(alloc),
        };
        errdefer self.map.deinit();

        try self.map.put("VOUY_DISABLE_KEYCHAIN", "1");
        for (entries) |entry| try self.map.put(entry[0], entry[1]);
        io_mod.setEnvironMap(&self.map);
        return self;
    }

    fn deinit(self: *CredentialTestEnv) void {
        io_mod.resetEnvironForTest();
        self.map.deinit();
        const alloc = self.alloc;
        alloc.destroy(self);
    }
};

const SecretStoreFixture = struct {
    value: ?[]const u8 = null,
    unreadable: bool = false,
    load_calls: usize = 0,
    presence_calls: usize = 0,

    fn provider(self: *@This()) host.SecretStore {
        return .{
            .context = self,
            .backend_label = "test credential store",
            .presence_fn = presence,
            .load_fn = load,
            .store_fn = store,
            .store_interactive_fn = storeInteractive,
        };
    }

    fn presence(raw_context: ?*anyopaque) host.SecretStorePresence {
        const self: *@This() = @ptrCast(@alignCast(raw_context.?));
        self.presence_calls += 1;
        if (self.unreadable) return .unavailable;
        return if (self.value == null) .missing else .present;
    }

    fn load(
        raw_context: ?*anyopaque,
        alloc: std.mem.Allocator,
    ) host.SecretStoreLoadError!?[]u8 {
        const self: *@This() = @ptrCast(@alignCast(raw_context.?));
        self.load_calls += 1;
        if (self.unreadable) return error.StoredKeyUnreadable;
        const value = self.value orelse return null;
        return try alloc.dupe(u8, value);
    }

    fn store(
        _: ?*anyopaque,
        _: std.mem.Allocator,
        _: []const u8,
    ) host.SecretStoreWriteError!void {
        return error.StoredKeyWriteFailed;
    }

    fn storeInteractive(
        _: ?*anyopaque,
    ) host.SecretStoreWriteError!bool {
        return false;
    }
};

/// A HOME holding an vouy login whose session is expired and whose refresh token
/// the issuer rejects, which is what an expired or revoked login looks like on
/// disk. Paired with `oauth_transport.unavailable_provider`, the refresh fails.
const ExpiredVouyLoginFixture = struct {
    fn install(alloc: std.mem.Allocator) !SavedLoginFixture {
        return savedVouyLogin(alloc, "access", "rejected-refresh", 1);
    }
};

const VouyLoginRefreshProbe = struct {
    /// The token request's HTTP status, which sets its disposition as every
    /// transport does: `accepted` only for a 200.
    token_status: u16 = 200,
    token_body: []const u8,
    auth_path_to_make_read_only: ?[]const u8 = null,
    /// Replaced by a folder during the token request, so neither saving the
    /// rotated login nor deleting it can work.
    auth_path_to_make_folder: ?[]const u8 = null,
    calls: usize = 0,

    fn provider(self: *VouyLoginRefreshProbe) oauth_transport.Provider {
        return .{ .context = self, .execute_fn = execute };
    }

    fn execute(
        raw: ?*anyopaque,
        alloc: std.mem.Allocator,
        request: oauth_transport.Request,
    ) !oauth_transport.Response {
        const self: *VouyLoginRefreshProbe = @ptrCast(@alignCast(raw.?));
        const response_body = switch (self.calls) {
            0 => blk: {
                if (request.method != .get) return error.UnexpectedOAuthRequest;
                break :blk "{\"issuer\":\"https://vo.uy\",\"device_authorization_endpoint\":\"https://vo.uy/oauth/device\",\"token_endpoint\":\"https://vo.uy/oauth/token\"}";
            },
            1 => blk: {
                if (request.method != .post_form) return error.UnexpectedOAuthRequest;
                if (self.auth_path_to_make_read_only) |auth_path| {
                    var file = try std.Io.Dir.openFileAbsolute(io_mod.getIo(), auth_path, .{ .mode = .read_write });
                    defer file.close(io_mod.getIo());
                    try file.setPermissions(
                        io_mod.getIo(),
                        std.Io.File.Permissions.fromMode(0o400),
                    );
                }
                if (self.auth_path_to_make_folder) |auth_path| {
                    try std.Io.Dir.deleteFileAbsolute(io_mod.getIo(), auth_path);
                    try std.Io.Dir.createDirAbsolute(io_mod.getIo(), auth_path, .default_dir);
                    var inside = try std.Io.Dir.openDirAbsolute(io_mod.getIo(), auth_path, .{});
                    defer inside.close(io_mod.getIo());
                    try inside.writeFile(io_mod.getIo(), .{ .sub_path = "keep", .data = "x" });
                }
                break :blk self.token_body;
            },
            else => return error.UnexpectedOAuthRequest,
        };
        const status: u16 = if (self.calls == 0) 200 else self.token_status;
        self.calls += 1;
        return .{
            .disposition = if (status == 200) .accepted else .rejected,
            .status = status,
            .body = try alloc.dupe(u8, response_body),
        };
    }
};

/// A HOME holding one saved login file, as another vouy would have left it:
/// `login` written as JSON to `~/.vouy/<file_name>`.
const SavedLoginFixture = struct {
    alloc: std.mem.Allocator,
    tmp: std.testing.TmpDir,
    env: *CredentialTestEnv,
    home: []u8,
    auth_path: []u8,

    fn install(alloc: std.mem.Allocator, file_name: []const u8, login: anytype) !SavedLoginFixture {
        var tmp = std.testing.tmpDir(.{});
        errdefer tmp.cleanup();
        const home = try io_mod.dirRealpathAlloc(alloc, tmp.dir, "");
        errdefer alloc.free(home);
        try tmp.dir.createDirPath(io_mod.getIo(), ".vouy");
        const auth_path = try std.Io.Dir.path.join(alloc, &.{ home, ".vouy", file_name });
        errdefer alloc.free(auth_path);

        var body: std.Io.Writer.Allocating = .init(alloc);
        defer body.deinit();
        try text_utils.writeJsonCompact(login, &body.writer);
        var file = try std.Io.Dir.createFileAbsolute(io_mod.getIo(), auth_path, .{
            .truncate = true,
            .permissions = std.Io.File.Permissions.fromMode(0o600),
        });
        defer file.close(io_mod.getIo());
        try file.writeStreamingAll(io_mod.getIo(), body.written());

        const env = try CredentialTestEnv.install(alloc, &.{.{ "HOME", home }});
        return .{ .alloc = alloc, .tmp = tmp, .env = env, .home = home, .auth_path = auth_path };
    }

    fn readSaved(self: *const SavedLoginFixture) ![]u8 {
        var file = try std.Io.Dir.openFileAbsolute(io_mod.getIo(), self.auth_path, .{});
        defer file.close(io_mod.getIo());
        return io_mod.readFileToEnd(self.alloc, &file, 64 * 1024);
    }

    fn deinit(self: *SavedLoginFixture) void {
        self.env.deinit();
        self.alloc.free(self.auth_path);
        self.alloc.free(self.home);
        self.tmp.cleanup();
    }
};

/// An vouy login whose saved tokens and expiry the test chooses.
fn savedVouyLogin(alloc: std.mem.Allocator, access_token: []const u8, refresh_token: []const u8, expires_at_ms: i64) !SavedLoginFixture {
    return SavedLoginFixture.install(alloc, profile_paths.auth_file_name, .{
        .version = 1,
        .issuer = "https://vo.uy",
        .client_id = "client",
        .access_token = access_token,
        .refresh_token = refresh_token,
        .expires_at_ms = expires_at_ms,
        .scope = "openid offline_access",
        .token_type = "Bearer",
        .team_slug = "team-slug",
        .team_id = "team-id",
    });
}

const rotated_vouy_login_body = "{\"access_token\":\"rotated-access\",\"refresh_token\":\"rotated-refresh\",\"expires_in\":3600,\"scope\":\"openid offline_access\",\"token_type\":\"Bearer\"}";

/// Forces a refresh of the fixture's login after the gateway rejected
/// `rejected`, and checks that it rotated exactly when `rotates`: the issuer
/// was asked and the new token returned and saved, or else the saved login
/// was returned untouched.
fn expectReplaceRejected(fixture: *const SavedLoginFixture, saved: []const u8, rejected: []const u8, rotates: bool) !void {
    const alloc = fixture.alloc;
    const before = try fixture.readSaved();
    defer alloc.free(before);
    var refresh = VouyLoginRefreshProbe{ .token_body = rotated_vouy_login_body };
    var credential = (try refreshVouyLoginCredential(alloc, refresh.provider(), rejected)) orelse return error.TestUnexpectedResult;
    defer credential.deinit(alloc);
    const after = try fixture.readSaved();
    defer alloc.free(after);
    if (rotates) {
        try std.testing.expectEqual(@as(usize, 2), refresh.calls);
        try std.testing.expectEqualStrings("rotated-access", credential.token);
        try std.testing.expect(std.mem.find(u8, after, "rotated-access") != null);
    } else {
        try std.testing.expectEqual(@as(usize, 0), refresh.calls);
        try std.testing.expectEqualStrings(saved, credential.token);
        try std.testing.expectEqualStrings(before, after);
    }
}

const hour_ms: i64 = 60 * 60 * 1000;

/// A token from a two-letter alphabet, so that equal tokens, prefixes, and
/// tokens one byte longer come up often.
fn fuzzLoginToken(smith: *std.testing.Smith, buf: []u8) []const u8 {
    const len: usize = smith.valueRangeAtMost(u8, 1, @intCast(buf.len));
    for (buf[0..len]) |*byte| byte.* = if (smith.value(bool)) 'a' else 'b';
    return buf[0..len];
}

/// A saved login and the token its provider rejected, drawn for the
/// replace-rejected fuzz targets. Its tokens point into its own buffers, so it
/// is drawn in place and never copied.
const FuzzRejectedLogin = struct {
    saved_buf: [8]u8 = undefined,
    rejected_buf: [9]u8 = undefined,
    saved: []const u8 = "",
    rejected: []const u8 = "",
    expires_at_ms: i64 = 0,
    expired: bool = false,

    fn draw(self: *FuzzRejectedLogin, smith: *std.testing.Smith) void {
        self.saved = fuzzLoginToken(smith, &self.saved_buf);
        self.rejected = switch (smith.valueRangeAtMost(u8, 0, 3)) {
            0 => self.saved,
            1 => self.saved[0..smith.valueRangeAtMost(u8, 0, @intCast(self.saved.len - 1))],
            2 => blk: {
                @memcpy(self.rejected_buf[0..self.saved.len], self.saved);
                self.rejected_buf[self.saved.len] = if (smith.value(bool)) 'a' else 'b';
                break :blk self.rejected_buf[0 .. self.saved.len + 1];
            },
            else => fuzzLoginToken(smith, &self.rejected_buf),
        };
        // Clear of the refresh deadline a minute before expiry, on either
        // side, so the milliseconds the refresh itself takes can't move it.
        self.expired = smith.value(bool);
        const offset_ms: i64 = if (self.expired)
            smith.valueRangeAtMost(i64, -hour_ms, 59 * 1000)
        else
            smith.valueRangeAtMost(i64, 61 * 1000, hour_ms);
        self.expires_at_ms = io_mod.milliTimestamp() + offset_ms;
    }

    /// Whether a forced refresh after the 401 must rotate the saved login.
    fn rotates(self: *const FuzzRejectedLogin) bool {
        return self.expired or std.mem.eql(u8, self.saved, self.rejected);
    }
};

/// The reads of `fuzzLoginToken` that draw `token`, a word of `a` and `b`.
fn loginTokenSeed(comptime token: []const u8) [1 + token.len]@import("fuzz_seed").Read {
    const fuzz_seed = @import("fuzz_seed");
    return comptime reads: {
        var reads: [1 + token.len]fuzz_seed.Read = undefined;
        reads[0] = .{ .int = token.len };
        for (token, reads[1..]) |byte, *read| {
            if (byte != 'a' and byte != 'b') @compileError("a login token seed holds only a and b: " ++ token);
            read.* = fuzz_seed.value(bool, byte == 'a');
        }
        break :reads reads;
    };
}

/// An input that `FuzzRejectedLogin.draw` reads as the saved token `saved`, the rejected token drawn by
/// `rejected` (its kind, then what that kind reads), and an expiry `offset_ms` from now.
fn rejectedLoginSeed(comptime saved: []const u8, comptime rejected: []const @import("fuzz_seed").Read, comptime expired: bool, comptime offset_ms: i64) []const @import("fuzz_seed").Read {
    const fuzz_seed = @import("fuzz_seed");
    return comptime reads: {
        const all = loginTokenSeed(saved) ++ rejected[0..rejected.len].* ++ [_]fuzz_seed.Read{ fuzz_seed.value(bool, expired), fuzz_seed.ranged(i64, offset_ms) };
        break :reads &all;
    };
}

/// A saved login and its rejected token in each way `FuzzRejectedLogin.draw` can draw them.
const rejected_login_seeds = seeds: {
    const fuzz_seed = @import("fuzz_seed");
    const half_hour_ms = 30 * 60 * 1000;
    break :seeds [_][]const fuzz_seed.Read{
        // The saved token itself, not yet expired: the refresh rotates it.
        rejectedLoginSeed("abab", &.{.{ .int = 0 }}, false, half_hour_ms),
        // A prefix of it, and one byte longer: the saved login is someone else's newer one, and stays.
        rejectedLoginSeed("abab", &.{ .{ .int = 1 }, .{ .int = 2 } }, false, half_hour_ms),
        rejectedLoginSeed("ab", &.{ .{ .int = 2 }, fuzz_seed.value(bool, true) }, false, 2 * 60 * 1000),
        // Another token while the saved login has expired: it rotates.
        rejectedLoginSeed("ab", &([_]fuzz_seed.Read{.{ .int = 3 }} ++ loginTokenSeed("bb")), true, -half_hour_ms),
        // An equal token drawn on its own, with the expiry 59 s away: a second past the refresh deadline.
        rejectedLoginSeed("a", &([_]fuzz_seed.Read{.{ .int = 3 }} ++ loginTokenSeed("a")), true, 59 * 1000),
    };
};

/// `rejected_login_seeds` as inputs of the vouy login target, after the empty input.
fn vouyLoginSeeds() [1 + rejected_login_seeds.len][]const u8 {
    return comptime seeds: {
        var out: [1 + rejected_login_seeds.len][]const u8 = undefined;
        out[0] = "";
        for (rejected_login_seeds, out[1..]) |reads, *seed| seed.* = @import("fuzz_seed").encode(reads);
        break :seeds out;
    };
}

/// `rejected_login_seeds` as inputs of the subscription target, each for Codex and for Grok, after the empty input.
fn subscriptionSeeds() [1 + 2 * rejected_login_seeds.len][]const u8 {
    const fuzz_seed = @import("fuzz_seed");
    return comptime seeds: {
        var out: [1 + 2 * rejected_login_seeds.len][]const u8 = undefined;
        out[0] = "";
        for (rejected_login_seeds, 0..) |reads, i| {
            out[1 + 2 * i] = fuzz_seed.encode(&([_]fuzz_seed.Read{fuzz_seed.value(bool, true)} ++ reads[0..reads.len].*));
            out[2 + 2 * i] = fuzz_seed.encode(&([_]fuzz_seed.Read{fuzz_seed.value(bool, false)} ++ reads[0..reads.len].*));
        }
        break :seeds out;
    };
}

fn fuzzVouyLoginReplaceRejected(_: void, smith: *std.testing.Smith) !void {
    var drawn: FuzzRejectedLogin = .{};
    drawn.draw(smith);
    var fixture = try savedVouyLogin(std.testing.allocator, drawn.saved, "saved-refresh", drawn.expires_at_ms);
    defer fixture.deinit();
    try expectReplaceRejected(&fixture, drawn.saved, drawn.rejected, drawn.rotates());
}

const Subscription = enum { codex, grok };

/// A Codex or Grok subscription login whose saved access token and expiry the
/// test chooses.
fn savedSubscriptionLogin(alloc: std.mem.Allocator, which: Subscription, access_token: []const u8, expires_at_ms: i64) !SavedLoginFixture {
    const file_name = switch (which) {
        .codex => profile_paths.chatgpt_auth_file_name,
        .grok => profile_paths.grok_auth_file_name,
    };
    return SavedLoginFixture.install(alloc, file_name, .{
        .version = 1,
        .access_token = access_token,
        .refresh_token = "saved-refresh",
        .expires_at_ms = expires_at_ms,
        .account_id = "acct_fixture",
    });
}

/// The Codex token the probe hands out: a JWT whose claim names acct_fixture.
const rotated_codex_access = "header.eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9hY2NvdW50X2lkIjoiYWNjdF9maXh0dXJlIn19.rotated";
const rotated_grok_access = "grok-rotated";

/// Answers a Codex or Grok refresh with a rotated login for acct_fixture, and
/// Grok's userinfo with that account.
const SubscriptionRefreshProbe = struct {
    which: Subscription,
    token_calls: usize = 0,

    fn provider(self: *SubscriptionRefreshProbe) oauth_transport.Provider {
        return .{ .context = self, .execute_fn = execute };
    }

    fn rotatedAccess(which: Subscription) []const u8 {
        return switch (which) {
            .codex => rotated_codex_access,
            .grok => rotated_grok_access,
        };
    }

    fn execute(raw: ?*anyopaque, alloc: std.mem.Allocator, request: oauth_transport.Request) !oauth_transport.Response {
        const self: *SubscriptionRefreshProbe = @ptrCast(@alignCast(raw.?));
        const body = switch (request.method) {
            .get => try alloc.dupe(u8, "{\"sub\":\"acct_fixture\"}"),
            .post_form, .post_json => blk: {
                self.token_calls += 1;
                break :blk try alloc.print(
                    "{{\"access_token\":\"{s}\",\"refresh_token\":\"rotated-refresh\",\"expires_in\":3600}}",
                    .{rotatedAccess(self.which)},
                );
            },
        };
        return .{ .disposition = .accepted, .body = body };
    }
};

/// Forces a refresh of the fixture's subscription login after the provider
/// rejected `rejected`, and checks that it rotated exactly when `rotates`.
fn expectSubscriptionReplaceRejected(fixture: *const SavedLoginFixture, which: Subscription, saved: []const u8, rejected: []const u8, rotates: bool) !void {
    const alloc = fixture.alloc;
    const before = try fixture.readSaved();
    defer alloc.free(before);
    var refresh = SubscriptionRefreshProbe{ .which = which };
    var credential = (switch (which) {
        .codex => try refreshChatGptCredential(alloc, refresh.provider(), rejected),
        .grok => try refreshGrokCredential(alloc, refresh.provider(), rejected),
    }) orelse return error.TestUnexpectedResult;
    defer credential.deinit(alloc);
    const after = try fixture.readSaved();
    defer alloc.free(after);
    if (rotates) {
        try std.testing.expectEqual(@as(usize, 1), refresh.token_calls);
        try std.testing.expectEqualStrings(SubscriptionRefreshProbe.rotatedAccess(which), credential.token);
        try std.testing.expect(std.mem.find(u8, after, "rotated-refresh") != null);
    } else {
        try std.testing.expectEqual(@as(usize, 0), refresh.token_calls);
        try std.testing.expectEqualStrings(saved, credential.token);
        try std.testing.expectEqualStrings(before, after);
    }
}

fn fuzzSubscriptionReplaceRejected(_: void, smith: *std.testing.Smith) !void {
    const which: Subscription = if (smith.value(bool)) .codex else .grok;
    var drawn: FuzzRejectedLogin = .{};
    drawn.draw(smith);
    var fixture = try savedSubscriptionLogin(std.testing.allocator, which, drawn.saved, drawn.expires_at_ms);
    defer fixture.deinit();
    try expectSubscriptionReplaceRejected(&fixture, which, drawn.saved, drawn.rejected, drawn.rotates());
}

/// A Codex or Grok token endpoint that refuses every refresh with `status`
/// and an `invalid_grant` body, and counts the refreshes it gets.
const RefusingSubscriptionIssuer = struct {
    status: u16,
    token_calls: usize = 0,

    fn provider(self: *RefusingSubscriptionIssuer) oauth_transport.Provider {
        return .{ .context = self, .execute_fn = execute };
    }

    fn execute(raw: ?*anyopaque, alloc: std.mem.Allocator, request: oauth_transport.Request) !oauth_transport.Response {
        const self: *RefusingSubscriptionIssuer = @ptrCast(@alignCast(raw.?));
        if (request.method == .get) return error.UnexpectedOAuthRequest;
        self.token_calls += 1;
        return .{ .disposition = .rejected, .status = self.status, .body = try alloc.dupe(u8, "{\"error\":\"invalid_grant\"}") };
    }
};

/// Refreshes the saved Codex or Grok login through `transport`, whatever it holds.
fn forceSubscriptionRefresh(alloc: std.mem.Allocator, which: Subscription, transport: oauth_transport.Provider) !?Credential {
    return switch (which) {
        .codex => refreshChatGptCredential(alloc, transport, null),
        .grok => refreshGrokCredential(alloc, transport, null),
    };
}

/// The one failed `issuer` record holds both parts, and no record holds a token.
fn expectIssuerFailure(step_and_error: []const u8, deleted: []const u8) !void {
    var events: [sign_in_trace.ring_capacity]sign_in_trace.Event = undefined;
    const count = sign_in_trace.snapshot(&events);
    var issuer_failures: usize = 0;
    for (events[0..count]) |*event| {
        try std.testing.expect(std.mem.find(u8, event.detail(), "rotated-refresh") == null);
        try std.testing.expect(std.mem.find(u8, event.detail(), "new-access") == null);
        if (event.kind != .issuer or !event.failed) continue;
        issuer_failures += 1;
        try std.testing.expect(std.mem.find(u8, event.detail(), step_and_error) != null);
        try std.testing.expect(std.mem.find(u8, event.detail(), deleted) != null);
    }
    try std.testing.expectEqual(@as(usize, 1), issuer_failures);
}

/// Answers an vouy login refresh. A cancel arrives while the token request is
/// on the wire, and a request that carries the cancelled flag is cut off, as
/// the real transport does.
const CancelDuringVouyLoginRefresh = struct {
    cancel: *std.atomic.Value(bool),

    fn provider(self: *CancelDuringVouyLoginRefresh) oauth_transport.Provider {
        return .{ .context = self, .execute_fn = execute };
    }

    fn execute(raw: ?*anyopaque, alloc: std.mem.Allocator, request: oauth_transport.Request) !oauth_transport.Response {
        const self: *CancelDuringVouyLoginRefresh = @ptrCast(@alignCast(raw.?));
        if (request.method == .get) return .{
            .disposition = .accepted,
            .body = try alloc.dupe(u8, "{\"issuer\":\"https://vo.uy\",\"device_authorization_endpoint\":\"https://vo.uy/oauth/device\",\"token_endpoint\":\"https://vo.uy/oauth/token\"}"),
        };
        self.cancel.store(true, .seq_cst);
        if (request.cancel_flag) |flag| if (flag.load(.seq_cst)) return error.Cancelled;
        return .{
            .disposition = .accepted,
            .body = try alloc.dupe(u8, "{\"access_token\":\"renewed-access\",\"refresh_token\":\"renewed-refresh\",\"expires_in\":3600,\"scope\":\"openid offline_access\",\"token_type\":\"Bearer\"}"),
        };
    }
};

/// Answers an vouy login's discovery, then gets a cancel before the token
/// request sends, as a Ctrl-C does while the connect to the issuer stalls.
const CancelBeforeVouyLoginSend = struct {
    cancel: *std.atomic.Value(bool),

    fn provider(self: *CancelBeforeVouyLoginSend) oauth_transport.Provider {
        return .{ .context = self, .execute_fn = execute };
    }

    fn execute(raw: ?*anyopaque, alloc: std.mem.Allocator, request: oauth_transport.Request) !oauth_transport.Response {
        const self: *CancelBeforeVouyLoginSend = @ptrCast(@alignCast(raw.?));
        if (request.method == .get) return .{
            .disposition = .accepted,
            .body = try alloc.dupe(u8, "{\"issuer\":\"https://vo.uy\",\"device_authorization_endpoint\":\"https://vo.uy/oauth/device\",\"token_endpoint\":\"https://vo.uy/oauth/token\"}"),
        };
        self.cancel.store(true, .seq_cst);
        const gate = request.send_gate orelse return error.TestUnexpectedResult;
        if (gate.cancelBeforeSend()) return error.Cancelled;
        return error.TestUnexpectedResult;
    }
};

/// A transport that a cancel already stopped: every request ends as a cancel.
const CancelledTransport = struct {
    fn execute(_: ?*anyopaque, _: std.mem.Allocator, _: oauth_transport.Request) !oauth_transport.Response {
        return error.Cancelled;
    }

    const provider: oauth_transport.Provider = .{ .context = null, .execute_fn = execute };
};

