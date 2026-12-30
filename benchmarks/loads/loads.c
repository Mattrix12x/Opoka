#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <stdbool.h>
static size_t primes(size_t limit) {
    bool *c = calloc(limit, 1); size_t count = 0;
    for (size_t i = 2; i < limit; i++) { if (c[i]) continue; count++; for (size_t j = i * i; j < limit; j += i) c[j] = true; }
    free(c); return count;
}
static double product(size_t n) {
    double *a = malloc(n*n*8), *b = malloc(n*n*8), *c = calloc(n*n, 8);
    for (size_t i = 0; i < n*n; i++) { a[i] = i % 7; b[i] = i % 5; }
    for (size_t i = 0; i < n; i++) for (size_t k = 0; k < n; k++) { double x = a[i*n+k]; for (size_t j = 0; j < n; j++) c[i*n+j] += x * b[k*n+j]; }
    double s = 0; for (size_t i = 0; i < n*n; i++) s += c[i];
    free(a); free(b); free(c); return s;
}
static uint64_t hash(uint32_t rounds) { uint64_t h = 14695981039346656037u; for (uint32_t i = 0; i < rounds; i++) h = (h ^ (i & 255)) * 1099511628211u; return h; }
int main(void) { printf("%zu ", primes(20000000)); printf("%.0f ", product(400)); printf("%llu\n", (unsigned long long)hash(200000000)); }
