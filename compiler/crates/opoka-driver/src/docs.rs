//! `opc doc`: pages, data or text about what modules offer, and a run of the examples in their comments.

use crate::{here, machine, open, packages, plural, sound, why, write, Done, Machine, System};
use opoka_diag::{render, Lines};
use opoka_doc::examples::{self, Example};
use opoka_doc::{describe, pages, text, Module, Source};
use opoka_interp::{Limits, Outcome};
use opoka_protocol::Workspace;
use std::path::Path;
use std::time::{Duration, Instant};

pub fn doc(args: &[String]) -> Done {
    let (Machine { build, wanted, .. }, args) = machine(args)?;
    let (mut form, mut library, mut out, mut files) = ("", false, None, Vec::new());
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--json" | "--text" | "--test" => form = a,
            "--library" => library = true,
            "-o" => out = Some(args.next().ok_or("`-o` needs a directory")?.clone()),
            _ => files.push(a.clone()),
        }
    }
    if library {
        let modules: Vec<Source> = opoka_library::for_programs().map(|(path, text)| Source { path, text }).collect();
        return tell(&modules, &format!("The library of {}", crate::LANGUAGE), form, out.as_deref().unwrap_or("doc"));
    }
    let files = here("doc", files)?;
    let is_package = packages::is_package(&files[0]);
    let (mut ws, names) = open(&files, &build.unwrap_or_default(), &wanted)?;
    if !sound(&ws, &names) {
        return Ok(false);
    }
    if form == "--test" {
        let all: Vec<Example> = names.iter().flat_map(|(name, _)| examples::of(&Source { path: name, text: &ws.modules[name].text })).collect();
        return try_all(&mut ws, &all, is_package.then(|| names[0].0.split('.').next().unwrap_or("").to_string()));
    }
    let (title, place) = if is_package {
        let m = packages::manifest_of(&files[0])?;
        let place = packages::shown(&Path::new(&files[0]).join("build/doc"));
        (format!("{} {}", m.name, m.version), place)
    } else {
        (names[0].0.clone(), "doc".to_string())
    };
    let sources: Vec<Source> = names.iter().map(|(name, _)| Source { path: name, text: &ws.modules[name].text }).collect();
    tell(&sources, &title, form, out.as_deref().unwrap_or(&place))
}

fn tell(sources: &[Source], title: &str, form: &str, place: &str) -> Done {
    match form {
        "--text" => sources.iter().for_each(|s| println!("{}", text(s))),
        "--json" => println!("{}", serde_json::json!({"title": title, "modules": sources.iter().map(|s| describe(s).json()).collect::<Vec<_>>()})),
        _ => {
            let modules: Vec<Module> = sources.iter().map(describe).collect();
            std::fs::create_dir_all(place).map_err(|e| format!("cannot create {place}: {e}"))?;
            for (name, text) in pages::site(title, &modules) {
                write(&format!("{place}/{name}"), &text)?;
            }
            println!("{place}/index.html: {}", plural(modules.len(), "module"));
        }
    }
    Ok(true)
}

/// Checks and runs the examples. Each is a module of its own, in the package if there is one.
fn try_all(ws: &mut Workspace, all: &[Example], package: Option<String>) -> Done {
    let paths: Vec<String> = (1..=all.len()).map(|i| package.as_ref().map_or(format!("example_{i}"), |p| format!("{p}.example_{i}"))).collect();
    let mut failed = 0;
    let mut good = Vec::new();
    // One at a time, because a mistake in one would be one of the program.
    for (e, path) in all.iter().zip(&paths) {
        ws.open(path, e.text.clone());
        let problems = ws.problems(&[path]).remove(path).unwrap_or_default();
        if problems.is_empty() {
            good.push((e, path));
        } else {
            let lines = Lines::new(&e.text);
            println!("{} ... FAILED", e.name);
            problems.iter().for_each(|d| println!("{}", render::human(d, &e.name, &lines)));
            ws.modules.remove(path);
            failed += 1;
        }
    }
    let mut passed = 0;
    opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(true), |p| {
        for (e, path) in good {
            let mut said = String::new();
            for t in opoka_interp::tests_of(p, path).into_iter().filter(|_| !e.only_check) {
                let mut system = System::kept();
                let ran = opoka_interp::run_within(p, t, &mut system, Limits { until: Some(Instant::now() + Duration::from_secs(60)), ..Limits::default() });
                if ran.outcome != Outcome::Returned {
                    said += &system.said();
                    said += &why(&ran.outcome).1.unwrap_or_default();
                }
            }
            println!("{} ... {}", e.name, if said.is_empty() { "ok" } else { "FAILED" });
            said.lines().for_each(|l| println!("  {l}"));
            if said.is_empty() { passed += 1 } else { failed += 1 }
        }
    });
    println!("{passed} passed, {failed} failed");
    Ok(failed == 0)
}
