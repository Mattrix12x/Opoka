#include <math.h>
#include <stdio.h>

typedef struct { double x, y, z, vx, vy, vz, mass; } Body;

static void advance(Body *b, double dt) {
    for (size_t i = 0; i < 5; i++)
        for (size_t j = i + 1; j < 5; j++) {
            double dx = b[i].x - b[j].x, dy = b[i].y - b[j].y, dz = b[i].z - b[j].z;
            double d = dx * dx + dy * dy + dz * dz, m = dt / (d * sqrt(d));
            double mi = b[i].mass * m, mj = b[j].mass * m;
            b[i].vx -= dx * mj, b[i].vy -= dy * mj, b[i].vz -= dz * mj;
            b[j].vx += dx * mi, b[j].vy += dy * mi, b[j].vz += dz * mi;
        }
    for (size_t i = 0; i < 5; i++) b[i].x += dt * b[i].vx, b[i].y += dt * b[i].vy, b[i].z += dt * b[i].vz;
}

static double energy(const Body *b) {
    double e = 0;
    for (size_t i = 0; i < 5; i++) {
        e += 0.5 * b[i].mass * (b[i].vx * b[i].vx + b[i].vy * b[i].vy + b[i].vz * b[i].vz);
        for (size_t j = i + 1; j < 5; j++) {
            double dx = b[i].x - b[j].x, dy = b[i].y - b[j].y, dz = b[i].z - b[j].z;
            e -= b[i].mass * b[j].mass / sqrt(dx * dx + dy * dy + dz * dz);
        }
    }
    return e;
}

int main(void) {
    Body b[5] = {
        {0, 0, 0, 0, 0, 0, 39.478},
        {4.841, -1.160, -0.104, 0.606, 2.812, -0.025, 0.0377},
        {8.343, 4.125, -0.404, -1.011, 1.826, 0.008, 0.0113},
        {12.894, -15.111, -0.223, 1.083, 0.869, -0.011, 0.0017},
        {15.380, -25.919, 0.179, 0.979, 0.594, -0.035, 0.0020},
    };
    for (int i = 0; i < 5000000; i++) advance(b, 0.01);
    printf("%.9f\n", energy(b));
}
