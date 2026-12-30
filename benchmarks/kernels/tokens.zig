//! Takes a text of 2.4 MB apart into words, numbers and signs, forty times: branches on bytes.

const std = @import("std");
const out = @import("out.zig");

const Token = union(enum) { word: usize, number: u64, sign: u8, end };

fn isLetter(c: u8) bool {
    return (c >= 'a' and c <= 'z') or (c >= 'A' and c <= 'Z') or c == '_';
}

fn isDigit(c: u8) bool {
    return c >= '0' and c <= '9';
}

const Lexer = struct {
    text: []const u8,
    at: usize = 0,

    fn next(l: *Lexer) Token {
        while (l.at < l.text.len and l.text[l.at] == ' ') l.at += 1;
        if (l.at == l.text.len) return .end;
        const c = l.text[l.at];
        if (isLetter(c)) {
            const start = l.at;
            while (l.at < l.text.len and (isLetter(l.text[l.at]) or isDigit(l.text[l.at]))) l.at += 1;
            return .{ .word = l.at - start };
        }
        if (isDigit(c)) {
            var n: u64 = 0;
            while (l.at < l.text.len and isDigit(l.text[l.at])) : (l.at += 1) n = n * 10 + (l.text[l.at] - '0');
            return .{ .number = n };
        }
        l.at += 1;
        return .{ .sign = c };
    }
};

pub fn main(init: std.process.Init) !void {
    const gpa = std.heap.c_allocator;
    var text: std.ArrayList(u8) = .empty;
    defer text.deinit(gpa);
    for (0..40000) |_| try text.appendSlice(gpa, "let total_1 = 42 * (rate + 1024) - offset / 7 ; if x < 99 { y }");
    var words: u64 = 0;
    var numbers: u64 = 0;
    var signs: u64 = 0;
    for (0..40) |_| {
        var l: Lexer = .{ .text = text.items };
        while (true) switch (l.next()) {
            .word => |length| words += length,
            .number => |n| numbers += n,
            .sign => |c| signs += c,
            .end => break,
        };
    }
    try out.print(init, "{} {} {}\n", .{ words, numbers, signs });
}
