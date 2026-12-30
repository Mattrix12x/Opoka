#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct { uint32_t id, score; double weight; } Record;

static int by_score(const void *x, const void *y) {
    const Record *a = x, *b = y;
    if (a->score != b->score) return a->score > b->score ? -1 : 1;
    return a->id < b->id ? -1 : a->id > b->id;
}
static int by_value(const void *x, const void *y) {
    uint64_t a = *(const uint64_t *)x, b = *(const uint64_t *)y;
    return a < b ? -1 : a > b;
}

int main(void) {
    uint32_t x = 2463534242, n = 3000000;
    Record *records = malloc(n / 3 * sizeof *records);
    uint64_t *numbers = malloc(n * sizeof *numbers);
    for (uint32_t i = 0; i < n; i++) {
        x ^= x << 13, x ^= x >> 17, x ^= x << 5;
        numbers[i] = x * 0x100000001u;
        if (i % 3 == 0) records[i / 3] = (Record){i, x % 1000, i};
    }
    qsort(records, n / 3, sizeof *records, by_score);
    qsort(numbers, n, sizeof *numbers, by_value);
    uint64_t sum = 0;
    for (size_t i = 0; i < 1000; i++) sum = sum * 31 + (records[i * 1000].id ^ records[i * 1000].score) + numbers[i * 3000];
    free(records), free(numbers);
    printf("%llu\n", (unsigned long long)sum);
}
