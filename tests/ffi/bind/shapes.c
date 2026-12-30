/* The library that shapes.h describes. */
#include "shapes.h"
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct shape_list {
    size_t count, room;
    shape *all;
};

int shapes_drawn = 3;
const char *const shapes_names[3] = {"point", "circle", "box"};

shape_list *shape_list_new(void) { return calloc(1, sizeof(shape_list)); }

void shape_list_free(shape_list *list, shape_done done, void *data) {
    if (done != SHAPES_KEEP && done != SHAPES_COPY) done(data);
    if (list != SHAPES_ALL) {
        free(list->all);
        free(list);
    }
}

int shape_list_add(shape_list *list, shape value) {
    if (list->count == list->room) {
        list->room = 2 * list->room + 1;
        list->all = realloc(list->all, list->room * sizeof *list->all);
    }
    list->all[list->count] = value;
    return (int)list->count++;
}

int shape_list_each(const shape_list *list, shape_visit visit, void *data) {
    for (size_t i = 0; i < list->count; i++) {
        int stop = visit(&list->all[i], data);
        if (stop) return stop;
    }
    return 0;
}

double shape_area(const shape *shape) {
    switch (shape->type) {
    case SHAPE_CIRCLE: return 3 * shape->radius * shape->radius;
    case SHAPE_BOX: return shape->box.width * shape->box.height;
    default: return 0;
    }
}

struct point ShapeCenter(const shape *shape) {
    struct point p = shape->at;
    if (shape->type == SHAPE_BOX) {
        p.x += (float)(shape->box.width / 2);
        p.y += (float)(shape->box.height / 2);
    }
    return p;
}

int shape_draw_v(const char *format, va_list args) { return vprintf(format, args); }

int shape_format(char *out, size_t size, const char *format, ...) {
    va_list args;
    va_start(args, format);
    int n = vsnprintf(out, size, format, args);
    va_end(args);
    return n;
}

void shape_abort(const char *why) {
    fputs(why, stderr);
    abort();
}

void shape_measure(struct shape_precise *out) { out->exact = 0.5L; }

/* What this machine says about the types. */
size_t shapes_size(int which) {
    switch (which) {
    case 0: return sizeof(shape);
    case 1: return offsetof(shape, box);
    case 2: return offsetof(shape, name);
    case 3: return offsetof(shape, color);
    case 4: return sizeof(struct shape_record);
    case 5: return offsetof(struct shape_record, length);
    case 6: return sizeof(struct shape_line);
    case 7: return _Alignof(struct shape_line);
    case 8: return offsetof(struct shape_line, values);
    case 9: return sizeof(struct shape_precise);
    default: return _Alignof(struct shape_precise);
    }
}

/* Fills what C has laid out, so that Opoka reads it. */
void shapes_fill(shape *shape, struct shape_record *record) {
    memset(shape, 0, sizeof *shape);
    shape->type = SHAPE_CIRCLE;
    shape->visible = 1;
    shape->layer = 33;
    shape->depth = -700;
    shape->radius = 2;
    shape->name = "round";
    shape->at.x = 1.5f;
    shape->at.y = -2.5f;
    shape->self = shape;
    shape->color[1][2] = 0.25f;
    record->kind = 7;
    record->length = 0x01020304;
    record->crc = 0x155;
    record->last = 1;
}
