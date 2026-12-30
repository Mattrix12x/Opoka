#include <iostream>
#include <vector>

static size_t primes(size_t limit) {
    // Not `vector<bool>`, which keeps eight flags in a byte.
    std::vector<char> composite;
    for (size_t i = 0; i < limit; i++) composite.push_back(false);
    size_t count = 0;
    for (size_t i = 2; i < limit; i++) {
        if (composite[i]) continue;
        count++;
        for (size_t j = i * i; j < limit; j += i) composite[j] = true;
    }
    return count;
}

int main() { std::cout << primes(20000000) << '\n'; }
