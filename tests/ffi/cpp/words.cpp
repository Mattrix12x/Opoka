#include "words.hpp"
#include <sstream>
#include <stdexcept>

namespace words {

static int alive = 0;

Counter::Counter(int least) : least(least) { alive++; }
Counter::~Counter() { alive--; }

void Counter::add(const char *text, unsigned long length) {
    std::istringstream in(std::string(text, length));
    for (std::string word; in >> word;)
        if ((int)word.size() >= least) all[word]++;
}

long Counter::count(const char *word) const {
    auto found = all.find(word);
    return found == all.end() ? 0 : found->second;
}

Range Counter::range() const {
    Range r{0, 0};
    for (auto &x : all) {
        if (r.first == 0 || x.second < r.first) r.first = x.second;
        if (x.second > r.last) r.last = x.second;
    }
    return r;
}

double mean(const Range &r) { return (double)(r.first + r.last) / 2; }
int instances() { return alive; }

} // namespace words

// What C and Opoka can call: objects behind pointers, and no exceptions.
extern "C" {

words::Counter *words_new(int least) {
    try {
        return new words::Counter(least);
    } catch (...) {
        return nullptr;
    }
}

void words_free(words::Counter *c) { delete c; }

// The number in the text, or 0 and the message of the exception.
long words_parse(const char *text, char *why, unsigned long room) {
    try {
        return std::stol(text);
    } catch (const std::exception &e) {
        snprintf(why, room, "%s", e.what());
        return 0;
    }
}

}
