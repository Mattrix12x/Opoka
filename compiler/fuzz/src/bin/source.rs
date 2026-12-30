//! Programs, changed as text and as trees. See `look` for what has to be so.
#![no_main]
use libfuzzer_sys::{fuzz_crossover, fuzz_mutator, fuzz_target, fuzzer_mutate};

fuzz_target!(|text: &str| {
    if text.len() < 20_000 {
        // A stack that is too small ends the program without a report. `FUZZ_NOW` names a file for what was tried last.
        if let Some(now) = std::env::var_os("FUZZ_NOW") {
            let _ = std::fs::write(now, text);
        }
        opoka_fuzz::look(text);
    }
});

fn put(data: &mut [u8], text: Option<String>, most: usize) -> Option<usize> {
    let text = text.filter(|t| t.len() <= most.min(data.len()))?;
    data[..text.len()].copy_from_slice(text.as_bytes());
    Some(text.len())
}

fuzz_mutator!(|data: &mut [u8], size: usize, max_size: usize, seed: u32| {
    // One in eight is changed as text, which mostly tries the parser.
    if seed % 8 != 0 {
        let text = String::from_utf8_lossy(&data[..size]).into_owned();
        if let Some(n) = put(data, opoka_fuzz::mutate(&text, &text, seed as u64), max_size) {
            return n;
        }
    }
    fuzzer_mutate(data, size, max_size)
});

fuzz_crossover!(|a: &[u8], b: &[u8], out: &mut [u8], seed: u32| {
    let most = out.len();
    let (a, b) = (String::from_utf8_lossy(a), String::from_utf8_lossy(b));
    put(out, opoka_fuzz::mutate(&a, &b, seed as u64), most).unwrap_or(0)
});
