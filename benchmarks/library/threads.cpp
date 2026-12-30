#include <atomic>
#include <cstdint>
#include <iostream>
#include <thread>

static bool is_prime(uint32_t n) {
    for (uint32_t d = 3; d * d <= n; d += 2)
        if (n % d == 0) return false;
    return (n % 2 == 1 && n > 1) || n == 2;
}

int main() {
    std::atomic<uint32_t> next = 0, found = 0;
    auto work = [&] {
        uint32_t mine = 0;
        for (;;) {
            uint32_t from = next.fetch_add(1000, std::memory_order_relaxed);
            if (from >= 4000000) break;
            for (uint32_t n = from; n < from + 1000; n++) mine += is_prime(n);
        }
        found.fetch_add(mine, std::memory_order_relaxed);
    };
    {
        std::jthread a(work), b(work);
    }
    std::cout << found << '\n';
}
