//! Two threads look for primes below four million, and take the numbers in blocks from a common counter.

const std = @import("std");
const out = @import("out.zig");

fn isPrime(n: u32) bool {
    var d: u32 = 3;
    while (d * d <= n) : (d += 2) {
        if (n % d == 0) return false;
    }
    return (n % 2 == 1 and n > 1) or n == 2;
}

fn work(next: *std.atomic.Value(u32), found: *std.atomic.Value(u32)) void {
    var mine: u32 = 0;
    while (true) {
        const from = next.fetchAdd(1000, .monotonic);
        if (from >= 4000000) break;
        var n = from;
        while (n < from + 1000) : (n += 1) mine += @intFromBool(isPrime(n));
    }
    _ = found.fetchAdd(mine, .monotonic);
}

pub fn main(init: std.process.Init) !void {
    var next: std.atomic.Value(u32) = .init(0);
    var found: std.atomic.Value(u32) = .init(0);
    var threads: [2]std.Thread = undefined;
    for (&threads) |*t| t.* = try std.Thread.spawn(.{}, work, .{ &next, &found });
    for (threads) |t| t.join();
    try out.print(init, "{}\n", .{found.load(.monotonic)});
}
