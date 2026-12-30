//! Takes a text of 2.4 MB apart into words, numbers and signs, forty times: branches on bytes.

enum Token {
    Word(usize),
    Number(u64),
    Sign(u8),
    End,
}

struct Lexer<'a> {
    text: &'a [u8],
    at: usize,
}

fn is_letter(c: u8) -> bool {
    c >= b'a' && c <= b'z' || c >= b'A' && c <= b'Z' || c == b'_'
}

fn is_digit(c: u8) -> bool {
    c >= b'0' && c <= b'9'
}

impl Lexer<'_> {
    fn next(&mut self) -> Token {
        while self.at < self.text.len() && self.text[self.at] == b' ' {
            self.at += 1;
        }
        if self.at == self.text.len() {
            return Token::End;
        }
        let c = self.text[self.at];
        if is_letter(c) {
            let start = self.at;
            while self.at < self.text.len() && (is_letter(self.text[self.at]) || is_digit(self.text[self.at])) {
                self.at += 1;
            }
            return Token::Word(self.at - start);
        }
        if is_digit(c) {
            let mut n = 0;
            while self.at < self.text.len() && is_digit(self.text[self.at]) {
                n = n * 10 + (self.text[self.at] - b'0') as u64;
                self.at += 1;
            }
            return Token::Number(n);
        }
        self.at += 1;
        Token::Sign(c)
    }
}

fn main() {
    let text = b"let total_1 = 42 * (rate + 1024) - offset / 7 ; if x < 99 { y }".repeat(40000);
    let (mut words, mut numbers, mut signs) = (0, 0, 0);
    for _ in 0..40 {
        let mut l = Lexer { text: &text, at: 0 };
        loop {
            match l.next() {
                Token::Word(length) => words += length as u64,
                Token::Number(n) => numbers += n,
                Token::Sign(c) => signs += c as u64,
                Token::End => break,
            }
        }
    }
    println!("{words} {numbers} {signs}");
}
