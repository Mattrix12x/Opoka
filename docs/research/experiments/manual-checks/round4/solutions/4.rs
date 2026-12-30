use std::io::Read;

struct Change {
    at: usize,
    old: Vec<char>,
    new: Vec<char>,
}

#[derive(Default)]
struct Editor {
    text: Vec<char>,
    past: Vec<Change>,
    future: Vec<Change>,
}

impl Editor {
    fn change(&mut self, at: usize, count: usize, new: Vec<char>) -> bool {
        let Some(end) = at.checked_add(count).filter(|e| *e <= self.text.len()) else { return false };
        let old = self.text.splice(at..end, new.iter().copied()).collect();
        self.past.push(Change { at, old, new });
        self.future.clear();
        true
    }

    fn undo(&mut self) -> bool {
        let Some(c) = self.past.pop() else { return false };
        self.text.splice(c.at..c.at + c.new.len(), c.old.iter().copied());
        self.future.push(c);
        true
    }

    fn redo(&mut self) -> bool {
        let Some(c) = self.future.pop() else { return false };
        self.text.splice(c.at..c.at + c.old.len(), c.new.iter().copied());
        self.past.push(c);
        true
    }

    fn replace(&mut self, old: &str, new: &str) -> usize {
        let text: String = self.text.iter().collect();
        let count = text.matches(old).count();
        if count > 0 {
            self.change(0, self.text.len(), text.replace(old, new).chars().collect());
        }
        count
    }
}

fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let mut e = Editor::default();
    for line in input.lines() {
        let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
        let (a, b) = rest.split_once(' ').unwrap_or((rest, ""));
        let number = |t: &str| t.parse().unwrap_or(usize::MAX);
        match command {
            "add" => {
                e.change(e.text.len(), 0, rest.chars().collect());
            }
            "insert" if !e.change(number(a), 0, b.chars().collect()) => println!("error: position"),
            "delete" if !e.change(number(a), number(b), Vec::new()) => println!("error: position"),
            "replace" => println!("{}", e.replace(a, b)),
            "undo" if !e.undo() => println!("error: nothing to undo"),
            "redo" if !e.redo() => println!("error: nothing to redo"),
            "show" => println!("[{}]", e.text.iter().collect::<String>()),
            _ => {}
        }
    }
}
