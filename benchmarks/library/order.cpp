#include <algorithm>
#include <cstdint>
#include <iostream>
#include <vector>

struct Record {
    uint32_t id, score;
    double weight;
};

int main() {
    uint32_t x = 2463534242;
    std::vector<Record> records;
    std::vector<uint64_t> numbers;
    for (uint32_t i = 0; i < 3000000; i++) {
        x ^= x << 13, x ^= x >> 17, x ^= x << 5;
        numbers.push_back(x * 0x100000001u);
        if (i % 3 == 0) records.push_back({i, x % 1000, double(i)});
    }
    std::stable_sort(records.begin(), records.end(), [](const Record &a, const Record &b) { return a.score != b.score ? a.score > b.score : a.id < b.id; });
    std::stable_sort(numbers.begin(), numbers.end());
    uint64_t sum = 0;
    for (size_t i = 0; i < 1000; i++) sum = sum * 31 + (records[i * 1000].id ^ records[i * 1000].score) + numbers[i * 3000];
    std::cout << sum << '\n';
}
