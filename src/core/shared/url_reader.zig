//! Reads an http or https URL into its parts, and writes it for display
//! with its secrets hidden. A URL that any reader that follows the URL specs
//! (RFC 3986 and WHATWG) could read in another way is `.unreadable`, and its
//! display shows nothing of it. Pure: no I/O, no allocation.
const std = @import("std");
const text_utils = @import("text_utils.zig");

/// The parts of a readable URL. Each is a slice of the text given to `read`.
pub const Url = struct {
    /// `http` or `https`, in the case it was written.
    scheme: []const u8,
    /// The authority holds user info before its last `@`.
    has_user_info: bool,
    /// A name, or an IPv6 address with its brackets.
    host: []const u8,
    /// The digits after the host's `:`, which can be empty. Null with no `:`.
    port: ?[]const u8,
    /// The host and its `:port` as written: the authority after its user info.
    host_and_port: []const u8,
    /// The index in the text given to `read` where the authority ends and
    /// the path, query and fragment start.
    authority_end: usize,
    /// From the end of the authority to the first `?` or `#`.
    path: []const u8,
    /// After the first `?` that follows the authority, up to the first `#`.
    query: ?[]const u8,
    /// After the first `#` that follows the authority.
    fragment: ?[]const u8,
};

/// Why `read` cannot read a text: the one check in it that failed.
pub const Unreadable = enum {
    /// Nothing is left after the trim.
    empty,
    /// A byte below 0x20, or 0x7f.
    control_byte,
    /// It does not start with `http://` or `https://`, in any case.
    no_http_scheme,
    space_in_authority,
    /// WHATWG ends the authority at a `\`, and vouy does not.
    backslash_in_authority,
    /// No host after the scheme or the user info, or `[]`.
    empty_host,
    /// A `[` with no `]`.
    ipv6_not_closed,
    /// A `%` in the brackets, which starts an IPv6 zone.
    ipv6_zone,
    /// A byte in the brackets that is not a hex digit, `:` or `.`.
    bad_ipv6_byte,
    /// Text after the `]` that is not a `:` and a port.
    text_after_ipv6,
    /// A `%` in a name host, which percent decoding can change.
    percent_in_host,
    /// A byte in a name host that `isHostNameByte` refuses.
    bad_host_byte,
    /// A byte above 0x7f in a name host, which IDNA can change.
    non_ascii_host,
    /// A port that is not all digits, or is past `max_port`.
    bad_port,
};

pub const Reading = union(enum) {
    url: Url,
    unreadable: Unreadable,
};

/// The bytes that `web_fetch` trims from a URL.
const trimmed_bytes = " \t\r\n";
const redacted_text = "[redacted]";
/// What a text that does not read as a URL shows as.
pub const unreadable_text = "[redacted URL]";
const max_port: u32 = 65535;

/// Reads `text` as an http or https URL, or gives the reason it cannot.
pub fn read(text: []const u8) Reading {
    const lead = text.len - std.mem.trimStart(u8, text, trimmed_bytes).len;
    const url = std.mem.trim(u8, text, trimmed_bytes);
    if (url.len == 0) return .{ .unreadable = .empty };
    for (url) |byte| {
        if (byte < 0x20 or byte == 0x7f) return .{ .unreadable = .control_byte };
    }
    const scheme = schemeOf(url) orelse return .{ .unreadable = .no_http_scheme };
    const authority_start = scheme.len + "://".len;
    const authority_end = std.mem.findAnyPos(u8, url, authority_start, "/?#") orelse url.len;
    const authority = url[authority_start..authority_end];
    if (std.mem.findAny(u8, authority, " \\")) |at| {
        return .{ .unreadable = if (authority[at] == ' ') .space_in_authority else .backslash_in_authority };
    }

    const user_info_end = std.mem.findScalarLast(u8, authority, '@');
    const host_and_port = if (user_info_end) |at| authority[at + 1 ..] else authority;
    const host_end = switch (hostEnd(host_and_port)) {
        .end => |end| end,
        .unreadable => |reason| return .{ .unreadable = reason },
    };
    const host = host_and_port[0..host_end];
    const after_host = host_and_port[host_end..];
    const port: ?[]const u8 = if (after_host.len == 0) null else after_host[1..];
    if (port) |digits| {
        if (!isPort(digits)) return .{ .unreadable = .bad_port };
    }

    const rest = url[authority_end..];
    const query_start = std.mem.findScalar(u8, rest, '?');
    const fragment_start = std.mem.findScalar(u8, rest, '#');
    const path_end = std.mem.findAny(u8, rest, "?#") orelse rest.len;
    const query: ?[]const u8 = if (query_start) |start| query: {
        if (fragment_start) |hash| {
            if (hash < start) break :query null;
        }
        break :query rest[start + 1 .. fragment_start orelse rest.len];
    } else null;

    return .{ .url = .{
        .scheme = scheme,
        .has_user_info = user_info_end != null,
        .host = host,
        .port = port,
        .host_and_port = host_and_port,
        .authority_end = lead + authority_end,
        .path = rest[0..path_end],
        .query = query,
        .fragment = if (fragment_start) |hash| rest[hash + 1 ..] else null,
    } };
}

/// Writes `text` for display: a readable URL with its user info, its
/// credential values, and its path segments that hold a known token shown as
/// `[redacted]`, and anything else as `[redacted URL]`. A URL inside the
/// path, a query or a fragment shows by the same rule (`writeNestedUrl`).
/// Writing its own output again gives the same output.
pub fn writeDisplay(writer: *std.Io.Writer, text: []const u8) std.Io.Writer.Error!void {
    return writeDisplayAt(writer, text, 0);
}

/// How many URLs deep, each inside the path, a query or a fragment of the
/// one before, `writeDisplay` shows. A URL nested deeper shows as
/// `[redacted]`.
const max_nested_url_depth = 3;

/// `writeDisplay` of a URL nested `depth` URLs deep.
fn writeDisplayAt(writer: *std.Io.Writer, text: []const u8, depth: usize) std.Io.Writer.Error!void {
    const url = switch (read(text)) {
        .url => |url| url,
        .unreadable => return writer.writeAll(unreadable_text),
    };
    try writer.writeAll(url.scheme);
    try writer.writeAll("://");
    if (url.has_user_info) try writer.writeAll(redacted_text ++ "@");
    try writer.writeAll(url.host);
    if (url.port) |port| {
        try writer.writeByte(':');
        try writer.writeAll(port);
    }
    // A URL inside the path runs from its scheme to the end of the path and
    // shows as `writeNestedUrl` shows it. When it does not read, that part
    // alone shows as `[redacted]`. In the path of a nested URL, the rest of
    // the path after a credential `;` parameter's `=` also hides. The path of
    // the URL itself shows as written (design 3.3).
    //
    // A path that starts with `//` reads as the authority of a URL with no
    // scheme (RFC 3986 4.2), such as the `//user:pw@b.com/y` that the empty
    // port of `http://https://user:pw@b.com/y`, or the port of
    // `https://a.com:443//user:pw@b.com/y`, leaves. It shows as written, as
    // `//docs?page=2` does, only when it would show as written as a nested
    // URL with no user info: its authority reads as a host and a port with
    // no known token and no URL nested inside it, and no credential parameter
    // in it hides. Otherwise, and when an `@` follows anywhere after the
    // authority, since user info ends at an `@` and can run past a `?` or a
    // `#`, all of it hides, query and fragment too. A part of it that hid alone could take the `/` that ends
    // that authority, which `segmentEnd` reads when the URL shows again.
    const network_path = std.mem.startsWith(u8, url.path, "//");
    const nested_start = nestedUrlStart(url.path);
    const shown_path = url.path[0 .. nested_start orelse url.path.len];
    const hidden_start = if (depth == 0 and !network_path) null else credentialParameterValueStart(shown_path);
    if (network_path) {
        const user_info_after = std.mem.findScalar(u8, text[url.authority_end..], '@') != null;
        if (user_info_after or hidden_start != null or !networkPathAuthorityShows(url.path, nested_start)) {
            return writer.writeAll("/" ++ redacted_text);
        }
    }
    var segments = std.mem.splitScalar(u8, shown_path[0 .. hidden_start orelse shown_path.len], '/');
    var first = true;
    while (segments.next()) |segment| {
        if (!first) try writer.writeByte('/');
        first = false;
        try writer.writeAll(shownSegment(segment));
    }
    if (hidden_start != null) {
        try writer.writeAll(redacted_text);
    } else if (nested_start) |start| {
        try writeNestedUrl(writer, url.path[start..], depth);
    }
    if (url.query) |query| {
        try writer.writeByte('?');
        const fragment_has_at = if (url.fragment) |fragment| std.mem.findScalar(u8, fragment, '@') != null else false;
        try writePairs(writer, query, fragment_has_at, depth);
    }
    if (url.fragment) |fragment| {
        try writer.writeByte('#');
        try writePairs(writer, fragment, false, depth);
    }
}

/// Whether the authority after the `//` that starts `path` reads as a host
/// and a port, as `read` reads one, and holds no known token, so it shows
/// as written as the authority of a nested URL does (`writeNestedUrl`).
/// A URL nested in `path` at `nested_start` must start after that
/// authority: one that starts inside it, as in `//https://user:pw`, shows
/// by its own rule, which can hide part of the authority, and the shown
/// text would then read another way.
fn networkPathAuthorityShows(path: []const u8, nested_start: ?usize) bool {
    const rest = path["//".len..];
    const authority = rest[0 .. std.mem.findScalar(u8, rest, '/') orelse rest.len];
    if (nested_start) |start| {
        if (start < "//".len + authority.len) return false;
    }
    const host_end = switch (hostEnd(authority)) {
        .end => |end| end,
        .unreadable => return false,
    };
    const after_host = authority[host_end..];
    if (after_host.len > 0 and !isPort(after_host[1..])) return false;
    return !text_utils.hasSecretToken(authority);
}

/// Where the hidden part of a nested URL's path starts: after the `=` of a
/// `;` parameter whose key is a credential key, such as the `token=` of
/// `/x;token=abc`. A `;` written as `%3B` starts a parameter too, as
/// `isCredentialKey` decodes it in a key, but the whole name before it is
/// still a key, so `;access_token%3Bv=abc` hides as `access_token%3Bv`.
/// Each `=` after a `;` in a segment ends a key: the text since that `;` or
/// the previous `=`. Null when it all shows.
fn credentialParameterValueStart(path: []const u8) ?usize {
    var key_start: ?usize = null;
    var name_start: ?usize = null;
    for (path, 0..) |byte, index| switch (byte) {
        '/' => {
            key_start = null;
            name_start = null;
        },
        ';' => {
            key_start = index + 1;
            name_start = null;
        },
        '%' => if (std.ascii.startsWithIgnoreCase(path[index..], "%3b")) {
            if (name_start == null) name_start = key_start;
            key_start = index + "%3b".len;
        },
        '=' => if (key_start) |start| {
            if (isCredentialKey(path[start..index])) return index + 1;
            if (name_start) |name| if (isCredentialKey(path[name..index])) return index + 1;
            key_start = index + 1;
            name_start = null;
        },
        else => {},
    };
    return null;
}

/// A path segment, the text between two `/`, as every surface shows it:
/// `[redacted]` when it holds a known token shape, such as a GitHub token or
/// an API key in a webhook path, and as written otherwise. A secret in a path
/// with no known token shape still shows.
pub fn shownSegment(segment: []const u8) []const u8 {
    return if (text_utils.hasSecretToken(segment)) redacted_text else segment;
}

/// `writeDisplay` into memory that the caller owns.
pub fn displayAlloc(alloc: std.mem.Allocator, text: []const u8) std.mem.Allocator.Error![]u8 {
    var out: std.Io.Writer.Allocating = .init(alloc);
    errdefer out.deinit();
    writeDisplay(&out.writer, text) catch return error.OutOfMemory;
    return out.toOwnedSlice();
}

/// `text_utils.maskSecrets` over `text`, except that each http or https
/// URL in it that already reads as `writeDisplay` shows it stays as it is:
/// a second mask would cut its tail after a credential key it already
/// hides. A URL runs to whitespace, a quote, `<`, `>` or a backtick. Other
/// text keeps its mask. The result lives in `arena`, or is `text` itself.
pub fn maskSecretsKeepingShownUrls(arena: std.mem.Allocator, text: []const u8) std.mem.Allocator.Error![]const u8 {
    var out: std.ArrayList(u8) = .empty;
    var masked_from: usize = 0;
    var kept_any = false;
    var index: usize = 0;
    while (index < text.len) {
        const start = nextUrlStart(text, index) orelse break;
        const end = std.mem.findAnyPos(u8, text, start, url_span_ends) orelse text.len;
        const span = text[start..end];
        index = end;
        const shown = try displayAlloc(arena, span);
        if (!std.mem.eql(u8, shown, span)) continue;
        // A URL that is the value of a sensitive assignment, such as
        // `API_KEY=https://...`, is masked with it, as `maskSecrets` masks
        // it. No secret value runs past a line break.
        const line_start = if (std.mem.findLastAny(u8, text[0..start], "\r\n")) |at| at + 1 else 0;
        if (text_utils.secretValueCovers(text[line_start..], start - line_start)) continue;
        try out.appendSlice(arena, try text_utils.maskSecrets(arena, text[masked_from..start]));
        try out.appendSlice(arena, span);
        masked_from = end;
        kept_any = true;
    }
    if (!kept_any) return text_utils.maskSecrets(arena, text);
    try out.appendSlice(arena, try text_utils.maskSecrets(arena, text[masked_from..]));
    return out.items;
}

/// The bytes that end a URL in free text.
const url_span_ends = " \t\r\n\"'<>`";

/// Where the next `http://` or `https://`, in any case, starts at or after `from`.
fn nextUrlStart(text: []const u8, from: usize) ?usize {
    var index = from;
    while (index < text.len) : (index += 1) {
        if (schemeOf(text[index..]) != null) return index;
    }
    return null;
}

/// The scheme of `url` when it starts with `http://` or `https://` in any case.
fn schemeOf(url: []const u8) ?[]const u8 {
    if (std.ascii.startsWithIgnoreCase(url, "https://")) return url[0.."https".len];
    if (std.ascii.startsWithIgnoreCase(url, "http://")) return url[0.."http".len];
    return null;
}

const HostEnd = union(enum) {
    end: usize,
    unreadable: Unreadable,
};

/// The end of the host at the start of `host_and_port`. What follows it is
/// nothing or a `:`. Unreadable when the host is empty or has no single
/// reading.
fn hostEnd(host_and_port: []const u8) HostEnd {
    if (host_and_port.len > 0 and host_and_port[0] == '[') {
        const close = std.mem.findScalar(u8, host_and_port, ']') orelse return .{ .unreadable = .ipv6_not_closed };
        const address = host_and_port[1..close];
        if (address.len == 0) return .{ .unreadable = .empty_host };
        for (address) |byte| {
            if (byte == '%') return .{ .unreadable = .ipv6_zone };
            if (!std.ascii.isHex(byte) and byte != ':' and byte != '.') return .{ .unreadable = .bad_ipv6_byte };
        }
        const end = close + 1;
        if (end < host_and_port.len and host_and_port[end] != ':') return .{ .unreadable = .text_after_ipv6 };
        return .{ .end = end };
    }
    const end = std.mem.findScalar(u8, host_and_port, ':') orelse host_and_port.len;
    if (end == 0) return .{ .unreadable = .empty_host };
    for (host_and_port[0..end]) |byte| {
        if (byte == '%') return .{ .unreadable = .percent_in_host };
        if (byte > 0x7f) return .{ .unreadable = .non_ascii_host };
        if (!isHostNameByte(byte)) return .{ .unreadable = .bad_host_byte };
    }
    return .{ .end = end };
}

/// An ASCII letter, a digit, `-` or `.`: the bytes `url_policy` allows in a
/// host name, so a host it refuses never reads and none of it shows (T1).
/// The specs allow more, such as `_`, `~` and `;`, but read as a host, the
/// `a.com}https` of `https://a.com}https://user:pw@b.com` would leave the
/// second URL's user info in the path, which shows as written.
fn isHostNameByte(byte: u8) bool {
    return std.ascii.isAlphanumeric(byte) or byte == '-' or byte == '.';
}

/// All digits and at most `max_port`. Empty is a port, as the specs allow.
fn isPort(digits: []const u8) bool {
    var value: u32 = 0;
    for (digits) |byte| {
        if (!std.ascii.isDigit(byte)) return false;
        value = value * 10 + (byte - '0');
        if (value > max_port) return false;
    }
    return true;
}

/// Writes `pairs`, a query or a fragment, split on `&` (`segmentEnd`). In each segment,
/// every `=` before a nested URL ends a key: the text since the segment
/// start or the previous `=`. After the first `=` whose key is a credential
/// key, the rest of the segment shows as `[redacted]`. A nested URL, such as
/// `next=https://other.example/cb?token=abc`, shows by its own keys
/// (`writeSegment`). A first key, or a
/// segment with no `=`, that holds a known token shows as one `[redacted]`,
/// and so does a value after the first `=` that holds one. Everything
/// else shows as written, so a search URL stays readable, and a secret under
/// another key with no known token shape shows. `at_after` tells whether the
/// text after `pairs`, the fragment after a query, holds an `@`.
fn writePairs(writer: *std.Io.Writer, pairs: []const u8, at_after: bool, depth: usize) std.Io.Writer.Error!void {
    var scan: PairsScan = .{ .last_at = std.mem.findScalarLast(u8, pairs, '@') orelse 0 };
    var start: usize = 0;
    while (true) {
        const end = segmentEnd(pairs, start, at_after, &scan);
        try writeSegment(writer, pairs[start..end], depth);
        if (end == pairs.len) return;
        try writer.writeByte('&');
        start = end + 1;
    }
}

/// What `segmentEnd` reads in one query or fragment: found once, or kept
/// because it asks from places that only grow, so each byte is scanned once.
const PairsScan = struct {
    /// The last `@`, or 0 when there is none.
    last_at: usize,
    /// The first `/`, `?` or `#` at or after the last authority start asked.
    authority_end: ?usize = null,
    /// The first `@` at or after the last `&` asked.
    at_sign: ?usize = null,
};

/// Where the `&` segment of `pairs` that begins at `start` ends: at a `&`
/// outside the authority of the last nested URL that starts before it. That
/// authority runs to the first `/`, `?` or `#`, or the end of `pairs`. A `&`
/// inside it ends the segment only when no `@` follows it, in `pairs` or in
/// the text after them (`at_after`), so it is not in user info, and the
/// nested text before it reads: the `&` of `https://user:pw&secret?`,
/// `https://user:1&secret@host` or `https://user:1&secret?@host` does not.
/// User info can run past a `/`, `?` or `#`, and past an `@`, to the last
/// `@`, as a lax reader takes it. When the nested authority does not read,
/// the nested URL hides whole, so the segment runs to the next `&` after
/// the last `@` in `pairs`, or to the end of `pairs` when an `@` is in the
/// text after them. When it reads, the rest of the segment would show as
/// its path, so the segment runs only to the next `&` after that authority
/// and the first `@` after the `&`, and each `&` after it splits by the
/// keys before it. An `@` later in the URL also takes the segment that far:
/// more hides than must, never less.
fn segmentEnd(pairs: []const u8, start: usize, at_after: bool, scan: *PairsScan) usize {
    var end = std.mem.findScalarPos(u8, pairs, start, '&') orelse return pairs.len;
    var search_start = start;
    while (true) {
        const scheme_end = search_start + (std.mem.findLast(u8, pairs[search_start..end], "://") orelse return end);
        const authority_start = scheme_end + "://".len;
        const authority_end = nextAnyCached(pairs, authority_start, "/?#", &scan.authority_end);
        if (authority_end <= end) return end;
        const at_sign = nextAnyCached(pairs, end, "@", &scan.at_sign);
        const nested_start = start + schemeStart(pairs[start..scheme_end]);
        const user_info_after = at_sign < pairs.len or at_after;
        if (!user_info_after and read(pairs[nested_start..end]) == .url) return end;
        // Up to the `/`, `?` or `#` after it, the nested URL reads as every
        // longer text with the same authority reads in a query that reads,
        // which holds no control byte.
        const hides_whole = user_info_after and authority_end < pairs.len and read(pairs[nested_start .. authority_end + 1]) != .url;
        if (hides_whole and at_after) return pairs.len;
        const user_info_end = if (hides_whole)
            @max(authority_end, scan.last_at)
        else if (at_sign < pairs.len)
            @max(authority_end, at_sign)
        else
            authority_end;
        end = std.mem.findScalarPos(u8, pairs, user_info_end, '&') orelse return pairs.len;
        search_start = scheme_end + 1;
    }
}

/// The first index at or after `from` in `text` that holds one of `bytes`,
/// or `text.len`. `cache` holds the answer for an earlier `from` no larger
/// than this one, which is still the answer while it is at or after `from`.
fn nextAnyCached(text: []const u8, from: usize, bytes: []const u8, cache: *?usize) usize {
    if (cache.*) |known| {
        if (known >= from) return known;
    }
    const found = std.mem.findAnyPos(u8, text, from, bytes) orelse text.len;
    cache.* = found;
    return found;
}

/// Writes one `&` segment of a query or fragment of a URL nested `depth`
/// URLs deep. A URL in it, of any scheme, runs from the scheme before its
/// first `://` to the segment end, and shows as `writeNestedUrl` shows it:
/// its keys are its own, so only the text before it can hide it whole.
fn writeSegment(writer: *std.Io.Writer, segment: []const u8, depth: usize) std.Io.Writer.Error!void {
    const nested_start = nestedUrlStart(segment);
    const head_len = nested_start orelse segment.len;
    if (redactedValueStart(segment, head_len)) |value_start| {
        try writer.writeAll(segment[0..value_start]);
        return writer.writeAll(redacted_text);
    }
    try writer.writeAll(segment[0..head_len]);
    if (nested_start) |start| try writeNestedUrl(writer, segment[start..], depth);
}

/// Writes `nested`, a URL inside the path, a query or a fragment of a URL
/// nested `depth` URLs deep, as `writeDisplay` shows it. One that does not
/// read, one past `max_nested_url_depth`, or one whose host holds a known
/// token shows as `[redacted]`, so a nested `postgres://user:pw@db` never
/// shows.
fn writeNestedUrl(writer: *std.Io.Writer, nested: []const u8, depth: usize) std.Io.Writer.Error!void {
    if (depth == max_nested_url_depth) return writer.writeAll(redacted_text);
    switch (read(nested)) {
        .unreadable => return writer.writeAll(redacted_text),
        .url => |url| if (text_utils.hasSecretToken(url.host_and_port)) return writer.writeAll(redacted_text),
    }
    // `read` trims spaces at the end, which are part of the text around it.
    const url = std.mem.trimEnd(u8, nested, trimmed_bytes);
    try writeDisplayAt(writer, url, depth + 1);
    try writer.writeAll(nested[url.len..]);
}

/// Where a URL in `text` starts: at the run of letters and digits before
/// its first `://`. A scheme that holds another byte, such as `svn+ssh`,
/// starts after it and does not read, so it still hides.
fn nestedUrlStart(text: []const u8) ?usize {
    return schemeStart(text[0 .. std.mem.find(u8, text, "://") orelse return null]);
}

/// Where the run of letters and digits at the end of `text` starts: the
/// scheme of a URL whose `://` follows `text`.
fn schemeStart(text: []const u8) usize {
    var start = text.len;
    while (start > 0 and std.ascii.isAlphanumeric(text[start - 1])) start -= 1;
    return start;
}

/// Where the hidden part of a `&` segment starts: at its start when its first
/// key holds a known token, or after the `=` that follows a credential key or
/// comes before a known token. Null when it all shows. Only the `=` before
/// `head_len` end keys: a nested URL from there holds its own keys. A token
/// past `head_len` hides from `head_len` on.
fn redactedValueStart(segment: []const u8, head_len: usize) ?usize {
    const first_equals = std.mem.findScalar(u8, segment, '=') orelse segment.len;
    if (text_utils.hasSecretToken(segment[0..first_equals])) return 0;
    if (first_equals == segment.len) return null;
    if (text_utils.hasSecretToken(segment[first_equals + 1 ..])) return @min(first_equals + 1, head_len);
    var key_start: usize = 0;
    var equals = first_equals;
    while (equals < head_len) {
        if (isCredentialKey(segment[key_start..equals])) return equals + 1;
        key_start = equals + 1;
        equals = std.mem.findScalarPos(u8, segment, key_start, '=') orelse return null;
    }
    return null;
}

/// Parts and words of query and fragment keys that name a credential in a
/// URL, on top of `text_utils.isSecretKey`, which `maskSecrets` also uses.
/// They are kept here because a `KEY=` in free text with one of them, such
/// as `SORT_KEY=` or `COOKIE=`, often holds no secret, and `maskSecrets`
/// takes `passwd` only as a whole key. A key matches when it
/// holds one of `url_credential_key_parts` anywhere, or when its last word,
/// a run of letters and digits, is one of `url_credential_words`: so
/// `api-key`, `#key`, `a?sig` and `X-Goog-Sig` match, and `monkey`,
/// `keyword` and `sigma` do not.
const url_credential_key_parts = [_][]const u8{ "passwd", "signature", "authorization", "cookie", "credential" };
/// Short keys that would match too many other keys as a part.
const url_credential_words = [_][]const u8{ "key", "sig" };
/// A longer key is taken as a credential key, since it is not compared.
const max_compared_key_bytes = 256;

/// Whether a query or fragment key names a credential. The key is
/// percent-decoded and compared in any case. It matches `text_utils.isSecretKey`
/// whole, or by its last name, a run of the bytes a `KEY=` in free text
/// holds, so `a=1;DATABASE_URL=` matches as `maskSecrets` would match it.
fn isCredentialKey(raw_key: []const u8) bool {
    var buffer: [max_compared_key_bytes]u8 = undefined;
    const key = percentDecodedLower(raw_key, &buffer) orelse return true;
    if (text_utils.isSecretKey(key) or text_utils.isSecretKey(lastRun(key, isAssignmentNameByte))) return true;
    const word = lastRun(key, std.ascii.isAlphanumeric);
    for (url_credential_words) |exact| {
        if (std.mem.eql(u8, word, exact)) return true;
    }
    for (url_credential_key_parts) |part| {
        if (std.mem.find(u8, key, part) != null) return true;
    }
    return false;
}

/// A byte of a `KEY` that `maskSecrets` reads before an `=`.
fn isAssignmentNameByte(byte: u8) bool {
    return std.ascii.isAlphanumeric(byte) or byte == '_';
}

/// The last run of bytes in `text` for which `inRun` holds.
fn lastRun(text: []const u8, comptime inRun: fn (u8) bool) []const u8 {
    var end = text.len;
    while (end > 0 and !inRun(text[end - 1])) end -= 1;
    var start = end;
    while (start > 0 and inRun(text[start - 1])) start -= 1;
    return text[start..end];
}

/// `text` with each `%XX` decoded and ASCII letters in lowercase, in
/// `buffer`. Null when it does not fit.
fn percentDecodedLower(text: []const u8, buffer: []u8) ?[]const u8 {
    var len: usize = 0;
    var index: usize = 0;
    while (index < text.len) : (len += 1) {
        if (len == buffer.len) return null;
        var byte = text[index];
        index += 1;
        if (byte == '%') {
            if (hexByte(text[index..])) |decoded| {
                byte = decoded;
                index += 2;
            }
        }
        buffer[len] = std.ascii.toLower(byte);
    }
    return buffer[0..len];
}

/// The byte that the two hex digits at the start of `text` encode.
fn hexByte(text: []const u8) ?u8 {
    if (text.len < 2) return null;
    const high = std.fmt.charToDigit(text[0], 16) catch return null;
    const low = std.fmt.charToDigit(text[1], 16) catch return null;
    return high * 16 + low;
}

fn expectDisplay(expected: []const u8, text: []const u8) !void {
    const shown = try displayAlloc(std.testing.allocator, text);
    defer std.testing.allocator.free(shown);
    try std.testing.expectEqualStrings(expected, shown);
}

fn expectStableDisplay(text: []const u8) !void {
    const shown = try displayAlloc(std.testing.allocator, text);
    defer std.testing.allocator.free(shown);
    const again = try displayAlloc(std.testing.allocator, shown);
    defer std.testing.allocator.free(again);
    try std.testing.expectEqualStrings(shown, again);
}

/// "f0&f1&...&f<count - 1>&", for the long query of a corpus input.
fn numberedFlags(comptime count: usize) []const u8 {
    comptime {
        @setEvalBranchQuota(count * 1000);
        var text: []const u8 = "";
        for (0..count) |n| text = text ++ std.fmt.comptimePrint("f{d}&", .{n});
        return text;
    }
}

/// Fake token bodies with no real credential in them.
const fake_github_token_body = "tok_test_" ++ text_utils.repeat("A", 27);
const fake_api_key_body = "tok_test_" ++ text_utils.repeat("b", 24);

const CorpusCase = struct {
    input: []const u8,
    /// Parts of the input that must not show.
    hidden: []const []const u8 = &.{},
    /// A known limit of the display rule: the secret shows as written.
    known_limit: bool = false,
};

/// The URLs of the earlier URL display fixes, their reviews and their gates,
/// with each password value replaced by a fake one. `tests/fuzz/corpus/url_reader/`
/// holds the same inputs as saved fuzz inputs.
const corpus_cases = [_]CorpusCase{
    .{ .input = "user:pw_test_456@example.com/v1?cb=https://other.com", .hidden = &.{ "user:pw_test_456", "pw_test_456" } },
    .{ .input = "https:/example.com/v1?token=pw_test_456&next=https://other.com", .hidden = &.{"pw_test_456"} },
    .{ .input = "user:pw_test_456://ss@example.com/v1", .hidden = &.{ "user:pw_test_456", "pw_test_456", "ss" } },
    .{ .input = "" },
    .{ .input = "http://127.0.0.1:8080" },
    .{ .input = "http://user:pw@127.0.0.1", .hidden = &.{"user:pw"} },
    .{ .input = "http://user:pw@127.0.0.1:8080", .hidden = &.{"user:pw"} },
    .{ .input = "user:pw@host?next=https://x", .hidden = &.{"user:pw"} },
    .{ .input = "https:/example.com/v1?token=abc&next=https://other.com", .hidden = &.{"token=abc"} },
    .{ .input = "http://127.0.0.1:8080/v1\x0d\x0aX-Injected: 1" },
    .{ .input = "https://mcp.slack.com/mcp" },
    .{ .input = "a:b://host" },
    .{ .input = "user:pw@x://host", .hidden = &.{"user:pw"} },
    .{ .input = "ftp://host" },
    .{ .input = "https://host" },
    .{ .input = "HTTP://Host/x" },
    .{ .input = "https://user:pass?token=x@host/", .hidden = &.{ "pass", "token=x" } },
    .{ .input = "user:pass?sig=x@host/", .hidden = &.{ "pass", "sig=x" } },
    .{ .input = "https://example.com/docs?design=blue&sig=pw_test_456", .hidden = &.{"pw_test_456"} },
    .{ .input = "https://example.com/@user/post" },
    .{ .input = "user:pw_test_456PW?x=@host", .hidden = &.{"pw_test_456PW"} },
    .{ .input = "https://user:pw@example.com/docs?token=abc&page=2", .hidden = &.{ "user:pw", "abc" } },
    .{ .input = "https://example.com:8080/a@b" },
    .{ .input = "https://evil.com:443?x=a@good.com" },
    .{ .input = "https://user:pw@host/?email=a@b.com", .hidden = &.{"user:pw"} },
    .{ .input = "https://[::1]:8080/x" },
    .{ .input = "https://host:/x" },
    .{ .input = "mailto:me@example.com", .hidden = &.{"me@"} },
    .{ .input = "localhost:8080/x" },
    .{ .input = "https://user:pa:ss/x", .hidden = &.{"pa:ss"} },
    .{ .input = "user:pa:ss/x", .hidden = &.{"pa:ss"} },
    .{ .input = "https://user:pa]ss?x=1", .hidden = &.{"pa]ss"} },
    .{ .input = "https://user:pa:ss]x", .hidden = &.{"pa:ss]x"} },
    .{ .input = "user:pa]ss?x=1", .hidden = &.{"pa]ss"} },
    .{ .input = "https://[::1]:abc/x", .hidden = &.{"abc"} },
    .{ .input = "https://evil.test\\@example.com/spoof", .hidden = &.{"evil.test"} },
    .{ .input = "https://agentclientprotocol.com:abc/x", .hidden = &.{"abc"} },
    .{ .input = "https://agent\x00client.com/x" },
    .{ .input = "file://srv/share/x" },
    .{ .input = "javascript://agentclientprotocol.com/%0aalert(1)" },
    .{ .input = "https://host:pass/x", .hidden = &.{"pass"} },
    .{ .input = "https://host/p?a&b=1" },
    .{ .input = "https://host/p?flag&token=pw_test_456", .hidden = &.{"pw_test_456"} },
    .{ .input = "https://host/p?a=1#x&y" },
    .{ .input = "https://host/p?token=pw_test_456#frag&x=1", .hidden = &.{"pw_test_456"} },
    .{ .input = "https://host/p?a&b&c" },
    .{ .input = "https://example.com/p?a&token=tok_test_123&b=1#x&y", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://user:tok_test_123@example.com/p", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://user:tok/test_123@example.com/p", .hidden = &.{ "tok", "test_123" } },
    .{ .input = "https://medium.com/@writer/post" },
    .{ .input = "https://example.com:8443/p?email=a@b.example&token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://[::1]:8080/@writer?token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://user:p@ss@127.0.0.1/x?token=tok_test_123", .hidden = &.{ "p@ss", "tok_test_123" } },
    .{ .input = "https://user:tok?test_123@example.com/p", .hidden = &.{ "tok", "test_123" } },
    .{ .input = "https://user:tok#test_123@example.com/p", .hidden = &.{ "tok", "test_123" } },
    .{ .input = "https://:tok/test_123@example.com/p", .hidden = &.{ "tok", "test_123" } },
    .{ .input = "https://example.com:tok/p", .hidden = &.{"tok"} },
    .{ .input = "user:tok_test_123@example.com/docs", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://user:tok_test_123@docs.example.org/p", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?a&token=<token>&b=1#x&y", .hidden = &.{"<token>"} },
    .{ .input = "https://user:p@ss@example.com/docs?token=abc", .hidden = &.{ "p@ss", "abc" } },
    .{ .input = "user:pw_test_456@example.com/v1?cb=https://allowed.com", .hidden = &.{ "user:pw_test_456", "pw_test_456" } },
    .{ .input = "https://user:pass?token=x@host/?api_key=pw_test_456", .hidden = &.{ "pass", "token=x", "pw_test_456" } },
    .{ .input = "https://alice@corp.invalid:pw_test_456_B1?token=x@host/", .hidden = &.{ "alice", "pw_test_456_B1" } },
    .{ .input = "alice@corp.invalid:pw_test_456_B2?x=@host", .hidden = &.{ "alice", "pw_test_456_B2" } },
    .{ .input = "https://user:p@ss:pw_test_456_B3?x=@host/", .hidden = &.{"pw_test_456_B3"} },
    .{ .input = "https://user:pw@host:pw_test_456_B4/x", .hidden = &.{ "user:pw", "pw_test_456_B4" } },
    .{ .input = "user@host:pw_test_456_B5/x", .hidden = &.{"pw_test_456_B5"} },
    .{ .input = "https://user:pw@host:pw_test_456_T3/x", .hidden = &.{ "user:pw", "pw_test_456_T3" } },
    .{ .input = "https:/example.com/v1?token=pw_test_456", .hidden = &.{"pw_test_456"} },
    .{ .input = "https://agentclientprotocol.com:pw_test_456_T1/x", .hidden = &.{"pw_test_456_T1"} },
    .{ .input = "https://[user:pw_test_456_BR]foo?x=@host/", .hidden = &.{"pw_test_456_BR"} },
    .{ .input = "https://example.com/p?a&b=1" },
    .{ .input = "https:/noslash.invalid/p?a&b=1&sig=TUIpw_test_456#x&y", .hidden = &.{"TUIpw_test_456"} },
    .{ .input = "?&" },
    .{ .input = "?a&#x&y" },
    .{ .input = "?#x&y" },
    .{ .input = "?a&b=1" },
    .{ .input = "?flag&token=pw_test_456", .hidden = &.{"pw_test_456"} },
    .{ .input = "?a=1#x&y" },
    .{ .input = "?sig=pw_test_456#frag&x=1", .hidden = &.{"pw_test_456"} },
    .{ .input = "?&b=1" },
    .{ .input = "?a&&b=1" },
    .{ .input = "?a&" },
    .{ .input = "user:pw_test_456_ALPHA@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_ALPHA"} },
    .{ .input = "https:/example.com/v1?sig=pw_test_456_BETA&next=https://other.com", .hidden = &.{"pw_test_456_BETA"} },
    .{ .input = "user:pw_test_456_GAMMA://ss@example.com/v1", .hidden = &.{"pw_test_456_GAMMA"} },
    .{ .input = "https://user:pw_test_456_DELTA@example.com/docs?sig=pw_test_456_EPSILON&page=2", .hidden = &.{ "pw_test_456_DELTA", "pw_test_456_EPSILON" } },
    .{ .input = "https:/example.com/v1?token=pw_test_456_ZETA&next=https://other.com", .hidden = &.{"pw_test_456_ZETA"} },
    .{ .input = "user:pw_test_456_GW1@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_GW1"} },
    .{ .input = "Svn+SSH.v-2://user:pw_test_456_GW2@example.com/x?k=pw_test_456_GW3", .hidden = &.{ "pw_test_456_GW2", "pw_test_456_GW3" } },
    .{ .input = "://" },
    .{ .input = "1http://user:pw_test_456_NUM@example.com/v1?sig=pw_test_456_NUM2&next=https://other.com", .hidden = &.{ "pw_test_456_NUM", "pw_test_456_NUM2" } },
    .{ .input = "a@b@c://user:pw_test_456_MULTI@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_MULTI"} },
    .{ .input = "user:pw_test_456_HASH@example.com#frag?sig=pw_test_456_H2&next=https://other.com", .hidden = &.{ "pw_test_456_HASH", "pw_test_456_H2" } },
    .{ .input = "user:pw_test_456_UNI_😀\x1b[31m@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_UNI"} },
    .{ .input = "héttp://user:pw_test_456_UTF8@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_UTF8"} },
    .{ .input = "a://user:pw_test_456_ONE@example.com/x", .hidden = &.{"pw_test_456_ONE"} },
    .{ .input = "a+b-c.9://user:pw_test_456_RFC@example.com/x", .hidden = &.{"pw_test_456_RFC"} },
    .{ .input = "https:/example.com/v1?%73%69%67=pw_test_456_PCT&next=https://other.com", .hidden = &.{"pw_test_456_PCT"} },
    .{ .input = "user:" ++ text_utils.repeat("A", 16000) ++ "pw_test_456_HUGE@example.com/v1?cb=https://other.com", .hidden = &.{ "pw_test_456_HUGE", text_utils.repeat("A", 100) } },
    .{ .input = "user:" ++ text_utils.repeat("X", 65000) ++ "pw_test_456_GW_HUGE\x0d\x0a\x1b[31m@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_GW_HUGE"} },
    .{ .input = "user:pw_test_456_KILL@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_KILL"} },
    .{ .input = "user:pw_test_456_TUI_1@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_TUI_1"} },
    .{ .input = "user:pw_test_456_TUI_2://ss@example.com/v1", .hidden = &.{"pw_test_456_TUI_2"} },
    .{ .input = "https:/example.com/v1?sig=pw_test_456_TUI_3&next=https://other.com", .hidden = &.{"pw_test_456_TUI_3"} },
    .{ .input = "user:pw_test_456_TRACE_99\x1b[31m@example.com/v1?cb=https://other.com", .hidden = &.{"pw_test_456_TRACE_99"} },
    .{ .input = "https://user:pw_test_456PW_ONE?token=x@host/", .hidden = &.{"pw_test_456PW_ONE"} },
    .{ .input = "user:pw_test_456PW_TWO?sig=x@host/", .hidden = &.{"pw_test_456PW_TWO"} },
    .{ .input = "https://user:pw_test_456PW_THREE?token=x@host/?api_key=pw_test_456_QUERY", .hidden = &.{ "pw_test_456PW_THREE", "pw_test_456_QUERY" } },
    .{ .input = "HTTP://Example.com/x" },
    .{ .input = "https://example.com" },
    .{ .input = "@" },
    .{ .input = "https://@host" },
    .{ .input = "https://user:pw_test_456_HUGE_" ++ text_utils.repeat("A", 16000) ++ "?token=x@host/", .hidden = &.{"pw_test_456_HUGE_"} },
    .{ .input = "https://user:pw_test_456_ANSI\x1b[31m?token=x@host/", .hidden = &.{"pw_test_456_ANSI"} },
    .{ .input = "https://u:pw_test_456_HASH#frag@mid?token=x@host/?sig=pw_test_456_TAIL", .hidden = &.{ "pw_test_456_HASH", "pw_test_456_TAIL" } },
    .{ .input = " https://host" },
    .{ .input = "http\x0a://host" },
    .{ .input = "javascript://host" },
    .{ .input = "1http://host" },
    .{ .input = "https://user:日本語pw_test_456_UNI?key=v@host/", .hidden = &.{"pw_test_456_UNI"} },
    .{ .input = "http://user:pw_test_456_GW\x0d\x0a\x1b[31m?token=x@" ++ text_utils.repeat("a", 64000) ++ ".example:8080/v1", .hidden = &.{"pw_test_456_GW"} },
    .{ .input = "http://user:THREAT_pw_test_456_8A\\x1b[31m?token=THREAT_QUERY_8A@example.com:8080/v1", .hidden = &.{ "THREAT_pw_test_456_8A", "THREAT_QUERY_8A" } },
    .{ .input = "https://user:pw_test_456_P1?token=x@host/", .hidden = &.{"pw_test_456_P1"} },
    .{ .input = "user:pw_test_456_P2?x=@host", .hidden = &.{"pw_test_456_P2"} },
    .{ .input = "https://user:pa]pw_test_456_P3?x=1", .hidden = &.{"pw_test_456_P3"} },
    .{ .input = "https://user:pa:pw_test_456_P4/x", .hidden = &.{"pw_test_456_P4"} },
    .{ .input = "https://[::1]:pw_test_456_P5/x", .hidden = &.{"pw_test_456_P5"} },
    .{ .input = "https://user:pw_test_456_P6@host/?email=a@b.com", .hidden = &.{"pw_test_456_P6"} },
    .{ .input = "https://user:pässpw_test_456_E1?token=x@host/", .hidden = &.{"pässpw_test_456_E1"} },
    .{ .input = "https://user:" ++ text_utils.repeat("X", 2048) ++ "pw_test_456_E2?token=x@host/", .hidden = &.{"pw_test_456_E2"} },
    .{ .input = "https://user:pw\x1b[31mpw_test_456_E3?x=1", .hidden = &.{"pw_test_456_E3"} },
    .{ .input = "https://user:pw_test_456_T2?token=x@host/", .hidden = &.{"pw_test_456_T2"} },
    .{ .input = "https://user:pw_test_456_W1?token=x@host/", .hidden = &.{"pw_test_456_W1"} },
    .{ .input = "https://alice@corp.invalid:pw_test_456_W2?token=x@host/", .hidden = &.{"pw_test_456_W2"} },
    .{ .input = "user:pw_test_456_W3?x=@host", .hidden = &.{"pw_test_456_W3"} },
    .{ .input = "https://user:" ++ text_utils.repeat("Z", 65536) ++ "HOSTILE_BIG?token=x@host/", .hidden = &.{"HOSTILE_BIG"} },
    .{ .input = "https://user:pw\x00\x07\x1b]8;;https://evil.test\x07HOSTILE_CTRL?x=1", .hidden = &.{"HOSTILE_CTRL"} },
    .{ .input = "https://[[[[::::]]]]HOSTILE_BR?x=1" },
    .{ .input = "https://[user:HOSTILE_OPEN?x=1", .hidden = &.{"HOSTILE_OPEN"} },
    .{ .input = "https://üser:🔒HOSTILE_U8?token=s@host/", .hidden = &.{"HOSTILE_U8"} },
    .{ .input = ":" },
    .{ .input = ":HOSTILE_EMPTYU?x=1", .hidden = &.{"HOSTILE_EMPTYU"} },
    .{ .input = "https://" },
    .{ .input = "https://u" ++ text_utils.repeat(":", 501) ++ "HOSTILE_COL/x", .hidden = &.{"HOSTILE_COL"} },
    .{ .input = "https://user:pw_test_456_CANCEL?token=x@host/", .hidden = &.{"pw_test_456_CANCEL"} },
    .{ .input = "https://user:pw_test_456_KILL?token=x@host/", .hidden = &.{"pw_test_456_KILL"} },
    .{ .input = "https://example.com/p?flag&token=TOPpw_test_4561", .hidden = &.{"TOPpw_test_4561"} },
    .{ .input = "https://example.com/p?a=1#x&y" },
    .{ .input = "https://example.com/p?sig=TOPpw_test_4562#frag&x=1", .hidden = &.{"TOPpw_test_4562"} },
    .{ .input = "https://example.com/p?flag&sig=TOPpw_test_4563", .hidden = &.{"TOPpw_test_4563"} },
    .{ .input = "https://example.com/p?a&b&c" },
    .{ .input = "https://example.com/p?&flag&%74oken=TOPpw_test_4564&tail=#f&g=2", .hidden = &.{"TOPpw_test_4564"} },
    .{ .input = "https://example.com/p?a&#x&y" },
    .{ .input = "https://example.com/p?#x&y=1" },
    .{ .input = "https://example.com/p?a&b=1&sig=CANCELpw_test_456#x&y", .hidden = &.{"CANCELpw_test_456"} },
    .{ .input = "https://example.com/p?" ++ numberedFlags(2000) ++ "sig=HOSTILEpw_test_4561#frag&x=1", .hidden = &.{"HOSTILEpw_test_4561"} },
    .{ .input = "https://example.com/p?&&&&&====&#&&&&====" },
    .{ .input = "https://example.com/p?" },
    .{ .input = "https://example.com/p?#&=" },
    .{ .input = "https://example.com/p?a&b=1=2=3&sig=x=HOSTILEpw_test_4562#d=5&e=6#f&g", .hidden = &.{"HOSTILEpw_test_4562"} },
    .{ .input = "https://example.com/p?日本語&clé=val&%73ig=HOSTILEpw_test_4563#é&z=1", .hidden = &.{"HOSTILEpw_test_4563"} },
    .{ .input = "https://example.com/p?flag\x1b[31m&a\x07&sig=HOSTILEpw_test_4564#\x1b[2J&y=1", .hidden = &.{"HOSTILEpw_test_4564"} },
    .{ .input = "https://example.com/p?flag&sig=KILLpw_test_456#x&y", .hidden = &.{"KILLpw_test_456"} },
    .{ .input = "https:/example.com/p?a&b=1#x&y" },
    .{ .input = "https://user:pa:ss/p?flag&sig=S1#x&y", .hidden = &.{ "pa:ss", "S1" } },
    .{ .input = "https://example.com/p#frag?a&b=1#tail&z=2" },
    .{ .input = "not-a-url?a&b=1&sig=S2#x&y", .hidden = &.{"S2"} },
    .{ .input = "a@b@c://d@e?token=pw_test_456#frag", .hidden = &.{"pw_test_456"} },
    .{ .input = "https://example.com/docs?page=2" },
    .{ .input = "https://user:pw@example.com/x", .hidden = &.{"user:pw"} },
    .{ .input = "HTTPS://Example.com/" },
    .{ .input = "https://[:pass]:x", .hidden = &.{"x"} },
    .{ .input = "https://[::1:pass", .hidden = &.{"pass"} },
    .{ .input = "https://user:pw@host/\x0d\x0a?x=1", .hidden = &.{"user:pw"} },
    .{ .input = "?a#b&token=pw_test_456" },
    .{ .input = "?a=1#x&y=2" },
    .{ .input = "?flag&token=S", .hidden = &.{"token=S"} },
    .{ .input = "?flag&api_key=S", .hidden = &.{"api_key=S"} },
    .{ .input = "?a&b&password=S", .hidden = &.{"password=S"} },
    .{ .input = "?&token=S#x", .hidden = &.{"token=S"} },
    .{ .input = "?a#x&token=S", .hidden = &.{"token=S"} },
    .{ .input = "?=" },
    .{ .input = "?=x" },
    .{ .input = "?a=1#token=pw_test_456", .hidden = &.{"pw_test_456"} },
    .{ .input = "https://example.com/p?a&token=pw_test_456&b=1#x&y", .hidden = &.{"pw_test_456"} },
    .{ .input = "http://127.0.0.1:<port>/p?a&token=tok_test_123&b=1#x&y", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://user:tok_test_123@127.0.0.1:<port>/p", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com:8443/p?email=a@b.example" },
    .{ .input = "https://example.com/docs/page" },
    .{ .input = "https://example.com/p#access_token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/tok_test_123/x", .known_limit = true },
    .{ .input = "https://example.com/p?a=tok_test_123&b=1", .known_limit = true },
    .{ .input = "https://user:pass?x@host/", .hidden = &.{"pass"} },
    .{ .input = "https://user:pa/ss@127.0.0.1/x", .hidden = &.{ "pa/ss", "ss@" } },
    .{ .input = "https://user:pa#ss@host/", .hidden = &.{"pa#ss"} },
    .{ .input = "https://user:p@ss@127.0.0.1/x?token=abc", .hidden = &.{ "p@ss", "abc" } },
    .{ .input = "https://user:pw_test_456@/docs", .hidden = &.{"user:pw_test_456"} },
    .{ .input = "user:pw_test_456@agentclientprotocol.com/docs", .hidden = &.{"user:pw_test_456"} },
    .{ .input = "user:tok_test_123?x=@host", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p?flag&token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p?token=tok_test_123#frag&x=1", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p?&b=1" },
    .{ .input = "https://host/p?a&&b=1" },
    .{ .input = "https://host/p?a&" },
    .{ .input = "https://host/p?&" },
    .{ .input = "https://host/p?a&#x&y" },
    .{ .input = "https://host/p?#x&y" },
    .{ .input = "https://host/p?" },
    .{ .input = "https://host/p?a=1=2&b==3" },
    .{ .input = "https://host/p?token=tok_test_123=x&next=a=b", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p?a=1#token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p#access_token=tok_test_123&state=x", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p#state=x&sig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p#%74oken=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p?a=1#/callback?access_token=tok_test_123&state=x", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p#id_token=tok_test_123?x=1", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://user:pw@host/p#token=tok_test_123", .hidden = &.{ "tok_test_123", "user:pw" } },
    .{ .input = "https:/host/p#token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "host/p#token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p#/callback?sig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://host/p#/tokens?page=2" },
    .{ .input = "https://host/p#section" },
    .{ .input = "https://host/p#/route" },
    .{ .input = "https://host/p#" },
    .{ .input = "https://host/p?a=1#" },
    .{ .input = "https://host/p#x&y" },
    .{ .input = "https://host/p#a=1&b&" },
    .{ .input = "https://user:pw@host/p?a&&token=tok_test_123&b=1=2#x&y", .hidden = &.{ "user:pw", "tok_test_123" } },
    .{ .input = "https://host/p?a=1#/callback?sig=tok_test_123&state=x", .hidden = &.{"tok_test_123"} },
    .{ .input = "user:pa:ss@[::1]:x/p?#token=tok_test_123?", .hidden = &.{ "pa:ss", "tok_test_123" } },
    .{ .input = "https://example.com/p?flag&token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?sig=tok_test_123#frag&x=1", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?a=1#sig=tok_test_123&state=x", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p#a b" },
    .{ .input = "https://example.com/p?a?sig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p#/cb?sig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?q=sk-tok_test_ABCDEFGH", .hidden = &.{"tok_test_"} },
    .{ .input = "https://user:tok_test_P]@a-b.example:443/?v=sk-tok_test_ABCDEFGH##key=tok_test_V&", .hidden = &.{"tok_test_"} },
    .{ .input = "https://example.com/p#/key=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?;sig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?a%3Fsig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?api-key=tok_test_123&x_key=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?my-sig=tok_test_123&X-Goog-Sig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?next=https://other.example/cb?token=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://example.com/p?ghp_" ++ fake_github_token_body, .hidden = &.{fake_github_token_body} },
    .{ .input = "https://example.com/p?ghp_" ++ fake_github_token_body ++ "=1", .hidden = &.{fake_github_token_body} },
    .{ .input = "https://example.com/p#sk-" ++ fake_api_key_body, .hidden = &.{fake_api_key_body} },
    .{ .input = "https://api.example.com/v1/ghp_" ++ fake_github_token_body ++ "/x", .hidden = &.{fake_github_token_body} },
    .{ .input = "https://hooks.example.com/services/sk-" ++ fake_api_key_body, .hidden = &.{fake_api_key_body} },
    .{ .input = "https://example.com/p?next=https://other.example/cb?sig=tok_test_123", .hidden = &.{"tok_test_123"} },
    .{ .input = "https://8.8.8.8:/a b?v=1#&=#/cb?X-Amz-Signature=tok_test_V%40&flag", .hidden = &.{"tok_test_"} },
    // The #4487 review's nested URLs (FXC-3349).
    .{ .input = "https://example.com/p?next=https://user:tok_test_N1@other.com/x", .hidden = &.{"tok_test_N1"} },
    .{ .input = "https://example.com/p#https://user:tok_test_N2@other.com/x", .hidden = &.{"tok_test_N2"} },
    .{ .input = "https://example.com/p?cb=http://user:tok_test_N3@other.com/x", .hidden = &.{"tok_test_N3"} },
    .{ .input = "https://example.com/p?next=HTTPS://user:tok_test_N4@other.com/x&q=zig", .hidden = &.{"tok_test_N4"} },
    .{ .input = "https://example.com/p?next=https://other.com/cb?token=tok_test_N5", .hidden = &.{"tok_test_N5"} },
    .{ .input = "https://example.com/p?a=1;DATABASE_URL=postgres://user:tok_test_N6@db/prod", .hidden = &.{"tok_test_N6"} },
    .{ .input = "https://example.com/v1?next=https://user:tok_test_WN1@other.com/x", .hidden = &.{"tok_test_WN1"} },
    .{ .input = "https://example.com/r/https://user:tok_test_P1@other.com/x", .hidden = &.{"tok_test_P1"} },
    .{ .input = "https://example.com/r/https://user:pw@host:tok_test_P5/x?q=zig", .hidden = &.{ "user:pw", "tok_test_P5" } },
    // The #4654 review's nested URLs (FXC-3429).
    .{ .input = "https://example.com/p?a=https://a.com;token=tok_test_REG1", .hidden = &.{"tok_test_REG1"} },
    .{ .input = "https://example.com/p?a=https://a.com/x;token=tok_test_REG2", .hidden = &.{"tok_test_REG2"} },
    .{ .input = "https://example.com/p?a=https://a.com;b=https://user:tok_test_ADV1@b.com/y", .hidden = &.{"tok_test_ADV1"} },
    .{ .input = "https://example.com/p?list=https://a.com,https://user:tok_test_ADV2@b.com/y", .hidden = &.{"tok_test_ADV2"} },
    .{ .input = "https://example.com/p?a=https://a.com;DATABASE_URL=postgres://user:tok_test_ADV3@db/prod", .hidden = &.{"tok_test_ADV3"} },
    .{ .input = "https://example.com/p?next=https://user:1234&tok_test_ADV4@other.com/x", .hidden = &.{"tok_test_ADV4"} },
    .{ .input = "https://example.com/p#https://user:pw&tok_test_ADV5@other.com/x", .hidden = &.{"tok_test_ADV5"} },
    .{ .input = "https://example.com/r/https://a.com,https://user:tok_test_ADV6@b.com/x", .hidden = &.{"tok_test_ADV6"} },
    .{ .input = "https://a.com;b=https://user:tok_test_ADV7@b.com/y", .hidden = &.{"tok_test_ADV7"} },
    .{ .input = "https://example.com/p#https://user:pw&tok_test_A3?@other.com/x", .hidden = &.{"tok_test_A3"} },
    .{ .input = "https://example.com/p#https://o.com;token=tok_test_A6 &k=v@&xhttps://user:pw&tok_test_A7?@other.com/x", .hidden = &.{"tok_test_A"} },
    .{ .input = "https://example.com/x;token=tok_test_TOP1", .known_limit = true },
    // The #4756 review's joined URLs (FXC-3553).
    .{ .input = "https://a.com}https://user:tok_test_BYP1@b.com/y", .hidden = &.{"tok_test_BYP1"} },
    .{ .input = "https://example.com/p?a=https://a.com}https://user:tok_test_BYP2@b.com/y", .hidden = &.{"tok_test_BYP2"} },
    .{ .input = "https://example.com/p?a=https://a.com\"https://user:tok_test_BYP3@b.com/y", .hidden = &.{"tok_test_BYP3"} },
    .{ .input = "https://example.com/p?a=https://a.com_https://user:tok_test_BYP4@b.com/y", .hidden = &.{"tok_test_BYP4"} },
    .{ .input = "https://example.com/p?a=https://a.com~https://user:tok_test_BYP5@b.com/y", .hidden = &.{"tok_test_BYP5"} },
    .{ .input = "https://example.com/p?a=https://a.com`https://user:tok_test_BYP6@b.com/y", .hidden = &.{"tok_test_BYP6"} },
    .{ .input = "http://https://user:tok_test_BYP7@b.com/y", .hidden = &.{"tok_test_BYP7"} },
    .{ .input = "https://a.com-https://user:tok_test_BYP8@b.com/y", .hidden = &.{"tok_test_BYP8"} },
    .{ .input = "https://[::1]://user:tok_test_BYP9@b.com/y", .hidden = &.{"tok_test_BYP9"} },
    .{ .input = "https://example.com/p?a=http://https://user:tok_test_BYP10@b.com/y", .hidden = &.{"tok_test_BYP10"} },
    .{ .input = "https://example.com/p?a=https://a.com-https://user:tok_test_BYP11@b.com/y", .hidden = &.{"tok_test_BYP11"} },
    .{ .input = "https://example.com/r/https://a.com-https://user:tok_test_BYP12@b.com/y", .hidden = &.{"tok_test_BYP12"} },
    .{ .input = "https://example.com/p?a=https://a.com/x%3Btoken=tok_test_BYP13", .hidden = &.{"tok_test_BYP13"} },
    .{ .input = "https://example.com/p#https://user:1234&tok_test_BYP14?@other.com/x", .hidden = &.{"tok_test_BYP14"} },
    .{ .input = "https://a.com:443//user:tok_test_RP1@b.com/y", .hidden = &.{"tok_test_RP1"} },
    .{ .input = "https://[::1]:443//user:tok_test_RP2@b.com/y", .hidden = &.{"tok_test_RP2"} },
    .{ .input = "https://example.com/p?next=https://user:1234&tok_test_F3B#@other.com/x", .hidden = &.{"tok_test_F3B"} },
    .{ .input = "https://example.com/p?next=http://a.comhttps://other.com%3Btoken=tok_test_RP5/&v=1", .hidden = &.{"tok_test_RP5"} },
    .{ .input = "http://a.com-hTtP://other.com;token=tok_test_RP6", .hidden = &.{"tok_test_RP6"} },
    .{ .input = "http://https://host:tok_test_RP7/x", .hidden = &.{"tok_test_RP7"} },
    .{ .input = "http://https://other.com/x;token=tok_test_RP8", .hidden = &.{"tok_test_RP8"} },
    .{ .input = "https://ttps://https://user:tok_test_RP9", .hidden = &.{"tok_test_RP9"} },
    // The #5114 review's nested user info past a `/`, `?` or `@` (FXC-3596).
    .{ .input = "https://example.com/p?next=https://user:1234&a/b&tok_test_LEAK1#@other.com/x", .hidden = &.{"tok_test_LEAK1"} },
    .{ .input = "https://example.com/p?next=https://user:1234&a?b&tok_test_LEAK2#@other.com/x", .hidden = &.{"tok_test_LEAK2"} },
    .{ .input = "https://example.com/p?next=https://user:pw&a/b&tok_test_LEAK3#@other.com/x", .hidden = &.{"tok_test_LEAK3"} },
    .{ .input = "https://example.com/p?next=https://user:1234&a@/b&tok_test_LEAK5@other.com/x", .hidden = &.{"tok_test_LEAK5"} },
    .{ .input = "https://example.com/p?next=https://user:1234&a@?b&tok_test_LEAK6@other.com/x", .hidden = &.{"tok_test_LEAK6"} },
    .{ .input = "https://example.com/p#https://user:1234&a@/b&tok_test_LEAK7@other.com/x&q=zig", .hidden = &.{"tok_test_LEAK7"} },
    .{ .input = "https://example.com/p?next=https://user:pw&tok_test_R1@other.com/x&token=tok_test_R2&e=me@y.com", .hidden = &.{ "tok_test_R1", "tok_test_R2" } },
    .{ .input = "https://example.com/p?next=https://user:pw&tok_test_R3[@other.com/x&%74oken=tok_test_R4#@other.com/x", .hidden = &.{ "tok_test_R3", "tok_test_R4" } },
};

