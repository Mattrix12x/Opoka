/* Uses two libraries that Opoka has made. */
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

uint64_t first_count(void);
size_t first_describe(const int32_t *numbers, size_t n, uint8_t *buffer, size_t size);
uint64_t second_count(void);

int main(void) {
    int32_t numbers[] = {1, -20, 300};
    uint8_t buffer[64];
    size_t n = first_describe(numbers, 3, buffer, sizeof buffer);
    printf("%.*s\n", (int)n, buffer);
    printf("%zu\n", first_describe(numbers, 3, buffer, 5));
    first_count();
    first_count();
    printf("%lu %lu\n", (unsigned long)first_count(), (unsigned long)second_count());
    return 0;
}
