const std = @import("std");

pub fn main(init: std.process.Init) !void {
    var buffer: [64]u8 = undefined;
    var w: std.Io.File.Writer = .initStreaming(.stdout(), init.io, &buffer);
    try w.interface.writeAll("Hello\n");
    try w.interface.flush();
}
