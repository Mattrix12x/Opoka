#include <stdio.h>
#include <stdlib.h>

static double *product(const double *a, const double *b, size_t n) {
    double *c = calloc(n * n, sizeof *c);
    for (size_t i = 0; i < n; i++)
        for (size_t k = 0; k < n; k++) {
            double x = a[i * n + k];
            for (size_t j = 0; j < n; j++) c[i * n + j] += x * b[k * n + j];
        }
    return c;
}

int main(void) {
    size_t n = 500;
    double *a = malloc(n * n * sizeof *a), *b = malloc(n * n * sizeof *b), sum = 0;
    for (size_t i = 0; i < n * n; i++) a[i] = i % 7, b[i] = i % 5;
    for (int r = 0; r < 4; r++) {
        double *c = product(a, b, n);
        for (size_t i = 0; i < n * n; i++) sum += c[i];
        free(c);
    }
    free(a), free(b);
    printf("%.1f\n", sum);
}
