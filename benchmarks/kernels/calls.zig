//! Functions that call themselves: Fibonacci's numbers, and Ackermann's function.

const std = @import("std");
const out = @import("out.zig");

fn fibonacci(n: u32) u64 {
    return if (n < 2) n else fibonacci(n - 1) + fibonacci(n - 2);
}

fn ackermann(m: u32, n: u32) u32 {
    if (m == 0) return n + 1;
    if (n == 0) return ackermann(m - 1, 1);
    return ackermann(m - 1, ackermann(m, n - 1));
}

pub fn main(init: std.process.Init) !void {
    try out.print(init, "{} {}\n", .{ fibonacci(42), ackermann(3, 10) });
}
