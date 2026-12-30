const std = @import("std");

pub const Point = struct {
    x: i32,
    y: i32,
};

pub const Shape = union(enum) {
    circle: struct { center: Point, radius: u32 },
    rect: struct { min: Point, max: Point },
};

pub const SumError = error{Overflow};

pub fn sum(values: []const i64) SumError!i64 {
    var total: i64 = 0;
    for (values) |v| {
        total = std.math.add(i64, total, v) catch return error.Overflow;
    }
    return total;
}

pub fn area(shape: *const Shape) u64 {
    switch (shape.*) {
        .circle => |c| {
            const r: u64 = c.radius;
            return 3 * r * r;
        },
        .rect => |rc| {
            const w: u64 = @abs(rc.max.x - rc.min.x);
            const h: u64 = @abs(rc.max.y - rc.min.y);
            return w * h;
        },
    }
}

pub fn max(comptime T: type, a: T, b: T) T {
    return if (a >= b) a else b;
}
