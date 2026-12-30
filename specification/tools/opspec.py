#!/usr/bin/env python3
"""opspec: checks the Opoka grammar and parses Opoka source with it.

Commands
  check              prove the grammar LL(1), lint it, check chapter 02's keyword table,
                     parse every example and reject every invalid example
  parse FILE...      parse files and report the first syntax error in each
  next FILE          treat FILE as an unfinished program: say whether it is a valid prefix
                     and list exactly which tokens may come next (principle P5)
  tokens FILE        print the token stream of a file
  keywords           print the keyword and punctuation sets derived from the grammar
  lark [--verify]    write grammar/opoka.lark; --verify parses the examples with Lark too

Only the standard library is needed, except `lark --verify` (pip install lark).
"""
import pathlib
import re
import sys

SPEC = pathlib.Path(__file__).resolve().parent.parent
GRAMMAR_FILE = SPEC / "grammar" / "opoka.ebnf"
LARK_FILE = SPEC / "grammar" / "opoka.lark"
EXAMPLES = SPEC / "examples"
LEXICAL_CHAPTER = SPEC / "02-lexical.md"

TOKEN_CLASSES = {"IDENT", "INT", "FLOAT", "STRING", "BYTESTRING", "CSTRING", "CHAR", "BYTE", "FSTRING_START",
                 "FSTRING_TEXT", "FSTRING_OPEN", "FSTRING_SPEC", "FSTRING_CLOSE",
                 "FSTRING_END", "EOF"}
EPS = None  # marker for the empty string in FIRST sets


class GrammarError(Exception):
    pass


# --------------------------------------------------------------------------- EBNF reader
def read_ebnf(text):
    """Return an ordered dict: rule name -> AST. AST nodes are tuples:
    ('seq', [..]) ('alt', [..]) ('opt', n) ('star', n) ('plus', n) ('t', text) ('nt', name)."""
    toks = []
    for lineno, line in enumerate(text.splitlines(), 1):
        line = line.split("#", 1)[0]  # the grammar has no '#' terminal
        for m in re.finditer(r"\s*(::=|'[^']*'|[A-Za-z_][A-Za-z0-9_]*|[;|()?*+]|\S)", line):
            tok = m.group(1)
            if tok.strip():
                toks.append((tok, lineno))
    pos = 0

    def peek():
        return toks[pos][0] if pos < len(toks) else None

    def take(expected=None):
        nonlocal pos
        if pos >= len(toks):
            raise GrammarError(f"unexpected end of grammar, expected {expected}")
        tok, line = toks[pos]
        if expected is not None and tok != expected:
            raise GrammarError(f"grammar line {line}: expected {expected!r}, found {tok!r}")
        pos += 1
        return tok

    def alt():
        options = [seq()]
        while peek() == "|":
            take("|")
            options.append(seq())
        return options[0] if len(options) == 1 else ("alt", options)

    def seq():
        items = []
        while peek() not in (None, "|", ")", ";"):
            items.append(postfix())
        if not items:
            line = toks[pos][1] if pos < len(toks) else "?"
            raise GrammarError(f"grammar line {line}: empty alternative (write x? instead)")
        return items[0] if len(items) == 1 else ("seq", items)

    def postfix():
        node = atom()
        while peek() in ("?", "*", "+"):
            node = ({"?": "opt", "*": "star", "+": "plus"}[take()], node)
        return node

    def atom():
        tok = take()
        if tok == "(":
            node = alt()
            take(")")
            return node
        if tok.startswith("'"):
            return ("t", tok[1:-1])
        if re.fullmatch(r"[A-Z][A-Z0-9_]*", tok):
            return ("t", tok)  # token class
        if re.fullmatch(r"[a-z][a-z0-9_]*", tok):
            return ("nt", tok)
        raise GrammarError(f"unexpected {tok!r} in grammar")

    rules = {}
    while pos < len(toks):
        name = take()
        if not re.fullmatch(r"[a-z][a-z0-9_]*", name):
            raise GrammarError(f"rule name expected, found {name!r}")
        take("::=")
        if name in rules:
            raise GrammarError(f"rule {name} defined twice")
        rules[name] = alt()
        take(";")
    return rules


# --------------------------------------------------------------------------- BNF and LL(1)
class Grammar:
    def __init__(self, rules, start="file"):
        self.rules = rules
        self.start = start
        self.prods = {}      # nonterminal -> list of productions (lists of ('t'|'nt', name))
        self.origin = {}     # helper nonterminal -> source rule
        self._n = 0
        for name, node in rules.items():
            self.origin[name] = name
            options = node[1] if node[0] == "alt" else [node]
            self.prods[name] = [self._lower(o, name) for o in options]
        self._analyse()

    def _fresh(self, rule):
        self._n += 1
        name = f"{rule}#{self._n}"
        self.origin[name] = rule
        return name

    def _lower(self, node, rule):
        kind = node[0]
        if kind in ("t", "nt"):
            return [node]
        if kind == "seq":
            out = []
            for child in node[1]:
                out += self._lower(child, rule)
            return out
        if kind == "alt":
            n = self._fresh(rule)
            self.prods[n] = [self._lower(o, rule) for o in node[1]]
            return [("nt", n)]
        if kind == "opt":
            n = self._fresh(rule)
            self.prods[n] = [self._lower(node[1], rule), []]
            return [("nt", n)]
        if kind == "star":
            n = self._fresh(rule)
            self.prods[n] = [self._lower(node[1], rule) + [("nt", n)], []]
            return [("nt", n)]
        if kind == "plus":
            # x+ is lowered as  n ::= x tail ;  tail ::= n | ε  so that it stays LL(1)
            n = self._fresh(rule)
            body = self._lower(node[1], rule)
            tail = self._fresh(rule)
            self.prods[n] = [body + [("nt", tail)]]
            self.prods[tail] = [[("nt", n)], []]
            return [("nt", n)]
        raise AssertionError(kind)

    def terminals(self):
        return {s[1] for ps in self.prods.values() for p in ps for s in p if s[0] == "t"}

    def _first_of_seq(self, seq):
        out = set()
        for kind, name in seq:
            if kind == "t":
                out.add(name)
                return out
            out |= self.first[name] - {EPS}
            if EPS not in self.first[name]:
                return out
        out.add(EPS)
        return out

    def _analyse(self):
        self.first = {n: set() for n in self.prods}
        changed = True
        while changed:
            changed = False
            for n, ps in self.prods.items():
                for p in ps:
                    f = self._first_of_seq(p)
                    if not f <= self.first[n]:
                        self.first[n] |= f
                        changed = True
        # Any phrase may end the input when it is parsed on its own, as the new text of an edit
        # is (REP-16), so EOF follows every nonterminal. EOF starts no production, so this adds
        # no conflicts; and a whole file never reaches these entries before its final EOF.
        self.follow = {n: {"EOF"} for n in self.prods}
        changed = True
        while changed:
            changed = False
            for n, ps in self.prods.items():
                for p in ps:
                    for i, (kind, name) in enumerate(p):
                        if kind != "nt":
                            continue
                        f = self._first_of_seq(p[i + 1:])
                        add = (f - {EPS}) | (self.follow[n] if EPS in f else set())
                        if not add <= self.follow[name]:
                            self.follow[name] |= add
                            changed = True
        self.table = {}
        self.conflicts = []
        for n, ps in self.prods.items():
            for idx, p in enumerate(ps):
                f = self._first_of_seq(p)
                lookahead = (f - {EPS}) | (self.follow[n] if EPS in f else set())
                for t in lookahead:
                    key = (n, t)
                    if key in self.table and self.table[key] != idx:
                        self.conflicts.append((self.origin[n], t, n))
                    else:
                        self.table[key] = idx

    def lint(self):
        problems = []
        defined = set(self.rules)
        used = {s[1] for ps in self.prods.values() for p in ps for s in p if s[0] == "nt"}
        for name in sorted({self.origin.get(u, u) for u in used} - defined):
            problems.append(f"undefined nonterminal: {name}")
        reachable, todo = set(), [self.start]
        while todo:
            n = todo.pop()
            if n in reachable:
                continue
            reachable.add(n)
            todo += [s[1] for p in self.prods.get(n, []) for s in p if s[0] == "nt"]
        for name in self.rules:
            if name not in reachable:
                problems.append(f"unreachable rule: {name}")
        for t in sorted(self.terminals()):
            if re.fullmatch(r"[A-Z][A-Z0-9_]*", t) and t not in TOKEN_CLASSES:
                problems.append(f"unknown token class: {t}")
        return problems

    def parse(self, tokens):
        """LL(1) predictive parse. tokens: list of Token ending with EOF. Returns None or an error.

        The start rule itself ends in EOF, so no end-of-input sentinel is pushed here.
        An LL(1) parser may detect an error a few expansions late, after choosing empty
        productions by FOLLOW; the expected set is therefore computed from the stack as it
        stood when the failing token became the lookahead, which makes it exact."""
        stack = [("nt", self.start)]
        before = list(stack)
        i = depth = 0
        while stack:
            kind, name = stack.pop()
            tok = tokens[i]
            if kind == "t":
                if tok.kind == name:
                    depth += bracket(name)
                    if depth > MAX_BRACKETS:
                        return too_many_brackets(tok)
                    i += 1
                    before = list(stack)
                    continue
                return syntax_error(self, tokens, i, self.viable(before))
            idx = self.table.get((name, tok.kind))
            if idx is None:
                return syntax_error(self, tokens, i, self.viable(before))
            stack.extend(reversed(self.prods[name][idx]))
        if i < len(tokens):
            return syntax_error(self, tokens, i, ["EOF"])
        return None

    def accepts_next(self, stack, t):
        """Would the parser, in state `stack`, consume terminal t as the next token?"""
        stack = list(stack)
        while stack:
            kind, name = stack.pop()
            if kind == "t":
                return name == t
            idx = self.table.get((name, t))
            if idx is None:
                return False
            stack.extend(reversed(self.prods[name][idx]))
        return False

    def viable(self, stack):
        """The exact set of terminals that may come next in parser state `stack` (P5)."""
        return sorted(t for t in self.terminals() | {"EOF"} if self.accepts_next(stack, t))

    def next_after(self, tokens):
        """The exact set of terminals that may follow `tokens` (all but the final EOF), or an
        error string if they do not start any program (P5)."""
        stack = [("nt", self.start)]
        depth = 0
        for i, tok in enumerate(tokens[:-1]):
            before = list(stack)
            while True:
                kind, name = stack.pop()
                if kind == "t":
                    if tok.kind != name:
                        return syntax_error(self, tokens, i, self.viable(before))
                    depth += bracket(name)
                    if depth > MAX_BRACKETS:
                        return too_many_brackets(tok)
                    break
                idx = self.table.get((name, tok.kind))
                if idx is None:
                    return syntax_error(self, tokens, i, self.viable(before))
                stack.extend(reversed(self.prods[name][idx]))
        return [t for t in self.viable(stack) if depth + bracket(t) <= MAX_BRACKETS]


# The deepest that brackets may nest in a text (REP-20).
MAX_BRACKETS = 256


def bracket(kind):
    """How a token changes the depth of brackets."""
    if kind in ("(", "[", "{", "FSTRING_OPEN"):
        return 1
    return -1 if kind in (")", "]", "}", "FSTRING_CLOSE") else 0


def too_many_brackets(tok):
    return f"{tok.line}:{tok.col}: syntax error: brackets nest more than {MAX_BRACKETS} deep (REP-20)"


TOKEN_GROUPS = [
    ("an assignment operator", {"=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="}),
    ("a comparison", {"==", "!=", "<", "<=", ">", ">="}),
    ("an arithmetic operator", {"+", "-", "*", "/", "%"}),
    ("a bitwise operator", {"&", "|", "^", "<<", ">>"}),
]
# Nonterminals whose FIRST sets are summarised by name when every member is expected.
PHRASE_GROUPS = [("a statement", "stmt"), ("an item", "item"), ("an expression", "expr"),
                 ("a type", "type"), ("a pattern", "pattern")]


def describe_expected(g, expected):
    left, labels = set(expected), []
    for label, rule in PHRASE_GROUPS:
        members = g.first.get(rule, set()) - {EPS}
        if members and members <= left:
            labels.append(label)
            left -= members
    for label, members in TOKEN_GROUPS:
        if members <= left:
            labels.append(label)
            left -= members
    labels += [e if re.fullmatch(r"[A-Z_]+", e) else f"'{e}'" for e in sorted(left)]
    if not labels:
        return "nothing (the parser cannot continue)"
    return labels[0] if len(labels) == 1 else ", ".join(labels[:-1]) + " or " + labels[-1]


def syntax_error(g, tokens, i, expected):
    tok = tokens[i]
    found = "end of file" if tok.kind == "EOF" else f"'{tok.text}'"
    message = f"{tok.line}:{tok.col}: syntax error: unexpected {found}; expected " \
              f"{describe_expected(g, expected)}"
    hint = parse_hint(tokens, i, expected)
    return f"{message}\n  hint: {hint}" if hint else message


# Tokens that can end an operand; an operator right after one of these is in infix position.
OPERAND_END = {"IDENT", "INT", "FLOAT", "STRING", "BYTESTRING", "CSTRING", "CHAR", "BYTE", "FSTRING_END",
               "true", "false", "self", "Self", ")", "]"}
COMPARISON = {"==", "!=", "<", "<=", ">", ">="}
MIXING = {"&", "|", "^", "<<", ">>", "+", "-", "*", "/", "%"}


BITWISE = {"&", "|", "^", "<<", ">>"}


STOPS = {";", "{", "}", ",", "=", ":", "?", "=>", "and", "or", "not", "return", "if", "while",
         "in", "orelse", "catch", "is"}


def _stop_before(tokens, i):
    """The token kind that starts the operand containing position i at the same nesting level."""
    depth = 0
    for j in range(i - 1, -1, -1):
        k = tokens[j].kind
        if k in (")", "]"):
            depth += 1
        elif k in ("(", "["):
            if depth == 0:
                return k
            depth -= 1
        elif depth == 0 and k in STOPS:
            return k
    return None


def _earlier_op(tokens, i, ops):
    """True if an infix operator from `ops` precedes position i in the same expression and
    nesting level. An operator counts as infix only when it follows the end of an operand."""
    depth = 0
    for j in range(i - 1, -1, -1):
        k = tokens[j].kind
        if k in (")", "]"):
            depth += 1
        elif k in ("(", "["):
            if depth == 0:
                return False
            depth -= 1
        elif depth == 0:
            if k in ops and j > 0 and tokens[j - 1].kind in OPERAND_END:
                return True
            if k in STOPS:
                return False
    return False


# Words that start a declaration in other languages.
FOREIGN_ITEMS = {
    "class": "types are declared with `struct` or `enum`, and their methods in an `impl`",
    "interface": "an interface is declared with `trait`",
    "async": "a function that waits declares the effect `suspend`, as in `fn f() effects [suspend]`",
    "export": "what other languages call is marked, as in `@export(\"f\") pub extern \"c\" fn f(x: u32) -> u32 { .. }`",
    "public": "visibility is `pub`, `internal` or, with no modifier, private to the module",
    "private": "visibility is `pub`, `internal` or, with no modifier, private to the module",
    "mod": "each file is one module, named by its path, so no module is declared",
    "module": "each file is one module, named by its path, so no module is declared",
    "namespace": "each file is one module, named by its path, so no module is declared",
    "package": "each file is one module, named by its path, so no module is declared",
    "import": "names are imported one at a time, as in `use alloc.vec.Vec;`",
    "from": "names are imported one at a time, as in `use alloc.vec.Vec;`",
    "using": "names are imported one at a time, as in `use alloc.vec.Vec;`",
}
# Tokens that start an item and never a statement.
ITEM_ONLY = {"pub", "internal", "struct", "enum", "union", "trait", "impl", "use", "type",
             "extern", "linear", "ref", "@"}


def _starts_with(tokens, i, word):
    """True if the statement or item containing position i starts with `word`."""
    for j in range(i - 1, -1, -1):
        if tokens[j].kind == word:
            return True
        if tokens[j].kind in (";", "{", "}"):
            return False
    return False


def _in_cfg(tokens, i):
    """True inside the brackets of `@cfg(..)`."""
    for j in range(i - 1, 0, -1):
        if tokens[j].kind == "IDENT" and tokens[j].text == "cfg" and tokens[j - 1].kind == "@":
            return True
        if tokens[j].kind not in ("IDENT", "STRING", "INT", "(", ")", ",", "=", "==", "not"):
            return False
    return False


def _inside(tokens, i):
    """The innermost bracket that is open at position i, or None."""
    depth = 0
    for j in range(i - 1, -1, -1):
        if tokens[j].kind in (")", "]", "}"):
            depth += 1
        elif tokens[j].kind in ("(", "[", "{"):
            if depth == 0:
                return tokens[j].kind
            depth -= 1
    return None


def _function_type(tokens, i):
    """True in the parameters of a type of functions that stands in brackets: `f[fn(u32) -> u32]`."""
    j = next((j for j in range(i - 1, -1, -1) if tokens[j].kind == "("), 0)
    return j > 1 and tokens[j - 1].kind == "fn" and tokens[j - 2].kind in ("[", ",", "&")


def _holds_fields(tokens, i):
    """True if the brace at position i starts what Rust writes between the braces of a value."""
    kinds = [t.kind for t in tokens[i + 1:i + 3]]
    return kinds[:1] == ["}"] or kinds[:1] == ["IDENT"] and kinds[1:] in ([":"], [","], ["}"])


def _habit(tokens, i, expected):
    """Hints for whole constructs of other languages, by what the parser expected instead."""
    tok = tokens[i]
    pk = tokens[i - 1].kind if i > 0 else None
    before = tokens[i - 2].kind if i > 1 else None
    after = tokens[i + 1] if i + 1 < len(tokens) else tok
    word = tokens[i - 1].text if pk == "IDENT" else None
    # The previous token is a name that starts a statement.
    first = pk == "IDENT" and before in (";", "{", "}") and ";" in expected
    expression, statement, item = "FSTRING_START" in expected, "defer" in expected, "struct" in expected
    if tok.kind == "EOF" and "}" in expected:
        return "a `}` is missing"
    if statement and tok.kind in ITEM_ONLY:
        return "a `}` is probably missing before this item"
    if statement and tok.kind in ("const", "static"):
        return "constants and statics are declared outside functions; use `let` here"
    if item and tok.kind in ("let", "var"):
        return "a module's data is declared with `const` or `static`"
    if item and tok.kind == "IDENT" and tok.text in FOREIGN_ITEMS:
        return FOREIGN_ITEMS[tok.text]
    if tok.kind == "IDENT" and pk == "fn" and "[" in expected:
        return "functions are not declared inside functions; if this is a new item, a `}` is " \
               "missing before it"
    if tok.kind == "_" and statement:
        return "a value is discarded with `let _ = ..;`"
    if tok.kind == ":" and pk == "self" and ")" in expected and "and" not in expected:
        return "a receiver has no type; it is written `self`, `&self` or `&mut self`"
    if tok.kind == "." and after.kind == "IDENT" and (expression or {"_", "IDENT"} <= expected):
        return "a variant is written with its type, as in `Color.red`"
    if tok.kind == "_" and "IDENT" in expected and "self" in expected and not expression:
        return "a parameter has a name; one that is not used starts with `_`, as in `_x: u32`"
    if expression and (tok.kind == "%" and pk in ("+", "-", "*") or tok.kind in ("+", "-", "*") and pk == "&"):
        return "arithmetic that wraps around is a method, as in `a.wrapping_add(b)`"
    if tok.kind in ("+", "-", "*", "/", "%", "<<", ">>", "(") and "]" in expected and set(expected) <= {"]", ".", ","}:
        return "a calculation that says how many is in braces, as in `[u8; {N * 2}]`"
    # Behind a name in an expression, brackets hold what an index could be (SYN-36).
    signature = tok.kind in (")", ",") and ":" in expected or tok.kind == "]" and pk == ")" and "->" in expected
    capital = i > 1 and before == "IDENT" and tokens[i - 2].text[0].isupper()
    if expression and tok.text == "dyn" and pk == "&" or signature and _function_type(tokens, i) \
            or expression and tok.kind == "{" and pk == "[" and capital:
        return "in an expression, brackets hold plain types; give this one a name with " \
               "`type Name = ..;`, and write the name"
    if tok.kind == "]" and pk == "[" and before == "fn":
        return "a closure that takes nothing with it has no brackets, as in " \
               "`fn (x: u32) -> u32 { return x + 1; }`"
    if expression and tok.kind == "if":
        return "`if` is a statement and has no value; choose between values with `condition ? a : b`"
    operand = pk in ("if", "while", "in", "match") or pk == "(" and ")" in expected
    if expression and (tok.kind == "unsafe" or tok.kind in ("{", "loop", "while", "for") and not operand):
        return "a block has no value; declare a `var` before it and assign the variable inside"
    if tok.kind == ":" and "{" in expected and after.line > tok.line:
        return "a body is a block in braces, as in `if x { ... }`"
    if tok.kind == ":" and "->" in expected:
        return "the result type follows `->`, as in `fn f(x: u32) -> u32`"
    if tok.kind == "IDENT" and tok.text == "fails" and "fails" in expected \
            or pk == "fails" and tok.kind in ("(", "[", "&", "fn"):
        return "a function fails with a type that has a name, as in `fails ParseError`; put anything " \
               "else into a struct or an enum"
    if tok.kind in ("fails", "effects") and "{" in expected and _starts_with(tokens, i, "fn"):
        return "the parts of a signature come in this order: the parameters, `fails E`, " \
               "`effects [..]`, `-> T`"
    if tok.kind == "mut" and pk in ("(", ",") and "self" in expected and not expression:
        return "a parameter is not reassigned; copy it into a variable, as in `var n: u32 = count;`"
    if tok.kind == "mut" and pk == "static":
        return "a mutable static is declared with `static var`"
    if tok.kind == "(" and pk == "var":
        return "`var` declares one variable; write one for each, or take the parts with `let (a, b) = ..;`"
    if before == "struct" and tok.kind == "(":
        return "the fields of a struct are named, as in `struct Meters { value: f64 }`"
    if before == "struct" and tok.kind == ";":
        return "a struct without fields is written `struct Marker { }`"
    if tok.kind == "=" and {",", "}", "("} <= expected:
        return "a variant's number is written before it, as in `@discriminant(1)`"
    if tok.kind == "=" and {",", "}"} <= expected:
        return "a field has no default value; give it one where the value is constructed"
    if tok.kind == ";" and {",", "}"} <= expected and not expected & {"and", "_"}:
        return "fields are separated by `,`"
    if tok.kind == ";" and "," in expected and not expected & {")", "]"}:
        return "an arm that is an expression ends with `,`"
    if tok.kind == ";" and "=" in expected and _starts_with(tokens, i, "let"):
        return "a `let` has a value; a `var` may get its value later, as in `var x: u32;`"
    if tok.kind == "]" and ";" in expected and _inside(tokens, i) == "[":
        return "a view of a sequence is `Span[T]` or `SpanMut[T]`, and an array is `[T; N]`"
    if tok.kind == "impl" and "dyn" in expected:
        return "a parameter of any type with a trait is generic, as in `fn f[T: Shape](x: T)`"
    if first and word in ("throw", "raise"):
        return "a function fails with `fail e;`"
    if first and word == "assert":
        return "`assert` is a function, as in `assert(a == b);`"
    if first and (tok.kind == ":" or tok.kind == "IDENT" and after.kind in ("=", ";")):
        return "a variable is declared with `let` or `var`, as in `let x: i32 = 5;`"
    if word == "new" and tok.kind == "IDENT":
        return "there is no `new`; a value is constructed by its type, as in `Point(x: 1, y: 2)`"
    if tok.kind == "else" and ";" in expected:
        return "there is no `let .. else`; unwrap with `orelse`, as in " \
               "`let x: T = option orelse return;`"
    if tok.kind == "await" and pk == ".":
        return "`await` is a prefix, as in `await task`"
    if tok.kind == "->" and "and" in expected:
        return "members are reached with `.`, also through a borrow"
    if tok.kind == "=" and {"==", "{"} <= expected:
        return "an assignment is a statement; compare with `==`"
    if expression and (tok.kind in ("..", "..=") or pk in ("..", "..=")):
        return "a range has both ends, as in `0..n`"
    return None


def parse_hint(tokens, i, expected):
    """A repair hint for the foreign idioms of chapter 03 §'Foreign idioms', or None.

    Each rule fires only where the failing token cannot mean anything else in Opoka."""
    tok = tokens[i]
    prev = tokens[i - 1] if i > 0 else None
    pk = prev.kind if prev else None
    after_operand = pk in OPERAND_END
    if tok.kind == "not" and _in_cfg(tokens, i):
        return "the opposite of a predicate is `none(..)`, as in `@cfg(none(os(\"windows\")))`"
    if tok.kind in ("=", "==") and _in_cfg(tokens, i):
        return "a predicate takes its value in parentheses, as in `os(\"linux\")` and `arch(\"aarch64\")`"
    if tok.kind in ("and", "or") and _in_cfg(tokens, i):
        return "predicates are joined with `all(a, b)` and `any(a, b)`"
    named = i + 1 < len(tokens) and tokens[i + 1].kind in (":", ",", ")", "=", ".", "]", "+=", "-=") or pk in ("fn", "struct", "enum", "trait", "const", "static")
    if "IDENT" in expected and named and tok.kind == tok.text and tok.kind.isalpha() \
            and tok.kind not in ("self", "Self", "true", "false", "in", "mut"):
        return f"`{tok.kind}` is a reserved word, so nothing can have this name; choose another one"
    if pk == "?" and tok.kind in (";", ")", ",", "}", "]", "."):
        return "failures propagate with a `try` prefix, as in `try parse(x)`; `?` is only the conditional operator"
    if tok.kind in ("{", "*") and pk == "." and _starts_with(tokens, i, "use"):
        return "`use` imports one item; write one `use` for each, as in `use alloc.vec.Vec;`"
    if tok.kind == "{" and pk in ("IDENT", "Self") and "and" in expected and _holds_fields(tokens, i):
        return "values are constructed with named arguments, as in `Point(x: 1, y: 2)`"
    if tok.kind == "{" and pk == "IDENT" and {"(", "}"} <= set(expected):
        return "a variant's payload is written in parentheses, as in `circle(radius: f32)`"
    if tok.kind == ">" and pk == "IDENT" and i >= 2 and tokens[i - 2].kind == "<" \
            and tokens[i + 1].kind == "(":
        return "explicit type arguments are written in brackets, as in `max[i32](a, b)`"
    if tok.kind == "not" and pk == "is":
        return "the whole test is negated: write `not (x is Option.none)`"
    if tok.kind == "is" and _stop_before(tokens, i) == "not":
        return "`not` applies only to the operand after it; write `not (x is Option.none)`"
    if tok.kind in COMPARISON | {"..", "..="} and _stop_before(tokens, i) == "not":
        return "`not` applies only to the operand after it; write `not (a == b)`, or `a != b`"
    if tok.kind in COMPARISON | {"..", "..="} and _earlier_op(tokens, i, BITWISE):
        return "C and Rust read `a & b == c` in opposite ways, so Opoka requires parentheses: " \
               "`(a & b) == c`"
    if tok.kind in BITWISE and after_operand and _earlier_op(tokens, i, COMPARISON):
        return "a bitwise operand of a comparison needs parentheses: `x == (a & b)`"
    if tok.kind in COMPARISON and _earlier_op(tokens, i, COMPARISON):
        return "comparisons do not chain; write `a < b and b < c`"
    if tok.kind == "..." and pk in ("IDENT", ":"):
        return "what a variadic function of C takes besides has no name: " \
               "`fn printf(format: Ptr[u8], ...) -> i32;`"
    if tok.kind == "<" and (pk in ("impl", "fn") or pk == "IDENT"):
        return "generic parameters and type arguments are written in brackets, as in `Vec[u8]` " \
               "and `fn max[T: Ord](a: T, b: T) -> T`"
    if tok.kind in ("and", "or") and after_operand:
        return "`and` and `or` do not mix without parentheses; write `(a and b) or c`"
    if tok.kind == "not" and pk in COMPARISON:
        return "`not` as an operand of a comparison needs parentheses: write `a == (not b)`"
    if tok.kind in MIXING and after_operand and "and" in expected:
        return "bitwise operators and shifts do not mix with each other or with arithmetic " \
               "without parentheses; write `(a & b) | c` or `(a << 2) + 1`"
    if tok.kind == "|" and not after_operand:
        return "closures are written `fn [captures] (params) -> T { ... }`"
    if tok.kind == "as":
        return "`x as T` is short for `T.from(x)` and stands behind a value, as in `(a + b) as u64`"
    if pk == "let" and tok.kind == "mut":
        return "mutable bindings are declared with `var`, as in `var count: u32 = 0;`"
    if pk == "pub" and tok.kind == "(":
        return "visibility is `pub`, `internal` or, with no modifier, private to the module"
    if tok.kind == "IDENT" and tok.text == "where":
        return "bounds are written in the generic parameter list, as in `fn f[T: Ord](x: T)`"
    if tok.kind == "match":
        return "`match` gives a value only as an initialiser, an assigned value or a returned " \
               "value (SYN-20); bind it with `let` first"
    if pk == "." and i >= 2 and tokens[i - 2].kind == "INT" and tok.kind not in ("IDENT", "INT"):
        return "float literals have digits on both sides of the point, as in `1.0`"
    if pk == "unsafe" and tok.kind == "{":
        return "an unsafe block states why it is sound: `unsafe(\"reason\") { ... }`"
    if tok.kind == "{" and pk == "STRING" and i >= 3 and tokens[i - 2].kind == "extern" and tokens[i - 3].kind == "unsafe":
        return "a block of foreign declarations is not marked `unsafe`: each call of them is unsafe"
    if tok.kind == "impl" and pk == "unsafe":
        return "an unsafe implementation states why it is sound: `unsafe(\"reason\") impl ...`"
    if pk in ("if", "while") and tok.kind == "let":
        return f"Opoka has no `{pk} let`; use `match`, or `let x: T = value orelse ...;`"
    if tok.kind == "IDENT" and tok.text in ("def", "func", "function", "fun"):
        return "functions are declared with `fn`"
    if pk == "IDENT" and prev.text in ("elif", "elsif", "elseif"):
        return "write `else if`"
    for j in range(i - 1, max(i - 7, 0) - 1, -1):
        if tokens[j].kind == "in":
            break
        if tokens[j].kind == "for" and tokens[j + 1].kind == "(":
            return "`for` iterates over a range or a collection, as in `for i in 0..n { ... }`"
    if tok.kind == ";" and pk == "}" and ("defer" in expected or "struct" in expected):
        return "remove this `;`: items and block statements do not end with `;`"
    hint = _habit(tokens, i, set(expected))
    if hint:
        return hint
    if {";", "and"} <= set(expected) and tok.kind == "}":
        return "a block's last expression is not its value: return with `return expr;`, " \
               "or end the statement with `;`"
    if ";" in expected and prev is not None and tok.line > prev.line:
        return "a `;` is probably missing at the end of the previous line"
    return None


def load_grammar():
    return Grammar(read_ebnf(GRAMMAR_FILE.read_text(encoding="utf-8")))

# --------------------------------------------------------------------------- lexer
class Token:
    __slots__ = ("kind", "text", "line", "col")

    def __init__(self, kind, text, line, col):
        self.kind, self.text, self.line, self.col = kind, text, line, col

    def __repr__(self):
        return f"{self.line}:{self.col} {self.kind} {self.text!r}"


class LexError(Exception):
    def __init__(self, line, col, message):
        super().__init__(f"{line}:{col}: lexical error: {message}")


ESC = r"\\(?:[nrt0\\'\"]|x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]{1,6}\})"
RE_ESC = re.compile(ESC)
RE_WS = re.compile(r"[ \t]+")
RE_COMMENT = re.compile(r"//[^\n]*")
RE_IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
RE_FLOAT = re.compile(r"[0-9](?:_?[0-9])*\.[0-9](?:_?[0-9])*(?:[eE][+-]?[0-9]+)?(?:_f(?:32|64))?")
RE_INT = re.compile(r"(?:0x[0-9a-fA-F](?:_?[0-9a-fA-F])*|0o[0-7](?:_?[0-7])*|0b[01](?:_?[01])*"
                    r"|[0-9](?:_?[0-9])*)(?:_[iu](?:size|[0-9]+))?")
RE_CHAR = re.compile(r"'(?:[^'\\\n]|" + ESC + r")'")
# A string in single quotes, which no use of a lifetime looks like.
RE_QUOTED = re.compile(r"'[A-Za-z0-9_][A-Za-z0-9_ .!?-]*[A-Za-z0-9_.!?]'")
RE_STRING = re.compile(r'"(?:[^"\\\n]|' + ESC + r')*"')
# Byte strings hold bytes, not characters: printable ASCII and byte escapes, no `\u{...}`.
ESC_BYTE = r"\\(?:[nrt0\\'\"]|x[0-9a-fA-F]{2})"
RE_BYTES = re.compile(r'b"(?:[ !#-\[\]-~]|' + ESC_BYTE + r')*"')
RE_BYTE = re.compile(r"b'(?:[ -&(-\[\]-~]|" + ESC_BYTE + r")'")
# A string for C. It ends at its first zero, so there is none in it; one is added behind it (LEX-22).
RE_CSTRING = re.compile("c" + RE_STRING.pattern)
RE_ZERO = re.compile(r"(?:[^\\]|\\[^0xu]|\\x(?!00)|\\u(?!\{0+\}))*(?:\\0|\\x00|\\u\{0+\})")
RE_SPEC = re.compile(r':[^}"\n]*')
# C0 controls except tab and LF, DEL, C1 controls, and the Unicode bidirectional and
# directional-mark characters used in "Trojan Source" attacks (CVE-2021-42574).
RE_HIDDEN = re.compile("[\x00-\x08\x0b-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]")

# Spellings from other languages that Opoka rejects at the lexical level, with the fix.
FOREIGN = {
    "&&": "Opoka writes logical and as `and`",
    "||": "Opoka writes logical or as `or`",
    "::": "Opoka paths use `.`, as in `core.mem.Span`",
    "!": "Opoka writes negation as `not` and has no macros (`name!`)",
    "#": "Opoka attributes are written `@name`, and comments `// text`",
    "$": "`$` is not used in Opoka",
    "/*": "Opoka has only line comments (`//`); to divide by a dereference write `a / *p`",
    "++": "Opoka has no increment operator; write `x += 1`",
    "--": "Opoka has no decrement operator; write `x -= 1` (and `a - -b` for a negated operand)",
}


# Words that are keywords only where their construct can stand (LEX-9).
CONTEXTUAL = {"union", "var", "is", "label", "effects", "fails", "safety", "requires", "ensures", "internal", "linear"}


class Lexer:
    def __init__(self, keywords, punct):
        self.keywords = keywords
        self.symbols = sorted(set(punct) | set(FOREIGN), key=len, reverse=True)

    def lex(self, text):
        self.text, self.tokens = text, []
        self.starts = [0] + [m.end() for m in re.finditer("\n", text)]
        i, n = 0, len(text)
        while i < n:
            i = self._step(i, in_interp=False)
        self._add("EOF", "", n)
        return self.tokens

    def _pos(self, i):
        import bisect
        line = bisect.bisect_right(self.starts, i) - 1
        return line + 1, i - self.starts[line] + 1

    def _err(self, i, message):
        raise LexError(*self._pos(i), message)

    def _is_name(self, word, end):
        """Whether a word of the keyword table is an ordinary name here (LEX-9)."""
        # After `.` and `fn` there is always a name.
        named = bool(self.tokens) and self.tokens[-1].kind in (".", "fn")
        rest = self.text[end:].lstrip(" \t\n")
        after = re.match(r"[A-Za-z0-9_]*", rest).group()
        if word in ("union", "var", "is"):
            return named
        if word == "label":
            return named or not after or after in self.keywords
        # An expression after `requires` and `ensures` can start with these.
        starts = word in ("requires", "ensures") and rest[:1] in ("-", "*", "&")
        return named or after in ("and", "or", "orelse", "catch", "in", "is") \
            or not starts and rest[:1] in tuple(":=;,.)]{}<>+-*&/%?|^")

    def _add(self, kind, text, i):
        if kind in ("CHAR", "STRING", "FSTRING_TEXT"):
            self._check_text(text, i)
        self.tokens.append(Token(kind, text, *self._pos(i)))

    def _check_text(self, text, i):
        """LEX-21: no invisible or bidirectional controls inside comments and literals."""
        m = RE_HIDDEN.search(text)
        if m:
            self._err(i + m.start(), f"invisible or bidirectional control character "
                                     f"U+{ord(m.group()):04X}; write it as an escape "
                                     f"(\\u{{{ord(m.group()):x}}}) in a literal, or remove it")

    def _step(self, i, in_interp):
        """Consume one token or one stretch of whitespace/comment at i; return the new position."""
        t = self.text
        ch = t[i]
        if ch == "\n":
            if in_interp:
                self._err(i, "line break inside an f-string interpolation")
            return i + 1
        if ch == "\r":
            self._err(i, "carriage return; Opoka source uses LF line endings")
        if ord(ch) > 0x7F:
            self._err(i, f"non-ASCII character U+{ord(ch):04X}; outside comments and string or "
                         "character literals Opoka source is ASCII")
        m = RE_WS.match(t, i)
        if m:
            return m.end()
        if t.startswith("//", i) and not in_interp:
            m = RE_COMMENT.match(t, i)
            self._check_text(m.group(), i)
            return m.end()
        if ch in "\"'" or t.startswith(('f"', 'b"', "b'", 'c"'), i):
            if in_interp and t.startswith('f"', i):
                self._err(i, "an f-string has no other f-string inside an interpolation")
            return self._literal(i)
        if ch.isalpha() or ch == "_":
            word = RE_IDENT.match(t, i).group()
            free = word in CONTEXTUAL and self._is_name(word, i + len(word))
            self._add(word if word in self.keywords and not free else "IDENT", word, i)
            return i + len(word)
        if ch.isdigit():
            after_dot = self.tokens and self.tokens[-1].kind == "."
            m = None if after_dot else RE_FLOAT.match(t, i)
            kind = "FLOAT" if m else "INT"
            m = m or RE_INT.match(t, i)
            end = m.end()
            if end < len(t) and (t[end].isalnum() or t[end] == "_"):
                self._err(i, f"invalid numeric literal {t[i:end + 1]!r}; suffixes are written `_u8`, `_i64`, `_f32`")
            self._add(kind, m.group(), i)
            return end
        for sym in self.symbols:
            if t.startswith(sym, i):
                if sym in FOREIGN:
                    self._err(i, f"unexpected '{sym}': {FOREIGN[sym]}")
                self._add(sym, sym, i)
                return i + len(sym)
        self._err(i, f"unexpected character {ch!r}")

    def _literal(self, i):
        t = self.text
        if t.startswith('f"', i):
            return self._fstring(i)
        if t.startswith('b"', i):
            m = RE_BYTES.match(t, i)
            if not m:
                self._err(i, "malformed byte string (printable ASCII and escapes only)")
            self._add("BYTESTRING", m.group(), i)
            return m.end()
        if t.startswith('c"', i):
            m = RE_CSTRING.match(t, i)
            if not m:
                self._err(i, "unterminated or malformed C string")
            if RE_ZERO.match(m.group()):
                self._err(i, "a C string ends at its first zero, so there is none in it; the one at its end is added")
            self._add("CSTRING", m.group(), i)
            return m.end()
        if t.startswith("b'", i):
            m = RE_BYTE.match(t, i)
            if not m:
                self._err(i, "a byte literal holds one printable ASCII character or an escape, as in "
                             "`b'a'`; a byte string is written `b\"..\"`")
            self._add("BYTE", m.group(), i)
            return m.end()
        if t[i] == "'":
            m = RE_CHAR.match(t, i)
            if m:
                self._add("CHAR", m.group(), i)
                return m.end()
            if RE_QUOTED.match(t, i):
                self._err(i, "a character literal holds one character; a string is written in "
                             "double quotes")
            if re.match(r"'[A-Za-z_]", t[i:i + 2]):
                self._err(i, "Opoka has no lifetime parameters; name the dependency instead, "
                             "as in `-> &T in items`")
            self._err(i, "malformed character literal")
        m = RE_STRING.match(t, i)
        if not m:
            self._err(i, "unterminated or malformed string literal")
        self._add("STRING", m.group(), i)
        return m.end()

    def _fstring(self, i):
        t = self.text
        self._add("FSTRING_START", 'f"', i)
        j, text_start = i + 2, i + 2

        def flush(end):
            if end > text_start:
                self._add("FSTRING_TEXT", t[text_start:end], text_start)

        while True:
            if j >= len(t) or t[j] == "\n":
                self._err(i, "unterminated f-string")
            c = t[j]
            if c == '"':
                flush(j)
                self._add("FSTRING_END", '"', j)
                return j + 1
            if c == "\\":
                m = RE_ESC.match(t, j)
                if not m:
                    self._err(j, "invalid escape in f-string")
                j = m.end()
            elif t.startswith(("{{", "}}"), j):
                j += 2
            elif c == "}":
                self._err(j, "a single '}' in an f-string must be written '}}'")
            elif c == "{":
                flush(j)
                self._add("FSTRING_OPEN", "{", j)
                j = self._interpolation(j + 1)
                text_start = j
            else:
                j += 1

    def _interpolation(self, j):
        t, depth, open_ = self.text, 0, 0
        while True:
            if j >= len(t):
                self._err(j, "unterminated f-string interpolation")
            c = t[j]
            if c == "}" and depth == 0:
                self._add("FSTRING_CLOSE", "}", j)
                return j + 1
            if c == ":" and depth == 0 and not open_:
                m = RE_SPEC.match(t, j)
                self._add("FSTRING_SPEC", m.group(), j)
                j = m.end()
                if j >= len(t) or t[j] != "}":
                    self._err(j, "format specification must end with '}'")
                continue
            if c in "{}":
                self._err(j, "braces are not allowed inside an f-string interpolation")
            if c in "([":
                depth += 1
            elif c in ")]":
                depth -= 1
            elif c in "?:" and depth == 0:
                open_ += 1 if c == "?" else -1
            j = self._step(j, in_interp=True)


# --------------------------------------------------------------------------- commands
def grammar_terms(g):
    terms = g.terminals() - TOKEN_CLASSES
    keywords = {t for t in terms if RE_IDENT.fullmatch(t)}
    return keywords, terms - keywords


def parse_source(g, lexer, text):
    try:
        tokens = lexer.lex(text)
    except LexError as e:
        return str(e)
    return g.parse(tokens)


def next_message(g, lexer, text):
    """Whether `text` is a valid prefix of a program, and what may follow it."""
    try:
        following = g.next_after(lexer.lex(text))
    except LexError as e:
        return str(e)
    if isinstance(following, str):
        return f"not a valid prefix: {following}"
    return f"valid prefix; may continue with: {describe_expected(g, following)}"


def chapter_blocks():
    """Yield (chapter file, line, verdict line or None, code) for each ```opoka block."""
    for f in sorted(SPEC.glob("[0-9][0-9]-*.md")):
        text = f.read_text(encoding="utf-8")
        for m in re.finditer(r"^```opoka\n(.*?)^```", text, re.S | re.M):
            block = m.group(1)
            head = re.match(r"// (rejects: ([A-Z]+-\d+)|accepts)\b", block)
            yield f, text.count("\n", 0, m.start()) + 2, head, block


RUST_TABLE_FILE = SPEC.parent / "compiler" / "crates" / "opoka-syntax" / "src" / "generated.rs"


def fnv1a64(data):
    """FNV-1a, 64 bits: a staleness check both Python and Rust compute without libraries."""
    h = 0xcbf29ce484222325
    for b in data:
        h = ((h ^ b) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return h


def rust_table(g):
    """The LL(1) parse table as Rust source, for the table-driven parser in opoka-syntax.

    The Rust parser runs the same algorithm on the same table as Grammar.parse, so its
    accept/reject decisions and expected-token sets are those of this reference parser."""
    import json
    keywords, punct = grammar_terms(g)
    terminals = sorted(g.terminals() | {"EOF"})
    t_index = {t: i for i, t in enumerate(terminals)}
    nonterminals = list(g.prods)
    n_index = {n: i for i, n in enumerate(nonterminals)}
    prod_lhs, prod_start, symbols, prod_id = [], [], [], {}
    for n in nonterminals:
        for k, prod in enumerate(g.prods[n]):
            prod_id[(n, k)] = len(prod_lhs)
            prod_lhs.append(n_index[n])
            prod_start.append(len(symbols))
            for kind, name in prod:
                symbols.append(t_index[name] if kind == "t" else 0x8000 | n_index[name])
    prod_start.append(len(symbols))
    entries = sorted((n_index[n], t_index[t], prod_id[(n, k)]) for (n, t), k in g.table.items())
    grammar_bytes = GRAMMAR_FILE.read_bytes()

    def strs(xs):
        return "\n".join(f"    {json.dumps(x)}," for x in xs)

    def nums(xs, per=16):
        rows = [", ".join(str(x) for x in xs[i:i + per]) for i in range(0, len(xs), per)]
        return "\n".join(f"    {r}," for r in rows)

    return f"""// @generated by `python3 specification/tools/opspec.py rust-table` from
// specification/grammar/opoka.ebnf. Do not edit: `opspec.py check` fails if this file is stale.

/// FNV-1a 64 of the grammar file this table was generated from.
pub const GRAMMAR_FNV1A64: u64 = {fnv1a64(grammar_bytes):#x};

/// Terminal names, indexed by terminal id.
pub const TERMINALS: &[&str] = &[
{strs(terminals)}
];

/// Keywords (LEX-8), sorted.
pub const KEYWORDS: &[&str] = &[
{strs(sorted(keywords))}
];

/// Punctuation tokens (LEX-19), sorted.
pub const PUNCTUATION: &[&str] = &[
{strs(sorted(punct))}
];

/// Nonterminal names, indexed by nonterminal id. Names containing `#` are helpers introduced
/// when lowering EBNF to BNF.
pub const NONTERMINALS: &[&str] = &[
{strs(nonterminals)}
];

pub const START: u16 = {n_index[g.start]};
pub const EOF: u16 = {t_index["EOF"]};

/// Production p has left side PROD_LHS[p] and symbols PROD_SYMBOLS[PROD_START[p]..PROD_START[p + 1]].
/// A symbol below 0x8000 is a terminal id; `0x8000 | n` is nonterminal n.
pub const PROD_LHS: &[u16] = &[
{nums(prod_lhs)}
];
pub const PROD_START: &[u32] = &[
{nums(prod_start)}
];
pub const PROD_SYMBOLS: &[u16] = &[
{nums(symbols)}
];

/// LL(1) table entries (nonterminal, terminal, production), sorted.
pub const TABLE: &[(u16, u16, u16)] = &[
{nums([f"({a}, {b}, {c})" for a, b, c in entries], per=8)}
];
"""


KINDS_FILE = SPEC / "representation" / "kinds.txt"
SCHEMA_FILE = SPEC / "representation" / "op-json.schema.json"
RE_FIELD_TYPE = re.compile(r"^(\[)?(@?[a-z_]+|one\([a-z_|]+\))(\])?(\?)?$")
PRIMITIVE_FIELD_TYPES = {"ident", "lexeme", "flag"}


def load_kinds():
    """Parse kinds.txt into (categories, kinds) and a list of problems (chapter 13).

    categories: name -> list of member names; kinds: list of (name, attachable, fields), where
    fields is a list of (field name, type text)."""
    categories, kinds, problems = {}, [], []
    for n, line in enumerate(KINDS_FILE.read_text(encoding="utf-8").splitlines(), 1):
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("@"):
            m = re.fullmatch(r"@([a-z_]+) = ([@a-z_ ]+)", line)
            if not m:
                problems.append(f"kinds.txt:{n}: malformed category line")
                continue
            if m.group(1) in categories:
                problems.append(f"kinds.txt:{n}: category @{m.group(1)} defined twice")
            categories[m.group(1)] = m.group(2).split()
            continue
        words = line.split()
        attachable = words[0].startswith("+")
        name = words[0].lstrip("+")
        if not re.fullmatch(r"[a-z_]+", name):
            problems.append(f"kinds.txt:{n}: malformed kind name {name!r}")
        fields = []
        for w in words[1:]:
            if ":" not in w:
                problems.append(f"kinds.txt:{n}: field {w!r} has no type")
                continue
            fname, ftype = w.split(":", 1)
            if not RE_FIELD_TYPE.match(ftype) or bool(RE_FIELD_TYPE.match(ftype).group(1)) != \
                    bool(RE_FIELD_TYPE.match(ftype).group(3)):
                problems.append(f"kinds.txt:{n}: malformed type {ftype!r} of field {fname}")
            if fname in (f for f, _ in fields) or fname in ("kind", "leading", "trailing", "end",
                                                            "blank_before"):
                problems.append(f"kinds.txt:{n}: field name {fname!r} repeated or reserved")
            fields.append((fname, ftype))
        if name in (k for k, _, _ in kinds):
            problems.append(f"kinds.txt:{n}: kind {name} defined twice")
        kinds.append((name, attachable, fields))
    kind_names = {k for k, _, _ in kinds}
    for c, members in categories.items():
        for m in members:
            if m.startswith("@") and m[1:] not in categories:
                problems.append(f"kinds.txt: category @{c} names undefined category {m}")
            elif not m.startswith("@") and m not in kind_names:
                problems.append(f"kinds.txt: category @{c} names undefined kind {m}")
    for k, _, fields in kinds:
        for fname, ftype in fields:
            base = RE_FIELD_TYPE.match(ftype).group(2) if RE_FIELD_TYPE.match(ftype) else ""
            if base.startswith("@") and base[1:] not in categories:
                problems.append(f"kinds.txt: {k}.{fname} uses undefined category {base}")
            elif not base.startswith(("@", "one(")) and base not in PRIMITIVE_FIELD_TYPES \
                    and base not in kind_names:
                problems.append(f"kinds.txt: {k}.{fname} uses undefined kind {base}")
    # every kind must be reachable from `file`
    def expand(t):
        return [t] if not t.startswith("@") else [x for m in categories.get(t[1:], [])
                                                   for x in expand(m)]
    fields_of = {k: f for k, _, f in kinds}
    seen, todo = set(), ["file"]
    while todo:
        k = todo.pop()
        if k in seen or k not in fields_of:
            continue
        seen.add(k)
        for _, ftype in fields_of[k]:
            m = RE_FIELD_TYPE.match(ftype)
            if m and not m.group(2).startswith("one(") and m.group(2) not in PRIMITIVE_FIELD_TYPES:
                todo.extend(expand(m.group(2)))
    for k in sorted(kind_names - seen):
        problems.append(f"kinds.txt: kind {k} is not reachable from file")
    return categories, kinds, problems


def json_schema():
    """The JSON Schema of OP-JSON (REP-11, REP-12), generated from kinds.txt."""
    categories, kinds, _ = load_kinds()

    def ref(name):
        return {"$ref": "#/$defs/" + (("cat_" + name[1:]) if name.startswith("@") else name)}

    def type_schema(ftype):
        m = RE_FIELD_TYPE.match(ftype)
        base = m.group(2)
        if base in ("ident", "lexeme"):
            s = {"type": "string"}
        elif base == "flag":
            s = {"type": "boolean"}
        elif base.startswith("one("):
            s = {"enum": base[4:-1].split("|")}
        else:
            s = ref(base)
        return {"type": "array", "items": s} if m.group(1) else s

    comments = {"type": "array", "items": {"type": "string"}}
    defs = {}
    for c, members in categories.items():
        defs["cat_" + c] = {"oneOf": [ref(m) for m in members]}
    for k, attachable, fields in kinds:
        props = {"kind": {"const": k}}
        required = ["kind"]
        for fname, ftype in fields:
            props[fname] = type_schema(ftype)
            if not ftype.endswith("?"):
                required.append(fname)
        if attachable:
            props["leading"] = comments
            props["trailing"] = {"type": "string"}
            props["blank_before"] = {"const": True}
        if any(RE_FIELD_TYPE.match(t).group(1) for _, t in fields):
            props["end"] = comments
        defs[k] = {"type": "object", "properties": props, "required": required,
                   "additionalProperties": False}
    schema = {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "OP-JSON, format version 1, language 0.1 (generated from kinds.txt)",
        "type": "object",
        "properties": {"format": {"const": "op-json"}, "version": {"const": 1},
                       "language": {"const": "0.1"}, "root": ref("file")},
        "required": ["format", "version", "language", "root"],
        "additionalProperties": False,
        "$defs": defs,
    }
    import json
    return json.dumps(schema, indent=1, ensure_ascii=False) + "\n"


RULE_CHAPTER = {
    "LEX": "02-lexical.md", "SYN": "03-syntax.md", "CAN": "03-syntax.md", "TYP": "04-types.md",
    "MEM": "05-memory.md", "EFF": "06-effects.md", "ERR": "07-errors.md",
    "CON": "08-concurrency.md", "MOD": "09-modules.md", "CMP": "10-compile-time.md",
    "ATT": "10-compile-time.md", "UNS": "11-unsafe.md", "FFI": "11-unsafe.md",
    "HW": "11-unsafe.md", "CTR": "12-contracts.md", "HOL": "12-contracts.md",
    "REP": "13-representation.md", "PRO": "14-protocol.md",
}
RE_RULE_DEF = re.compile(r"^\*\*([A-Z]+)-(\d+)\.\*\*", re.M)
RE_RULE_REF = re.compile(r"\b(" + "|".join(RULE_CHAPTER) + r")-(\d+)\b")


def check_rules():
    """Every rule is defined once, in its prefix's chapter, numbered without gaps, and every
    rule cited anywhere in the specification, grammar, tool, examples or docs is defined.
    Citations of rules whose chapter is not written yet are reported as pending."""
    problems, defined = [], {}
    for f in sorted(SPEC.glob("[0-9][0-9]-*.md")):
        for m in RE_RULE_DEF.finditer(f.read_text(encoding="utf-8")):
            prefix, rid = m.group(1), f"{m.group(1)}-{m.group(2)}"
            if prefix not in RULE_CHAPTER:
                problems.append(f"{f.name}: unknown rule prefix in {rid}")
            elif RULE_CHAPTER[prefix] != f.name:
                problems.append(f"{f.name}: {rid} belongs in {RULE_CHAPTER[prefix]}")
            if rid in defined:
                problems.append(f"{rid} is defined twice ({defined[rid]} and {f.name})")
            defined[rid] = f.name
    for prefix in sorted({r.split("-")[0] for r in defined}):
        numbers = sorted(int(r.split("-")[1]) for r in defined if r.split("-")[0] == prefix)
        missing = sorted(set(range(1, numbers[-1] + 1)) - set(numbers))
        if missing:
            problems.append(f"{prefix} rules are not numbered consecutively; missing "
                            + ", ".join(f"{prefix}-{n}" for n in missing))
    sources = sorted(SPEC.glob("*.md")) + [GRAMMAR_FILE, pathlib.Path(__file__)] \
        + sorted(EXAMPLES.rglob("*.op")) + sorted((SPEC.parent / "docs").glob("*.md"))
    pending = set()
    for f in sources:
        for m in RE_RULE_REF.finditer(f.read_text(encoding="utf-8")):
            rid = f"{m.group(1)}-{m.group(2)}"
            if rid in defined:
                continue
            if (SPEC / RULE_CHAPTER[m.group(1)]).exists():
                problems.append(f"{f.name}: cites {rid}, which {RULE_CHAPTER[m.group(1)]} does not define")
            else:
                pending.add(rid)
    return defined, problems, pending


# (name, source, None for "must parse" or a fragment the error message must contain)
PARSER_SELF_TESTS = [
    ("empty file", "", None),
    ("one item", "fn f() {\n}\n", None),
    ("unclosed block", "fn f() {\n", "unexpected end of file"),
    ("byte escapes", 'const B: Span[u8] = b"\\x00\\n";\n', None),
    ("no unicode escape in bytes", 'const B: Span[u8] = b"\\u{e9}";\n', "malformed byte string"),
    ("tab in a string", 'const S: str = "a\tb";\n', None),
    ("control in a string", 'const S: str = "a\x01b";\n', "invisible or bidirectional"),
    ("unicode in strings", 'const S: str = "\u00e9t\u00e9 \\u{1F600}";\n', None),
    ("bad escape", 'const S: str = "\\q";\n', "malformed string literal"),
    ("tuple fields", "fn f(t: ((u8, u8), u8)) -> u8 {\n    return t.0.1;\n}\n", None),
]


def evidence(defined):
    """Rules that nothing shows to hold: no test names them, and `evidence.txt` says nothing true about them."""
    root = SPEC.parent
    if not (root / "compiler").exists():
        return []
    places = ["compiler/crates/*/tests/**/*", "tests/**/*.op", "tests/**/*.py", "specification/examples/**/*.op",
              "specification/protocol/*.jsonl", "specification/tools/*.py"]
    texts = [p.read_text(encoding="utf-8", errors="replace") for place in places for p in root.glob(place) if p.is_file()]
    for chapter in SPEC.glob("*.md"):
        texts += re.findall(r"```opoka\n(.*?)```", chapter.read_text(encoding="utf-8"), re.S)
    named = {m for t in texts for m in re.findall(r"\b[A-Z]{2,3}-\d+\b", t)}
    out, listed = [], set()
    for line in (SPEC / "evidence.txt").read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        rule, place, what = line.split(None, 2)
        listed.add(rule)
        if rule not in defined:
            out.append(f"evidence.txt: there is no rule {rule}")
        if place != "-":
            f = root / place
            if not f.exists() or not re.search(rf"\bfn {re.escape(what.strip())}\b", f.read_text(encoding="utf-8")):
                out.append(f"evidence.txt: {rule} names a test that is not there: {place} {what}")
    out += [f"{rule}: no test names it, and evidence.txt does not say where it is tested"
            for rule in sorted(set(defined) - named - listed)]
    decisions = (root / "docs/TECHNICAL_DECISIONS.md").read_text(encoding="utf-8")
    index = set(re.findall(r"^\| (TD-\d+) \|", decisions, re.M))
    out += [f"TECHNICAL_DECISIONS.md: {x} is not in the table at its beginning"
            for x in re.findall(r"^### (TD-\d+):", decisions, re.M) if x not in index]
    print(f"evidence: {len(set(defined) & named)} rules are named in tests, {len(listed - named)} more are in evidence.txt")
    return out


def cmd_check():
    g = load_grammar()
    keywords, punct = grammar_terms(g)
    lexer = Lexer(keywords, punct)
    problems = g.lint()
    problems += [f"LL(1) conflict in rule '{rule}' on '{tok}' (helper {helper})"
                 for rule, tok, helper in g.conflicts]
    if LEXICAL_CHAPTER.exists():
        m = re.search(r"<!-- keywords:start -->(.*?)<!-- keywords:end -->",
                      LEXICAL_CHAPTER.read_text(encoding="utf-8"), re.S)
        if not m:
            problems.append("02-lexical.md: keyword table markers not found")
        else:
            listed = set(re.findall(r"`([^`]+)`", m.group(1)))
            real = keywords - {"_"}
            for w in sorted(real - listed):
                problems.append(f"02-lexical.md: keyword `{w}` is in the grammar but not listed")
            for w in sorted(listed - real):
                problems.append(f"02-lexical.md: `{w}` is listed but is not a keyword in the grammar")
    for name, text, want_error in PARSER_SELF_TESTS:
        err = parse_source(g, lexer, text)
        if (err is None) == want_error or (want_error and want_error not in err):
            problems.append(f"parser self-test '{name}': got {err!r}, wanted {want_error or 'success'}")
    valid = sorted(EXAMPLES.glob("*.op"))
    invalid = sorted((EXAMPLES / "invalid").glob("*.op"))
    for f in valid:
        err = parse_source(g, lexer, f.read_text(encoding="utf-8"))
        if err:
            problems.append(f"{f.relative_to(SPEC)}: {err}")
    for f in invalid:
        text = f.read_text(encoding="utf-8")
        m = re.match(r"// expect: (.+)", text)
        if not m:
            problems.append(f"{f.relative_to(SPEC)}: first line must be `// expect: <message fragment>`")
            continue
        err = parse_source(g, lexer, text)
        if err is None:
            problems.append(f"{f.relative_to(SPEC)}: accepted, but it must be rejected")
        elif m.group(1).strip() not in err:
            problems.append(f"{f.relative_to(SPEC)}: rejected with \"{err}\", "
                            f"expected a message containing \"{m.group(1).strip()}\"")
    prefixes = sorted((EXAMPLES / "prefix").glob("*.op"))
    for f in prefixes:
        text = f.read_text(encoding="utf-8")
        m = re.match(r"// next: (.+)", text)
        if not m:
            problems.append(f"{f.relative_to(SPEC)}: first line must be `// next: <expected tokens>`")
            continue
        try:
            following = g.next_after(lexer.lex(text))
        except LexError as e:
            problems.append(f"{f.relative_to(SPEC)}: {e}")
            continue
        got = following if isinstance(following, str) else describe_expected(g, following)
        if got != m.group(1).strip():
            problems.append(f"{f.relative_to(SPEC)}: may continue with {got!r}, "
                            f"but the file states {m.group(1).strip()!r}")
    if RUST_TABLE_FILE.exists() and RUST_TABLE_FILE.read_text(encoding="utf-8") != rust_table(g):
        problems.append("compiler/crates/opoka-syntax/src/generated.rs is out of date; "
                        "run `opspec.py rust-table`")
    categories, kinds, kind_problems = load_kinds()
    problems += kind_problems
    if not kind_problems and (not SCHEMA_FILE.exists()
                              or SCHEMA_FILE.read_text(encoding="utf-8") != json_schema()):
        problems.append("representation/op-json.schema.json is out of date; run `opspec.py schema`")
    defined, rule_problems, pending = check_rules()
    problems += rule_problems
    # Executable examples in the chapters: a fenced `opoka` block whose first line is
    # `// rejects: RULE-N` or `// accepts` must parse, and a cited rule must exist. Whether the
    # compiler rejects or accepts it is checked by the Phase 4 compiler's test harness.
    spec_blocks = 0
    for f, line, head, block in chapter_blocks():
        if not head:
            problems.append(f"{f.name}:{line}: an opoka block must start with "
                            "`// rejects: RULE-N` or `// accepts`")
            continue
        spec_blocks += 1
        if head.group(2) and head.group(2) not in defined:
            problems.append(f"{f.name}:{line}: rejects {head.group(2)}, which is not defined")
        err = parse_source(g, lexer, block)
        if err:
            problems.append(f"{f.name}:{line}: example does not parse: {err}")
    nprods = sum(len(p) for p in g.prods.values())
    print(f"grammar: {len(g.rules)} rules, {nprods} BNF productions, {len(keywords)} keywords, "
          f"{len(punct)} punctuation tokens, {len(g.conflicts)} LL(1) conflicts")
    print(f"examples: {len(valid)} valid, {len(invalid)} invalid, {len(prefixes)} prefixes")
    print(f"representation: {len(kinds)} node kinds, {len(categories)} categories")
    print(f"spec examples in chapters: {spec_blocks}")
    problems += evidence(defined)
    print(f"spec rules: {len(defined)} defined"
          + (f"; cited but in chapters not yet written: {', '.join(sorted(pending))}" if pending else ""))
    for p in problems:
        print("FAIL", p)
    print("ok" if not problems else f"{len(problems)} problem(s)")
    return 0 if not problems else 1


def lark_terminals():
    """Lark terminal definitions, built from the lexer's own regular expressions so the two
    cannot drift apart. An f-string is one token here; its interpolations are not checked."""
    inside = r'(?:[^{}"\'\n]|' + RE_CHAR.pattern + "|" + RE_STRING.pattern + ")*"
    fstring = r'f"(?:[^"\\{}\n]|' + ESC + r'|\{\{|\}\}|\{' + inside + r'\})*"'
    return "\n".join([
        f"IDENT: /{RE_IDENT.pattern}/",
        f"FLOAT.2: /{RE_FLOAT.pattern}/",
        f"INT: /{RE_INT.pattern}/",
        f"CHAR: /{RE_CHAR.pattern}/",
        f"STRING: /{RE_STRING.pattern}/",
        "// Priority 2: like the Opoka lexer, try b\"...\", b'.', c\"...\" and f\"...\" before identifiers.",
        f"BYTESTRING.2: /{RE_BYTES.pattern}/",
        f"CSTRING.2: /{RE_CSTRING.pattern}/",
        f"BYTE.2: /{RE_BYTE.pattern}/",
        f"FSTRING.2: /{fstring}/",
        r"COMMENT: /\/\/[^\n]*/",
        r"%ignore /[ \t\n]+/",
        "%ignore COMMENT",
    ]) + "\n"


def to_lark(node):
    kind = node[0]
    if kind == "t":
        if node[1] == "EOF":
            return ""
        return node[1] if node[1] in TOKEN_CLASSES else '"' + node[1].replace("\\", "\\\\") + '"'
    if kind == "nt":
        return node[1]
    if kind == "seq":
        return " ".join(p for p in (to_lark(c) for c in node[1]) if p)
    if kind == "alt":
        return "(" + " | ".join(to_lark(c) for c in node[1]) + ")"
    return "(" + to_lark(node[1]) + ")" + {"opt": "?", "star": "*", "plus": "+"}[kind]


def cmd_lark(verify):
    rules = read_ebnf(GRAMMAR_FILE.read_text(encoding="utf-8"))
    lines = ["// Generated from opoka.ebnf by tools/opspec.py. Do not edit.",
             "// f-strings are a single FSTRING token here; their interpolations are not checked."]
    for name, node in rules.items():
        if name == "fstring":
            lines.append("fstring: FSTRING")
            continue
        if name == "fstring_part":  # only reachable from fstring, which is one token here
            continue
        options = node[1] if node[0] == "alt" else [node]
        lines.append(f"{name}: " + "\n    | ".join(to_lark(o) for o in options))
    LARK_FILE.write_text("\n".join(lines) + "\n\n" + lark_terminals(), encoding="utf-8")
    print(f"wrote {LARK_FILE.relative_to(SPEC)}")
    if not verify:
        return 0
    from lark import Lark
    from lark.exceptions import LarkError
    grammar_text = LARK_FILE.read_text(encoding="utf-8")
    try:
        parser = Lark(grammar_text, start="file", parser="lalr", lexer="contextual")
        mode = "LALR(1), contextual lexer"
    except LarkError as e:
        print(f"note: Lark could not build an LALR(1) parser ({str(e).splitlines()[0][:160]}); "
              "using Earley")
        parser = Lark(grammar_text, start="file", parser="earley")
        mode = "Earley"
    from lark import Token as LarkToken
    g = load_grammar()
    keywords, punct = grammar_terms(g)

    def reserved_words_used(tree):
        # Lark's contextual lexer reads a keyword as IDENT wherever only IDENT fits, so the
        # reservation of keywords (LEX-8) is checked on the tree instead.
        return sorted({v.value for v in tree.scan_values(
            lambda v: isinstance(v, LarkToken) and v.type == "IDENT" and v.value in keywords - CONTEXTUAL)})

    failures = 0
    for f in sorted(EXAMPLES.glob("*.op")):
        try:
            words = reserved_words_used(parser.parse(f.read_text(encoding="utf-8")))
            if words:
                failures += 1
                print(f"FAIL {f.relative_to(SPEC)}: keywords used as identifiers: {', '.join(words)}")
        except LarkError as e:
            failures += 1
            print(f"FAIL {f.relative_to(SPEC)}: Lark rejected a valid example: {str(e).splitlines()[0]}")
    # Some invalid examples are rejected by a lexical rule (chapter 02) rather than by the
    # context-free grammar: `a && b` is reserved-token misuse for the Opoka lexer, but as
    # characters it is also `a & &b`. Lark sees only the grammar, so for those examples its
    # verdict is reported, not required. The same holds for an error inside an interpolation, since an
    # f-string is one token for Lark. A keyword read as IDENT counts as a Lark rejection.
    lexer = Lexer(keywords, punct)

    def in_interpolation(text):
        m = re.match(r"(\d+):(\d+):", parse_source(g, lexer, text) or "")
        depth = 0
        for t in lexer.lex(text) if m else []:
            if (t.line, t.col) == (int(m[1]), int(m[2])):
                break
            depth += (t.kind == "FSTRING_OPEN") - (t.kind == "FSTRING_CLOSE")
        return depth > 0

    lexical_only = []
    syntactic = 0
    for f in sorted((EXAMPLES / "invalid").glob("*.op")):
        text = f.read_text(encoding="utf-8")
        try:
            lexer.lex(text)
            is_lexical = in_interpolation(text)
        except LexError:
            is_lexical = True
        try:
            accepted = not reserved_words_used(parser.parse(text))
        except LarkError:
            accepted = False
        if not is_lexical:
            syntactic += 1
            if accepted:
                failures += 1
                print(f"FAIL {f.relative_to(SPEC)}: Lark accepted a syntactically invalid example")
        elif accepted:
            lexical_only.append(f.name)
    blocks = 0
    for f, line, head, block in chapter_blocks():
        blocks += 1
        try:
            words = reserved_words_used(parser.parse(block))
            if words:
                failures += 1
                print(f"FAIL {f.name}:{line}: keywords used as identifiers: {', '.join(words)}")
        except LarkError as e:
            failures += 1
            print(f"FAIL {f.name}:{line}: Lark rejected a chapter example: {str(e).splitlines()[0]}")
    print(f"lark ({mode}): {blocks} chapter examples parsed")
    print(f"lark ({mode}): {len(list(EXAMPLES.glob('*.op')))} valid examples parsed, "
          f"{syntactic} syntactically invalid examples rejected")
    if lexical_only:
        print("note: rejected only by the Opoka lexer or inside an f-string: " + ", ".join(lexical_only))
    print("ok" if not failures else f"{failures} failure(s)")
    return 1 if failures else 0


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return 0
    cmd, args = argv[0], argv[1:]
    if cmd == "check":
        return cmd_check()
    if cmd == "lark":
        return cmd_lark("--verify" in args)
    g = load_grammar()
    keywords, punct = grammar_terms(g)
    lexer = Lexer(keywords, punct)
    if cmd == "keywords":
        print("keywords:", " ".join(sorted(keywords)))
        print("punctuation:", " ".join(sorted(punct, key=lambda s: (len(s), s))))
        return 0
    if cmd == "tokens":
        for tok in lexer.lex(pathlib.Path(args[0]).read_text(encoding="utf-8")):
            print(tok)
        return 0
    if cmd == "parse":
        status = 0
        for name in args:
            err = parse_source(g, lexer, pathlib.Path(name).read_text(encoding="utf-8"))
            print(f"{name}: {err or 'ok'}")
            status |= bool(err)
        return status
    if cmd == "rust-table":
        RUST_TABLE_FILE.parent.mkdir(parents=True, exist_ok=True)
        RUST_TABLE_FILE.write_text(rust_table(g), encoding="utf-8")
        print(f"wrote {RUST_TABLE_FILE.relative_to(SPEC.parent)}")
        return 0
    if cmd == "tokens-json":
        # Machine-readable token stream for the Rust lexer's conformance test.
        # With --all: every example file and every chapter code block. With --stdin: a JSON array
        # of texts.
        import json
        sources = []
        if "--stdin" in args:
            sources = [("", text) for text in json.load(sys.stdin)]
        elif "--all" in args:
            for f in sorted(EXAMPLES.rglob("*.op")):
                sources.append((str(f.relative_to(SPEC)), f.read_text(encoding="utf-8")))
            for f, line, _, block in chapter_blocks():
                sources.append((f"{f.name}:{line}", block))
        else:
            sources = [(n, pathlib.Path(n).read_text(encoding="utf-8")) for n in args]
        out = []
        for name, text in sources:
            entry = {"name": name, "text": text}
            try:
                entry["tokens"] = [[t.kind, t.text, t.line, t.col] for t in lexer.lex(text)]
            except LexError as e:
                entry["error"] = str(e)
            out.append(entry)
        print(json.dumps(out, ensure_ascii=False))
        return 0
    if cmd == "parse-json":
        # The reference parser's verdict on every example and chapter block (`--all`), for the
        # Rust parser's conformance test: null when it parses, else the first diagnostic. Prefix
        # examples report what `next` prints instead. With --stdin: both, for each text of a JSON
        # array.
        import json
        out = []
        if "--stdin" in args:
            for text in json.load(sys.stdin):
                out.append({"error": parse_source(g, lexer, text), "next": next_message(g, lexer, text)})
            print(json.dumps(out, ensure_ascii=False))
            return 0
        for f in sorted(EXAMPLES.rglob("*.op")):
            text = f.read_text(encoding="utf-8")
            entry = {"name": str(f.relative_to(SPEC)), "text": text}
            if f.parent.name == "prefix":
                entry["next"] = next_message(g, lexer, text)
            else:
                entry["error"] = parse_source(g, lexer, text)
            out.append(entry)
        for f, line, _, block in chapter_blocks():
            out.append({"name": f"{f.name}:{line}", "text": block,
                        "error": parse_source(g, lexer, block)})
        print(json.dumps(out, ensure_ascii=False))
        return 0
    if cmd == "schema":
        _, _, kind_problems = load_kinds()
        if kind_problems:
            print("\n".join(kind_problems))
            return 1
        SCHEMA_FILE.write_text(json_schema(), encoding="utf-8")
        print(f"wrote {SCHEMA_FILE.relative_to(SPEC.parent)}")
        return 0
    if cmd == "next":
        # Treat the file as a prefix: report whether it is a valid prefix and what may follow.
        message = next_message(g, lexer, pathlib.Path(args[0]).read_text(encoding="utf-8"))
        print(message)
        return 0 if message.startswith("valid prefix") else 1
    print(f"unknown command {cmd!r}\n{__doc__}")
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
