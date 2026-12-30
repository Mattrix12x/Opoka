//! Writes two million lines with two numbers each to the standard output, with a buffer.

const std = @import("std");

pub fn main(init: std.process.Init) !void {
    var buffer: [8192]u8 = undefined;
    var w: std.Io.File.Writer = .initStreaming(.stdout(), init.io, &buffer);
    for (0..2000000) |i| try w.interface.print("{} {}\n", .{ i, i * i });
    try w.interface.flush();
}
