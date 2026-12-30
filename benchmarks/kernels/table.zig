//! A hash table with open addressing: three million keys, looked up and counted.

const std = @import("std");
const out = @import("out.zig");
const gpa = std.heap.c_allocator;

const Entry = struct { key: u64, count: u64 };

const Table = struct {
    entries: []Entry,
    mask: usize,

    fn init(comptime bits: u6) !Table {
        const entries = try gpa.alloc(Entry, 1 << bits);
        @memset(entries, .{ .key = 0, .count = 0 });
        return .{ .entries = entries, .mask = (1 << bits) - 1 };
    }

    fn add(t: *Table, key: u64) void {
        var i = (key *% 0x9e3779b97f4a7c15 >> 40) & t.mask;
        while (true) : (i = (i + 1) & t.mask) {
            const e = &t.entries[i];
            if (e.count == 0 or e.key == key) {
                e.key = key;
                e.count += 1;
                return;
            }
        }
    }
};

pub fn main(init: std.process.Init) !void {
    var t = try Table.init(20);
    defer gpa.free(t.entries);
    var x: u64 = 88172645463325252;
    for (0..20000000) |_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        t.add(x % 500000);
    }
    var used: u64 = 0;
    var most: u64 = 0;
    for (t.entries) |e| {
        if (e.count > 0) {
            used += 1;
            most = @max(most, e.count);
        }
    }
    try out.print(init, "{} {}\n", .{ used, most });
}
