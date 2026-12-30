//! What comes from outside of the compiler in other forms: messages of the protocol, manifests, trees in two encodings.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((kind, rest)) = data.split_first() else { return };
    match kind % 4 {
        0 => {
            let mut ws = opoka_protocol::Workspace::default();
            for line in String::from_utf8_lossy(rest).lines().take(20) {
                if let Some(answer) = opoka_protocol::handle(&mut ws, line) {
                    assert!(answer.starts_with('{') && !answer.contains('\n'), "no answer: {answer}");
                }
            }
        }
        1 => drop(opoka_package::manifest::read(&String::from_utf8_lossy(rest))),
        2 => {
            if let Ok(n) = opoka_tree::bin::decode(rest) {
                assert_eq!(opoka_tree::bin::encode(&n).as_deref(), Ok(rest), "two encodings for one tree");
            }
        }
        _ => {
            let text = String::from_utf8_lossy(rest);
            drop(opoka_doc::describe(&opoka_doc::Source { path: "m", text: &text }));
            drop(opoka_syntax::repair::repair("m", &text));
        }
    }
});
