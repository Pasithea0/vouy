const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});

    const lib_mod = b.createModule(.{
        .root_source_file = b.path("src/ffi.zig"),
        .target = target,
        .optimize = optimize,
        .link_libc = true,
        .stack_protector = false,
        .stack_check = false,
    });

    const lib = b.addLibrary(.{
        .name = "glide_native",
        .root_module = lib_mod,
        .linkage = .static,
    });
    if (target.result.os.tag == .windows) {
        lib.root_module.linkSystemLibrary("user32", .{});
        lib.root_module.linkSystemLibrary("gdi32", .{});
        lib.root_module.linkSystemLibrary("shcore", .{});
        lib.root_module.linkSystemLibrary("kernel32", .{});
    }
    b.installArtifact(lib);

    const test_mod = b.createModule(.{
        .root_source_file = b.path("src/ffi.zig"),
        .target = target,
        .optimize = optimize,
        .link_libc = true,
    });
    if (target.result.os.tag == .windows) {
        test_mod.linkSystemLibrary("user32", .{});
        test_mod.linkSystemLibrary("gdi32", .{});
        test_mod.linkSystemLibrary("shcore", .{});
        test_mod.linkSystemLibrary("kernel32", .{});
    }
    const unit_tests = b.addTest(.{
        .root_module = test_mod,
    });
    const run_tests = b.addRunArtifact(unit_tests);
    const test_step = b.step("test", "Run Zig native ABI, pixel, capture, and input tests");
    test_step.dependOn(&run_tests.step);
}
