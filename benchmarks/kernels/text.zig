//! Writes six million numbers as text and reads them back.

const std = @import("std");
const out = @import("out.zig");

pub fn main(init: std.process.Init) !void {
    var buffer: [32]u8 = undefined;
    var length: u64 = 0;
    var sum: u64 = 0;
    var i: u32 = 0;
    while (i < 6000000) : (i += 1) {
        const s = try std.fmt.bufPrint(&buffer, "{}", .{i *% 2654435761});
        length += s.len;
        var n: u64 = 0;
        for (s) |c| n = n * 10 + (c - '0');
        sum += n;
    }
    try out.print(init, "{} {}\n", .{ length, sum });
}
