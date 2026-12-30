//! What the programs in Zig share: writing the result.

const std = @import("std");

pub fn print(init: std.process.Init, comptime format: []const u8, values: anytype) !void {
    var buffer: [256]u8 = undefined;
    var w: std.Io.File.Writer = .initStreaming(.stdout(), init.io, &buffer);
    try w.interface.print(format, values);
    try w.interface.flush();
}
