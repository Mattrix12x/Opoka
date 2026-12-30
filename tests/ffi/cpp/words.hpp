// A library in C++, as C++ programs see it.
#pragma once
#include <map>
#include <string>

namespace words {

struct Range {
    long first, last;
};

class Counter {
public:
    explicit Counter(int least);
    ~Counter();
    void add(const char *text, unsigned long length);
    long count(const char *word) const;
    Range range() const;

private:
    std::map<std::string, long> all;
    int least;
};

double mean(const Range &r);
int instances();

} // namespace words
