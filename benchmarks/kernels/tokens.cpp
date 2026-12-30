#include <cstdint>
#include <iostream>
#include <string>
#include <string_view>

struct Token {
    enum { WORD, NUMBER, SIGN, END } kind;
    uint64_t value;
};

static bool is_letter(char c) { return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_'; }
static bool is_digit(char c) { return c >= '0' && c <= '9'; }

struct Lexer {
    std::string_view text;
    size_t at = 0;

    Token next() {
        while (at < text.size() && text[at] == ' ') at++;
        if (at == text.size()) return {Token::END, 0};
        char c = text[at];
        if (is_letter(c)) {
            size_t start = at;
            while (at < text.size() && (is_letter(text[at]) || is_digit(text[at]))) at++;
            return {Token::WORD, at - start};
        }
        if (is_digit(c)) {
            uint64_t n = 0;
            while (at < text.size() && is_digit(text[at])) n = n * 10 + uint64_t(text[at++] - '0');
            return {Token::NUMBER, n};
        }
        at++;
        return {Token::SIGN, uint8_t(c)};
    }
};

int main() {
    std::string text;
    for (int i = 0; i < 40000; i++) text += "let total_1 = 42 * (rate + 1024) - offset / 7 ; if x < 99 { y }";
    uint64_t sums[3] = {};
    for (int r = 0; r < 40; r++) {
        Lexer l{text};
        for (Token t = l.next(); t.kind != Token::END; t = l.next()) sums[t.kind] += t.value;
    }
    std::cout << sums[0] << ' ' << sums[1] << ' ' << sums[2] << '\n';
}
