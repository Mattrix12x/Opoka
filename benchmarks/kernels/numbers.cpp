#include <cstdint>
#include <iostream>

static uint32_t chain(uint64_t x) {
    uint32_t steps = 1;
    for (; x != 1; steps++) x = x % 2 == 0 ? x / 2 : 3 * x + 1;
    return steps;
}
static uint64_t gcd(uint64_t a, uint64_t b) {
    while (b) { uint64_t r = a % b; a = b, b = r; }
    return a;
}

int main() {
    uint64_t best = 0, sum = 0;
    uint32_t longest = 0;
    for (uint64_t n = 1; n < 2000000; n++) {
        uint32_t c = chain(n);
        if (c > longest) best = n, longest = c;
    }
    for (uint64_t a = 1; a < 3000; a++)
        for (uint64_t b = 1; b < 1000; b++) sum += gcd(a, b);
    std::cout << best << ' ' << longest << ' ' << sum << '\n';
}
