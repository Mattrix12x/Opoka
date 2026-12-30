#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct { uint64_t key, count; } Entry;
typedef struct { Entry *entries; size_t mask; } Table;

static void add(Table *t, uint64_t key) {
    size_t i = (size_t)(key * 0x9e3779b97f4a7c15u >> 40) & t->mask;
    for (;; i = (i + 1) & t->mask) {
        Entry *e = &t->entries[i];
        if (e->count == 0 || e->key == key) {
            e->key = key, e->count++;
            return;
        }
    }
}

int main(void) {
    size_t n = (size_t)1 << 20;
    Table t = {calloc(n, sizeof(Entry)), n - 1};
    uint64_t x = 88172645463325252, used = 0, most = 0;
    for (int i = 0; i < 20000000; i++) {
        x ^= x << 13, x ^= x >> 7, x ^= x << 17;
        add(&t, x % 500000);
    }
    for (size_t i = 0; i < n; i++)
        if (t.entries[i].count) {
            used++;
            if (t.entries[i].count > most) most = t.entries[i].count;
        }
    free(t.entries);
    printf("%llu %llu\n", (unsigned long long)used, (unsigned long long)most);
}
