//! What everything is called in Opoka. Items have one name for the whole program, because the modules of a crate become one.
use crate::Sema;
use ra_ap_hir::{Adt, HasVisibility, Module, ModuleDef, StructKind};
use ra_ap_ide_db::RootDatabase;
use std::collections::{HashMap, HashSet};

const KEYWORDS: &[&str] = &[
    "fn", "struct", "enum", "union", "trait", "impl", "type", "const", "static", "use", "as", "extern", "pub", "internal", "linear", "ref", "fails", "effects", "effect", "in", "safety",
    "requires", "ensures", "unsafe", "dyn", "mut", "self", "Self", "let", "var", "if", "else", "match", "for", "while", "loop", "label", "break", "continue", "return", "fail", "defer", "asm",
    "and", "or", "not", "try", "await", "orelse", "catch", "true", "false", "is", "todo", "never", "trap", "assert",
];

pub fn word(name: &str) -> String {
    let name = name.strip_prefix("r#").unwrap_or(name);
    if KEYWORDS.contains(&name) { format!("{name}_") } else { name.to_string() }
}

/// The module that a crate becomes. `asm` is a word of the language.
pub fn module(krate: &str) -> &str {
    if krate == "asm" { "assembly" } else { krate }
}

/// `NoReturn` as `no_return`.
pub fn snake(name: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            let starts = i > 0 && (!chars[i - 1].is_ascii_uppercase() || chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase()));
            if starts && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(*c);
        }
    }
    word(&out)
}

fn camel(name: &str) -> String {
    name.split('_').map(|w| w[..1].to_uppercase() + &w[1..]).collect()
}

/// Items that are declared in functions.
fn inside(m: Module, sema: &Sema) -> Vec<ModuleDef> {
    use ra_ap_syntax::ast::{self, AstNode};
    let node = sema.module_definition_node(m).value;
    let mut out = Vec::new();
    for d in node.descendants().filter(|d| d.parent().is_some_and(|p| p.kind() == ra_ap_syntax::SyntaxKind::STMT_LIST)).filter_map(ast::Item::cast) {
        // A module of tests has nothing to say.
        if d.syntax().ancestors().filter_map(ast::Module::cast).any(|x| x.item_list().is_some() && x.syntax() != &node && !x.syntax().text_range().contains_range(node.text_range())) {
            continue;
        }
        out.extend(match &d {
            ast::Item::Fn(x) => sema.to_def(x).map(ModuleDef::from),
            ast::Item::Struct(x) => sema.to_def(x).map(ModuleDef::from),
            ast::Item::Enum(x) => sema.to_def(x).map(ModuleDef::from),
            ast::Item::Const(x) => sema.to_def(x).map(ModuleDef::from),
            ast::Item::Static(x) => sema.to_def(x).map(ModuleDef::from),
            ast::Item::TypeAlias(x) => sema.to_def(x).map(ModuleDef::from),
            _ => None,
        });
    }
    out
}

#[derive(Default)]
pub struct Names {
    /// The name of each item, and the module that has it.
    items: HashMap<ModuleDef, (String, String)>,
    /// All names of items, which no variable may have.
    pub all: HashSet<String>,
}

impl Names {
    pub fn new(db: &RootDatabase, sema: &Sema, crates: &[(String, Vec<Module>)]) -> Names {
        let mut taken: HashSet<String> = ["Vec", "String", "Box", "Option", "Result", "Span", "SpanMut", "Copy", "Clone", "PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Format", "Default", "Drop", "Iterator", "Rc", "Weak", "Cell", "RefCell", "Ordering", "HashMap", "HashSet", "BTreeMap", "BTreeSet", "Formatter", "Range", "Args", "Lines", "Chars", "CharIndices", "IntoIter", "Items", "Peekable", "Reverse", "Ptr", "VecDeque", "BinaryHeap", "OnceCell", "Ref", "RefMut", "support", "core", "alloc", "std", "unicode", "io"].iter().map(|s| s.to_string()).collect();
        let mut items = HashMap::new();
        for (krate, modules) in crates {
            for m in modules {
                let mut all = m.declarations(db);
                all.extend(inside(*m, sema));
                for def in all {
                    let Some(name) = def.name(db) else { continue };
                    if matches!(def, ModuleDef::Module(_) | ModuleDef::Macro(_) | ModuleDef::EnumVariant(_)) {
                        continue;
                    }
                    let is_type = matches!(def, ModuleDef::Adt(_) | ModuleDef::Trait(_) | ModuleDef::TypeAlias(_));
                    let is_const = matches!(def, ModuleDef::Const(_) | ModuleDef::Static(_));
                    let base = word(name.as_str());
                    let owner = m.name(db).map_or(krate.clone(), |n| n.as_str().to_string());
                    let with = |o: &str| if is_type { camel(o) + &base } else if is_const { format!("{}_{base}", o.to_uppercase()) } else { format!("{o}_{base}") };
                    let mut own = base.clone();
                    for next in [with(&owner), with(&format!("{krate}_{owner}")), format!("{base}2"), format!("{base}3")] {
                        if !taken.contains(&own) {
                            break;
                        }
                        own = next;
                    }
                    taken.insert(own.clone());
                    items.insert(def, (krate.clone(), own));
                }
            }
        }
        Names { items, all: taken }
    }
    pub fn get(&self, def: &ModuleDef) -> Option<&(String, String)> {
        self.items.get(def)
    }
}

impl crate::Port<'_> {
    /// The name of an item where it is used, which needs an import if another module has it.
    pub fn item(&self, def: impl Into<ModuleDef>) -> Option<String> {
        let def = def.into();
        let (krate, name) = self.names.get(&def)?;
        if *krate != *self.here.borrow() {
            self.uses.borrow_mut().insert(format!("opc.{}.{name}", module(krate)));
        }
        Some(name.clone())
    }
    pub fn is_ours(&self, adt: Adt) -> bool {
        self.names.get(&adt.into()).is_some()
    }
    /// The name of a field, whose number is its name in a struct of Rust without names.
    pub fn field(&self, f: ra_ap_hir::Field) -> String {
        let n = f.name(self.db);
        let n = n.as_str();
        if n.starts_with(|c: char| c.is_ascii_digit()) { format!("n{n}") } else { word(n) }
    }
    pub fn is_tuple_like(&self, v: ra_ap_hir::Variant) -> bool {
        let kind = match v {
            ra_ap_hir::Variant::Struct(s) => s.kind(self.db),
            ra_ap_hir::Variant::EnumVariant(e) => e.kind(self.db),
            ra_ap_hir::Variant::Union(_) => StructKind::Record,
        };
        kind == StructKind::Tuple
    }
    pub fn _is_public(&self, m: ModuleDef) -> bool {
        matches!(m.visibility(self.db), ra_ap_hir::Visibility::Public)
    }
}
