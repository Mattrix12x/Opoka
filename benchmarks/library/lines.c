#include <stdint.h>
#include <stdio.h>

int main(void) {
    for (uint64_t i = 0; i < 2000000; i++) printf("%llu %llu\n", (unsigned long long)i, (unsigned long long)(i * i));
}
