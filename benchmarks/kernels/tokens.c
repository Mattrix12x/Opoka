#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct { enum { WORD, NUMBER, SIGN, END } kind; uint64_t value; } Token;
typedef struct { const uint8_t *text; size_t len, at; } Lexer;

static bool is_letter(uint8_t c) { return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_'; }
static bool is_digit(uint8_t c) { return c >= '0' && c <= '9'; }

static Token next(Lexer *l) {
    while (l->at < l->len && l->text[l->at] == ' ') l->at++;
    if (l->at == l->len) return (Token){END, 0};
    uint8_t c = l->text[l->at];
    if (is_letter(c)) {
        size_t start = l->at;
        while (l->at < l->len && (is_letter(l->text[l->at]) || is_digit(l->text[l->at]))) l->at++;
        return (Token){WORD, l->at - start};
    }
    if (is_digit(c)) {
        uint64_t n = 0;
        while (l->at < l->len && is_digit(l->text[l->at])) n = n * 10 + (l->text[l->at++] - '0');
        return (Token){NUMBER, n};
    }
    l->at++;
    return (Token){SIGN, c};
}

int main(void) {
    const char *line = "let total_1 = 42 * (rate + 1024) - offset / 7 ; if x < 99 { y }";
    size_t n = strlen(line), len = 40000 * n;
    uint8_t *text = malloc(len);
    for (size_t i = 0; i < 40000; i++) memcpy(text + i * n, line, n);
    uint64_t sums[3] = {0};
    for (int r = 0; r < 40; r++) {
        Lexer l = {text, len, 0};
        for (Token t = next(&l); t.kind != END; t = next(&l)) sums[t.kind] += t.value;
    }
    free(text);
    printf("%llu %llu %llu\n", (unsigned long long)sums[0], (unsigned long long)sums[1], (unsigned long long)sums[2]);
}
