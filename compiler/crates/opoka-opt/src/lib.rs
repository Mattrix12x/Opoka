//! The optimiser. It takes a module of LIR and makes one that does the same with less work.
//!
//! - Passes are functions from LIR to LIR. In tests and debug builds everything is verified after each.
//! - Rewrite rules are data (`rules.txt`), and each has a proof (`rules.proved`).
//! - Choices without a proof are written down, and can be given ([`decide`]).

pub mod alias;
pub mod calls;
pub mod dead;
pub mod decide;
pub mod flow;
pub mod kept;
pub mod loops;
pub mod memory;
pub mod parts;
pub mod profile;
pub mod prove;
pub mod ranges;
pub mod rules;
pub mod simplify;
pub mod thread;

use opoka_lir::dominance::Dominance;
use opoka_lir::*;
use calls::{Calls, Sizes};
use decide::Decisions;
use rules::Rules;

/// The rules of the compiler. All of them have a proof on record.
pub const RULES: &str = include_str!("../rules.txt");
pub const PROVED: &str = include_str!("../rules.proved");

/// What an optimiser is allowed, and what it has decided.
pub struct Options {
    pub rules: Rules,
    pub decisions: Decisions,
    pub sizes: Sizes,
    /// Names of passes that are left out, to find out what they are good for.
    pub without: Vec<String>,
    /// Verify after each pass.
    pub verify: bool,
    /// What earlier builds have made of functions, and what this one makes. It goes with the usual rules, sizes, decisions and passes
    /// only.
    pub kept: Option<kept::Kept>,
    /// Do the work again for what is kept, and stop at any difference.
    pub recheck: bool,
}

impl Default for Options {
    fn default() -> Options {
        let rules = Rules::new(rules::read(RULES).expect("the rules of the compiler can be read"));
        Options { rules, decisions: Decisions::default(), sizes: Sizes::default(), without: Vec::new(), verify: cfg!(debug_assertions), kept: None, recheck: false }
    }
}

impl Options {
    fn leaves_out(&self, pass: &str) -> bool {
        self.without.iter().any(|w| w == pass)
    }
}

/// The names of the passes, which can be left out.
pub const PASSES: &[&str] = &["inline", "simplify", "flow", "thread", "hoist", "memory", "ranges", "dead", "guard", "repeat"];

/// Optimises a module. An error is a mistake in the optimiser: a pass has made something invalid.
pub fn optimise(m: &mut Module, o: &mut Options) -> Result<(), String> {
    let calls = Calls::new(m);
    let mut summaries: Vec<Option<alias::Summary>> = vec![None; m.functions.len()];
    let mut decisions = std::mem::take(&mut o.decisions);
    // Where a debugger finds variables is not in what is kept.
    let kept = o.kept.as_ref().filter(|_| m.functions.iter().all(|f| f.variables.is_empty())).and_then(|k| Some((k, kept::Keys::new(m, &calls)?)));
    let mut earlier = kept.as_ref().map_or(Vec::new(), |(kept, keys)| keys.find(m, kept));
    for group in &calls.groups {
        // What stays is the declaration, for calls of the functions themselves.
        let bodies: Vec<_> = group.iter().map(|i| {
            let old = &m.functions[i.index()];
            let declared = Function { blocks: Vec::new(), variables: Vec::new(), slots: Vec::new(), values: Vec::new(), name: old.name.clone(), shown: old.shown.clone(), signature: old.signature.clone(), attributes: old.attributes.clone(), ..*old };
            (std::mem::replace(&mut m.functions[i.index()], declared), earlier.get_mut(i.index()).and_then(Option::take))
        }).collect();
        // Nobody sees what the others make in the meantime, so the result does not depend on how many processors there are.
        let done = opoka_target::together(bodies, |k, (mut f, earlier)| {
            let mut d = decisions.apart();
            match earlier {
                Some(e) if !o.recheck => f = e,
                earlier => {
                    function(&mut f, group[k], m, &calls, &summaries, o, &mut d)?;
                    if let Some(e) = earlier.filter(|e| *e != f) {
                        return Err(format!("what is kept of `{}` is not what is made of it now:\n{}\n{}", f.shown, m.show(&e), m.show(&f)));
                    }
                    if let Some((kept, keys)) = &kept {
                        keys.put(group[k], &f, kept);
                    }
                }
            }
            let summary = alias::Alias::new(&f, m, &summaries).summarise();
            Ok::<_, String>((f, summary, d))
        });
        for (i, x) in group.iter().zip(done) {
            let (f, summary, d) = x?;
            summaries[i.index()] = Some(summary);
            m.functions[i.index()] = f;
            decisions.join(d);
        }
    }
    o.decisions = decisions;
    calls::remove_unused(m);
    effects::infer(m);
    Ok(())
}

/// The most rounds through the passes for one function. Nearly all need two or three.
const ROUNDS: usize = 8;

fn function(f: &mut Function, me: Func, m: &Module, calls: &Calls, summaries: &[Option<alias::Summary>], o: &Options, d: &mut Decisions) -> Result<(), String> {
    promote(f);
    rounds(f, me, m, calls, summaries, o, d)?;
    if !o.leaves_out("guard") {
        let name = if f.shown.is_empty() { f.name.clone() } else { f.shown.clone() };
        if loops::guard(f, &name, d) {
            check(f, m, o, "guard")?;
            rounds(f, me, m, calls, summaries, o, d)?;
        }
    }
    if !o.leaves_out("repeat") && calls::repeat(f, me, d) {
        promote(f);
        rounds(f, me, m, calls, summaries, o, d)?;
    }
    promote(f);
    flow::flow(f);
    flow::heat(f, m);
    arrange(f);
    f.renumber();
    Ok(())
}

/// Verifies a function after a pass, if that is asked for.
fn check(f: &mut Function, m: &Module, o: &Options, pass: &str) -> Result<(), String> {
    if o.verify {
        f.renumber();
        if let Some(e) = verify_function(m, f).first() {
            return Err(format!("after `{pass}`: {e}\n{}", m.show(f)));
        }
    }
    Ok(())
}

/// Goes through the passes until nothing changes any more.
fn rounds(f: &mut Function, me: Func, m: &Module, calls: &Calls, summaries: &[Option<alias::Summary>], o: &Options, d: &mut Decisions) -> Result<(), String> {
    let mut before = fingerprint(f);
    let mut open = None;
    for round in 0..ROUNDS {
        flow::heat(f, m);
        for &pass in PASSES {
            if o.leaves_out(pass) {
                continue;
            }
            match pass {
                "inline" => {
                    if round + 2 < ROUNDS && calls::inline(f, me, m, calls, &o.sizes, d) {
                        promote(f);
                    }
                }
                "simplify" => simplify::simplify(f, m, &o.rules),
                "flow" => flow::flow(f),
                "thread" => thread::thread(f),
                "hoist" => loops::hoist(f),
                "memory" => memory::memory(f, m, summaries),
                "ranges" => {
                    // This is the pass that takes longest. What it could not decide twice, it decides only if something else has
                    // changed the operations that it looks at.
                    let now = undecided(f);
                    if round < 2 || open != Some(now) {
                        ranges::ranges(f, m);
                        open = Some(undecided(f));
                    }
                }
                "dead" => dead::dead(f),
                // These are done once, after the others.
                "guard" | "repeat" => {}
                _ => unreachable!("a pass without a function"),
            }
            check(f, m, o, pass)?;
        }
        f.renumber();
        let now = fingerprint(f);
        if std::mem::replace(&mut before, now) == now {
            break;
        }
    }
    Ok(())
}

/// How many operations a function has that knowledge of numbers can make simpler, and how many blocks.
fn undecided(f: &Function) -> (usize, usize) {
    let of = |x: &&Inst| matches!(x.op, Op::Compare(..) | Op::Overflowing(..) | Op::Select(..) | Op::Binary(..) | Op::Convert(..));
    (f.blocks.iter().flat_map(|b| &b.insts).filter(of).count(), f.blocks.len())
}

/// A number that is another one if anything in the code is different, as good as always.
fn fingerprint(f: &Function) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    f.blocks.hash(&mut h);
    f.slots.len().hash(&mut h);
    h.finish()
}

/// Brings the blocks into an order in which most ways only go on: each after those that lead to it, and
/// what runs rarely at the end.
fn arrange(f: &mut Function) {
    let order = Dominance::new(f).order;
    let (often, rarely): (Vec<Block>, Vec<Block>) = order.into_iter().partition(|b| b.0 == 0 || !f.blocks[b.index()].cold);
    let order: Vec<Block> = often.into_iter().chain(rarely).collect();
    let mut new = vec![Block(0); f.blocks.len()];
    order.iter().enumerate().for_each(|(i, b)| new[b.index()] = Block(i as u32));
    let empty = || BlockData { params: Vec::new(), insts: Vec::new(), end: End::Unreachable, at: Loc::default(), cold: false };
    let mut old: Vec<BlockData> = std::mem::take(&mut f.blocks);
    f.blocks = order.iter().map(|b| std::mem::replace(&mut old[b.index()], empty())).collect();
    for t in f.blocks.iter_mut().flat_map(|b| b.end.targets_mut()) {
        t.block = new[t.block.index()];
    }
}
