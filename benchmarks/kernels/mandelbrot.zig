//! How long points of the plane stay near zero: floats in a loop whose end depends on them.

const std = @import("std");
const out = @import("out.zig");

fn rounds(x: f64, y: f64, most: u32) u32 {
    var a: f64 = 0;
    var b: f64 = 0;
    var i: u32 = 0;
    while (i < most) : (i += 1) {
        const p = a * a;
        const q = b * b;
        if (p + q > 4.0) return i;
        b = 2.0 * a * b + y;
        a = p - q + x;
    }
    return most;
}

pub fn main(init: std.process.Init) !void {
    const n: u32 = 1000;
    var sum: u64 = 0;
    var i: u32 = 0;
    while (i < n) : (i += 1) {
        var j: u32 = 0;
        while (j < n) : (j += 1) {
            const x = @as(f64, @floatFromInt(j)) * 3.0 / @as(f64, @floatFromInt(n)) - 2.0;
            const y = @as(f64, @floatFromInt(i)) * 2.0 / @as(f64, @floatFromInt(n)) - 1.0;
            sum += rounds(x, y, 500);
        }
    }
    try out.print(init, "{}\n", .{sum});
}
