#include <stdint.h>
#include <stdio.h>

static uint32_t rounds(double x, double y, uint32_t most) {
    double a = 0, b = 0;
    for (uint32_t i = 0; i < most; i++) {
        double p = a * a, q = b * b;
        if (p + q > 4.0) return i;
        b = 2.0 * a * b + y;
        a = p - q + x;
    }
    return most;
}

int main(void) {
    uint32_t n = 1000;
    uint64_t sum = 0;
    for (uint32_t i = 0; i < n; i++)
        for (uint32_t j = 0; j < n; j++) sum += rounds(j * 3.0 / n - 2.0, i * 2.0 / n - 1.0, 500);
    printf("%llu\n", (unsigned long long)sum);
}
