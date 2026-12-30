#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    size_t limit = 20000000, count = 0, len = 0, cap = 0;
    bool *composite = NULL;
    for (size_t i = 0; i < limit; i++) {
        if (len == cap) composite = realloc(composite, cap = cap ? 2 * cap : 4);
        composite[len++] = false;
    }
    for (size_t i = 2; i < limit; i++) {
        if (composite[i]) continue;
        count++;
        for (size_t j = i * i; j < limit; j += i) composite[j] = true;
    }
    free(composite);
    printf("%zu\n", count);
}
