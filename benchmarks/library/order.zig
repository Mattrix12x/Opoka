//! Sorts a million records by two of their fields, and three million numbers, with the library.

const std = @import("std");
const out = @import("out.zig");
const gpa = std.heap.c_allocator;

const Record = struct {
    id: u32,
    score: u32,
    weight: f64,

    fn before(_: void, a: Record, b: Record) bool {
        return if (a.score != b.score) a.score > b.score else a.id < b.id;
    }
};

pub fn main(init: std.process.Init) !void {
    var x: u32 = 2463534242;
    var records: std.ArrayList(Record) = .empty;
    defer records.deinit(gpa);
    var numbers: std.ArrayList(u64) = .empty;
    defer numbers.deinit(gpa);
    var i: u32 = 0;
    while (i < 3000000) : (i += 1) {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        try numbers.append(gpa, @as(u64, x) * 0x100000001);
        if (i % 3 == 0) try records.append(gpa, .{ .id = i, .score = x % 1000, .weight = @floatFromInt(i) });
    }
    std.mem.sort(Record, records.items, {}, Record.before);
    std.mem.sort(u64, numbers.items, {}, std.sort.asc(u64));
    var sum: u64 = 0;
    for (0..1000) |k| {
        const r = records.items[k * 1000];
        sum = sum *% 31 +% (r.id ^ r.score) +% numbers.items[k * 3000];
    }
    try out.print(init, "{}\n", .{sum});
}
