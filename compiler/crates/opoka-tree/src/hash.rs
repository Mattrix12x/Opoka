//! Declaration hashes (REP-15): BLAKE3-256 of the semantic encoding of a declaration, and of its
//! interface form. Comments, blank lines and spans never change a hash (REP-4).

use crate::{bin, field as f, Kind, Node, Value};

/// A BLAKE3-256 hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hash(pub [u8; 32]);

impl std::fmt::Display for Hash {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// The hash of a declaration's semantic encoding. Fails for trees with error nodes.
pub fn body_hash(decl: &Node) -> Result<Hash, String> {
    Ok(Hash(*blake3::hash(&bin::semantic(decl)?).as_bytes()))
}

/// The hash of a declaration's interface form: what its dependents can rely on.
pub fn interface_hash(decl: &Node) -> Result<Hash, String> {
    body_hash(&interface_form(decl))
}

/// The declaration without the bodies of functions, the values of statics and the bodies of
/// the members of impls and traits (REP-15). Contracts and the values of constants stay.
pub fn interface_form(decl: &Node) -> Node {
    let mut n = decl.clone();
    strip(&mut n);
    if let Some(members) = match n.kind {
        Kind::Impl => Some(f::IMPL_MEMBERS),
        Kind::Trait => Some(f::TRAIT_MEMBERS),
        _ => None,
    }
        && let Value::List(items) = &mut n.fields[members] {
            items.iter_mut().for_each(strip);
        }
    n
}

fn strip(n: &mut Node) {
    match n.kind {
        Kind::Fn => n.set(f::FN_BODY, Value::Absent),
        Kind::Static => n.set(f::STATIC_VALUE, Value::Absent),
        _ => {}
    }
}
