#include <cstdint>
#include <iostream>
#include <memory>

struct Tree {
    std::unique_ptr<Tree> left, right;
};

static std::unique_ptr<Tree> build(uint32_t depth) {
    auto t = std::make_unique<Tree>();
    if (depth) t->left = build(depth - 1), t->right = build(depth - 1);
    return t;
}
static uint32_t count(const Tree &t) {
    uint32_t n = 1;
    if (t.left) n += count(*t.left);
    if (t.right) n += count(*t.right);
    return n;
}

int main() {
    uint32_t sum = 0;
    for (uint32_t i = 0; i < 40; i++) sum += count(*build(12 + i % 6));
    std::cout << sum << '\n';
}
