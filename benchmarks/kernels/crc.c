#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint32_t table[256];

static uint32_t crc(const uint8_t *data, size_t n, uint32_t start) {
    uint32_t c = ~start;
    for (size_t i = 0; i < n; i++) c = table[(c ^ data[i]) & 255] ^ c >> 8;
    return ~c;
}

int main(void) {
    for (uint32_t i = 0; i < 256; i++) {
        uint32_t c = i;
        for (int k = 0; k < 8; k++) c = c & 1 ? c >> 1 ^ 0xedb88320 : c >> 1;
        table[i] = c;
    }
    size_t n = 1000000;
    uint8_t *data = malloc(n);
    for (uint32_t i = 0; i < n; i++) data[i] = (uint8_t)(i * 7 >> 3);
    uint32_t c = 0;
    for (int r = 0; r < 200; r++) c = crc(data, n, c);
    free(data);
    printf("%u\n", c);
}
