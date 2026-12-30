#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct Shape { double (*const *table)(const struct Shape *); } Shape;
typedef struct { Shape shape; double side; } Square;
typedef struct { Shape shape; double width, height; } Rectangle;
typedef struct { Shape shape; double base, height; } Triangle;

static double square(const Shape *s) { const Square *q = (const Square *)s; return q->side * q->side; }
static double rectangle(const Shape *s) { const Rectangle *r = (const Rectangle *)s; return r->width * r->height; }
static double triangle(const Shape *s) { const Triangle *t = (const Triangle *)s; return 0.5 * t->base * t->height; }
static double (*const square_table[])(const Shape *) = {square};
static double (*const rectangle_table[])(const Shape *) = {rectangle};
static double (*const triangle_table[])(const Shape *) = {triangle};

int main(void) {
    Shape *all[1000];
    uint32_t x = 1;
    for (int i = 0; i < 1000; i++) {
        x = x * 1103515245 + 12345;
        double a = x >> 16 & 15, b = x >> 20 & 15;
        switch (x >> 28 & 3) {
        case 0: { Square *s = malloc(sizeof *s); *s = (Square){{square_table}, a}; all[i] = &s->shape; break; }
        case 1: { Rectangle *s = malloc(sizeof *s); *s = (Rectangle){{rectangle_table}, a, b}; all[i] = &s->shape; break; }
        default: { Triangle *s = malloc(sizeof *s); *s = (Triangle){{triangle_table}, a, b}; all[i] = &s->shape; }
        }
    }
    double sum = 0;
    for (int r = 0; r < 200000; r++)
        for (int i = 0; i < 1000; i++) sum += all[i]->table[0](all[i]);
    for (int i = 0; i < 1000; i++) free(all[i]);
    printf("%.1f\n", sum);
}
