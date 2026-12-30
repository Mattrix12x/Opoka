//! Choices for which there is no proof that one is better: whether to inline a call, how often to
//! repeat a loop. The optimiser asks for each of them with a key, gives its own answer by a rule of
//! thumb, and writes down both. Such a log is a policy: a person or a model can change answers in it,
//! and the next build takes them.
//!
//! **A policy chooses; it transforms nothing.** Every answer leads to code that does the same, because
//! the optimiser only asks where all answers are right. A policy that is wrong, old or malicious can
//! make a program slower or larger, and nothing else.

use rustc_hash::FxHashMap as HashMap;
use std::collections::BTreeSet;
use std::sync::Arc;

/// One choice: what was asked, the answer, and why.
#[derive(Clone, PartialEq, Debug)]
pub struct Decision {
    pub key: String,
    pub answer: String,
    pub why: String,
}

#[derive(Default)]
pub struct Decisions {
    /// Answers that were given from outside, with their lines.
    given: Arc<HashMap<String, (String, usize)>>,
    /// Those of them that have been asked for, by their lines.
    asked: BTreeSet<usize>,
    log: Vec<Decision>,
    made: HashMap<String, usize>,
    /// Answers from outside that are none, with their lines.
    refused: Vec<String>,
}

impl Decisions {
    /// Reads a policy: lines `KEY = ANSWER`, with comments after `//`.
    pub fn read(text: &str) -> Result<Decisions, String> {
        let mut given = HashMap::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.split_once("//").map_or(line, |l| l.0).trim();
            if line.is_empty() {
                continue;
            }
            let (key, answer) = line.rsplit_once(" = ").ok_or_else(|| format!("line {}: a decision is written `KEY = ANSWER`", i + 1))?;
            if given.insert(key.trim().into(), (answer.trim().into(), i + 1)).is_some() {
                return Err(format!("line {}: `{}` is decided twice", i + 1, key.trim()));
            }
        }
        Ok(Decisions { given: Arc::new(given), ..Decisions::default() })
    }

    /// The decisions for one function, which start with the same answers from outside.
    pub fn apart(&self) -> Decisions {
        Decisions { given: self.given.clone(), ..Decisions::default() }
    }
    /// Adds the decisions for one function.
    pub fn join(&mut self, other: Decisions) {
        for d in other.log {
            if !self.made.contains_key(&d.key) {
                self.made.insert(d.key.clone(), self.log.len());
                self.log.push(d);
            }
        }
        self.asked.extend(other.asked);
        other.refused.into_iter().for_each(|r| if !self.refused.contains(&r) { self.refused.push(r) });
    }

    fn ask(&mut self, key: String, usual: String, why: String, fits: impl Fn(&str) -> bool) -> String {
        if let Some(&i) = self.made.get(&key) {
            return self.log[i].answer.clone();
        }
        let (mut answer, mut why) = (usual, why);
        if let Some((given, line)) = self.given.get(&key) {
            self.asked.insert(*line);
            if !fits(given) {
                self.refused.push(format!("line {line}: `{given}` is no answer for `{key}`"));
            } else if *given != answer {
                why = format!("by the policy, usually {answer}: {why}");
                answer = given.clone();
            }
        }
        self.made.insert(key.clone(), self.log.len());
        self.log.push(Decision { key, answer: answer.clone(), why });
        answer
    }
    pub fn yes(&mut self, key: String, usual: bool, why: String) -> bool {
        self.ask(key, if usual { "yes" } else { "no" }.into(), why, |a| a == "yes" || a == "no") == "yes"
    }
    pub fn number(&mut self, key: String, usual: u32, allowed: &[u32], why: String) -> u32 {
        self.ask(key, usual.to_string(), why, |a| a.parse().is_ok_and(|n| allowed.contains(&n))).parse().expect("it is a number")
    }

    pub fn log(&self) -> &[Decision] {
        &self.log
    }
    /// The log as a policy.
    pub fn write(&self) -> String {
        self.log.iter().map(|d| format!("{} = {}  // {}\n", d.key, d.answer, d.why)).collect()
    }
    /// What is wrong with the policy that was given: answers that are none, and keys that nothing has
    /// asked for, because the program is another one now.
    pub fn problems(&self) -> Vec<String> {
        let mut old: Vec<(usize, String)> = self.given.iter().filter(|g| !self.asked.contains(&g.1.1)).map(|(k, g)| (g.1, format!("line {}: nothing asks for `{k}`", g.1))).collect();
        old.sort();
        self.refused.iter().cloned().chain(old.into_iter().map(|o| o.1)).collect()
    }
}
