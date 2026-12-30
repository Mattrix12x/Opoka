//! Asks an SMT solver whether rules are right. Only rules with a proof are used, wherever they come
//! from: those of the compiler have theirs on record, and others are proved when they are read.

use crate::rules::Rule;
use opoka_lir::Type;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, PartialEq)]
pub enum Proof {
    /// Right for all numbers, for so many combinations of types and comparisons.
    Proved(usize),
    /// Wrong, for these types and numbers.
    Wrong(String),
    /// The solver could not say it in time. The rule must not be used.
    Unknown(String),
}

const WIDTHS: [Type; 5] = [Type::I8, Type::I16, Type::I32, Type::I64, Type::I128];

/// Proves a rule for every combination of its types. A question that takes too long is asked again for
/// each number that a constant can be, if a condition leaves only few. An error means that the solver
/// cannot be used.
pub fn prove(rule: &Rule, solver: &str, seconds: u32) -> Result<Proof, String> {
    let mut count = 0;
    for types in rule.types(&WIDTHS) {
        for p in rule.predicates() {
            let question = rule.smt(&types, p);
            let mut answer = ask(solver, seconds, &question)?;
            if answer == Answer::Unknown
                && let Some((constant, numbers)) = rule.choices(&types) {
                    answer = Answer::Holds;
                    for n in numbers {
                        let one = format!("(assert (= c{constant} (_ bv{n} {})))\n(check-sat)\n", rule.letters(&types).1[constant].bits());
                        answer = ask(solver, seconds, &question.replace("(check-sat)\n", &one))?;
                        if answer != Answer::Holds {
                            break;
                        }
                    }
                }
            let names: Vec<String> = types.iter().map(|t| t.to_string()).collect();
            let what = format!("{}{}", names.join(", "), p.map_or(String::new(), |p| format!(", {}", p.name())));
            match answer {
                Answer::Holds => count += 1,
                Answer::Example(e) => return Ok(Proof::Wrong(format!("{what}: {e}"))),
                Answer::Unknown => return Ok(Proof::Unknown(format!("{what}: no answer in {seconds} s"))),
            }
        }
    }
    Ok(Proof::Proved(count))
}

#[derive(PartialEq)]
enum Answer {
    /// There are no numbers for which the rule is wrong.
    Holds,
    Example(String),
    Unknown,
}

fn ask(solver: &str, seconds: u32, question: &str) -> Result<Answer, String> {
    let run = |question: &str| {
        let wrong = |e: std::io::Error| format!("the solver `{solver}` cannot be used: {e}");
        let mut child = Command::new(solver).arg(format!("-T:{seconds}")).arg("-in").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(wrong)?;
        child.stdin.take().expect("it is piped").write_all(question.as_bytes()).map_err(wrong)?;
        let done = child.wait_with_output().map_err(wrong)?;
        Ok::<String, String>(String::from_utf8_lossy(&done.stdout).into_owned())
    };
    let answer = run(question)?;
    Ok(match answer.lines().next().unwrap_or("").trim() {
        "unsat" => Answer::Holds,
        "sat" => Answer::Example(numbers(&run(&format!("{question}(get-model)\n"))?)),
        _ => Answer::Unknown,
    })
}

/// `v0 = 5, c0 = 128` from a model such as `(define-fun v0 () (_ BitVec 8) #x05)`.
fn numbers(model: &str) -> String {
    let words: Vec<&str> = model.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if *w == "(define-fun"
            && let Some(name) = words.get(i + 1)
            && let Some(value) = words[i..].iter().find(|w| w.starts_with("#x") || w.starts_with("#b")) {
                let digits = value.trim_end_matches(')');
                let n = if let Some(h) = digits.strip_prefix("#x") { u128::from_str_radix(h, 16) } else { u128::from_str_radix(&digits[2..], 2) };
                out.push(format!("{name} = {}", n.map_or(digits.to_string(), |n| n.to_string())));
            }
    }
    out.sort();
    out.join(", ")
}

/// Which rules have been proved: a line `NAME FINGERPRINT` for each.
#[derive(Default)]
pub struct Record(Vec<(String, String)>);

impl Record {
    pub fn read(text: &str) -> Record {
        Record(text.lines().filter(|l| !l.starts_with("//")).filter_map(|l| l.split_once(' ')).map(|(a, b)| (a.to_string(), b.trim().to_string())).collect())
    }
    pub fn has(&self, r: &Rule) -> bool {
        self.0.iter().any(|(name, print)| *name == r.name && *print == r.fingerprint())
    }
    pub fn add(&mut self, r: &Rule) {
        self.0.retain(|(name, _)| *name != r.name);
        self.0.push((r.name.clone(), r.fingerprint()));
    }
    pub fn write(&self) -> String {
        let mut out = String::from("// The rules that an SMT solver has proved for all numbers of 8 to 128 bits, and the fingerprint of the\n// text that was proved. `opc rules --record OUT` writes this file.\n");
        self.0.iter().for_each(|(name, print)| out += &format!("{name} {print}\n"));
        out
    }
}
