// Confirms programs/03-zig.zig is a valid Zig program with the reference behaviour.
// Run via ../check-real.sh.
const std = @import("std");
const g = @import("geometry");

test "reference behaviour" {
    const a = [_]i64{ 1, 2, 3 };
    try std.testing.expectEqual(@as(i64, 6), try g.sum(&a));
    const b = [_]i64{ std.math.maxInt(i64), 1 };
    try std.testing.expectError(error.Overflow, g.sum(&b));
    const rect = g.Shape{ .rect = .{ .min = .{ .x = 0, .y = 0 }, .max = .{ .x = 2, .y = 3 } } };
    try std.testing.expectEqual(@as(u64, 6), g.area(&rect));
    const circle = g.Shape{ .circle = .{ .center = .{ .x = 0, .y = 0 }, .radius = 2 } };
    try std.testing.expectEqual(@as(u64, 12), g.area(&circle));
    try std.testing.expectEqual(@as(i32, 5), g.max(i32, 5, 3));
}
