//! Counts the words of a text of 20 MB with the library's hash map, and sorts them by how often they occur.

const std = @import("std");
const out = @import("out.zig");
const gpa = std.heap.c_allocator;

const Count = struct {
    word: []const u8,
    n: u32,

    fn before(_: void, a: Count, b: Count) bool {
        if (a.n != b.n) return a.n > b.n;
        return std.mem.lessThan(u8, a.word, b.word);
    }
};

pub fn main(init: std.process.Init) !void {
    var text: std.ArrayList(u8) = .empty;
    defer text.deinit(gpa);
    var x: u32 = 2463534242;
    for (0..3000000) |_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        try text.print(gpa, "w{} ", .{x % 1000 * (x >> 16) % 100000});
    }
    var counts: std.StringHashMapUnmanaged(u32) = .empty;
    defer counts.deinit(gpa);
    var words = std.mem.splitScalar(u8, text.items, ' ');
    while (words.next()) |word| {
        const e = try counts.getOrPut(gpa, word);
        if (!e.found_existing) e.value_ptr.* = 0;
        e.value_ptr.* += 1;
    }
    var all: std.ArrayList(Count) = .empty;
    defer all.deinit(gpa);
    var each = counts.iterator();
    while (each.next()) |e| try all.append(gpa, .{ .word = e.key_ptr.*, .n = e.value_ptr.* });
    std.mem.sort(Count, all.items, {}, Count.before);
    for (all.items[0..5]) |c| try out.print(init, "{s} {}\n", .{ c.word, c.n });
    try out.print(init, "{}\n", .{all.items.len});
}
