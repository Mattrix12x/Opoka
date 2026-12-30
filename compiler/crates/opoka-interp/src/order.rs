//! What the threads of a program know of each other (CON-18). Two accesses to one place race if the later one is made
//! by a thread that does not know of the earlier one. An atomic load may find a value that has been replaced already,
//! as long as its thread does not know of the replacement: that is how orderings that are too weak are found here.
//!
//! The rules are those of RC11 for the executions in which every store comes after the ones that were made before it.
//! The order in which `seq_cst` operations run here is their one order, which leaves out some executions that RC11
//! allows, and adds none.

use std::collections::{BTreeMap, VecDeque};

/// For each thread, the time up to which its deeds are known.
#[derive(Clone, Default, Debug, PartialEq)]
struct Clock(Vec<u32>);

/// A thread and a time of it. At time 0, the program had one thread, so everybody knows of it.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Moment {
    thread: u32,
    time: u32,
}

impl Clock {
    fn at(&self, thread: u32) -> u32 {
        self.0.get(thread as usize).copied().unwrap_or(0)
    }
    fn knows(&self, m: Moment) -> bool {
        m.time <= self.at(m.thread)
    }
    fn covers(&self, other: &Clock) -> bool {
        other.0.iter().enumerate().all(|(i, t)| *t <= self.at(i as u32))
    }
    fn set(&mut self, m: Moment) {
        let i = m.thread as usize;
        if self.0.len() <= i {
            self.0.resize(i + 1, 0);
        }
        self.0[i] = self.0[i].max(m.time);
    }
    fn join(&mut self, other: &Clock) {
        if self.0.len() < other.0.len() {
            self.0.resize(other.0.len(), 0);
        }
        self.0.iter_mut().zip(&other.0).for_each(|(a, b)| *a = (*a).max(*b));
    }
    /// The first thread of which another clock knows more.
    fn missing(&self, other: &Clock) -> u32 {
        (0..other.0.len() as u32).find(|i| other.at(*i) > self.at(*i)).unwrap_or(0)
    }
}

/// What happened before a point in the program.
#[derive(Clone, Default, Debug)]
struct View {
    known: Clock,
    /// What was known at the `seq_cst` fences that came before a `seq_cst` fence among this.
    fenced: Clock,
    /// The number of the last `seq_cst` fence among this.
    fence: u64,
}

impl View {
    fn join(&mut self, other: &View) {
        self.known.join(&other.known);
        self.fenced.join(&other.fenced);
        self.fence = self.fence.max(other.fence);
    }
}

#[derive(Default)]
struct Knowledge {
    now: View,
    /// What came with the values of relaxed loads. An acquire fence makes it known.
    found: View,
    /// What was known at the last release fence. Relaxed stores pass it on.
    released: View,
}

/// A value that was stored in an atomic place.
#[derive(Clone)]
struct Stored {
    value: u128,
    by: Moment,
    /// What a thread learns that finds the value with an acquire load.
    view: View,
    /// When each thread found it first.
    loads: Clock,
    /// The number of the operation if it was `seq_cst`, or 0.
    number: u64,
}

struct Atom {
    size: u32,
    loads: Clock,
    stores: Clock,
    /// The last one is what memory holds.
    values: VecDeque<Stored>,
}

/// How many values of an atomic place are kept.
const KEPT: usize = 12;

/// Where in the program something happened: a function, a block and a statement.
pub type Site = u64;

/// The last accesses to a few bytes that are always used together.
#[derive(Clone, Copy, Default)]
struct Cell {
    write: Moment,
    /// The last read. If there were several that do not know of each other, their number in `many` with `MANY` as the thread.
    read: Moment,
    written_at: Site,
    read_at: Site,
}

const MANY: u32 = u32::MAX;

/// The accesses to one allocation since the program has had a second thread.
pub struct Shadow {
    /// A cell has `1 << unit` bytes.
    unit: u32,
    size: u64,
    cells: Vec<Cell>,
    many: Vec<Clock>,
    /// The atomic places by their offsets.
    atoms: BTreeMap<u64, Atom>,
}

impl Shadow {
    fn new(size: u64, birth: Cell) -> Shadow {
        Shadow { unit: 3, size, cells: vec![birth; size.div_ceil(8) as usize], many: Vec::new(), atoms: BTreeMap::new() }
    }
    /// The record of memory that was there before the program had a second thread.
    pub fn before(size: u64) -> Shadow {
        Shadow::new(size, Cell::default())
    }
    /// The cells of a part of the allocation, after making them small enough for it.
    fn cells(&mut self, offset: u64, size: u64) -> std::ops::Range<usize> {
        let end = offset + size;
        let fits = |unit: u32| offset.is_multiple_of(1 << unit) && (end.is_multiple_of(1 << unit) || end == self.size);
        if !fits(self.unit) {
            let unit = (0..self.unit).rev().find(|u| fits(*u)).unwrap_or(0);
            let each = 1usize << (self.unit - unit);
            let count = self.size.div_ceil(1 << unit) as usize;
            self.cells = self.cells.iter().flat_map(|c| std::iter::repeat_n(*c, each)).take(count).collect();
            self.unit = unit;
        }
        (offset >> self.unit) as usize..end.div_ceil(1 << self.unit) as usize
    }
    /// The atomic places that a part of the allocation touches.
    fn touched(&self, offset: u64, size: u64) -> Vec<u64> {
        self.atoms.range(offset.saturating_sub(16)..offset + size).filter(|(at, a)| *at + a.size as u64 > offset).map(|x| *x.0).collect()
    }
}

/// The orderings, as `core.sync.Ordering` numbers them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ordering {
    Relaxed,
    Acquire,
    Release,
    AcqRel,
    SeqCst,
}

impl Ordering {
    pub fn of(tag: u128) -> Option<Ordering> {
        Some(match tag {
            0 => Ordering::Relaxed,
            1 => Ordering::Acquire,
            2 => Ordering::Release,
            3 => Ordering::AcqRel,
            4 => Ordering::SeqCst,
            _ => return None,
        })
    }
    fn acquires(self) -> bool {
        matches!(self, Ordering::Acquire | Ordering::AcqRel | Ordering::SeqCst)
    }
    fn releases(self) -> bool {
        matches!(self, Ordering::Release | Ordering::AcqRel | Ordering::SeqCst)
    }
}

/// Two accesses that nothing orders.
pub struct Race {
    mine: &'static str,
    theirs: &'static str,
    /// The other thread, and where it did that if it is known.
    pub thread: u32,
    pub site: Option<Site>,
}

impl Race {
    pub fn what(&self) -> String {
        format!("data race: this thread {} memory that another thread has {}, and nothing says which of them is first (CON-9)", self.mine, self.theirs)
    }
}

/// Numbers that look random and are the same in every run (SplitMix64).
#[derive(Clone)]
pub struct Dice(pub u64);

impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }
    /// A number from 0, below another.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

pub struct Order {
    threads: Vec<Knowledge>,
    now: usize,
    /// What is being run.
    pub site: Site,
    /// What was known at all `seq_cst` fences, and the number of `seq_cst` operations so far.
    fences: View,
    count: u64,
    /// Chooses the values that loads find. Without it, they find the last one.
    dice: Option<Dice>,
}

impl Default for Order {
    fn default() -> Order {
        Order::new(None)
    }
}

type Found<T> = Result<T, Race>;

impl Order {
    /// A program with one thread.
    pub fn new(dice: Option<Dice>) -> Order {
        Order { threads: vec![Knowledge::default()], now: 0, site: 0, fences: View::default(), count: 0, dice }
    }

    fn moment(&self) -> Moment {
        let thread = self.now as u32;
        Moment { thread, time: self.threads[self.now].now.known.at(thread) }
    }
    /// What comes from now on is not known to those who learn what is known now.
    fn tick(&mut self) {
        let m = self.moment();
        self.threads[self.now].now.known.set(Moment { time: m.time + 1, ..m });
    }
    fn known(&self) -> &Clock {
        &self.threads[self.now].now.known
    }

    /// A new thread, which knows what the one knows that starts it.
    pub fn start(&mut self) {
        let mut now = self.threads[self.now].now.clone();
        now.known.set(Moment { thread: self.threads.len() as u32, time: 1 });
        self.threads.push(Knowledge { now, ..Knowledge::default() });
        self.tick();
    }
    pub fn turn_to(&mut self, thread: usize) {
        self.now = thread;
    }
    /// The running thread has waited for the end of another one.
    pub fn joined(&mut self, thread: usize) {
        let theirs = self.threads[thread].now.clone();
        self.threads[self.now].now.join(&theirs);
    }

    fn stamp(&self) -> Cell {
        Cell { write: self.moment(), read: Moment::default(), written_at: self.site, read_at: 0 }
    }
    /// The record of memory that is allocated now.
    pub fn born(&self, size: u64) -> Shadow {
        Shadow::new(size, self.stamp())
    }
    /// The same in the place of an old record.
    pub fn birth(&self, s: &mut Shadow, size: u64) {
        (s.unit, s.size) = (3, size);
        s.cells.clear();
        s.cells.resize(size.div_ceil(8) as usize, self.stamp());
        s.many.clear();
        s.atoms.clear();
    }

    pub fn read(&self, s: &mut Shadow, offset: u64, size: u64) -> Found<()> {
        let me = self.moment();
        for i in s.cells(offset, size) {
            let c = &mut s.cells[i];
            if c.read == me {
                continue;
            }
            if !self.known().knows(c.write) {
                return Err(Race { mine: "reads", theirs: "written", thread: c.write.thread, site: Some(c.written_at) });
            }
            if c.read.thread == MANY {
                s.many[c.read.time as usize].set(me);
            } else if self.known().knows(c.read) {
                c.read = me;
            } else {
                let mut both = Clock::default();
                both.set(c.read);
                both.set(me);
                c.read = Moment { thread: MANY, time: s.many.len() as u32 };
                s.many.push(both);
            }
            c.read_at = self.site;
        }
        if !s.atoms.is_empty() {
            for a in s.touched(offset, size) {
                let stores = &s.atoms[&a].stores;
                if !self.known().covers(stores) {
                    return Err(Race { mine: "reads", theirs: "stored atomically", thread: self.known().missing(stores), site: None });
                }
            }
        }
        Ok(())
    }

    /// Nobody may be using a cell that is written.
    fn alone(&self, s: &Shadow, i: usize, mine: &'static str) -> Found<()> {
        let c = &s.cells[i];
        if !self.known().knows(c.write) {
            return Err(Race { mine, theirs: "written", thread: c.write.thread, site: Some(c.written_at) });
        }
        if c.read.thread == MANY {
            let all = &s.many[c.read.time as usize];
            if !self.known().covers(all) {
                return Err(Race { mine, theirs: "read", thread: self.known().missing(all), site: None });
            }
        } else if !self.known().knows(c.read) {
            return Err(Race { mine, theirs: "read", thread: c.read.thread, site: Some(c.read_at) });
        }
        Ok(())
    }

    /// The access to memory that is being written, or freed.
    pub fn write(&self, s: &mut Shadow, offset: u64, size: u64, mine: &'static str) -> Found<()> {
        let stamp = self.stamp();
        for i in s.cells(offset, size) {
            if s.cells[i].write != stamp.write || s.cells[i].read != Moment::default() {
                self.alone(s, i, mine)?;
            }
            s.cells[i] = stamp;
        }
        if !s.atoms.is_empty() {
            for a in s.touched(offset, size) {
                self.settled(&s.atoms[&a], mine)?;
                s.atoms.remove(&a);
            }
        }
        Ok(())
    }
    /// Whether the thread knows of all that has been done with an atomic place.
    fn settled(&self, a: &Atom, mine: &'static str) -> Found<()> {
        for (all, theirs) in [(&a.stores, "stored atomically"), (&a.loads, "loaded atomically")] {
            if !self.known().covers(all) {
                return Err(Race { mine, theirs, thread: self.known().missing(all), site: None });
            }
        }
        Ok(())
    }

    /// The record of an atomic place, for a load or for something that also stores.
    fn atom<'s>(&self, s: &'s mut Shadow, offset: u64, size: u32, value: u128, stores: bool) -> Found<&'s mut Atom> {
        let mine = if stores { "stores atomically" } else { "loads atomically" };
        for i in s.cells(offset, size as u64) {
            if stores {
                self.alone(s, i, mine)?;
            } else if !self.known().knows(s.cells[i].write) {
                return Err(Race { mine, theirs: "written", thread: s.cells[i].write.thread, site: Some(s.cells[i].written_at) });
            }
        }
        for a in s.touched(offset, size as u64) {
            if (a, s.atoms[&a].size) != (offset, size) {
                self.settled(&s.atoms[&a], mine)?;
                s.atoms.remove(&a);
            }
        }
        // What is there now was written by somebody who everybody knows of that may use it.
        Ok(s.atoms.entry(offset).or_insert_with(|| {
            let mut values = VecDeque::new();
            values.push_back(Stored { value, by: Moment::default(), view: View::default(), loads: Clock::default(), number: 0 });
            Atom { size, loads: Clock::default(), stores: Clock::default(), values }
        }))
    }

    /// Whether a load by the running thread must not find a value from before another one.
    fn replaced(&self, by: &Stored, order: Ordering) -> bool {
        let sees = |c: &Clock| c.knows(by.by) || by.loads.0.iter().enumerate().any(|(i, t)| *t > 0 && *t <= c.at(i as u32));
        let me = &self.threads[self.now].now;
        sees(&me.known) || sees(&me.fenced) || by.number != 0 && by.number < me.fence || order == Ordering::SeqCst && (by.number != 0 || sees(&self.fences.known))
    }

    /// What a thread learns with a value, and what it leaves there.
    fn found(&mut self, stored: &mut Stored, order: Ordering) {
        let me = self.moment();
        if stored.loads.at(me.thread) == 0 {
            stored.loads.set(me);
        }
        let k = &mut self.threads[self.now];
        if order.acquires() { k.now.join(&stored.view) } else { k.found.join(&stored.view) }
    }

    /// The value that an atomic load finds, in a place that holds `value`.
    pub fn load(&mut self, s: &mut Shadow, offset: u64, size: u32, value: u128, order: Ordering, last: bool) -> Found<u128> {
        let me = self.moment();
        let atom = self.atom(s, offset, size, value, false)?;
        atom.loads.set(me);
        let newest = atom.values.len() - 1;
        let oldest = (0..=newest).rev().find(|i| *i == 0 || self.replaced(&atom.values[*i], order)).unwrap_or(newest);
        let mut i = newest;
        if let (false, Some(d)) = (last, &mut self.dice) {
            // The last value half of the time, the one before it a quarter, and so on.
            while i > oldest && d.below(2) == 0 {
                i -= 1;
            }
        }
        if order == Ordering::SeqCst {
            self.count += 1;
        }
        let value = atom.values[i].value;
        self.found(&mut atom.values[i], order);
        Ok(value)
    }

    /// An atomic place gets a new value in the place of the old one. With `after`, it replaces the last one and no other can come between: what a
    /// thread learns with that, it also learns with the new one.
    pub fn store(&mut self, s: &mut Shadow, offset: u64, size: u32, (old, new): (u128, u128), order: Ordering, after: bool) -> Found<()> {
        let me = self.moment();
        let atom = self.atom(s, offset, size, old, true)?;
        let mut view = View::default();
        if after {
            atom.loads.set(me);
            let last = atom.values.back_mut().expect("there is a value");
            view = last.view.clone();
            self.found(last, order);
        }
        atom.stores.set(me);
        view.join(if order.releases() { &self.threads[self.now].now } else { &self.threads[self.now].released });
        self.count += (order == Ordering::SeqCst) as u64;
        let number = if order == Ordering::SeqCst { self.count } else { 0 };
        atom.values.push_back(Stored { value: new, by: me, view, loads: Clock::default(), number });
        if atom.values.len() > KEPT {
            atom.values.pop_front();
        }
        if order.releases() {
            self.tick();
        }
        Ok(())
    }

    pub fn fence(&mut self, order: Ordering) {
        let k = &mut self.threads[self.now];
        if order.acquires() {
            let found = k.found.clone();
            k.now.join(&found);
        }
        if order == Ordering::SeqCst {
            self.count += 1;
            k.now.fence = self.count;
            k.now.fenced.join(&self.fences.known);
            self.fences.known.join(&k.now.known);
        }
        if order.releases() {
            k.released = k.now.clone();
            self.tick();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Ordering::*;

    /// Threads that use two atomic places and one ordinary one, step by step.
    struct Play {
        order: Order,
        shadow: Shadow,
        values: [u128; 3],
    }

    impl Play {
        fn new(threads: usize) -> Play {
            let mut order = Order::default();
            (1..threads).for_each(|_| order.start());
            Play { order, shadow: Shadow::before(24), values: [0; 3] }
        }
        fn store(&mut self, t: usize, at: usize, v: u128, o: Ordering) {
            self.order.turn_to(t);
            assert!(self.order.store(&mut self.shadow, 8 * at as u64, 4, (self.values[at], v), o, false).is_ok());
            self.values[at] = v;
        }
        fn add(&mut self, t: usize, at: usize, v: u128, o: Ordering) {
            self.order.turn_to(t);
            assert!(self.order.store(&mut self.shadow, 8 * at as u64, 4, (self.values[at], self.values[at] + v), o, true).is_ok());
            self.values[at] += v;
        }
        /// All the values that a load can find now.
        fn can_find(&mut self, t: usize, at: usize, o: Ordering) -> Vec<u128> {
            self.order.turn_to(t);
            let atom = self.order.atom(&mut self.shadow, 8 * at as u64, 4, self.values[at], false).ok().expect("no race");
            let newest = atom.values.len() - 1;
            let oldest = (0..=newest).rev().find(|i| *i == 0 || self.order.replaced(&atom.values[*i], o)).unwrap_or(newest);
            atom.values.iter().skip(oldest).map(|s| s.value).collect()
        }
        fn load(&mut self, t: usize, at: usize, o: Ordering) -> u128 {
            self.order.turn_to(t);
            self.order.load(&mut self.shadow, 8 * at as u64, 4, self.values[at], o, true).ok().expect("no race")
        }
        fn fence(&mut self, t: usize, o: Ordering) {
            self.order.turn_to(t);
            self.order.fence(o);
        }
        fn write(&mut self, t: usize) -> bool {
            self.order.turn_to(t);
            self.order.write(&mut self.shadow, 16, 8, "writes").is_ok()
        }
        fn read(&mut self, t: usize) -> bool {
            self.order.turn_to(t);
            self.order.read(&mut self.shadow, 16, 8).is_ok()
        }
    }

    #[test]
    fn a_message_is_passed_on() {
        for (store, load, fine) in [(Release, Acquire, true), (SeqCst, SeqCst, true), (Relaxed, Acquire, false), (Release, Relaxed, false)] {
            let mut p = Play::new(2);
            assert!(p.write(0));
            p.store(0, 0, 1, store);
            // Only a `seq_cst` load has to find the last `seq_cst` store.
            assert_eq!(p.can_find(1, 0, load), if load == SeqCst { vec![1] } else { vec![0, 1] });
            assert_eq!(p.load(1, 0, load), 1);
            // It never goes back.
            assert_eq!(p.can_find(1, 0, load), [1]);
            assert_eq!(p.read(1), fine, "{store:?} {load:?}");
        }
        // The same with fences around relaxed accesses.
        for (before, after, fine) in [(true, true, true), (true, false, false), (false, true, false)] {
            let mut p = Play::new(2);
            assert!(p.write(0));
            if before {
                p.fence(0, Release);
            }
            p.store(0, 0, 1, Relaxed);
            assert_eq!(p.load(1, 0, Relaxed), 1);
            if after {
                p.fence(1, Acquire);
            }
            assert_eq!(p.read(1), fine);
        }
    }

    #[test]
    fn what_comes_after_a_release_is_not_known() {
        let mut p = Play::new(2);
        p.store(0, 0, 1, Release);
        assert!(p.write(0));
        assert_eq!(p.load(1, 0, Acquire), 1);
        assert!(!p.read(1));
    }

    #[test]
    fn a_chain_of_updates_passes_on_what_began_it() {
        let mut p = Play::new(3);
        assert!(p.write(0));
        p.store(0, 0, 1, Release);
        p.add(1, 0, 1, Relaxed);
        assert_eq!(p.load(2, 0, Acquire), 2);
        assert!(p.read(2));
        // A store of its own ends the chain.
        let mut p = Play::new(3);
        assert!(p.write(0));
        p.store(0, 0, 1, Release);
        p.store(1, 0, 2, Relaxed);
        assert_eq!(p.load(2, 0, Acquire), 2);
        assert!(!p.read(2));
    }

    /// Each thread stores in one place and looks at the other.
    #[test]
    fn two_that_miss_each_other() {
        let mut p = Play::new(2);
        p.store(0, 0, 1, Release);
        p.store(1, 1, 1, Release);
        assert_eq!((p.can_find(0, 1, Acquire), p.can_find(1, 0, Acquire)), (vec![0, 1], vec![0, 1]));
        let mut p = Play::new(2);
        p.store(0, 0, 1, SeqCst);
        p.store(1, 1, 1, SeqCst);
        assert_eq!((p.can_find(0, 1, SeqCst), p.can_find(1, 0, SeqCst)), (vec![1], vec![1]));
        // Relaxed, with fences between the store and the load.
        let mut p = Play::new(2);
        p.store(0, 0, 1, Relaxed);
        p.store(1, 1, 1, Relaxed);
        p.fence(0, SeqCst);
        assert_eq!(p.can_find(0, 1, Relaxed), [0, 1]);
        p.fence(1, SeqCst);
        assert_eq!(p.can_find(1, 0, Relaxed), [1]);
    }

    /// Two threads look at two places that others have written, in different orders.
    #[test]
    fn all_agree_on_one_order_only_if_they_ask_for_it() {
        for (store, load, both) in [(Release, Acquire, true), (SeqCst, SeqCst, false)] {
            let mut p = Play::new(4);
            p.store(0, 0, 1, store);
            assert_eq!(p.load(2, 0, load), 1);
            p.store(1, 1, 1, store);
            assert_eq!(p.can_find(2, 1, load).contains(&0), both);
            assert_eq!(p.load(3, 1, load), 1);
            assert_eq!(p.can_find(3, 0, load).contains(&0), both);
        }
    }

    #[test]
    fn what_one_thread_has_seen_another_learns() {
        let mut p = Play::new(3);
        p.store(0, 0, 1, Relaxed);
        assert_eq!(p.load(1, 0, Relaxed), 1);
        p.store(1, 1, 1, Release);
        assert_eq!(p.load(2, 1, Acquire), 1);
        assert_eq!(p.can_find(2, 0, Relaxed), [1]);
    }

    #[test]
    fn ordinary_and_atomic_accesses_do_not_mix() {
        let mut p = Play::new(2);
        assert!(p.write(0));
        p.order.turn_to(1);
        assert!(p.order.store(&mut p.shadow, 16, 8, (0, 1), SeqCst, false).is_err());
        assert!(p.order.load(&mut p.shadow, 16, 8, 0, SeqCst, true).is_err());
        for (thread, fine) in [(0, true), (1, false)] {
            for access in [Play::read, Play::write] {
                let mut p = Play::new(2);
                p.store(0, 2, 1, SeqCst);
                assert_eq!(access(&mut p, thread), fine);
            }
        }
        // Nor do atomic accesses of different sizes.
        let mut p = Play::new(2);
        p.store(0, 0, 1, SeqCst);
        p.order.turn_to(1);
        assert!(p.order.load(&mut p.shadow, 0, 2, 0, SeqCst, true).is_err());
        p.order.turn_to(0);
        assert!(p.order.load(&mut p.shadow, 0, 2, 0, SeqCst, true).is_ok());
    }

    #[test]
    fn reads_by_several_threads_all_count() {
        let mut p = Play::new(3);
        assert!(p.read(0) && p.read(1) && p.read(2));
        p.store(1, 0, 1, Release);
        assert_eq!(p.load(0, 0, Acquire), 1);
        assert!(!p.write(0));
        p.store(2, 1, 1, Release);
        assert_eq!(p.load(0, 1, Acquire), 1);
        assert!(p.write(0));
    }

    #[test]
    fn parts_of_a_word_are_apart() {
        let mut order = Order::default();
        order.start();
        let mut s = Shadow::before(16);
        for (t, at) in [(0, 0), (1, 4), (0, 8), (1, 13)] {
            order.turn_to(t);
            assert!(order.write(&mut s, at, 1, "writes").is_ok());
        }
        order.turn_to(0);
        assert!(order.write(&mut s, 1, 3, "writes").is_ok() && order.write(&mut s, 4, 1, "writes").is_err());
        assert!(order.read(&mut s, 8, 5).is_ok() && order.read(&mut s, 8, 8).is_err());
    }
}
