//! Types of C, read from the way Clang writes them: `const struct node *(*)(void *, int)`.

/// A type of C, as far as Opoka has something for it.
#[derive(Clone, PartialEq, Debug)]
pub enum C {
    Void,
    /// A number, by Opoka's name for it, such as `c.Int`.
    Number(&'static str),
    /// A struct, a union or an enum by its name with that word before it, or something with the name of a typedef.
    Named(String),
    Pointer {
        to: Box<C>,
        /// Nothing is written through it.
        fixed: bool,
    },
    /// Without a length, it is the open end of a struct.
    Array(Box<C>, Option<u64>),
    Function(Box<Function>),
    /// Something that Opoka has no type for.
    Other(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Function {
    pub ret: C,
    pub params: Vec<C>,
    pub variadic: bool,
}

/// Reads a type.
pub fn read(text: &str) -> C {
    let tokens = tokens(text);
    let mut p = Parser { tokens: &tokens, at: 0 };
    let t = p.whole();
    match t {
        Some(t) if p.at == tokens.len() => t,
        _ => C::Other(text.into()),
    }
}

/// Words, numbers and signs. Where something without a name stands in brackets, as in `struct (unnamed at a.h:1:2)`,
/// all of that is one word.
fn tokens(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        let Some(c) = rest.chars().next() else { return out };
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
        let mut n = if word(c) { rest.find(|c| !word(c)).unwrap_or(rest.len()) } else if rest.starts_with("...") { 3 } else { c.len_utf8() };
        if matches!(&rest[..n], "struct" | "union" | "enum") {
            // The name belongs to the word. It has parts if the type is inside another one.
            let mut end = n + rest[n..].len() - rest[n..].trim_start().len();
            loop {
                let more = &rest[end..];
                if more.starts_with('(') {
                    end += closing(more);
                } else {
                    end += more.find(|c| !word(c)).unwrap_or(more.len());
                }
                if !rest[end..].starts_with("::") {
                    break;
                }
                end += 2;
            }
            n = end;
        }
        out.push(rest[..n].to_string());
        rest = &rest[n..];
    }
}

/// Behind the bracket that closes the first one.
fn closing(text: &str) -> usize {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        depth += (c == '(') as i32 - (c == ')') as i32;
        if depth == 0 {
            return i + 1;
        }
    }
    text.len()
}

struct Parser<'t> {
    tokens: &'t [String],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> &str {
        self.tokens.get(self.at).map_or("", |t| t)
    }
    fn takes(&mut self, sign: &str) -> bool {
        let yes = self.peek() == sign;
        self.at += yes as usize;
        yes
    }
    /// Words that change nothing for Opoka. The answer says whether `const` was among them.
    fn qualifiers(&mut self) -> bool {
        let mut fixed = false;
        loop {
            match self.peek() {
                "const" => fixed = true,
                "volatile" | "restrict" | "__restrict" | "_Nonnull" | "_Nullable" | "_Null_unspecified" => {}
                _ => return fixed,
            }
            self.at += 1;
        }
    }

    fn whole(&mut self) -> Option<C> {
        let (base, fixed) = self.base()?;
        self.declarator(base, fixed)
    }

    /// What stands before the signs, and whether it is `const`.
    fn base(&mut self) -> Option<(C, bool)> {
        let mut fixed = self.qualifiers();
        if self.takes("_Atomic") {
            // It lies in memory like the type itself.
            if !self.takes("(") {
                return None;
            }
            let t = self.whole()?;
            return self.takes(")").then_some((t, fixed));
        }
        let (mut words, mut named): (Vec<&str>, Option<C>) = (Vec::new(), None);
        loop {
            let w = self.tokens.get(self.at).map_or("", |t| t.as_str());
            match w {
                "signed" | "unsigned" | "short" | "long" | "int" | "char" | "float" | "double" | "void" | "_Bool" | "bool" | "__int128" | "_Complex" | "_Float16" | "__float128" => words.push(w),
                "const" | "volatile" => fixed |= w == "const",
                _ if words.is_empty() && named.is_none() && w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => named = Some(C::Named(w.into())),
                _ => break,
            }
            self.at += 1;
        }
        let t = named.or_else(|| (!words.is_empty()).then(|| basic(&words)))?;
        Some((t, fixed))
    }

    /// Pointers, arrays and functions around a type. `fixed` says whether the type itself is `const`.
    fn declarator(&mut self, mut t: C, mut fixed: bool) -> Option<C> {
        while self.takes("*") {
            t = C::Pointer { to: Box::new(t), fixed };
            fixed = self.qualifiers();
        }
        // `(*)`, `(**)[4]` or `(*(*)(int))`: what stands in the brackets goes around what comes behind them.
        let inner = self.peek() == "(" && matches!(self.tokens.get(self.at + 1).map(String::as_str), Some("*" | "(" | "["));
        if !inner {
            return self.suffixes(t);
        }
        let open = self.at;
        let mut depth = 0;
        let close = (open..self.tokens.len()).find(|&i| {
            depth += (self.tokens[i] == "(") as i32 - (self.tokens[i] == ")") as i32;
            depth == 0
        })?;
        self.at = close + 1;
        let t = self.suffixes(t)?;
        let mut p = Parser { tokens: &self.tokens[open + 1..close], at: 0 };
        let t = p.declarator(t, false)?;
        (p.at == p.tokens.len()).then_some(t)
    }

    fn suffixes(&mut self, t: C) -> Option<C> {
        if self.takes("(") {
            let mut f = Function { ret: t, params: Vec::new(), variadic: false };
            while !self.takes(")") {
                if self.takes("...") {
                    f.variadic = true;
                } else {
                    f.params.push(self.whole()?);
                }
                if !self.takes(",") && self.peek() != ")" {
                    return None;
                }
            }
            if f.params == [C::Void] {
                f.params.clear();
            }
            // Other attributes here say that it is called in another way.
            while self.takes("__attribute__") {
                if !["(", "(", "noreturn", ")", ")"].iter().all(|sign| self.takes(sign)) {
                    return None;
                }
            }
            return Some(C::Function(Box::new(f)));
        }
        let mut lengths = Vec::new();
        while self.takes("[") {
            lengths.push(self.peek().parse().ok());
            self.at += lengths[lengths.len() - 1].is_some() as usize;
            if !self.takes("]") {
                return None;
            }
        }
        Some(lengths.into_iter().rev().fold(t, |t, n| C::Array(Box::new(t), n)))
    }
}

fn basic(words: &[&str]) -> C {
    let has = |w: &str| words.contains(&w);
    let long = words.iter().filter(|w| **w == "long").count();
    C::Number(match () {
        _ if has("_Complex") || has("_Float16") || has("__float128") || has("double") && long > 0 => return C::Other(words.join(" ")),
        _ if has("void") => return C::Void,
        _ if has("_Bool") || has("bool") => "bool",
        _ if has("float") => "f32",
        _ if has("double") => "f64",
        _ if has("__int128") => if has("unsigned") { "u128" } else { "i128" },
        _ if has("char") && has("signed") => "c.SChar",
        _ if has("char") => if has("unsigned") { "c.UChar" } else { "c.Char" },
        _ if has("short") => if has("unsigned") { "c.UShort" } else { "c.Short" },
        _ if long == 2 => if has("unsigned") { "c.ULongLong" } else { "c.LongLong" },
        _ if long == 1 => if has("unsigned") { "c.ULong" } else { "c.Long" },
        _ => if has("unsigned") { "c.UInt" } else { "c.Int" },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointer(to: C, fixed: bool) -> C {
        C::Pointer { to: Box::new(to), fixed }
    }

    #[test]
    fn types_as_clang_writes_them() {
        let (int, char_) = (C::Number("c.Int"), C::Number("c.Char"));
        let named = |n: &str| C::Named(n.into());
        let function = |ret: C, params: Vec<C>, variadic: bool| C::Function(Box::new(Function { ret, params, variadic }));
        for (text, want) in [
            ("int", int.clone()),
            ("unsigned long long", C::Number("c.ULongLong")),
            ("const char *", pointer(char_.clone(), true)),
            ("char *const", pointer(char_.clone(), false)),
            ("const char *const *restrict", pointer(pointer(char_.clone(), true), true)),
            ("char *const *", pointer(pointer(char_.clone(), false), true)),
            ("char[16]", C::Array(Box::new(char_.clone()), Some(16))),
            ("int[2][3]", C::Array(Box::new(C::Array(Box::new(int.clone()), Some(3))), Some(2))),
            ("char[]", C::Array(Box::new(char_.clone()), None)),
            ("int (const char *, size_t, ...)", function(int.clone(), vec![pointer(char_.clone(), true), named("size_t")], true)),
            ("void (void)", function(C::Void, vec![], false)),
            ("void (int) __attribute__((noreturn))", function(C::Void, vec![int.clone()], false)),
            ("void (int) __attribute__((ms_abi))", C::Other("void (int) __attribute__((ms_abi))".into())),
            ("int (*)(void *, int)", pointer(function(int.clone(), vec![pointer(C::Void, false), int.clone()], false), false)),
            ("void (*(*)(int))(void)", pointer(function(pointer(function(C::Void, vec![], false), false), vec![int.clone()], false), false)),
            ("int (*[4])(void)", C::Array(Box::new(pointer(function(int.clone(), vec![], false), false)), Some(4))),
            ("int (*)[4]", pointer(C::Array(Box::new(int.clone()), Some(4)), false)),
            ("const struct node *", pointer(named("struct node"), true)),
            ("struct outer::(unnamed at a.h:14:51)[2]", C::Array(Box::new(named("struct outer::(unnamed at a.h:14:51)")), Some(2))),
            ("struct (unnamed struct at /usr/a (b)/x.h:1:2) *", pointer(named("struct (unnamed struct at /usr/a (b)/x.h:1:2)"), false)),
            ("_Atomic(int) *", pointer(int.clone(), false)),
            ("long double", C::Other("long double".into())),
            ("int __attribute__((vector_size(16)))", C::Other("int __attribute__((vector_size(16)))".into())),
        ] {
            assert_eq!(read(text), want, "{text}");
        }
    }
}
