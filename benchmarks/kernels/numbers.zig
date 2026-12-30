//! Whole numbers: the longest chain of Collatz below two million, and greatest common divisors.

const std = @import("std");
const out = @import("out.zig");

fn chain(n: u64) u32 {
    var x = n;
    var steps: u32 = 1;
    while (x != 1) : (steps += 1) x = if (x % 2 == 0) x / 2 else 3 * x + 1;
    return steps;
}

fn gcd(x: u64, y: u64) u64 {
    var a = x;
    var b = y;
    while (b != 0) {
        const rest = a % b;
        a = b;
        b = rest;
    }
    return a;
}

pub fn main(init: std.process.Init) !void {
    var best: u64 = 0;
    var longest: u32 = 0;
    for (1..2000000) |n| {
        const c = chain(n);
        if (c > longest) {
            best = n;
            longest = c;
        }
    }
    var sum: u64 = 0;
    for (1..3000) |a| {
        for (1..1000) |b| sum += gcd(a, b);
    }
    try out.print(init, "{} {} {}\n", .{ best, longest, sum });
}
