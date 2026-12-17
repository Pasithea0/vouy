//! Locale selection and lookup for the CLI and TUI. Strings live in
//! `catalog.zig`; a missing translation reads as English.
//!
//! The locale comes from, in order: `--lang <code>`, `VOUY_LANG`, the
//! profile `settings.json` `language` key, then `LC_ALL`, `LC_MESSAGES`, or
//! `LANG`. vouy resolves it once at startup, before any other thread runs.

const std = @import("std");
const catalog = @import("catalog.zig");

pub const Key = catalog.Key;

pub const Locale = enum(u8) {
    en,
    zh,
    zh_TW,
    ja,
    ko,
    ar,
    he,
    fr,
    es,
    de,
    pt_BR,
    ru,
    it,
    tr,
    hi,
    fa,
    nl,
    pl,
    uk,
    id,
    vi,

    pub const count = @typeInfo(Locale).@"enum".field_names.len;

    /// The BCP 47 tag the desktop app and `--lang` use, such as `zh-TW`.
    pub fn code(self: Locale) []const u8 {
        return switch (self) {
            .zh_TW => "zh-TW",
            .pt_BR => "pt-BR",
            else => @tagName(self),
        };
    }

    pub fn isRtl(self: Locale) bool {
        return self == .ar or self == .he or self == .fa;
    }

    /// The locale a tag or POSIX locale name selects, such as `zh`, `zh-TW`,
    /// `zh_Hant`, `pt_BR.UTF-8`, `in_ID`, or `C`; null for a language vouy has no
    /// catalog for.
    pub fn parse(tag: []const u8) ?Locale {
        var name = std.mem.trim(u8, tag, " \t");
        if (std.mem.findAny(u8, name, ".@")) |end| name = name[0..end];
        if (name.len == 0 or name.len > 32) return null;
        var buf: [32]u8 = undefined;
        const lower = std.ascii.lowerString(&buf, name);
        std.mem.replaceScalar(u8, lower, '_', '-');
        if (std.mem.eql(u8, lower, "c") or std.mem.eql(u8, lower, "posix")) return .en;
        const language = lower[0 .. std.mem.findScalar(u8, lower, '-') orelse lower.len];
        if (std.mem.eql(u8, language, "zh")) {
            const region = lower[language.len..];
            for ([_][]const u8{ "tw", "hk", "mo", "hant" }) |traditional| {
                if (std.mem.find(u8, region, traditional) != null) return .zh_TW;
            }
            return .zh;
        }
        if (std.mem.eql(u8, language, "pt")) return .pt_BR;
        if (std.mem.eql(u8, language, "iw")) return .he;
        if (std.mem.eql(u8, language, "in")) return .id;
        inline for (.{ .en, .ja, .ko, .ar, .he, .fr, .es, .de, .ru, .it, .tr, .hi, .fa, .nl, .pl, .uk, .id, .vi }) |locale| {
            if (std.mem.eql(u8, language, @tagName(locale))) return locale;
        }
        return null;
    }
};

/// Where a locale can come from, highest priority first.
pub const Sources = struct {
    flag: ?[]const u8 = null,
    vouy_lang: ?[]const u8 = null,
    settings: ?[]const u8 = null,
    lc_all: ?[]const u8 = null,
    lc_messages: ?[]const u8 = null,
    lang: ?[]const u8 = null,
};

/// The first source that names a language vouy has a catalog for. The system
/// variables follow POSIX: the first one set decides, and one vouy has no
/// catalog for reads as English.
pub fn resolve(sources: Sources) Locale {
    for ([_]?[]const u8{ sources.flag, sources.vouy_lang, sources.settings }) |maybe| {
        const value = maybe orelse continue;
        if (Locale.parse(value)) |locale| return locale;
    }
    for ([_]?[]const u8{ sources.lc_all, sources.lc_messages, sources.lang }) |maybe| {
        const value = maybe orelse continue;
        if (value.len == 0) continue;
        return Locale.parse(value) orelse .en;
    }
    return .en;
}

/// The top-level `language` value of a settings file's bytes, or null when the
/// file doesn't set one or doesn't parse. Every other key is ignored.
pub fn settingsLanguage(arena: std.mem.Allocator, bytes: []const u8) ?[]const u8 {
    const Settings = struct { language: ?[]const u8 = null };
    const parsed = std.json.parseFromSliceLeaky(Settings, arena, bytes, .{
        .ignore_unknown_fields = true,
        .duplicate_field_behavior = .use_last,
    }) catch return null;
    return parsed.language;
}

var active_locale: Locale = .en;

/// The locale this process shows text in.
pub fn active() Locale {
    return active_locale;
}

/// Sets the locale for the whole process. Call it once at startup, before
/// other threads read it.
pub fn setActive(locale: Locale) void {
    active_locale = locale;
}

/// `key` in `locale`, or in English when `locale` has no translation.
pub fn t(locale: Locale, key: Key) []const u8 {
    const row = catalog.rows[@intFromEnum(key)];
    if (locale == .en) return row.en;
    const translated = row.tr[@intFromEnum(locale) - 1];
    return if (translated.len == 0) row.en else translated;
}

/// `key` in the active locale.
pub fn get(key: Key) []const u8 {
    return t(active_locale, key);
}

const by_english = blk: {
    var pairs: [catalog.rows.len]struct { []const u8, Key } = undefined;
    for (catalog.rows, &pairs) |row, *pair| pair.* = .{ row.en, row.key };
    break :blk std.StaticStringMap(Key).initComptime(pairs);
};

/// The catalog key whose English text is `english`, if any.
pub fn keyFor(english: []const u8) ?Key {
    return by_english.get(english);
}

/// `english` in `locale` when the catalog has it, else `english` as given.
/// Help text that a registry already holds in English goes through here.
pub fn text(locale: Locale, english: []const u8) []const u8 {
    if (locale == .en) return english;
    const key = keyFor(english) orelse return english;
    return t(locale, key);
}

comptime {
    for (catalog.rows, 0..) |row, index| {
        if (@intFromEnum(row.key) != index) @compileError("catalog row out of order: " ++ @tagName(row.key));
    }
    if (catalog.rows.len != @typeInfo(Key).@"enum".field_names.len) @compileError("each catalog key needs exactly one row");
    if (catalog.translated_locales != Locale.count - 1) @compileError("each catalog row needs one slot per non-English locale");
}

test "parse reads tags, POSIX names, and script or region variants" {
    const cases = [_]struct { []const u8, ?Locale }{
        .{ "en", .en },
        .{ "en_US.UTF-8", .en },
        .{ "C", .en },
        .{ "POSIX", .en },
        .{ "zh", .zh },
        .{ "zh_CN.UTF-8", .zh },
        .{ "zh-Hans", .zh },
        .{ "zh-TW", .zh_TW },
        .{ "zh_HK", .zh_TW },
        .{ "zh-Hant-TW", .zh_TW },
        .{ "ja_JP.UTF-8", .ja },
        .{ "ko", .ko },
        .{ "ar_EG", .ar },
        .{ "he", .he },
        .{ "iw_IL", .he },
        .{ "fr_CA", .fr },
        .{ "es-419", .es },
        .{ "de_DE@euro", .de },
        .{ "pt-BR", .pt_BR },
        .{ "pt_PT", .pt_BR },
        .{ "ru", .ru },
        .{ "it", .it },
        .{ "tr_TR", .tr },
        .{ "hi_IN", .hi },
        .{ "fa", .fa },
        .{ "fa-IR", .fa },
        .{ "fa_IR.UTF-8", .fa },
        .{ "nl", .nl },
        .{ "nl_NL", .nl },
        .{ "nl-BE", .nl },
        .{ "pl", .pl },
        .{ "pl_PL.UTF-8", .pl },
        .{ "uk", .uk },
        .{ "uk_UA", .uk },
        .{ "id", .id },
        .{ "id_ID", .id },
        .{ "in", .id },
        .{ "in_ID", .id },
        .{ "vi", .vi },
        .{ "vi_VN", .vi },
        .{ "sv_SE", null },
        .{ "", null },
    };
    for (cases) |case| try std.testing.expectEqual(case[1], Locale.parse(case[0]));
}

test "each locale's code parses back to it" {
    inline for (@typeInfo(Locale).@"enum".field_names) |name| {
        const locale = @field(Locale, name);
        try std.testing.expectEqual(locale, Locale.parse(locale.code()).?);
    }
}

test "resolve prefers the flag, then VOUY_LANG, then settings, then the system" {
    try std.testing.expectEqual(Locale.en, resolve(.{}));
    try std.testing.expectEqual(Locale.ja, resolve(.{ .flag = "ja", .vouy_lang = "ar", .settings = "zh", .lang = "fr_FR.UTF-8" }));
    try std.testing.expectEqual(Locale.ar, resolve(.{ .vouy_lang = "ar", .settings = "zh", .lang = "fr_FR.UTF-8" }));
    try std.testing.expectEqual(Locale.zh, resolve(.{ .settings = "zh", .lang = "fr_FR.UTF-8" }));
    try std.testing.expectEqual(Locale.fr, resolve(.{ .lang = "fr_FR.UTF-8" }));
    try std.testing.expectEqual(Locale.zh, resolve(.{ .flag = "xx", .settings = "zh" }));
}

test "resolve reads the system variables the way POSIX orders them" {
    try std.testing.expectEqual(Locale.en, resolve(.{ .lc_all = "C", .lang = "de_DE.UTF-8" }));
    try std.testing.expectEqual(Locale.ko, resolve(.{ .lc_messages = "ko_KR", .lang = "de_DE" }));
    try std.testing.expectEqual(Locale.de, resolve(.{ .lc_all = "", .lang = "de_DE" }));
    try std.testing.expectEqual(Locale.en, resolve(.{ .lang = "sv_SE.UTF-8" }));
}

test "t falls back to English for a missing translation" {
    for (catalog.rows) |row| {
        try std.testing.expectEqualStrings(row.en, t(.en, row.key));
        inline for (@typeInfo(Locale).@"enum".field_names) |name| {
            const translated = t(@field(Locale, name), row.key);
            try std.testing.expect(translated.len > 0);
            const slot = if (@field(Locale, name) == .en) "" else row.tr[@intFromEnum(@field(Locale, name)) - 1];
            if (slot.len == 0) try std.testing.expectEqualStrings(row.en, translated);
        }
    }
    try std.testing.expectEqualStrings("Usage:", t(.en, .help_usage));
    try std.testing.expectEqualStrings("用法：", t(.zh, .help_usage));
}

test "text translates catalog English and passes anything else through" {
    try std.testing.expectEqualStrings("Show this help", text(.en, "Show this help"));
    try std.testing.expect(!std.mem.eql(u8, "Show this help", text(.fr, "Show this help")));
    try std.testing.expectEqualStrings("not in the catalog", text(.ja, "not in the catalog"));
}

test "settingsLanguage reads only the top-level language key" {
    var arena: std.heap.ArenaAllocator = .init(std.testing.allocator);
    defer arena.deinit();
    const alloc = arena.allocator();
    try std.testing.expectEqualStrings("zh", settingsLanguage(alloc, "{\"provider\":\"grok\",\"models\":{\"a\":\"b\"},\"language\":\"zh\",\"theme\":\"dark\"}").?);
    try std.testing.expectEqual(@as(?[]const u8, null), settingsLanguage(alloc, "{\"provider\":\"grok\"}"));
    try std.testing.expectEqual(@as(?[]const u8, null), settingsLanguage(alloc, "{\"language\":3}"));
    try std.testing.expectEqual(@as(?[]const u8, null), settingsLanguage(alloc, "{not json"));
    try std.testing.expectEqual(@as(?[]const u8, null), settingsLanguage(alloc, "{\"workspaces\":{\"/w\":{\"language\":\"ar\"}}}"));
}

test "Arabic, Hebrew, and Persian read right to left" {
    try std.testing.expect(Locale.ar.isRtl());
    try std.testing.expect(Locale.he.isRtl());
    try std.testing.expect(Locale.fa.isRtl());
    try std.testing.expect(!Locale.vi.isRtl());
    try std.testing.expect(!Locale.zh.isRtl());
}
