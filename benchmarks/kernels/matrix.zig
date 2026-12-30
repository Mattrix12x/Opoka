//! The product of two matrices of 500 x 500 numbers.

const std = @import("std");
const out = @import("out.zig");
const gpa = std.heap.c_allocator;

fn product(a: []const f64, b: []const f64, n: usize) ![]f64 {
    const c = try gpa.alloc(f64, n * n);
    @memset(c, 0);
    for (0..n) |i| {
        for (0..n) |k| {
            const x = a[i * n + k];
            for (0..n) |j| c[i * n + j] += x * b[k * n + j];
        }
    }
    return c;
}

pub fn main(init: std.process.Init) !void {
    const n = 500;
    var a: std.ArrayList(f64) = .empty;
    defer a.deinit(gpa);
    var b: std.ArrayList(f64) = .empty;
    defer b.deinit(gpa);
    for (0..n * n) |i| {
        try a.append(gpa, @floatFromInt(i % 7));
        try b.append(gpa, @floatFromInt(i % 5));
    }
    var sum: f64 = 0;
    for (0..4) |_| {
        const c = try product(a.items, b.items, n);
        defer gpa.free(c);
        for (c) |x| sum += x;
    }
    try out.print(init, "{d:.1}\n", .{sum});
}
