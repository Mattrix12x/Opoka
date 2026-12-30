//! Methods called through tables. Zig has no trait objects, and its library writes them like this.

const std = @import("std");
const out = @import("out.zig");
const gpa = std.heap.c_allocator;

const Shape = struct {
    ptr: *const anyopaque,
    vtable: *const VTable,

    const VTable = struct { area: *const fn (*const anyopaque) f64 };

    fn area(s: Shape) f64 {
        return s.vtable.area(s.ptr);
    }

    fn of(comptime T: type, value: T) !Shape {
        const Table = struct {
            fn call(p: *const anyopaque) f64 {
                const self: *const T = @ptrCast(@alignCast(p));
                return self.area();
            }
            const vtable: VTable = .{ .area = call };
        };
        const p = try gpa.create(T);
        p.* = value;
        return .{ .ptr = p, .vtable = &Table.vtable };
    }
};

const Square = struct {
    side: f64,
    fn area(s: *const Square) f64 {
        return s.side * s.side;
    }
};

const Rectangle = struct {
    width: f64,
    height: f64,
    fn area(s: *const Rectangle) f64 {
        return s.width * s.height;
    }
};

const Triangle = struct {
    base: f64,
    height: f64,
    fn area(s: *const Triangle) f64 {
        return 0.5 * s.base * s.height;
    }
};

pub fn main(init: std.process.Init) !void {
    var all: std.ArrayList(Shape) = .empty;
    defer all.deinit(gpa);
    var x: u32 = 1;
    for (0..1000) |_| {
        x = x *% 1103515245 +% 12345;
        const a: f64 = @floatFromInt(x >> 16 & 15);
        const b: f64 = @floatFromInt(x >> 20 & 15);
        try all.append(gpa, switch (x >> 28 & 3) {
            0 => try Shape.of(Square, .{ .side = a }),
            1 => try Shape.of(Rectangle, .{ .width = a, .height = b }),
            else => try Shape.of(Triangle, .{ .base = a, .height = b }),
        });
    }
    var sum: f64 = 0;
    for (0..200000) |_| {
        for (all.items) |s| sum += s.area();
    }
    try out.print(init, "{d:.1}\n", .{sum});
}
