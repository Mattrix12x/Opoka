#include <charconv>
#include <cstdint>
#include <iostream>
#include <string_view>

int main() {
    char s[32];
    uint64_t length = 0, sum = 0;
    for (uint32_t i = 0; i < 6000000; i++) {
        auto end = std::to_chars(s, s + sizeof s, i * 2654435761u).ptr;
        std::string_view text(s, end);
        uint64_t n = 0;
        for (char c : text) n = n * 10 + uint64_t(c - '0');
        length += text.size(), sum += n;
    }
    std::cout << length << ' ' << sum << '\n';
}
