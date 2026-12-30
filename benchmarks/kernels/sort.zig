//! Quicksort of four million numbers, by hand: exchanges, and two indices that meet.

const std = @import("std");
const out = @import("out.zig");

fn sort(v: []u32) void {
    const n = v.len;
    if (n < 2) return;
    const pivot = v[n / 2];
    var i: usize = 0;
    var j = n - 1;
    while (true) {
        while (v[i] < pivot) i += 1;
        while (v[j] > pivot) j -= 1;
        if (i >= j) break;
        std.mem.swap(u32, &v[i], &v[j]);
        i += 1;
        j -= 1;
    }
    sort(v[0..i]);
    sort(v[i..]);
}

pub fn main(init: std.process.Init) !void {
    const gpa = std.heap.c_allocator;
    var v: std.ArrayList(u32) = .empty;
    defer v.deinit(gpa);
    var x: u32 = 2463534242;
    for (0..4000000) |_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        try v.append(gpa, x);
    }
    sort(v.items);
    var sum: u64 = 0;
    var i: usize = 0;
    while (i < v.items.len) : (i += 1000) {
        if (i != 0 and v.items[i - 1] > v.items[i]) @panic("not sorted");
        sum = sum *% 31 +% v.items[i];
    }
    try out.print(init, "{}\n", .{sum});
}
