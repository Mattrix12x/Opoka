#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static void sort(uint32_t *v, size_t n) {
    if (n < 2) return;
    uint32_t pivot = v[n / 2];
    size_t i = 0, j = n - 1;
    for (;;) {
        while (v[i] < pivot) i++;
        while (v[j] > pivot) j--;
        if (i >= j) break;
        uint32_t t = v[i];
        v[i] = v[j], v[j] = t;
        i++, j--;
    }
    sort(v, i);
    sort(v + i, n - i);
}

int main(void) {
    size_t n = 4000000;
    uint32_t *v = malloc(n * sizeof *v), x = 2463534242;
    for (size_t i = 0; i < n; i++) {
        x ^= x << 13, x ^= x >> 17, x ^= x << 5;
        v[i] = x;
    }
    sort(v, n);
    uint64_t sum = 0;
    for (size_t i = 0; i < n; i += 1000) {
        assert(i == 0 || v[i - 1] <= v[i]);
        sum = sum * 31 + v[i];
    }
    free(v);
    printf("%llu\n", (unsigned long long)sum);
}
