//! Makes the programs that fuzzing starts from: `corpus OUT FILE...` writes each test of the files as a small program of
//! its own, and says how many of them the compiler accepts. With `--look`, it only looks at the files, and
//! `--reduce FILE` makes one with a finding smaller.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "--look" {
        for f in &args[1..] {
            let accepted = opoka_fuzz::look(&std::fs::read_to_string(f).unwrap());
            println!("{f}: {}", if accepted { "accepted" } else { "refused" });
        }
        return;
    }
    if args[0] == "--reduce" {
        return reduce(&args[1]);
    }
    let (mut n, mut good) = (0, 0);
    for f in &args[1..] {
        for text in opoka_fuzz::parts(&std::fs::read_to_string(f).unwrap()) {
            good += opoka_fuzz::look(&text) as u32;
            std::fs::write(format!("{}/{n:04}.op", args[0]), text).unwrap();
            n += 1;
        }
    }
    println!("{n} programs, {good} of them accepted");
}

/// Makes a program with a finding as small as it can, and prints it.
fn reduce(file: &str) {
    let me = std::env::current_exe().unwrap();
    let scratch = std::env::temp_dir().join(format!("reduce-{}.op", std::process::id()));
    let what = |text: &str| -> Option<String> {
        std::fs::write(&scratch, text).unwrap();
        let out = std::process::Command::new(&me).args(["--look"]).arg(&scratch).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        // The place and the numbers in it change.
        let line = said.lines().skip_while(|l| !l.contains("panicked at")).take(2).collect::<Vec<_>>().join(" ");
        let words: String = line.split_once("panicked at ")?.1.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
        Some(words.replace('#', "").chars().take(90).collect())
    };
    let mut text = std::fs::read_to_string(file).unwrap();
    let wanted = what(&text).expect("it has a finding");
    while let Some(next) = opoka_fuzz::smaller(&text).into_iter().find(|t| t.len() < text.len() && what(t).as_ref() == Some(&wanted)) {
        text = next;
    }
    let _ = std::fs::remove_file(&scratch);
    println!("{wanted}\n{text}");
}

/// What the instruments call. In the other programs, libFuzzer has these functions.
#[cfg(fuzzing)]
mod instruments {
    macro_rules! nothing {
        ($($name:ident)*) => { $(#[unsafe(no_mangle)] extern "C" fn $name() {})* };
    }
    nothing! {
        __sanitizer_cov_8bit_counters_init __sanitizer_cov_pcs_init __sanitizer_cov_trace_pc_indir __sanitizer_cov_trace_switch
        __sanitizer_cov_trace_cmp1 __sanitizer_cov_trace_cmp2 __sanitizer_cov_trace_cmp4 __sanitizer_cov_trace_cmp8
        __sanitizer_cov_trace_const_cmp1 __sanitizer_cov_trace_const_cmp2 __sanitizer_cov_trace_const_cmp4 __sanitizer_cov_trace_const_cmp8
    }
}
