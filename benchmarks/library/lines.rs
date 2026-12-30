//! Writes two million lines with two numbers each to the standard output, with a buffer.

use std::io::{self, BufWriter, Write};

fn main() -> io::Result<()> {
    let mut w = BufWriter::new(io::stdout().lock());
    for i in 0..2000000u64 {
        writeln!(w, "{} {}", i, i * i)?;
    }
    w.flush()
}
