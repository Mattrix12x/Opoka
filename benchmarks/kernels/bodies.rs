//! Five bodies that attract each other: floats in structs in an array.

#[derive(Copy, Clone)]
struct Body {
    x: f64,
    y: f64,
    z: f64,
    vx: f64,
    vy: f64,
    vz: f64,
    mass: f64,
}

fn advance(b: &mut [Body; 5], dt: f64) {
    for i in 0..5 {
        for j in i + 1..5 {
            let (dx, dy, dz) = (b[i].x - b[j].x, b[i].y - b[j].y, b[i].z - b[j].z);
            let d = dx * dx + dy * dy + dz * dz;
            let m = dt / (d * d.sqrt());
            let (mi, mj) = (b[i].mass * m, b[j].mass * m);
            b[i].vx -= dx * mj;
            b[i].vy -= dy * mj;
            b[i].vz -= dz * mj;
            b[j].vx += dx * mi;
            b[j].vy += dy * mi;
            b[j].vz += dz * mi;
        }
    }
    for x in b {
        x.x += dt * x.vx;
        x.y += dt * x.vy;
        x.z += dt * x.vz;
    }
}

fn energy(b: &[Body; 5]) -> f64 {
    let mut e = 0.0;
    for i in 0..5 {
        e += 0.5 * b[i].mass * (b[i].vx * b[i].vx + b[i].vy * b[i].vy + b[i].vz * b[i].vz);
        for j in i + 1..5 {
            let (dx, dy, dz) = (b[i].x - b[j].x, b[i].y - b[j].y, b[i].z - b[j].z);
            e -= b[i].mass * b[j].mass / (dx * dx + dy * dy + dz * dz).sqrt();
        }
    }
    e
}

fn main() {
    let body = |x, y, z, vx, vy, vz, mass| Body { x, y, z, vx, vy, vz, mass };
    let mut b = [
        body(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 39.478),
        body(4.841, -1.160, -0.104, 0.606, 2.812, -0.025, 0.0377),
        body(8.343, 4.125, -0.404, -1.011, 1.826, 0.008, 0.0113),
        body(12.894, -15.111, -0.223, 1.083, 0.869, -0.011, 0.0017),
        body(15.380, -25.919, 0.179, 0.979, 0.594, -0.035, 0.0020),
    ];
    for _ in 0..5000000 {
        advance(&mut b, 0.01);
    }
    println!("{:.9}", energy(&b));
}
