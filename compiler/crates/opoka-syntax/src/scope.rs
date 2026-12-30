//! What the tree alone says about the variables of a function: where a name is used, and what follows from that for a
//! fix that renames a variable or lets a closure capture one.

use crate::lexer::Token;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_tree::{field as f, Kind as K, Node};

/// The names that an expression or a statement uses, and whether something is assigned to them or they are lent
/// with `&mut`. What is behind a borrow can change without the variable that holds the borrow.
pub fn uses<'t>(n: &'t Node, changed: bool, out: &mut Vec<(&'t Node, &'t str, bool)>) {
    let name = match n.kind {
        K::Name => n.text(f::NAME_NAME),
        K::Capture => n.text(f::CAPTURE_NAME),
        _ => None,
    };
    if let Some(name) = name {
        out.push((n, name, changed || n.kind == K::Capture && n.word(f::CAPTURE_MODE) == Some("ref_mut")));
    }
    for c in n.children() {
        let through = match n.kind {
            K::Assign => n.node(f::ASSIGN_PLACE).is_some_and(|p| std::ptr::eq(p, c)),
            K::Unary => n.word(f::UNARY_OP) == Some("ref_mut"),
            K::Dot => changed,
            K::Index => changed && n.node(f::INDEX_BASE).is_some_and(|b| std::ptr::eq(b, c)),
            _ => false,
        };
        uses(c, through, out);
    }
}

/// The name that a node itself gives to a new variable.
fn binds(n: &Node) -> Option<&str> {
    match n.kind {
        K::PatBind => n.text(f::PAT_BIND_NAME),
        K::Var => n.text(f::VAR_NAME),
        K::Param => n.text(f::PARAM_NAME),
        K::Catch => n.text(f::CATCH_BINDER),
        _ => None,
    }
}

/// The node that gives this name to a new variable, in a pattern or by itself. In `Port(level: level)` it is the second word.
pub fn binding<'t>(binder: &'t Node, name: &str) -> Option<&'t Node> {
    if binds(binder) == Some(name) { Some(binder) } else { binder.children().find_map(|c| binding(c, name)) }
}

/// The nodes in which the variable that `binder` declares can be used. A pattern stands for each of its names.
fn reach<'t>(n: &'t Node, binder: &Node) -> Option<Vec<&'t Node>> {
    let is = |x: Option<&Node>| x.is_some_and(|x| std::ptr::eq(x, binder));
    match n.kind {
        K::Block => {
            let stmts = n.list(f::BLOCK_STMTS);
            if let Some(i) = stmts.iter().position(|s| is(Some(s)) || s.kind == K::Let && is(s.node(f::LET_PATTERN))) {
                return Some(stmts[i + 1..].iter().collect());
            }
        }
        K::Arm if is(n.node(f::ARM_PATTERN)) => return Some(n.node(f::ARM_GUARD).into_iter().chain(n.node(f::ARM_BODY)).collect()),
        K::For if is(n.node(f::FOR_PATTERN)) => return Some(n.node(f::FOR_BODY).into_iter().collect()),
        K::Catch if is(Some(n)) => return Some(n.node(f::CATCH_HANDLER).into_iter().collect()),
        K::Closure if n.list(f::CLOSURE_PARAMS).iter().any(|p| is(Some(p))) => return Some(n.node(f::CLOSURE_BODY).into_iter().collect()),
        _ => {}
    }
    n.children().find_map(|c| reach(c, binder))
}

fn any(n: &Node, test: &mut dyn FnMut(&Node) -> bool) -> bool {
    test(n) || n.children().any(|c| any(c, test))
}

/// Gives a new variable another name, here and where it is used, because the name is taken (MOD-8). Every use after
/// the declaration means the new variable, as in the languages that allow this.
pub fn renamed(function: &Node, binder: &Node, name: &str, tokens: &[Token]) -> Option<Fix> {
    let within = reach(function, binder)?;
    // One that is declared further inside has to be renamed first.
    if within.iter().any(|x| any(x, &mut |x| binds(x) == Some(name))) {
        return None;
    }
    let taken = |new: &str| any(function, &mut |x| binds(x) == Some(new) || x.kind == K::Name && x.text(f::NAME_NAME) == Some(new));
    let new = (2..).map(|i| format!("{name}{i}")).find(|x| !taken(x))?;
    let token = |n: &Node| {
        let (start, end) = (n.span.start as usize, n.span.end as usize);
        let first = tokens.partition_point(|t| t.start < start);
        tokens[first..].iter().take_while(|t| t.start < end).find(|t| t.text == name).map(|t| (t.start, t.end))
    };
    let declared = if binder.kind == K::Catch {
        let handler = binder.node(f::CATCH_HANDLER)?.span.start as usize;
        tokens[..tokens.partition_point(|t| t.start < handler)].iter().rev().find(|t| t.text == name).map(|t| (t.start, t.end))?
    } else {
        token(binding(binder, name)?)?
    };
    // `A.x(n) | B.y(n)` and a pattern that has the name twice declare it in several places.
    let mut times = 0;
    any(binder, &mut |x| {
        times += (x.kind == K::PatBind && binds(x) == Some(name)) as usize;
        false
    });
    if times > 1 {
        return None;
    }
    let mut used = Vec::new();
    within.iter().for_each(|x| uses(x, false, &mut used));
    let mut places = vec![declared];
    for (n, ..) in used.iter().filter(|u| u.1 == name) {
        places.push(token(n)?);
    }
    places.sort_unstable();
    places.dedup();
    let replace = places.into_iter().map(|(start, end)| Replacement { start, end, text: new.clone() }).collect();
    Some(Fix { title: format!("name the new one `{new}`"), grade: Grade::Auto, replace })
}

/// Whether values with this type, as it is written, are copied: numbers, `str`, borrows and views.
fn is_copied(t: &Node) -> bool {
    match t.kind {
        K::TypeRef => !t.flag(f::TYPE_REF_MUT),
        K::TypeStatic => true,
        K::TypePath => {
            let segments = t.list(f::TYPE_PATH_SEGMENTS);
            let name = segments.last().and_then(|s| s.text(f::SEGMENT_NAME)).unwrap_or("");
            segments.len() == 1 && (crate::tree::NUMBERS.contains(&name) || matches!(name, "bool" | "str" | "Span" | "Ptr" | "PtrMut"))
        }
        _ => false,
    }
}

/// How a closure should capture a variable that it uses and does not list (SYN-37): `x`, `&x` or `&mut x`.
pub fn captured(function: &Node, closure: &Node, name: &str, changed: bool) -> String {
    if changed {
        return format!("&mut {name}");
    }
    // Where the variable is declared, and its type if that is written.
    let mut declared = (function.span, false);
    any(function, &mut |n| {
        let (binds_it, ty) = match n.kind {
            K::Let => (n.node(f::LET_PATTERN).is_some_and(|p| any(p, &mut |p| binds(p) == Some(name))), n.node(f::LET_TYPE).filter(|_| n.node(f::LET_PATTERN).is_some_and(|p| p.kind == K::PatBind))),
            K::Var => (binds(n) == Some(name), n.node(f::VAR_TYPE)),
            K::Param => (binds(n) == Some(name), n.node(f::PARAM_TYPE)),
            K::PatBind => (binds(n) == Some(name), None),
            _ => (false, None),
        };
        // The `let` that holds a pattern has been seen before it, and knows more.
        let held = n.kind == K::PatBind && n.span.start < declared.0.end && declared.0 != function.span;
        if binds_it && n.span.end <= closure.span.start && !held {
            declared = (n.span, ty.is_some_and(is_copied));
        }
        false
    });
    let mut all = Vec::new();
    uses(function, false, &mut all);
    // What stands before the closure in a loop comes after it in the next round.
    let mut again = closure.span.end;
    any(function, &mut |n| {
        if matches!(n.kind, K::For | K::While | K::Loop) && n.span.start > declared.0.start && n.span.start < closure.span.start && n.span.end >= closure.span.end {
            again = again.min(n.span.start);
        }
        false
    });
    let later = |u: &&(&Node, &str, bool)| u.1 == name && u.0.span.start >= again && !(u.0.span.start >= closure.span.start && u.0.span.end <= closure.span.end);
    let changes = all.iter().filter(later).any(|u| u.2);
    let used = all.iter().any(|u| later(&u)) || again < closure.span.end;
    if if declared.1 { changes } else { used } { format!("&{name}") } else { name.to_string() }
}
