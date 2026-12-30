#include <stdint.h>
#include <stdio.h>

int main(void) {
    char s[32];
    uint64_t length = 0, sum = 0;
    for (uint32_t i = 0; i < 6000000; i++) {
        int k = snprintf(s, sizeof s, "%u", i * 2654435761u);
        uint64_t n = 0;
        for (int j = 0; j < k; j++) n = n * 10 + (uint64_t)(s[j] - '0');
        length += (uint64_t)k, sum += n;
    }
    printf("%llu %llu\n", (unsigned long long)length, (unsigned long long)sum);
}
