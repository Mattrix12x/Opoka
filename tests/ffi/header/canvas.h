/* Made by `opc header` from canvas.op. What is changed here is lost when it is made again. */
#pragma once

#include <assert.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct StyleName StyleName;
/* C sees only pointers to it. */
typedef struct Canvas Canvas;
typedef struct Shape Shape;
typedef struct Point Point;
typedef struct Flags Flags;
typedef struct Record Record;
typedef struct Wide Wide;

/** How a shape is drawn. */
typedef enum Style {
    /** Only its border. */
    STYLE_LINE = 0,
    STYLE_FILLED = 5,
} Style;

struct StyleName {
    Style style;
    const char *name;
};
static_assert(sizeof(StyleName) == 16, "StyleName has another size for this compiler");

typedef enum ShapeTag {
    SHAPE_EMPTY = 0,
    SHAPE_CIRCLE = 1,
    SHAPE_MANY = 2,
} ShapeTag;

/** A point in the plane. */
struct Point {
    /** To the right. */
    double x;
    double y;
};
static_assert(sizeof(Point) == 16, "Point has another size for this compiler");

struct Shape {
    ShapeTag tag;
    union {
        struct {
            Point center;
            double radius;
        } circle;
        struct {
            const Point *_0;
            size_t _1;
        } many;
    } as;
};
static_assert(sizeof(Shape) == 32, "Shape has another size for this compiler");

struct Flags {
    uint32_t on : 1;
    int32_t level : 7;
    uint32_t : 8;
    uint32_t count : 16;
};
static_assert(sizeof(Flags) == 4, "Flags has another size for this compiler");

/** Is called for each shape. The last argument is what `each_shape` was given. */
typedef int (*Visitor)(const Shape *, void *);

struct __attribute__((packed)) Record {
    uint8_t kind;
    uint32_t length;
    uint16_t default_[2][3];
};
static_assert(sizeof(Record) == 17, "Record has another size for this compiler");

typedef uint8_t Level;
enum {
    LEVEL_LOW = 0,
    LEVEL_HIGH = 200,
};

struct __attribute__((aligned(32))) Wide {
    Level level;
    unsigned __int128 big;
    Shape shape;
};
static_assert(sizeof(Wide) == 64, "Wide has another size for this compiler");

/** The version of this library. */
extern const int canvas_version;

/** How many there are now. */
extern int canvas_count;

extern const StyleName canvas_styles[2];

Canvas *canvas_new(void);

/**
 * Adds a shape.
 *
 * It returns how many there are.
 *
 * Safety: `canvas` comes from `canvas_new` and has not been freed.
 */
long canvas_add(Canvas *canvas, Shape shape, Style style, Flags flags);

/** Safety: `canvas` comes from `canvas_new`, and `visit` can be called with `data`. */
void each_shape(const Canvas *canvas, Visitor visit, Visitor or_else, void *data);

/**
 * The last canvas is gone after this.
 *
 * Safety: `canvas` comes from `canvas_new` and is not used any more.
 */
void canvas_free(Canvas *canvas);

/**
 * Fields that lie close together, a type that is aligned to 32 bytes, and a pointer to an array.
 *
 * Safety: all pointers lead to values that nobody else changes, and `names` to a string of C.
 */
uint64_t record_sum(Record record, const Wide *wide, const uint8_t *const *names, float (*out)[4]);

void fatal(int register_) __attribute__((noreturn));

#ifdef __cplusplus
}
#endif
