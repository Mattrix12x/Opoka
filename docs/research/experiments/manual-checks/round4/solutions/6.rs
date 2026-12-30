use std::io::Read;

enum Number {
    Value(u64, usize),
    CutOff,
    TooLarge,
}

fn number(d: &[u8], start: usize, end: usize) -> Number {
    let mut n = 0u64;
    for i in 0..10 {
        if start + i >= end {
            return Number::CutOff;
        }
        let b = d[start + i];
        if i == 9 && b > 1 {
            return Number::TooLarge;
        }
        n |= u64::from(b & 127) << (7 * i);
        if b < 128 {
            return Number::Value(n, start + i + 1);
        }
    }
    Number::TooLarge
}

fn records(d: &[u8], start: usize, end: usize) -> Result<Vec<String>, (usize, String)> {
    let mut out = Vec::new();
    let mut sum = 0u32;
    let mut at = start;
    while at < end {
        let here = at;
        let bad = |why: &str| Err((here, why.to_string()));
        let kind = d[at];
        if !(1..=4).contains(&kind) {
            return bad(&format!("unknown kind {kind}"));
        }
        let length = match number(d, at + 1, end) {
            Number::Value(n, next) => {
                at = next;
                n
            }
            Number::CutOff => return bad("cut off"),
            Number::TooLarge => return bad("bad length"),
        };
        if length > (end - at) as u64 {
            return bad("cut off");
        }
        let stop = at + length as usize;
        let content = &d[at..stop];
        match kind {
            1 => match number(d, at, stop) {
                Number::Value(n, next) if next == stop => {
                    let half = (n >> 1) as i64;
                    out.push(if n & 1 == 0 { half } else { -half - 1 }.to_string());
                }
                _ => return bad("bad number"),
            },
            2 => match std::str::from_utf8(content) {
                Ok(t) => out.push(format!("\"{t}\"")),
                Err(_) => return bad("bad text"),
            },
            3 => out.push(format!("[{}]", records(d, at, stop)?.join(", "))),
            _ => {
                if content != sum.to_be_bytes() {
                    return bad("bad sum");
                }
            }
        }
        for b in &d[here..stop] {
            sum = sum.wrapping_mul(31).wrapping_add(u32::from(*b));
        }
        at = stop;
    }
    Ok(out)
}

fn bytes(text: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u8>> = text.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    let digits = digits?;
    if digits.len() % 2 != 0 {
        return None;
    }
    Some(digits.chunks(2).map(|p| p[0] * 16 + p[1]).collect())
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let Some(data) = bytes(&text) else {
        println!("error: not hexadecimal");
        return;
    };
    match records(&data, 0, data.len()) {
        Ok(all) => all.iter().for_each(|l| println!("{l}")),
        Err((at, why)) => println!("error at {at}: {why}"),
    }
}
