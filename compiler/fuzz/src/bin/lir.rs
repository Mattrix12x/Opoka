//! Texts of LIR. What the verifier accepts can be optimised, and does the same afterwards.
#![no_main]
use opoka_lir::run::{run_main, Stop};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let Ok(m) = opoka_lir::parse(text) else { return };
    if !opoka_lir::verify(&m).is_empty() {
        return;
    }
    let again = opoka_lir::parse(&m.to_string()).expect("what is written can be read");
    assert_eq!(again.to_string(), m.to_string());
    let mut o = m.clone();
    opoka_opt::optimise(&mut o, &mut opoka_opt::Options::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(opoka_lir::verify(&o).is_empty(), "{:?}", opoka_lir::verify(&o).first().map(|e| e.to_string()));
    let (old, new) = (run_main(&m, &["0"], 100_000), run_main(&o, &["0"], 400_000));
    if !matches!(old.0, Err(Stop::Undefined(_) | Stop::TooLong | Stop::Unsupported(_))) && !matches!(new.0, Err(Stop::TooLong)) {
        assert_eq!((&old.0, &old.1.output), (&new.0, &new.1.output));
    }
});
