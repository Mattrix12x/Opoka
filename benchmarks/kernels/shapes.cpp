#include <cstdint>
#include <cstdio>
#include <memory>
#include <vector>

struct Shape {
    virtual ~Shape() = default;
    virtual double area() const = 0;
};
struct Square : Shape {
    double side;
    explicit Square(double a) : side(a) {}
    double area() const override { return side * side; }
};
struct Rectangle : Shape {
    double width, height;
    Rectangle(double a, double b) : width(a), height(b) {}
    double area() const override { return width * height; }
};
struct Triangle : Shape {
    double base, height;
    Triangle(double a, double b) : base(a), height(b) {}
    double area() const override { return 0.5 * base * height; }
};

int main() {
    std::vector<std::unique_ptr<Shape>> all;
    uint32_t x = 1;
    for (int i = 0; i < 1000; i++) {
        x = x * 1103515245 + 12345;
        double a = x >> 16 & 15, b = x >> 20 & 15;
        switch (x >> 28 & 3) {
        case 0: all.push_back(std::make_unique<Square>(a)); break;
        case 1: all.push_back(std::make_unique<Rectangle>(a, b)); break;
        default: all.push_back(std::make_unique<Triangle>(a, b));
        }
    }
    double sum = 0;
    for (int r = 0; r < 200000; r++)
        for (const auto &s : all) sum += s->area();
    std::printf("%.1f\n", sum);
}
