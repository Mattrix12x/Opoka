#include <algorithm>
#include <cstdint>
#include <iostream>
#include <vector>

struct Entry {
    uint64_t key = 0, count = 0;
};

class Table {
    size_t mask;

public:
    std::vector<Entry> entries;
    explicit Table(int bits) : mask((size_t(1) << bits) - 1), entries(size_t(1) << bits) {}
    void add(uint64_t key) {
        size_t i = size_t(key * 0x9e3779b97f4a7c15u >> 40) & mask;
        for (;; i = (i + 1) & mask) {
            Entry &e = entries[i];
            if (e.count == 0 || e.key == key) {
                e.key = key, e.count++;
                return;
            }
        }
    }
};

int main() {
    Table t(20);
    uint64_t x = 88172645463325252, used = 0, most = 0;
    for (int i = 0; i < 20000000; i++) {
        x ^= x << 13, x ^= x >> 7, x ^= x << 17;
        t.add(x % 500000);
    }
    for (const Entry &e : t.entries)
        if (e.count) used++, most = std::max(most, e.count);
    std::cout << used << ' ' << most << '\n';
}
