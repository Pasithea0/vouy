//! Drop-in HTTP response decompressor supporting `identity`, `gzip`, `deflate`,
//! and `zstd` without pulling in `std.compress.zstd` / `std.sort.block`.

const std = @import("std");
const zstd_decompress = @import("zstd_decompress.zig");

const Reader = std.Io.Reader;

pub const zstd_block_size_max: usize = zstd_decompress.block_size_max;
pub const zstd_default_window_len: usize = zstd_decompress.default_window_len;
pub const zstd_decompress_buffer_bytes: usize = zstd_decompress.recommended_buffer_len;
pub const ZstdError = zstd_decompress.Error;

pub const Decompress = union(enum) {
    none: void,
    flate: std.compress.flate.Decompress,
    zstd: zstd_decompress.Decompress,

    pub fn init(
        self: *Decompress,
        input: *Reader,
        buffer: []u8,
        content_encoding: std.http.ContentEncoding,
    ) *Reader {
        switch (content_encoding) {
            .identity => {
                self.* = .none;
                return input;
            },
            .deflate => {
                self.* = .{ .flate = .init(input, .zlib, buffer) };
                return &self.flate.reader;
            },
            .gzip => {
                self.* = .{ .flate = .init(input, .gzip, buffer) };
                return &self.flate.reader;
            },
            .zstd => {
                self.* = .{ .zstd = .init(input, buffer, .{}) };
                return &self.zstd.reader;
            },
            .compress => unreachable,
        }
    }

    pub fn initFlate(
        self: *Decompress,
        input: *Reader,
        buffer: []u8,
        container: std.compress.flate.Container,
    ) *Reader {
        self.* = .{ .flate = .init(input, container, buffer) };
        return &self.flate.reader;
    }

    pub fn decoderErr(self: *const Decompress) ?anyerror {
        return switch (self.*) {
            .none => null,
            .flate => |*f| f.err,
            .zstd => |*z| z.err,
        };
    }
};

pub fn decodeSlice(
    alloc: std.mem.Allocator,
    content_encoding: std.http.ContentEncoding,
    encoded: []const u8,
    max_bytes: usize,
) ![]u8 {
    if (encoded.len == 0) return alloc.dupe(u8, "");
    if (content_encoding == .identity) {
        if (encoded.len > max_bytes) return error.BodyTooLarge;
        return alloc.dupe(u8, encoded);
    }

    const scratch_len: usize = switch (content_encoding) {
        .gzip, .deflate => std.compress.flate.max_window_len,
        .zstd => zstd_decompress_buffer_bytes,
        .identity, .compress => unreachable,
    };
    const scratch = try alloc.alloc(u8, scratch_len);
    defer alloc.free(scratch);

    if (content_encoding == .deflate) {
        return decodeSliceWithFlateContainer(alloc, encoded, scratch, .zlib, max_bytes) catch |err| switch (err) {
            error.OutOfMemory, error.BodyTooLarge => return err,
            else => return decodeSliceWithFlateContainer(alloc, encoded, scratch, .raw, max_bytes),
        };
    }

    var encoded_reader: Reader = .fixed(encoded);
    var decompressor: Decompress = undefined;
    const decoded_reader = Decompress.init(&decompressor, &encoded_reader, scratch, content_encoding);
    return drainDecoded(alloc, decoded_reader, max_bytes);
}

fn decodeSliceWithFlateContainer(
    alloc: std.mem.Allocator,
    encoded: []const u8,
    scratch: []u8,
    container: std.compress.flate.Container,
    max_bytes: usize,
) ![]u8 {
    var encoded_reader: Reader = .fixed(encoded);
    var decompressor: Decompress = undefined;
    const decoded_reader = decompressor.initFlate(&encoded_reader, scratch, container);
    return drainDecoded(alloc, decoded_reader, max_bytes);
}

fn drainDecoded(alloc: std.mem.Allocator, decoded_reader: *Reader, max_bytes: usize) ![]u8 {
    var decoded: std.ArrayList(u8) = .empty;
    errdefer decoded.deinit(alloc);
    const overflow_limit = std.math.add(usize, max_bytes, 1) catch return error.BodyTooLarge;
    decoded_reader.appendRemaining(alloc, &decoded, .limited(overflow_limit)) catch |err| switch (err) {
        error.StreamTooLong => return error.BodyTooLarge,
        else => return err,
    };
    if (decoded.items.len > max_bytes) return error.BodyTooLarge;
    return decoded.toOwnedSlice(alloc);
}

test "decodeSlice falls back from zlib to raw deflate" {
    const alloc = std.testing.allocator;
    // Raw deflate stream for "hello" (RFC 1951 without 2-byte zlib header / Adler-32 trailer).
    const raw_deflate = "\xcb\x48\xcd\xc9\xc9\x07\x00";
    const decoded = try decodeSlice(alloc, .deflate, raw_deflate, 1024);
    defer alloc.free(decoded);
    try std.testing.expectEqualStrings("hello", decoded);
}
