/* A header with what headers have, for the test of `opc bind`. */
#ifndef SHAPES_H
#define SHAPES_H

#include <stddef.h>
#include <stdint.h>
#include "parts.h"

#ifdef __cplusplus
extern "C" {
#endif

#define SHAPES_VERSION "2.1 \"beta\""
#define SHAPES_MAJOR 2
#define SHAPES_MASK 0xFF00u
#define SHAPES_LIMIT (1ULL << 40)
#define SHAPES_SCALE 1.5
#define SHAPES_NEWLINE '\n'
#define SHAPES_ALL ((shape_list *) -1)
#define SHAPES_KEEP ((shape_done) 0)
#define SHAPES_COPY ((shape_done) -1)
#define SHAPES_ALIAS shape_area
#define SHAPES_COUNT shapes_drawn
#define SHAPES_SIZE size_t
#define SHAPES_ANY (~(SHAPES_SIZE)0)
/* Names that are put together, as libraries do it that have several versions of everything. */
#define SHAPES_JOIN(a, b) a##b
#define SHAPES_OF(name) SHAPES_JOIN(shape_, name)
#define shapes_area SHAPES_OF(area)
#define shapes_kind SHAPES_OF(kind)
#define SHAPES_MAX(a, b) ((a) > (b) ? (a) : (b))
#define SHAPES_API

/* A type that only the library knows. */
typedef struct shape_list shape_list;

typedef enum shape_kind {
    SHAPE_POINT,
    SHAPE_CIRCLE = 4,
    SHAPE_BOX,
} shape_kind;

/* Without a name of its own. */
enum { SHAPE_BLACK = 0x000000, SHAPE_WHITE = 0xFFFFFF, SHAPE_NONE = -1 };

struct shape;
typedef void (*shape_done)(void *data);
typedef int (*shape_visit)(const struct shape *shape, void *data);

/* A struct with parts that have no name, bit-fields and names that are words of Opoka. */
typedef struct shape {
    shape_kind type;
    unsigned visible : 1, filled : 1;
    unsigned layer : 6;
    int depth : 12;
    union {
        struct { double radius; };
        struct { double width, height; } box;
        unsigned char bytes[16];
    };
    const char *name;
    struct point at;
    struct shape *next, *self;
    void *match;
    float color[2][4];
} shape;

/* As a file or a network has it. */
#pragma pack(push, 1)
struct shape_record {
    uint8_t kind;
    uint32_t length;
    uint16_t crc : 9, last : 1, : 6;
};
#pragma pack(pop)

struct shape_line {
    _Alignas(16) char used;
    size_t count;
    int16_t values[];
};

/* Opoka has no type for this, so only its size is known. */
struct shape_precise {
    long double exact;
};

extern int shapes_drawn;
extern const char *const shapes_names[3];

SHAPES_API shape_list *shape_list_new(void);
void shape_list_free(shape_list *list, shape_done done, void *data);
int shape_list_add(shape_list *list, shape value);
int shape_list_each(const shape_list *list, shape_visit visit, void *data);
double shape_area(const shape *shape) __attribute__((pure));
struct point ShapeCenter(const shape *shape);
int shape_format(char *out, size_t size, const char *format, ...);
int shape_draw_v(const char *format, __builtin_va_list args);
void shape_abort(const char *why) __attribute__((noreturn));
void shape_measure(struct shape_precise *out);
static inline int shape_double(int x) { return 2 * x; }

#ifdef __cplusplus
}
#endif

#endif
