#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

int64_t opoka_sum(const int32_t *values, size_t count);
double opoka_mixed(int8_t a, uint16_t b, float c, double d, bool e, uint64_t f, int64_t g, int32_t h, uint8_t i);
int64_t opoka_many(uint64_t a, uint64_t b, uint64_t c, uint64_t d, uint64_t e, uint64_t f, uint64_t g, uint64_t h, int8_t i, uint16_t j, bool k, int32_t l);
int64_t opoka_narrow(int8_t a, uint16_t b, bool c, uint32_t d);
int64_t opoka_uses_c(int32_t *out);

// On ARM, whoever gets a small number looks only at its own bits. On x86-64, compilers rely on 32 of them.
#ifdef __aarch64__
#define REST 0xdeadbeefabcdef00
int64_t c_dirty(uint64_t a) { return REST | (a + 4); }
#else
#define REST 0xdeadbeef00000000
int8_t c_dirty(uint8_t a) { return a + 4; }
#endif

int64_t c_limit = 1000000000000;
uint32_t c_counter = 41;

double c_scale(int32_t value, double factor) { return value * factor; }
int8_t c_small(int8_t a, uint8_t b, int16_t c, bool d) { return a == -3 && b == 200 && c == -300 && d ? -100 : 1; }
int32_t c_apply_twice(int32_t (*f)(int32_t), int32_t value) { return f(f(value)); }

int main(void) {
    int32_t values[] = {1, -2, 2147483647, 4}, out = 0;
    printf("%lld\n", (long long)opoka_sum(values, 4));
    printf("%.3f\n", opoka_mixed(-100, 60000, 0.5f, 0.25, true, 1ull << 40, -5, -6, 250));
    printf("%.3f\n", opoka_mixed(1, 1, 1, 1, false, 1, 1, 1, 1));
    printf("%lld\n", (long long)opoka_many(1, 2, 3, 4, 5, 6, 7, 8, -5, 60000, true, -7));
    // The same calls with something else in the bits that do not count.
    int64_t (*wide)(uint64_t, uint64_t, uint64_t, uint64_t) = (int64_t (*)(uint64_t, uint64_t, uint64_t, uint64_t))opoka_narrow;
#ifdef __aarch64__
    printf("%lld %lld\n", (long long)opoka_narrow(-100, 60000, true, 7), (long long)wide(REST | 0x9c, 0xdeadbeefabcd0000 | 60000, REST | 1, 0xdeadbeef00000007));
#else
    printf("%lld %lld\n", (long long)opoka_narrow(-100, 60000, true, 7), (long long)wide(REST | 0xffffff9c, REST | 60000, REST | 1, REST | 7));
#endif
    long long r = opoka_uses_c(&out);
    printf("%lld %d %u\n", r, out, c_counter);
    return 0;
}
