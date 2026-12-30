fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t = std::fs::read_to_string(&args[2]).unwrap();
    match args[1].as_str() {
        "lir" => {
            let m = opoka_lir::parse(&t).unwrap();
            for p in opoka_lir::verify(&m) { println!("{p}"); }
            print!("{m}");
        }
        _ => {
            let c = opoka_syntax::check::check("module", &t);
            match opoka_tree::json::encode(&c.tree) { Ok(x) => println!("{x}"), Err(e) => println!("{e}") }
            let lines = opoka_diag::Lines::new(&t);
            for d in &c.diagnostics {
                println!("{}", opoka_diag::render::human(d, &args[2], &lines));
                for f in &d.fixes { println!("{}", f.apply(&t)); }
            }
            if c.diagnostics.is_empty() { println!("{}", opoka_syntax::print::print(&c.tree)); }
        }
    }
}
