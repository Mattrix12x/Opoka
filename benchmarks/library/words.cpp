#include <algorithm>
#include <charconv>
#include <cstdint>
#include <iostream>
#include <string>
#include <string_view>
#include <unordered_map>
#include <utility>
#include <vector>

int main() {
    std::string text;
    uint32_t x = 2463534242;
    for (int i = 0; i < 3000000; i++) {
        x ^= x << 13, x ^= x >> 17, x ^= x << 5;
        char s[16];
        text += 'w';
        text.append(s, std::to_chars(s, s + sizeof s, x % 1000 * (x >> 16) % 100000).ptr);
        text += ' ';
    }
    std::unordered_map<std::string_view, uint32_t> counts;
    for (size_t at = 0;;) {
        size_t end = std::min(text.find(' ', at), text.size());
        counts[std::string_view(text).substr(at, end - at)]++;
        if (end == text.size()) break;
        at = end + 1;
    }
    std::vector<std::pair<std::string_view, uint32_t>> all(counts.begin(), counts.end());
    std::stable_sort(all.begin(), all.end(), [](const auto &a, const auto &b) { return a.second != b.second ? a.second > b.second : a.first < b.first; });
    for (int i = 0; i < 5; i++) std::cout << all[i].first << ' ' << all[i].second << '\n';
    std::cout << all.size() << '\n';
}
