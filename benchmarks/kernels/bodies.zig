//! Five bodies that attract each other: floats in structs in an array.

const std = @import("std");
const out = @import("out.zig");

const Body = struct { x: f64, y: f64, z: f64, vx: f64, vy: f64, vz: f64, mass: f64 };

fn advance(b: *[5]Body, dt: f64) void {
    for (0..5) |i| {
        for (i + 1..5) |j| {
            const dx = b[i].x - b[j].x;
            const dy = b[i].y - b[j].y;
            const dz = b[i].z - b[j].z;
            const d = dx * dx + dy * dy + dz * dz;
            const m = dt / (d * @sqrt(d));
            const mi = b[i].mass * m;
            const mj = b[j].mass * m;
            b[i].vx -= dx * mj;
            b[i].vy -= dy * mj;
            b[i].vz -= dz * mj;
            b[j].vx += dx * mi;
            b[j].vy += dy * mi;
            b[j].vz += dz * mi;
        }
    }
    for (b) |*x| {
        x.x += dt * x.vx;
        x.y += dt * x.vy;
        x.z += dt * x.vz;
    }
}

fn energy(b: *const [5]Body) f64 {
    var e: f64 = 0;
    for (0..5) |i| {
        e += 0.5 * b[i].mass * (b[i].vx * b[i].vx + b[i].vy * b[i].vy + b[i].vz * b[i].vz);
        for (i + 1..5) |j| {
            const dx = b[i].x - b[j].x;
            const dy = b[i].y - b[j].y;
            const dz = b[i].z - b[j].z;
            e -= b[i].mass * b[j].mass / @sqrt(dx * dx + dy * dy + dz * dz);
        }
    }
    return e;
}

pub fn main(init: std.process.Init) !void {
    var b = [5]Body{
        .{ .x = 0, .y = 0, .z = 0, .vx = 0, .vy = 0, .vz = 0, .mass = 39.478 },
        .{ .x = 4.841, .y = -1.160, .z = -0.104, .vx = 0.606, .vy = 2.812, .vz = -0.025, .mass = 0.0377 },
        .{ .x = 8.343, .y = 4.125, .z = -0.404, .vx = -1.011, .vy = 1.826, .vz = 0.008, .mass = 0.0113 },
        .{ .x = 12.894, .y = -15.111, .z = -0.223, .vx = 1.083, .vy = 0.869, .vz = -0.011, .mass = 0.0017 },
        .{ .x = 15.380, .y = -25.919, .z = 0.179, .vx = 0.979, .vy = 0.594, .vz = -0.035, .mass = 0.0020 },
    };
    for (0..5000000) |_| advance(&b, 0.01);
    try out.print(init, "{d:.9}\n", .{energy(&b)});
}
