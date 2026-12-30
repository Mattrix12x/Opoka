// Confirms programs/02-c.c is a valid C23 program with the reference behaviour.
// Run via ../check-real.sh.
#include "../programs/02-c.c"
#include <assert.h>
#include <stdio.h>

int main(void) {
    int64_t out = 0;
    const int64_t a[] = {1, 2, 3};
    assert(sum(a, 3, &out) == SUM_OK && out == 6);
    const int64_t b[] = {INT64_MAX, 1};
    assert(sum(b, 2, &out) == SUM_OVERFLOW);
    Shape rect = {.kind = SHAPE_RECT, .rect = {.min = {0, 0}, .max = {2, 3}}};
    assert(area(&rect) == 6);
    Shape circle = {.kind = SHAPE_CIRCLE, .circle = {.center = {0, 0}, .radius = 2}};
    assert(area(&circle) == 12);
    assert(MAX(5, 3) == 5);
    puts("c: reference behaviour ok");
    return 0;
}
