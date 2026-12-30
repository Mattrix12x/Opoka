#include <cstdint>
#include <iostream>

int main() {
    std::ios::sync_with_stdio(false);
    for (uint64_t i = 0; i < 2000000; i++) std::cout << i << ' ' << i * i << '\n';
}
