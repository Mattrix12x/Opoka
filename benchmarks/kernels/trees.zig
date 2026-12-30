//! Trees that are built, counted and destroyed: many small allocations.

const std = @import("std");
const out = @import("out.zig");
const gpa = std.heap.c_allocator;

const Tree = struct {
    left: ?*Tree,
    right: ?*Tree,

    fn build(depth: u32) !*Tree {
        const t = try gpa.create(Tree);
        t.* = if (depth == 0) .{ .left = null, .right = null } else .{ .left = try build(depth - 1), .right = try build(depth - 1) };
        return t;
    }

    fn count(t: *const Tree) u32 {
        var n: u32 = 1;
        if (t.left) |b| n += b.count();
        if (t.right) |b| n += b.count();
        return n;
    }

    fn destroy(t: *Tree) void {
        if (t.left) |b| b.destroy();
        if (t.right) |b| b.destroy();
        gpa.destroy(t);
    }
};

pub fn main(init: std.process.Init) !void {
    var sum: u32 = 0;
    for (0..40) |i| {
        const t = try Tree.build(@intCast(12 + i % 6));
        defer t.destroy();
        sum += t.count();
    }
    try out.print(init, "{}\n", .{sum});
}
