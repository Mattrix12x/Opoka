//! Who may use memory while it is lent (UNS-6). A borrow that is made of a raw pointer is a loan of its bytes, and so is one that a
//! function gets, until the function returns. Pointers know the loan that they were made through. An access that goes
//! around a loan conflicts with it if it writes, or if the loan is exclusive. After that, nothing may use the loan for these
//! bytes, and a function that still has it was wrong at once: machine code relies on it.

use crate::memory::Wrong;
use crate::order::Site;

/// The number of a loan. 0 is none.
pub type Loan = u32;
/// Nobody knows how a pointer was made, for example of a number. What is done through it is not checked.
pub const ANY: Loan = Loan::MAX;

/// How an access gets to its memory: through which loan, and whether by a raw pointer, which may be used whenever its memory is there.
#[derive(Clone, Copy, Default, Debug)]
pub struct Way {
    pub loan: Loan,
    pub raw: bool,
}

impl Way {
    pub const UNKNOWN: Way = Way { loan: ANY, raw: true };
}

#[derive(Default)]
struct Record {
    /// The loan that this one was made through.
    of: Loan,
    /// The allocation and the bytes in it.
    index: u32,
    from: u64,
    to: u64,
    exclusive: bool,
    /// It was made of a raw pointer, which may be used whatever has happened to the borrow that it was made of itself.
    of_raw: bool,
    /// A function has it until it returns.
    held: bool,
    /// It has ended with its function. What was made through it was made through the one before.
    over: bool,
    /// The bytes that somebody else has used.
    lost: Vec<(u64, u64)>,
    /// Where the last time was, or where it was lent.
    site: Site,
}

impl Record {
    /// Whether it is a loan like a new shared one of these bytes would be.
    fn is_same(&self, of: Loan, bytes: (u64, u64)) -> bool {
        self.of == of && (self.from, self.to) == bytes && !self.held && self.lost.is_empty()
    }
}

/// The loans of each allocation that something can conflict with.
#[derive(Default)]
struct Lists {
    exclusive: Vec<Loan>,
    shared: Vec<Loan>,
}

#[derive(Default)]
pub struct Loans {
    all: Vec<Record>,
    free: Vec<Loan>,
    lists: Vec<Lists>,
    /// What the program does now.
    pub site: Site,
    /// What belongs to the last thing that was wrong, and where it was.
    pub conflict: Option<(&'static str, Site)>,
    /// So many records are made before those that nothing refers to are looked for.
    limit: usize,
}

/// Fewer than this are not worth a search. Every access to memory looks at the loans that are left there, so there should not be many.
const FEW: usize = 64;

fn meets(a: (u64, u64), b: (u64, u64)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

impl Loans {
    /// The loan that still counts for something that was made through this one.
    pub fn live(&self, mut l: Loan) -> Loan {
        while l != 0 && l != ANY && self.all[l as usize].over {
            l = self.all[l as usize].of;
        }
        l
    }

    /// Whether there are so many records that the ones without use should go.
    pub fn is_full(&self) -> bool {
        self.all.len() - self.free.len() > self.limit.max(FEW)
    }

    /// Lends bytes of an allocation, through a loan or none.
    pub fn lend(&mut self, index: usize, bytes: (u64, u64), exclusive: bool, held: bool, of: Loan) -> Loan {
        if self.all.is_empty() {
            self.all.push(Record::default());
        }
        let of = self.live(of);
        // One more like the last one says nothing new.
        if !exclusive && !held
            && let Some(l) = self.lists.get(index).and_then(|l| l.shared.last())
            && self.all[*l as usize].is_same(of, bytes)
        {
            return *l;
        }
        let r = Record { of, index: index as u32, from: bytes.0, to: bytes.1, exclusive, of_raw: !held, held, site: self.site, ..Record::default() };
        let l = match self.free.pop() {
            Some(l) => {
                self.all[l as usize] = r;
                l
            }
            None => {
                self.all.push(r);
                self.all.len() as Loan - 1
            }
        };
        while self.lists.len() <= index {
            self.lists.push(Lists::default());
        }
        let list = &mut self.lists[index];
        if exclusive { list.exclusive.push(l) } else { list.shared.push(l) }
        l
    }

    /// The function that got them returns.
    pub fn end(&mut self, held: &[Loan]) {
        for l in held.iter().rev() {
            let r = &mut self.all[*l as usize];
            (r.over, r.held) = (true, false);
            let (index, exclusive) = (r.index as usize, r.exclusive);
            let list = &mut self.lists[index];
            let list = if exclusive { &mut list.exclusive } else { &mut list.shared };
            // It is nearly always the last one.
            if let Some(i) = list.iter().rposition(|x| x == l) {
                list.remove(i);
            }
        }
    }

    /// An allocation has ended.
    pub fn forget(&mut self, index: usize) {
        if let Some(l) = self.lists.get_mut(index) {
            l.exclusive.clear();
            l.shared.clear();
        }
    }

    /// Notes that bytes of an allocation are read or written.
    pub fn used(&mut self, index: usize, bytes: (u64, u64), way: Way, write: bool) -> Result<(), Wrong> {
        // What this goes through has to be left of the loan.
        let loan = self.live(way.loan);
        let mut l = loan;
        while l != 0 && l != ANY {
            let r = &self.all[l as usize];
            if !way.raw && !r.over && r.index as usize == index && r.lost.iter().any(|x| meets(*x, bytes)) {
                self.conflict = Some(("the other way was", r.site));
                return Err(Wrong(format!("{} is used for memory that has been {} another way since it was made", kind(r), if r.exclusive { "used in" } else { "written in" })));
            }
            if r.of_raw && !r.over {
                break;
            }
            l = r.of;
        }
        let Some(lists) = self.lists.get(index) else { return Ok(()) };
        if lists.exclusive.is_empty() && (!write || lists.shared.is_empty()) {
            return Ok(());
        }
        let through = |all: &[Record], x: Loan| {
            let mut l = loan;
            while l != 0 && l != x && l != ANY {
                l = all[l as usize].of;
            }
            l != 0
        };
        for shared in [false, true] {
            if shared && !write {
                break;
            }
            let list = if shared { &lists.shared } else { &lists.exclusive };
            let mut gone = false;
            for x in list {
                let r = &self.all[*x as usize];
                // Not even the one who has it may write through a shared borrow.
                if !meets((r.from, r.to), bytes) || through(&self.all, *x) && (!shared || loan == ANY) {
                    continue;
                }
                if r.held {
                    let what = if write { "written" } else { "read" };
                    self.conflict = Some(("the borrow was lent", r.site));
                    return Err(Wrong(format!("memory is {what} around {} that a function has got and that is still in use there", kind(r))));
                }
                let r = &mut self.all[*x as usize];
                r.site = self.site;
                add(&mut r.lost, (bytes.0.max(r.from), bytes.1.min(r.to)));
                gone |= r.lost[..] == [(r.from, r.to)];
            }
            // Nothing more can be lost of these.
            if gone {
                let all = &self.all;
                let left = |x: &Loan| { let r = &all[*x as usize]; r.lost[..] != [(r.from, r.to)] };
                let lists = &mut self.lists[index];
                if shared { lists.shared.retain(left) } else { lists.exclusive.retain(left) }
                return if shared { Ok(()) } else { self.shared_too(index, bytes, way, write) };
            }
        }
        Ok(())
    }

    /// The second half of an access whose first half has changed the lists.
    fn shared_too(&mut self, index: usize, bytes: (u64, u64), way: Way, write: bool) -> Result<(), Wrong> {
        if write { self.used(index, bytes, Way { raw: true, ..way }, true) } else { Ok(()) }
    }

    /// Forgets the records that none of these loans was made through and that no function has.
    pub fn sweep(&mut self, seen: impl Iterator<Item = Loan>) {
        let mut keep = vec![false; self.all.len()];
        let mut looked = 0;
        let held = self.all.iter().enumerate().filter(|r| r.1.held).map(|r| r.0 as Loan).collect::<Vec<_>>();
        for mut l in seen.chain(held) {
            looked += 1;
            while l != 0 && l != ANY && !std::mem::replace(&mut keep[l as usize], true) {
                l = self.all[l as usize].of;
            }
        }
        for l in &mut self.lists {
            l.exclusive.retain(|x| keep[*x as usize]);
            l.shared.retain(|x| keep[*x as usize]);
        }
        self.free = (1..self.all.len() as Loan).rev().filter(|l| !keep[*l as usize]).collect();
        // A search takes as long as there are pointers, so more of them have to be worth it.
        self.limit = (2 * keep.iter().filter(|k| **k).count()).max(looked / 16);
    }
}

fn kind(r: &Record) -> &'static str {
    if r.exclusive { "an exclusive borrow" } else { "a shared borrow" }
}

/// Adds bytes to a list of parts that do not touch.
fn add(list: &mut Vec<(u64, u64)>, mut new: (u64, u64)) {
    list.retain(|x| {
        let apart = x.1 < new.0 || new.1 < x.0;
        if !apart {
            new = (new.0.min(x.0), new.1.max(x.1));
        }
        apart
    });
    list.push(new);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loans_are_lost_byte_by_byte() {
        let mut l = Loans::default();
        let (none, raw) = (Way::default(), Way { loan: 0, raw: true });
        let a = l.lend(1, (0, 8), true, false, 0);
        let b = l.lend(1, (0, 4), true, false, a);
        let (by_a, by_b) = (Way { loan: a, raw: false }, Way { loan: b, raw: false });
        assert!(l.used(1, (0, 8), by_b, true).is_ok() && l.used(2, (0, 8), raw, true).is_ok());
        // `a` takes back the first two bytes, which does nothing to a raw pointer.
        assert!(l.used(1, (0, 2), by_a, false).is_ok() && l.used(1, (1, 2), by_b, false).is_err() && l.used(1, (2, 4), by_b, true).is_ok());
        assert!(l.used(1, (0, 1), Way { loan: b, raw: true }, true).is_ok());
        // Somebody else reads the last byte.
        assert!(l.used(1, (7, 8), none, false).is_ok() && l.used(1, (7, 8), by_a, false).is_err() && l.used(1, (6, 7), by_a, true).is_ok());
        let s = l.lend(1, (0, 8), false, false, 0);
        let by_s = Way { loan: s, raw: false };
        assert!(l.used(1, (0, 8), raw, false).is_ok() && l.used(1, (0, 8), by_s, false).is_ok() && l.used(1, (3, 4), raw, true).is_ok());
        assert!(l.used(1, (0, 3), by_s, false).is_ok() && l.used(1, (0, 8), by_s, false).is_err());
    }

    #[test]
    fn functions_have_their_loans_for_themselves() {
        let mut l = Loans::default();
        let p = l.lend(1, (0, 8), true, true, 0);
        assert!(l.used(1, (0, 1), Way::default(), false).is_err() && l.used(1, (0, 1), Way { loan: p, raw: true }, true).is_ok());
        let q = l.lend(1, (0, 8), false, true, p);
        assert!(l.used(1, (0, 1), Way { loan: p, raw: false }, false).is_ok() && l.used(1, (0, 1), Way { loan: p, raw: false }, true).is_err());
        l.end(&[q]);
        assert!(l.live(q) == p && l.used(1, (0, 1), Way { loan: q, raw: false }, true).is_ok());
        l.end(&[p]);
        assert!(l.live(q) == 0 && l.used(1, (0, 1), Way::default(), true).is_ok());
        l.sweep([q].into_iter());
        assert!(l.free.is_empty());
        l.sweep(std::iter::empty());
        assert_eq!(l.free.len(), 2);
    }
}
