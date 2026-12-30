#include <cstdio>
#include <vector>

static std::vector<double> product(const std::vector<double> &a, const std::vector<double> &b, size_t n) {
    std::vector<double> c(n * n);
    for (size_t i = 0; i < n; i++)
        for (size_t k = 0; k < n; k++) {
            double x = a[i * n + k];
            for (size_t j = 0; j < n; j++) c[i * n + j] += x * b[k * n + j];
        }
    return c;
}

int main() {
    size_t n = 500;
    std::vector<double> a, b;
    for (size_t i = 0; i < n * n; i++) a.push_back(i % 7), b.push_back(i % 5);
    double sum = 0;
    for (int r = 0; r < 4; r++)
        for (double x : product(a, b, n)) sum += x;
    std::printf("%.1f\n", sum);
}
