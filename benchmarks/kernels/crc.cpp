#include <array>
#include <cstdint>
#include <iostream>
#include <span>
#include <vector>

constexpr std::array<uint32_t, 256> table = [] {
    std::array<uint32_t, 256> t{};
    for (uint32_t i = 0; i < 256; i++) {
        uint32_t c = i;
        for (int k = 0; k < 8; k++) c = c & 1 ? c >> 1 ^ 0xedb88320 : c >> 1;
        t[i] = c;
    }
    return t;
}();

static uint32_t crc(std::span<const uint8_t> data, uint32_t start) {
    uint32_t c = ~start;
    for (uint8_t b : data) c = table[(c ^ b) & 255] ^ c >> 8;
    return ~c;
}

int main() {
    std::vector<uint8_t> data;
    for (uint32_t i = 0; i < 1000000; i++) data.push_back(uint8_t(i * 7 >> 3));
    uint32_t c = 0;
    for (int r = 0; r < 200; r++) c = crc(data, c);
    std::cout << c << '\n';
}
