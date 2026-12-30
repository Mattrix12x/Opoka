#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <stdckdint.h>

typedef struct {
    int32_t x;
    int32_t y;
} Point;

typedef enum { SHAPE_CIRCLE, SHAPE_RECT } ShapeKind;

typedef struct {
    ShapeKind kind;
    union {
        struct {
            Point center;
            uint32_t radius;
        } circle;
        struct {
            Point min;
            Point max;
        } rect;
    };
} Shape;

typedef enum { SUM_OK, SUM_OVERFLOW } SumError;

SumError sum(const int64_t *values, size_t len, int64_t *out) {
    int64_t total = 0;
    for (size_t i = 0; i < len; i++) {
        if (ckd_add(&total, total, values[i])) {
            return SUM_OVERFLOW;
        }
    }
    *out = total;
    return SUM_OK;
}

uint64_t area(const Shape *shape) {
    switch (shape->kind) {
    case SHAPE_CIRCLE: {
        uint64_t r = shape->circle.radius;
        return 3 * r * r;
    }
    case SHAPE_RECT: {
        uint64_t w = (uint64_t)llabs((int64_t)shape->rect.max.x - shape->rect.min.x);
        uint64_t h = (uint64_t)llabs((int64_t)shape->rect.max.y - shape->rect.min.y);
        return w * h;
    }
    }
    return 0;
}

#define MAX(a, b) ((a) >= (b) ? (a) : (b))
