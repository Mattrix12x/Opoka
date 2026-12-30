//! CRC-32 of 200 MB with a table: bytes, shifts and an index that is always in range.

const std = @import("std");
const out = @import("out.zig");

const table = blk: {
    @setEvalBranchQuota(10000);
    var t: [256]u32 = undefined;
    for (0..256) |i| {
        var c: u32 = i;
        for (0..8) |_| c = if (c & 1 == 1) c >> 1 ^ 0xedb88320 else c >> 1;
        t[i] = c;
    }
    break :blk t;
};

fn crc(data: []const u8, start: u32) u32 {
    var c = ~start;
    for (data) |b| c = table[(c ^ b) & 255] ^ c >> 8;
    return ~c;
}

pub fn main(init: std.process.Init) !void {
    const gpa = std.heap.c_allocator;
    var data: std.ArrayList(u8) = .empty;
    defer data.deinit(gpa);
    for (0..1000000) |i| try data.append(gpa, @truncate(i * 7 >> 3));
    var c: u32 = 0;
    for (0..200) |_| c = crc(data.items, c);
    try out.print(init, "{}\n", .{c});
}
