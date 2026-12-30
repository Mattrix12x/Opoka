/* Uses a library in Opoka through the header that `opc header` makes. This is C and C++ at once. */
#include "canvas.h"
#include <stdio.h>
#include <string.h>

static int seen(const Shape *shape, void *data) {
    double *sum = (double *)data;
    switch (shape->tag) {
    case SHAPE_CIRCLE: *sum += shape->as.circle.center.x * shape->as.circle.radius; break;
    case SHAPE_MANY: *sum += shape->as.many._0[1].y * (double)shape->as.many._1; break;
    default: *sum += 1;
    }
    return 0;
}

int main(void) {
    Canvas *canvas = canvas_new();
    Shape shape;
    Flags flags;
    Point points[2] = {{1, 2}, {3, 4}};
    double sum = 0;
    memset(&shape, 0, sizeof shape);
    memset(&flags, 0, sizeof flags);
    flags.on = 1;
    flags.level = -5;
    flags.count = 7;
    shape.tag = SHAPE_CIRCLE;
    shape.as.circle.center.x = 2;
    shape.as.circle.radius = 10;
    canvas_add(canvas, shape, STYLE_FILLED, flags);
    shape.tag = SHAPE_MANY;
    shape.as.many._0 = points;
    shape.as.many._1 = 2;
    canvas_add(canvas, shape, STYLE_LINE, flags);
    shape.tag = SHAPE_EMPTY;
    printf("%ld shapes\n", (long)canvas_add(canvas, shape, STYLE_LINE, flags));
    each_shape(canvas, seen, NULL, &sum);
    canvas_count += 10;
    canvas_free(canvas);
    printf("%d %d %s %d\n", canvas_version, canvas_count, canvas_styles[1].name, canvas_styles[1].style == STYLE_FILLED);

    Record record;
    Wide wide;
    memset(&record, 0, sizeof record);
    memset(&wide, 0, sizeof wide);
    record.length = 1000000;
    record.default_[1][2] = 65535;
    wide.level = LEVEL_HIGH;
    wide.big = 5;
    const uint8_t *name = (const uint8_t *)"seven!!";
    float out[4];
    unsigned long long total = record_sum(record, &wide, &name, &out);
    printf("%g %llu %g %g\n", sum, total, (double)out[0], (double)out[3]);
    return 0;
}
