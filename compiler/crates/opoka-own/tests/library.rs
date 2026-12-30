//! The library is held to the rules that programs are held to, for each machine that it can be part of.

#[test]
fn the_library_owns_what_it_should() {
    for target in opoka_target::TARGETS {
        let found = opoka_types::with_program(&[], &opoka_syntax::cfg::Build::new(target, true), |p| {
            p.check(|_| true);
            opoka_own::check(p, |_| true);
            let mut out = String::new();
            for x in p.cx.problems.borrow().iter() {
                let d = &x.diagnostic;
                let (line, column) = p.cx.position(x.module, d.start as u32);
                out += &format!("{}:{line}:{column}: {} {}\n", p.cx.modules[x.module].path, d.code, d.message);
            }
            out
        });
        assert!(found.is_empty(), "{target}: {found}");
    }
}
