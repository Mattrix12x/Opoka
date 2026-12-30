//! Declarations for Opoka from headers of C. Clang reads the headers, so what comes out is what C programs get, with
//! every size and offset. Names follow Opoka's rules, and `@link_name` keeps what the linker knows them by.

mod export;
mod header;
mod names;
mod types;
mod write;

pub use export::header as header_of;

use opoka_mir::{Layouts, Shape};
use opoka_target::{Build, Target};
use opoka_types::cx::Res;
use opoka_types::{Input, Program};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use write::Laid;

/// Which headers are read, and how.
pub struct Job {
    /// Paths, or names such as `zlib.h` that Clang finds by itself.
    pub headers: Vec<String>,
    /// The starts of the names that are wanted. Without any, all are.
    pub only: Vec<String>,
    /// More options for Clang, such as `-I` and `-D`.
    pub options: Vec<String>,
    pub target: &'static Target,
    /// What the functions may do, as it stands in `effects [..]`. No header says that.
    pub effects: String,
    /// What single functions may do instead, by their names in C.
    pub effects_of: Vec<(String, String)>,
    /// The file in C with functions that a linker finds, for those whose bodies are in the header.
    pub wraps: Option<PathBuf>,
}

/// What a header became.
pub struct Bound {
    /// The module, in canonical form.
    pub text: String,
    /// What has no declaration: the reasons, and the names in C.
    pub left_out: Vec<(String, Vec<String>)>,
    /// A file in C with the functions that stand for others, and their number.
    pub wrappers: Option<(String, usize)>,
}

/// Makes the declarations, and holds them against what Clang has said: nothing comes out that this compiler does not
/// take, or that it lays out in another way than C.
pub fn bind(job: &Job) -> Result<Bound, String> {
    let header = header::read(job)?;
    if let Some((name, _)) = job.effects_of.iter().find(|x| !header.functions.iter().any(|f| f.name == x.0)) {
        return Err(format!("no function has the name `{name}`, for which effects are given"));
    }
    let mut w = write::Writer::new(job, &header);
    let text = w.write();
    let checked = opoka_syntax::check::check(MODULE, &text);
    let text = match checked.diagnostics.is_empty() {
        true => opoka_syntax::print::print(&checked.tree),
        false => text,
    };
    let checked = opoka_syntax::check::check(MODULE, &text);
    let modules = [Input { path: MODULE, text: &text, tree: &checked.tree }];
    let build = Build { target: job.target, ..Build::default() };
    let types = if checked.diagnostics.is_empty() { opoka_query::check(&modules, &build, |_| true, None).problems } else { BTreeMap::new() };
    if let Some(d) = checked.diagnostics.first().or_else(|| types.values().flatten().next()) {
        let line = text[..d.start].matches('\n').count();
        return Err(format!("this compiler cannot write what the header declares: {}, in `{}`", d.message, text.lines().nth(line).unwrap_or("").trim()));
    }
    if let Some(name) = opoka_query::with_program(&modules, &build, |p| elsewhere(p, &w.laid_out)) {
        return Err(format!("this compiler has made a mistake: `{name}` would not lie in memory as in C"));
    }
    let wrappers = (!w.wrappers.is_empty()).then(|| {
        let dir = job.wraps.as_deref().and_then(|w| std::path::absolute(w).ok()).and_then(|w| header::place(w.parent()?, Path::is_dir));
        let shown = header::beginning(job, |h| dir.as_deref().map_or_else(|| h.display().to_string(), |dir| way(dir, h)));
        (format!("/* Functions whose bodies are in a header, as functions that a linker finds. Made by `opc bind`. */\n{shown}\n{}\n", w.wrappers.join("\n")), w.wrappers.len())
    });
    Ok(Bound { text, left_out: w.left_out.into_iter().collect(), wrappers })
}

/// The way from a directory to a file, as `#include` takes it.
fn way(from: &Path, to: &Path) -> String {
    let (a, b): (Vec<Component>, Vec<Component>) = (from.components().collect(), to.components().collect());
    let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    // Without a directory in common the whole path is clearer.
    if b[..same].iter().all(|c| !matches!(c, Component::Normal(_))) {
        return to.display().to_string();
    }
    let down = b[same..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
    std::iter::repeat_n("..".to_string(), a.len() - same).chain(down).collect::<Vec<_>>().join("/")
}

const MODULE: &str = "bindings";

/// The first type whose size, alignment or parts are not where C has them.
fn elsewhere(p: &Program, all: &[Laid]) -> Option<String> {
    let cx = &p.cx;
    let layouts = Layouts::new(cx);
    let right = |l: &Laid| {
        let (Res::Def(d), _) = cx.absolute(&[MODULE, &l.name])? else { return None };
        let own = layouts.of(cx.adt(d, Vec::new())).ok()?;
        let Shape::Parts(offsets) = &own.shape else { return None };
        let fields = cx.fields(d, 0, &[]);
        let at = |name: &str| fields.iter().position(|f| f.name == name).map(|i| offsets[i]);
        (own.size == l.size && own.align == l.align && l.parts.iter().all(|(name, offset)| at(name) == Some(*offset))).then_some(())
    };
    all.iter().find(|l| right(l).is_none()).map(|l| l.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_from_one_place_to_another() {
        for (from, to, want) in [
            ("/home/me/lib", "/home/me/lib/a.h", "a.h"),
            ("/home/me/lib/src", "/home/me/lib/include/a.h", "../include/a.h"),
            ("/home/me", "/home/me/lib/a.h", "lib/a.h"),
            ("/tmp", "/home/me/a.h", "/home/me/a.h"),
        ] {
            assert_eq!(way(Path::new(from), Path::new(to)), want);
        }
    }
}
