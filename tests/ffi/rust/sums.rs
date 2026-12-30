//! A library in Rust, for programs in Opoka, and one function that Opoka gives it.

use std::collections::BTreeMap;
use std::ffi::{c_char, c_void, CStr};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Stats {
    pub count: u32,
    pub mean: f64,
    pub largest: i64,
}

#[repr(C)]
pub enum Kind {
    Even,
    Odd,
}

/// Only Rust knows what is in it.
pub struct Tally(BTreeMap<String, u32>);

unsafe extern "C" {
    /// Defined in Opoka.
    fn op_square(x: i64) -> i64;
}

/// # Safety
/// `values` points to `count` numbers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sums_stats(values: *const i64, count: usize) -> Stats {
    let values = unsafe { std::slice::from_raw_parts(values, count) };
    let sum: i64 = values.iter().sum();
    Stats { count: count as u32, mean: sum as f64 / count.max(1) as f64, largest: values.iter().copied().max().unwrap_or(0) }
}

#[unsafe(no_mangle)]
pub extern "C" fn sums_of_squares(n: i64) -> i64 {
    (1..=n).map(|x| unsafe { op_square(x) }).sum()
}

#[unsafe(no_mangle)]
pub extern "C" fn sums_kind(n: i64) -> Kind {
    if n % 2 == 0 { Kind::Even } else { Kind::Odd }
}

#[unsafe(no_mangle)]
pub extern "C" fn tally_new() -> *mut Tally {
    Box::into_raw(Box::new(Tally(BTreeMap::new())))
}

/// # Safety
/// `tally` comes from `tally_new`, and `word` is a string of C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tally_add(tally: *mut Tally, word: *const c_char) {
    let word = unsafe { CStr::from_ptr(word) }.to_string_lossy().into_owned();
    *unsafe { &mut *tally }.0.entry(word).or_default() += 1;
}

/// # Safety
/// `tally` comes from `tally_new`, and `each` can be called with `data`. The words are there for the time of a call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tally_each(tally: *const Tally, each: extern "C" fn(*const u8, usize, u32, *mut c_void), data: *mut c_void) {
    for (word, count) in &unsafe { &*tally }.0 {
        each(word.as_ptr(), word.len(), *count, data);
    }
}

/// # Safety
/// `tally` comes from `tally_new` and is not used any more.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tally_free(tally: *mut Tally) {
    drop(unsafe { Box::from_raw(tally) });
}
