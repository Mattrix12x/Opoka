#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct Tree { struct Tree *left, *right; } Tree;

static Tree *build(uint32_t depth) {
    Tree *t = malloc(sizeof *t);
    if (!t) abort();
    if (depth == 0) t->left = t->right = NULL;
    else t->left = build(depth - 1), t->right = build(depth - 1);
    return t;
}
static uint32_t count(const Tree *t) {
    uint32_t n = 1;
    if (t->left) n += count(t->left);
    if (t->right) n += count(t->right);
    return n;
}
static void destroy(Tree *t) {
    if (!t) return;
    destroy(t->left), destroy(t->right);
    free(t);
}

int main(void) {
    uint32_t sum = 0;
    for (uint32_t i = 0; i < 40; i++) {
        Tree *t = build(12 + i % 6);
        sum += count(t);
        destroy(t);
    }
    printf("%u\n", sum);
}
