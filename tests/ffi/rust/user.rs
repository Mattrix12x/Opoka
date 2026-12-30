//! A program in Rust that uses the library in Opoka of `tests/ffi/header`. An enum with payloads and `#[repr(C)]` is
//! laid out as one with `@layout(c)`, so both sides can match on it.

use std::ffi::{c_int, c_long, c_void};

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
enum Shape {
    Empty,
    Circle { center: Point, radius: f64 },
    Many(*const Point, usize),
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
enum Style {
    Line,
    Filled = 5,
}

#[repr(C)]
struct Canvas {
    _private: [u8; 0],
}

type Visitor = extern "C" fn(*const Shape, *mut c_void) -> c_int;

unsafe extern "C" {
    fn canvas_new() -> *mut Canvas;
    fn canvas_add(canvas: *mut Canvas, shape: Shape, style: Style, flags: u32) -> c_long;
    fn each_shape(canvas: *const Canvas, visit: Visitor, or_else: Option<Visitor>, data: *mut c_void);
    fn canvas_free(canvas: *mut Canvas);
}

extern "C" fn area(shape: *const Shape, data: *mut c_void) -> c_int {
    let sum = unsafe { &mut *(data as *mut f64) };
    match unsafe { *shape } {
        Shape::Empty => *sum += 1.0,
        Shape::Circle { center, radius } => *sum += center.x * radius,
        Shape::Many(points, count) => *sum += unsafe { std::slice::from_raw_parts(points, count) }.iter().map(|p| p.y).sum::<f64>(),
    }
    0
}

fn main() {
    let points = [Point { x: 1.0, y: 2.0 }, Point { x: 3.0, y: 4.0 }];
    let mut sum = 0.0f64;
    unsafe {
        let canvas = canvas_new();
        canvas_add(canvas, Shape::Circle { center: Point { x: 2.0, y: 0.0 }, radius: 10.0 }, Style::Filled, 1);
        canvas_add(canvas, Shape::Many(points.as_ptr(), points.len()), Style::Line, 0);
        let count = canvas_add(canvas, Shape::Empty, Style::Line, 0);
        each_shape(canvas, area, None, &mut sum as *mut f64 as *mut c_void);
        canvas_free(canvas);
        println!("{count} shapes, {sum}");
    }
}
