const std = @import("std");

pub const url = "https://vo.uy/feedback";

test "feedback URL stays on the vo.uy domain" {
    try std.testing.expectEqualStrings("https://vo.uy/feedback", url);
}
