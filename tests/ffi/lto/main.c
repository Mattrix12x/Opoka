/* Calls a function in Opoka in a loop. When both are optimised together, no call is left. */
#include <stdint.h>
#include <stdio.h>

uint64_t mix(uint64_t x);

int main(void) {
    uint64_t sum = 0;
    for (uint64_t i = 0; i < 1000; i++) sum += mix(i);
    printf("%llx\n", (unsigned long long)sum);
    return 0;
}
