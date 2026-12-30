//! Primes below twenty million: a large array of flags with a step that grows.

const std = @import("std");
const out = @import("out.zig");

fn primes(limit: usize) !usize {
    const gpa = std.heap.c_allocator;
    var composite: std.ArrayList(bool) = .empty;
    defer composite.deinit(gpa);
    for (0..limit) |_| try composite.append(gpa, false);
    var count: usize = 0;
    for (2..limit) |i| {
        if (composite.items[i]) continue;
        count += 1;
        var j = i * i;
        while (j < limit) : (j += i) composite.items[j] = true;
    }
    return count;
}

pub fn main(init: std.process.Init) !void {
    try out.print(init, "{}\n", .{try primes(20000000)});
}
