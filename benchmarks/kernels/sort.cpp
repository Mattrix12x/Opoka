#include <cassert>
#include <cstdint>
#include <iostream>
#include <span>
#include <utility>
#include <vector>

static void sort(std::span<uint32_t> v) {
    size_t n = v.size();
    if (n < 2) return;
    uint32_t pivot = v[n / 2];
    size_t i = 0, j = n - 1;
    for (;;) {
        while (v[i] < pivot) i++;
        while (v[j] > pivot) j--;
        if (i >= j) break;
        std::swap(v[i], v[j]);
        i++, j--;
    }
    sort(v.first(i));
    sort(v.subspan(i));
}

int main() {
    std::vector<uint32_t> v;
    uint32_t x = 2463534242;
    for (int i = 0; i < 4000000; i++) {
        x ^= x << 13, x ^= x >> 17, x ^= x << 5;
        v.push_back(x);
    }
    sort(v);
    uint64_t sum = 0;
    for (size_t i = 0; i < v.size(); i += 1000) {
        assert(i == 0 || v[i - 1] <= v[i]);
        sum = sum * 31 + v[i];
    }
    std::cout << sum << '\n';
}
