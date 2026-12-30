//! What a debugger shows of a program that is built with `--debug`. The debugger is GDB, if there is one.

mod common;

use common::Place;
use std::process::Command;

#[test]
fn a_debugger_shows_variables() {
    if Command::new("gdb").arg("--version").output().is_err() {
        println!("not tested, because there is no GDB");
        return;
    }
    let p = Place::new("debugger");
    p.write("variables.op", include_str!("../../../../tests/debugger/variables.op"));
    p.write("commands", "set debuginfod enabled off\nset width 0\nbreak variables.op:19\nrun\ninfo locals\ninfo args\nbreak variables.op:21\nbreak variables.op:24\ncontinue\nprint k\ndelete 2\ncontinue\nprint k\nprint view.pointer[3]\nprint *o.some._0\nprint big[4]\n");
    // The second time, the machine code comes from what the first one has kept.
    for _ in 0..2 {
        p.good(".", &["build", "--debug", "-o", "program", "variables.op"]);
        let out = Command::new("gdb").args(["-q", "-batch", "-nx", "-x", "commands", "program"]).current_dir(&p.0).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        for wanted in [
            "variables.work (count=4, big=",
            "p = {x = -7, y = 2.5}",
            "s = {is = square,",
            "square = {side = 9, name = {pointer = ",
            "length = 3}}",
            "capacity = 4, length = 4",
            "t = {_0 = true, _1 = 107",
            "count = 4",
            "$1 = 10\n",
            "$2 = 20\n",
            "$3 = 3\n",
            "$4 = {x = -7, y = 2.5}\n",
            "$5 = 5\n",
        ] {
            assert!(said.contains(wanted), "{wanted} is missing:\n{said}{}", String::from_utf8_lossy(&out.stderr));
        }
    }
    p.bad(".", &["build", "--debug", "--release", "variables.op"], &["`--debug` keeps variables"]);
}
