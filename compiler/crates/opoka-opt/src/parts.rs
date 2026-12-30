//! Divides a large module into several, whose machine code can be made at the same time, and again only where something has
//! changed. Small ones stay whole.
//!
//! What belongs together is what comes from one file. All calls that are better inlined are inlined before this, so the limits
//! between the parts cost next to nothing.

use crate::calls::{remove_unused, size};
use opoka_lir::*;
use rustc_hash::FxHashMap as HashMap;

/// A module is divided if it has more operations than this. LLVM needs less than a second for so many.
const WHOLE: u32 = 8000;
/// The most operations of a part, unless a single function has more.
const PART: u32 = 5000;

/// The parts of a module, or none if it is better left whole. The answer depends only on the module, and not on the machine
/// that this runs on, so that a program is the same wherever it is built.
pub fn split(m: &Module) -> Vec<Module> {
    let sizes: Vec<u32> = m.functions.iter().map(|f| if f.is_defined() { size(f) + 1 } else { 0 }).collect();
    if sizes.iter().sum::<u32>() <= WHOLE {
        return Vec::new();
    }
    // File by file. One that fits into the part before joins it.
    let mut files: Vec<Vec<usize>> = Vec::new();
    let mut of_file: HashMap<Option<u32>, usize> = HashMap::default();
    for (i, f) in m.functions.iter().enumerate().filter(|f| f.1.is_defined()) {
        let k = *of_file.entry(f.place.map(|p| p.0)).or_insert_with(|| {
            files.push(Vec::new());
            files.len() - 1
        });
        files[k].push(i);
    }
    let mut home = vec![0; m.functions.len()];
    let (mut part, mut filled) = (0, 0);
    for file in files {
        let whole: u32 = file.iter().map(|i| sizes[*i]).sum();
        if filled > 0 && filled + whole > PART {
            (part, filled) = (part + 1, 0);
        }
        for i in file {
            if filled > 0 && filled + sizes[i] > PART {
                (part, filled) = (part + 1, 0);
            }
            home[i] = part;
            filled += sizes[i];
        }
    }
    if part == 0 {
        return Vec::new();
    }
    let data = homes_of_data(m, &home);
    let names = names(m);
    let make = |k: usize| {
        let functions = m.functions.iter().enumerate().map(|(i, f)| {
            let local = f.linkage == Linkage::Local;
            let mut f = if home[i] == k || !f.is_defined() {
                f.clone()
            } else {
                // Only its declaration.
                Function { linkage: Linkage::Import, blocks: Vec::new(), values: Vec::new(), slots: Vec::new(), variables: Vec::new(), name: f.name.clone(), shown: f.shown.clone(), signature: f.signature.clone(), attributes: f.attributes.clone(), place: f.place }
            };
            if local {
                f.name = names.0[i].clone();
                if f.is_defined() {
                    f.linkage = Linkage::Hidden;
                }
                f.attributes.section = f.attributes.section.filter(|_| f.linkage != Linkage::Import);
            }
            f
        }).collect();
        let data = m.data.iter().enumerate().map(|(i, d)| {
            let (first, single) = data[i];
            if d.linkage == Linkage::Import {
                return d.clone();
            }
            let name = if d.linkage == Linkage::Local { names.1[i].clone() } else { d.name.clone() };
            if first != k {
                return Data { name, linkage: Linkage::Import, writable: d.writable, align: d.align, ..Data::default() };
            }
            let linkage = if d.linkage == Linkage::Local && !single { Linkage::Hidden } else { d.linkage };
            Data { name, linkage, ..d.clone() }
        }).collect();
        let mut part = Module { target: m.target, features: m.features.clone(), files: m.files.clone(), data, functions, types: m.types.clone() };
        // What this part does not refer to is not even declared, or every change would reach every part.
        remove_unused(&mut part);
        part
    };
    (0..=part).map(make).collect()
}

/// For each piece of data the part that has it, and whether no other one refers to it.
fn homes_of_data(m: &Module, home: &[usize]) -> Vec<(usize, bool)> {
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); m.data.len()];
    for (i, f) in m.functions.iter().enumerate() {
        for x in f.blocks.iter().flat_map(|b| &b.insts) {
            if let Some(Address { base: Base::Data(d), .. }) = x.op.address() {
                users[d.index()].push(home[i]);
            }
            if let Op::Asm(a) = &x.op {
                a.symbols().for_each(|s| if let Symbol::Data(d, _) = s { users[d.index()].push(home[i]) });
            }
        }
    }
    // Data can refer to other data, which goes with it.
    let mut changed = true;
    while changed {
        changed = false;
        for (i, d) in m.data.iter().enumerate() {
            for s in &d.addresses {
                if let Symbol::Data(e, _) = s.1 {
                    for u in users[i].clone() {
                        if !users[e.index()].contains(&u) {
                            users[e.index()].push(u);
                            changed = true;
                        }
                    }
                }
            }
        }
    }
    users.iter().map(|u| (u.iter().min().copied().unwrap_or(0), u.iter().all(|x| *x == u[0]))).collect()
}

/// Names for what only this program sees. They come from what is named and not from a count, so that something new does not
/// change the names, and with them the parts, of everything behind it.
pub(crate) fn names(m: &Module) -> (Vec<String>, Vec<String>) {
    let mut seen: HashMap<String, u32> = HashMap::default();
    let mut unique = |name: String| {
        let n = seen.entry(name.clone()).or_default();
        *n += 1;
        if *n == 1 { name } else { format!("{name}.{n}") }
    };
    let functions = m.functions.iter().map(|f| unique(format!("{}.{:016x}", plain(&f.shown), mixed(format!("{} {:?}", f.shown, f.signature).as_bytes()))));
    let functions = functions.collect();
    let data = m.data.iter().map(|d| {
        let kind = d.name.split('.').next().unwrap_or("data");
        unique(format!("{}.{:016x}", plain(kind), mixed(&d.bytes) ^ d.bytes.len() as u64))
    }).collect();
    (functions, data)
}

fn plain(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') { c } else { '_' }).collect()
}

/// FNV-1a: always the same for the same bytes.
fn mixed(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}
