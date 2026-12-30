//! The commands that make declarations for the other side: Opoka's from a header of C, and a header from Opoka.

use crate::{machine, open, sound, write, Done};
use opoka_bind::{bind as declarations, header_of, Job};
use opoka_target::Target;

/// Arguments that are for Clang: where headers are, and what is defined.
fn is_for_clang(a: &str) -> bool {
    ["-I", "-D", "-U", "-std=", "-isystem"].iter().any(|p| a.starts_with(p))
}

/// `opc bind`: prints the declarations of headers of C.
pub fn bind(args: &[String]) -> Done {
    let (m, args) = machine(args)?;
    let target = m.build.map_or_else(Target::host, |b| b.target);
    let mut job = Job { headers: Vec::new(), only: Vec::new(), options: Vec::new(), target, effects: "alloc, block, io, trap".into(), effects_of: Vec::new(), wraps: None };
    let mut out = None;
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().cloned().ok_or_else(|| format!("`{a}` needs a value"));
        match a.as_str() {
            "-o" => out = Some(value()?),
            "--inline" => job.wraps = Some(value()?.into()),
            "--only" => job.only.extend(value()?.split(',').map(String::from)),
            "--effects" => {
                let given = value()?;
                let (functions, list) = given.split_once('=').map_or((None, given.as_str()), |x| (Some(x.0), x.1));
                let names: Vec<&str> = list.split(',').map(str::trim).filter(|n| !n.is_empty() && *n != "none").collect();
                if let Some(n) = names.iter().find(|n| !opoka_syntax::tree::EFFECTS.contains(n)) {
                    return Err(format!("`{n}` is no effect; the effects are {}", opoka_syntax::tree::EFFECTS.join(", ")));
                }
                match functions {
                    Some(f) => job.effects_of.extend(f.split(',').map(|f| (f.trim().into(), names.join(", ")))),
                    None => job.effects = names.join(", "),
                }
            }
            // The value may stand by itself.
            "-I" | "-D" | "-U" | "-isystem" => job.options.extend([a.clone(), value()?]),
            _ if is_for_clang(a) => job.options.push(a.clone()),
            _ if a.starts_with('-') => return Err(format!("`opc bind` has no option `{a}`")),
            _ => job.headers.push(a.clone()),
        }
    }
    if job.headers.is_empty() {
        return Err("`opc bind` needs a header".into());
    }
    let made = declarations(&job)?;
    for (why, names) in &made.left_out {
        eprintln!("opc: left out, because {why}: {}", names.join(", "));
    }
    if let Some(path) = job.wraps {
        let path = path.to_string_lossy();
        match made.wrappers {
            Some((text, count)) => {
                write(&path, &text)?;
                eprintln!("opc: {path} has {}; the program needs its object file, `cc -O2 -c {path}`", crate::plural(count, "function"));
            }
            None => eprintln!("opc: no function has its body in the header, so there is no {path}"),
        }
    }
    match out {
        Some(path) => write(&path, &made.text)?,
        None => crate::say(made.text),
    }
    Ok(true)
}

/// `opc header`: prints a header of C for the functions that files export.
pub fn header(args: &[String]) -> Done {
    let (m, args) = machine(args)?;
    let mut out = None;
    let mut files = Vec::new();
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "-o" => out = Some(args.next().ok_or("`-o` needs a value")?),
            _ if a.starts_with('-') => return Err(format!("`opc header` has no option `{a}`")),
            _ => files.push(a),
        }
    }
    let (ws, names) = open(&crate::here("header", files)?, &m.build.unwrap_or_default(), &m.wanted)?;
    if !sound(&ws, &names) {
        return Ok(false);
    }
    let from: Vec<&str> = names.iter().map(|n| n.1.rsplit('/').next().unwrap_or(&n.1)).collect();
    let modules: Vec<&str> = names.iter().map(|n| n.0.as_str()).collect();
    let text = opoka_query::with_program(&ws.inputs(), &ws.build, |p| header_of(p, &modules, &from.join(", ")))?;
    match out {
        Some(path) => write(&path, &text)?,
        None => crate::say(text),
    }
    Ok(true)
}
