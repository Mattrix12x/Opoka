//! The layout engine of the canonical printer (CAN-6, CAN-7), in the style of Oppen's and Wadler's
//! pretty printers.
//!
//! The printer appends operations to one flat list; nothing here is a tree, so nothing recurses:
//! not building a layout, not rendering it and not dropping it. A *group* is printed flat when it
//! fits in the line and broken otherwise. Groups are decided from left to right, each looking
//! ahead to the next place where the line could break.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    /// `text[start..end]`, without line breaks.
    Text(u32, u32),
    /// `,` or `;`. It goes before a trailing comment that is waiting for the end of the line.
    Sep(char),
    /// A space when the group is flat, a line break when it is broken.
    Line,
    /// Nothing when the group is flat, a line break when it is broken.
    SoftLine,
    /// Always a line break.
    HardLine,
    /// `,` when the group is broken.
    TrailingComma,
    /// A trailing comment, `text[start..end]`, written at the end of the line: after any
    /// separator that follows it. Any other text that follows starts a new line (REP-3).
    Suffix(u32, u32),
    Indent,
    /// Indents only when the group is broken.
    IndentIfBroken,
    Dedent,
    /// Starts a group. `hard`: it contains a line break, which breaks it, unless it is decided by
    /// its `first_line` alone, up to its first line break.
    Open { hard: bool, first_line: bool },
    Close,
}

#[derive(Default)]
pub struct Layout {
    text: String,
    ops: Vec<Op>,
    /// The open groups, as indexes into `ops`.
    open: Vec<usize>,
    hard_lines: usize,
}

impl Layout {
    pub fn text(&mut self, s: &str) {
        debug_assert!(!s.contains('\n'), "text holds no line break: {s:?}");
        let start = self.text.len() as u32;
        self.text.push_str(s);
        let end = self.text.len() as u32;
        match self.ops.last_mut() {
            Some(Op::Text(_, e)) if *e == start => *e = end,
            _ if start < end => self.ops.push(Op::Text(start, end)),
            _ => {}
        }
    }
    pub fn sep(&mut self, c: char) {
        self.ops.push(Op::Sep(c));
    }
    pub fn line(&mut self) {
        self.ops.push(Op::Line);
    }
    pub fn soft_line(&mut self) {
        self.ops.push(Op::SoftLine);
    }
    pub fn hard_line(&mut self) {
        self.ops.push(Op::HardLine);
        self.mark_hard();
    }
    pub fn trailing_comma(&mut self) {
        self.ops.push(Op::TrailingComma);
    }
    pub fn suffix(&mut self, s: &str) {
        let start = self.text.len() as u32;
        self.text.push_str(s);
        self.ops.push(Op::Suffix(start, self.text.len() as u32));
        self.mark_hard();
    }
    pub fn indent(&mut self) {
        self.ops.push(Op::Indent);
    }
    pub fn indent_if_broken(&mut self) {
        self.ops.push(Op::IndentIfBroken);
    }
    pub fn dedent(&mut self) {
        self.ops.push(Op::Dedent);
    }
    pub fn open(&mut self) -> usize {
        self.open.push(self.ops.len());
        self.ops.push(Op::Open { hard: false, first_line: false });
        self.ops.len() - 1
    }
    /// Decides the group at `at` by its first line alone, whatever line breaks follow in it.
    pub fn by_first_line(&mut self, at: usize) {
        if let Op::Open { first_line, .. } = &mut self.ops[at] {
            *first_line = true;
        }
    }
    pub fn close(&mut self) {
        self.open.pop().expect("a group is open");
        self.ops.push(Op::Close);
    }
    /// How many line breaks that always happen have been added so far.
    pub fn hard_lines(&self) -> usize {
        self.hard_lines
    }

    fn mark_hard(&mut self) {
        self.hard_lines += 1;
        for &at in self.open.iter().rev() {
            match &mut self.ops[at] {
                // The groups around one that is marked are marked already.
                Op::Open { hard: true, .. } => break,
                Op::Open { hard, .. } => *hard = true,
                _ => unreachable!("only groups are open"),
            }
        }
    }

    fn slice(&self, start: u32, end: u32) -> &str {
        &self.text[start as usize..end as usize]
    }

    /// Lays the operations out within `width` columns, with `step` spaces per indentation level.
    /// Lines never end in spaces, and a line that holds only indentation is written empty.
    pub fn render(&self, width: usize, step: usize) -> String {
        debug_assert!(self.open.is_empty(), "every group is closed");
        let mut w = Writer { out: String::with_capacity(self.text.len()), col: 0, pending: None, suffix: None };
        // The enclosing groups as (broken, decided by first line). The outermost level is broken.
        let mut groups = vec![(true, true)];
        let mut indents = vec![0usize];
        for (i, op) in self.ops.iter().enumerate() {
            let (broken, first_line) = *groups.last().unwrap();
            let ind = *indents.last().unwrap();
            match *op {
                Op::Text(a, b) => w.text(self.slice(a, b), ind),
                Op::Sep(c) => w.sep(c),
                Op::Line if !broken => w.text(" ", ind),
                Op::Line | Op::HardLine => w.newline(ind),
                Op::SoftLine if broken => w.newline(ind),
                Op::TrailingComma if broken => w.sep(','),
                Op::SoftLine | Op::TrailingComma => {}
                Op::Suffix(a, b) => {
                    if w.suffix.is_some() {
                        w.newline(ind);
                    }
                    w.suffix = Some(self.slice(a, b));
                }
                Op::Indent => indents.push(ind + step),
                Op::IndentIfBroken => indents.push(if broken { ind + step } else { ind }),
                Op::Dedent => {
                    indents.pop();
                }
                Op::Open { hard, first_line: own_first_line } => {
                    let flat = if !broken && !first_line {
                        true // inside a group that is flat as a whole
                    } else if hard && !own_first_line {
                        false
                    } else {
                        self.fits(i, width as isize - w.column() as isize, &groups)
                    };
                    groups.push((!flat, own_first_line));
                }
                Op::Close => {
                    groups.pop();
                }
            }
        }
        if let Some(s) = w.suffix.take() {
            w.out.push_str(s);
        }
        w.out
    }

    /// Whether the group that starts at `ops[start]`, printed flat, and the rest of its line fit in
    /// `left` columns. The rest runs to the next place where the line can break: a line of an
    /// enclosing broken group, or of a later group that is still to be decided.
    fn fits(&self, start: usize, mut left: isize, groups: &[(bool, bool)]) -> bool {
        let mut depth = 0usize; // groups opened since `start`
        let mut inside = true; // still in the group that starts there
        let mut around = groups.len(); // `groups[..around]` are still open
        for op in &self.ops[start..] {
            // A line of an enclosing group is as that group is. A later group can break unless it
            // is inside one that is flat as a whole.
            let (outer_broken, outer_first_line) = groups[around - 1];
            let broken = !inside && (outer_broken || (depth > 0 && outer_first_line));
            match *op {
                Op::Text(a, b) => left -= self.slice(a, b).chars().count() as isize,
                Op::Sep(_) => left -= 1,
                Op::TrailingComma if broken => left -= 1,
                Op::Line if !broken => left -= 1,
                Op::Line | Op::SoftLine if broken => return true,
                Op::HardLine | Op::Suffix(..) => return true,
                Op::Open { .. } => depth += 1,
                Op::Close if depth > 0 => {
                    depth -= 1;
                    inside &= depth > 0;
                }
                Op::Close => around -= 1,
                _ => {}
            }
            if left < 0 {
                return false;
            }
        }
        true
    }
}

struct Writer<'a> {
    out: String,
    col: usize,
    /// The indentation owed by the last line break, written only if text follows on the line.
    pending: Option<usize>,
    /// A trailing comment waiting for the end of its line.
    suffix: Option<&'a str>,
}

impl Writer<'_> {
    fn column(&self) -> usize {
        self.pending.unwrap_or(self.col)
    }
    fn newline(&mut self, ind: usize) {
        if let Some(s) = self.suffix.take() {
            self.out.push_str(s);
        }
        self.out.push('\n');
        self.col = 0;
        self.pending = Some(ind);
    }
    fn text(&mut self, s: &str, ind: usize) {
        let mut s = s;
        if self.suffix.is_some() {
            self.newline(ind);
            s = s.trim_start();
        }
        self.write(s);
    }
    fn sep(&mut self, c: char) {
        self.write(c.encode_utf8(&mut [0; 4]));
    }
    fn write(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if let Some(n) = self.pending.take() {
            self.out.extend(std::iter::repeat_n(' ', n));
            self.col = n;
        }
        self.out.push_str(s);
        self.col += s.chars().count();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Layout {
        let mut l = Layout::default();
        l.open();
        l.text("f(");
        l.indent_if_broken();
        l.soft_line();
        for (i, it) in items.iter().enumerate() {
            if i > 0 {
                l.sep(',');
                l.line();
            }
            l.text(it);
        }
        l.trailing_comma();
        l.dedent();
        l.soft_line();
        l.text(")");
        l.close();
        l
    }

    #[test]
    fn groups_stay_flat_when_they_fit() {
        assert_eq!(list(&["a", "b"]).render(100, 4), "f(a, b)");
        // The limit is inclusive.
        assert_eq!(list(&["a", "b"]).render(7, 4), "f(a, b)");
        assert_eq!(list(&["a", "b"]).render(6, 4), "f(\n    a,\n    b,\n)");
    }

    #[test]
    fn text_after_a_group_counts_up_to_the_next_break() {
        let mut l = list(&["a", "b"]);
        l.text(" + c;");
        assert_eq!(l.render(12, 4), "f(a, b) + c;");
        assert_eq!(l.render(11, 4), "f(\n    a,\n    b,\n) + c;");
    }

    #[test]
    fn blank_lines_carry_no_indentation() {
        let mut l = Layout::default();
        l.indent();
        l.text("x");
        l.hard_line();
        l.hard_line();
        l.text("y");
        l.dedent();
        assert_eq!(l.render(100, 4), "x\n\n    y");
    }

    #[test]
    fn a_suffix_waits_for_separators_and_breaks_before_other_text() {
        let mut l = Layout::default();
        l.text("a");
        l.suffix(" // c");
        l.sep(',');
        l.text(" b");
        assert_eq!(l.render(100, 4), "a, // c\nb");
        let mut l = Layout::default();
        l.text("a");
        l.suffix(" // c");
        l.hard_line();
        l.text("b");
        assert_eq!(l.render(100, 4), "a // c\nb");
    }

    #[test]
    fn a_later_group_can_break_inside_a_group_decided_by_its_first_line() {
        // `call(fn {` is flat, but the lists in its body are on their own.
        let mut l = Layout::default();
        let at = l.open();
        l.by_first_line(at);
        l.text("call(fn {");
        l.indent();
        l.hard_line();
        for (i, name) in ["f", " + g"].iter().enumerate() {
            l.open();
            l.text(name);
            l.text("(");
            l.indent_if_broken();
            l.soft_line();
            l.text(if i == 0 { "x" } else { "yyyyyyyyyy" });
            l.trailing_comma();
            l.dedent();
            l.soft_line();
            l.text(")");
            l.close();
        }
        l.dedent();
        l.hard_line();
        l.text("})");
        l.close();
        assert_eq!(l.render(14, 4), "call(fn {\n    f(x) + g(\n        yyyyyyyyyy,\n    )\n})");
    }

    #[test]
    fn a_group_decided_by_its_first_line_ignores_later_breaks() {
        let layout = || {
            let mut l = Layout::default();
            let at = l.open();
            l.by_first_line(at);
            l.text("call(");
            l.indent_if_broken();
            l.soft_line();
            l.text("fn {");
            l.indent();
            l.hard_line();
            l.text("body");
            l.dedent();
            l.hard_line();
            l.text("}");
            l.trailing_comma();
            l.dedent();
            l.soft_line();
            l.text(")");
            l.close();
            l
        };
        assert_eq!(layout().render(100, 4), "call(fn {\n    body\n})");
        assert_eq!(layout().render(8, 4), "call(\n    fn {\n        body\n    },\n)");
    }
}
