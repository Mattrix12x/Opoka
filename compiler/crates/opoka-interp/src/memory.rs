//! Memory in which every access is checked. An address holds the number of an allocation and an
//! offset in it, so a pointer that has left its allocation, or outlived it, is always noticed. It
//! begins with a mark, so numbers that a program takes for addresses can be told apart. Each byte also knows whether anybody has
//! written it, and between the variables of a function whose addresses are taken are bytes that belong to nobody.

use crate::loans::{Loan, Loans, Way, ANY};
use crate::order::{Dice, Order, Ordering, Race, Shadow, Site};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct Allocation {
    /// Tells the uses of one entry of the table apart.
    generation: u8,
    live: bool,
    align: u64,
    data: Vec<u8>,
    /// What is known of each byte.
    state: Vec<u8>,
    /// Where the bytes begin that belong to nobody, in order.
    gaps: Rc<[u64]>,
    /// Who has used it since the program has had several threads.
    shadow: RefCell<Option<Shadow>>,
    /// Through which loan the pointer was made that is in each eight bytes. Empty if there is none.
    loans: Vec<Loan>,
    /// Bytes of it have been lent.
    lent: bool,
}

#[derive(Default)]
pub struct Memory {
    table: Vec<Allocation>,
    free: Vec<u32>,
    /// The bytes of all live allocations.
    used: u64,
    /// What the threads know of each other, and whether accesses are compared with that: the program has several
    /// threads, and it is the program that runs and not the compiler.
    order: RefCell<Order>,
    watching: bool,
    /// The race that was found last.
    race: RefCell<Option<Race>>,
    pub(crate) loans: RefCell<Loans>,
}

/// The bytes that a program can use here at one time.
pub const MOST_MEMORY: u64 = 1 << 30;

pub type Address = u64;

/// What an unsafe operation did that it must not (UNS-5).
pub struct Wrong(pub String);

type Answer<T> = Result<T, Wrong>;

/// Nobody has written this byte.
const EMPTY: u8 = 0;
const WRITTEN: u8 = 1;
/// This one is between two variables.
const GAP: u8 = 2;
/// How many bytes are between two variables.
pub const GAP_SIZE: u64 = 32;

const INDEX: u32 = 24;
const GENERATIONS: u8 = 1 << 6;
/// The two highest bits of every address here. No processor has memory at such an address.
const MARK: u64 = 0b01;

/// Whether an address belongs to the interpreter. Others are numbers that a program has chosen.
pub fn is_ours(a: Address) -> bool {
    a >> 62 == MARK
}
/// The address of the first byte of the allocation that an address is in.
pub fn start(a: Address) -> Address {
    a >> 32 << 32
}

fn unwritten(state: u8) -> Wrong {
    Wrong(if state == GAP { "an access is outside of the variable that the pointer was made of" } else { "memory is read that nobody has written" }.into())
}
pub fn misaligned(address: Address, align: u64) -> Wrong {
    Wrong(format!("an address is no multiple of {align}, which the type needs, but {} more", address % align))
}
fn fill(state: &mut [u8]) -> Answer<()> {
    if state.contains(&GAP) {
        return Err(unwritten(GAP));
    }
    state.fill(WRITTEN);
    Ok(())
}

impl Allocation {
    /// Something without a loan is written here.
    fn no_pointer(&mut self, at: usize, size: usize) {
        if !self.loans.is_empty() {
            for w in at / 8..(at + size).div_ceil(8) {
                // A part of a pointer that stays makes a pointer that nobody knows.
                let whole = at <= 8 * w && 8 * w + 8 <= at + size;
                self.loans[w] = if whole || self.loans[w] == 0 { 0 } else { ANY };
            }
        }
    }
    /// What is copied from `from` in an allocation with these loans is at `at` now.
    fn pointers(&mut self, loans: &[Loan], from: usize, at: usize, size: usize) {
        let any = !loans.is_empty() && loans[from / 8..(from + size).div_ceil(8)].iter().any(|l| *l != 0);
        if !any {
            return self.no_pointer(at, size);
        }
        if self.loans.is_empty() {
            self.loans.resize(self.data.len().div_ceil(8), 0);
        }
        for w in at / 8..(at + size).div_ceil(8) {
            let whole = at <= 8 * w && 8 * w + 8 <= at + size;
            self.loans[w] = if whole && from % 8 == at % 8 { loans[(8 * w + from - at) / 8] } else { ANY };
        }
    }
}

impl Memory {
    // ---- loans ----

    fn index(address: Address) -> usize {
        (address >> 32) as usize & ((1 << INDEX) - 1)
    }
    /// The loan that the pointer was made through that is at an address.
    pub fn loan_at(&self, address: Address) -> Loan {
        match self.table.get(Memory::index(address)) {
            Some(a) if is_ours(address) && !a.loans.is_empty() => {
                let at = address as u32 as usize;
                if at.is_multiple_of(8) { a.loans.get(at / 8).copied().unwrap_or(0) } else { ANY }
            }
            // Loans are not noted for those that are not at a multiple of 8.
            _ => if address.is_multiple_of(8) { 0 } else { ANY },
        }
    }
    /// The pointer that has just been written at an address was made through this loan.
    pub fn made_through(&mut self, address: Address, loan: Loan) {
        if loan != 0 && is_ours(address) && address.is_multiple_of(8) && let Some(a) = self.table.get_mut(Memory::index(address)) {
            if a.loans.is_empty() {
                a.loans.resize(a.data.len().div_ceil(8), 0);
            }
            if let Some(l) = a.loans.get_mut(address as u32 as usize / 8) {
                *l = loan;
            }
        }
    }
    /// Lends bytes that are there. Returns the loan for the pointer to them.
    pub fn lend(&mut self, address: Address, size: u64, exclusive: bool, held: bool, of: Loan) -> Loan {
        if size == 0 || !is_ours(address) {
            return of;
        }
        let (index, at) = (Memory::index(address), address as u32 as u64);
        self.table[index].lent = true;
        self.loans.get_mut().lend(index, (at, at + size), exclusive, held, of)
    }
    /// Notes that bytes are read or written in this way (UNS-6). Whether they are there is asked elsewhere.
    #[inline]
    pub fn used(&self, address: Address, size: u64, way: Way, write: bool) -> Answer<()> {
        let index = Memory::index(address);
        if size == 0 || way.loan == ANY || way.loan == 0 && !self.table.get(index).is_some_and(|a| a.lent) || !is_ours(address) {
            return Ok(());
        }
        let at = address as u32 as u64;
        self.loans.borrow_mut().used(index, (at, at + size), way, write)
    }
    /// The memory at an address is given back in this way.
    pub fn given_back(&self, address: Address, way: Way) -> Answer<()> {
        let size = self.table.get(Memory::index(address)).map_or(0, |a| a.data.len() as u64);
        self.used(start(address), size, Way { raw: true, ..way }, true)
    }
    /// Forgets the loans that no pointer was made through, neither in memory nor among these.
    pub fn sweep(&mut self, others: Vec<Loan>) {
        let stored = self.table.iter().filter(|a| a.live).flat_map(|a| a.loans.iter().copied());
        self.loans.get_mut().sweep(stored.chain(others));
    }

    // ---- memory ----

    /// The address of new memory, unless there is not enough left.
    pub fn allocate(&mut self, size: u64, align: u64) -> Option<Address> {
        if size > MOST_MEMORY - self.used {
            return None;
        }
        self.used += size;
        let index = match self.free.pop() {
            Some(i) => i,
            None => {
                if self.table.is_empty() {
                    self.table.push(Allocation::default()); // no address is null
                }
                self.table.push(Allocation::default());
                self.table.len() as u32 - 1
            }
        };
        let a = &mut self.table[index as usize];
        a.live = true;
        a.align = align;
        a.data.clear();
        a.data.resize(size as usize, 0);
        a.state.clear();
        a.state.resize(size as usize, EMPTY);
        a.gaps = Rc::default();
        a.loans.clear();
        a.lent = false;
        match a.shadow.get_mut() {
            Some(s) if self.watching => self.order.get_mut().birth(s, size),
            s => *s = self.watching.then(|| self.order.get_mut().born(size)),
        }
        Some(MARK << 62 | ((a.generation as u64) << INDEX | index as u64) << 32)
    }

    pub fn release(&mut self, address: Address) -> Answer<()> {
        let index = self.find(address, 0)?;
        if address as u32 != 0 {
            return Err(Wrong("memory is given back through a pointer into its middle".into()));
        }
        // Without a record, no thread but the first has seen it.
        if self.watching && self.table[index].shadow.get_mut().is_some() {
            self.written(index, 0, self.table[index].data.len() as u64, "gives back")?;
        }
        if self.table[index].lent {
            self.loans.get_mut().forget(index);
        }
        let a = &mut self.table[index];
        self.used -= a.data.len() as u64;
        a.live = false;
        a.generation = (a.generation + 1) % GENERATIONS;
        if a.data.capacity() > 4096 {
            a.data = Vec::new();
            a.state = Vec::new();
        }
        self.free.push(index as u32);
        Ok(())
    }

    /// The same as `realloc`: new memory with what was in the old one, which ends.
    pub fn reallocate(&mut self, address: Address, size: u64, align: u64) -> Answer<Option<Address>> {
        let before = self.table[self.find(address, 0)?].data.len() as u64;
        let Some(new) = self.allocate(size, align) else { return Ok(None) };
        self.copy(new, address, before.min(size))?;
        self.release(address)?;
        Ok(Some(new))
    }

    fn find(&self, address: Address, size: u64) -> Answer<usize> {
        let index = (address >> 32) as usize & ((1 << INDEX) - 1);
        let generation = (address >> (32 + INDEX)) as u8 % GENERATIONS;
        let Some(a) = self.table.get(index).filter(|a| is_ours(address) && index != 0 && a.generation == generation && a.live) else {
            let what = match address {
                0 => "a null pointer is followed",
                1..4096 => "a pointer to nothing is followed",
                a if is_ours(a) => "a pointer is followed to memory that has ended",
                _ => "a pointer is followed that is only a number: in the interpreter there is nothing at such an address",
            };
            return Err(Wrong(what.into()));
        };
        let offset = address as u32 as u64;
        if offset + size > a.data.len() as u64 {
            return Err(Wrong(format!("{size} bytes at offset {offset} are outside an allocation of {} bytes", a.data.len())));
        }
        Ok(index)
    }

    /// Bytes that belong to nobody begin at these offsets of an allocation.
    pub fn separate(&mut self, address: Address, gaps: &Rc<[u64]>) {
        if !gaps.is_empty()
            && let Ok(i) = self.find(address, 0) {
                let a = &mut self.table[i];
                gaps.iter().for_each(|g| a.state[*g as usize..(*g + GAP_SIZE) as usize].fill(GAP));
                a.gaps = gaps.clone();
            }
    }

    /// Bytes that say something: somebody has written all of them.
    pub fn bytes(&self, address: Address, size: u64) -> Answer<&[u8]> {
        let all = self.raw(address, size)?;
        if size > 0 {
            let at = address as u32 as usize;
            let state = &self.table[(address >> 32) as usize & ((1 << INDEX) - 1)].state[at..at + size as usize];
            if let Some(s) = state.iter().find(|s| **s != WRITTEN) {
                return Err(unwritten(*s));
            }
        }
        Ok(all)
    }
    /// Bytes as they are. Those that nobody has written are 0.
    pub fn raw(&self, address: Address, size: u64) -> Answer<&[u8]> {
        if size == 0 {
            return Ok(&[]);
        }
        let i = self.find(address, size)?;
        let at = address as u32 as usize;
        if self.watching {
            self.seen(i, at as u64, size)?;
        }
        Ok(&self.table[i].data[at..at + size as usize])
    }
    pub fn bytes_mut(&mut self, address: Address, size: u64) -> Answer<&mut [u8]> {
        if size == 0 {
            return Ok(&mut []);
        }
        let i = self.find(address, size)?;
        let at = address as u32 as usize;
        if self.watching {
            self.written(i, at as u64, size, "writes")?;
        }
        let a = &mut self.table[i];
        fill(&mut a.state[at..at + size as usize])?;
        a.no_pointer(at, size as usize);
        Ok(&mut a.data[at..at + size as usize])
    }

    pub fn read(&self, address: Address, size: u64) -> Answer<u128> {
        let mut out = [0; 16];
        out[..size as usize].copy_from_slice(self.bytes(address, size)?);
        Ok(u128::from_le_bytes(out))
    }
    pub fn write(&mut self, address: Address, size: u64, value: u128) -> Answer<()> {
        self.bytes_mut(address, size)?.copy_from_slice(&value.to_le_bytes()[..size as usize]);
        Ok(())
    }
    /// Copies the first element of an array to the others.
    pub fn repeat(&mut self, first: Address, size: u64, count: u64) -> Answer<()> {
        let (all, mut done) = (size * count, size);
        while done < all {
            let n = done.min(all - done);
            self.copy(first + done, first, n)?;
            done += n;
        }
        Ok(())
    }
    pub fn copy(&mut self, to: Address, from: Address, size: u64) -> Answer<()> {
        if size == 0 || to == from {
            return Ok(());
        }
        let (a, b) = (self.find(from, size)?, self.find(to, size)?);
        let (x, y, n) = (from as u32 as usize, to as u32 as usize, size as usize);
        if self.watching {
            self.seen(a, x as u64, size)?;
            self.written(b, y as u64, size, "writes")?;
        }
        // What nobody has written may be moved, as the space between two fields is, and stays so.
        if self.table[a].state[x..x + n].contains(&GAP) || self.table[b].state[y..y + n].contains(&GAP) {
            return Err(unwritten(GAP));
        }
        if a == b {
            self.table[a].data.copy_within(x..x + n, y);
            self.table[a].state.copy_within(x..x + n, y);
            if !self.table[a].loans.is_empty() {
                // Only the words that are copied.
                let first = x / 8;
                let loans = self.table[a].loans[first..(x + n).div_ceil(8)].to_vec();
                self.table[a].pointers(&loans, x - 8 * first, y, n);
            }
            return Ok(());
        }
        // Two parts of one table cannot be borrowed at once, so the bytes that are read leave it for a moment.
        let from = std::mem::take(&mut self.table[a].data);
        self.table[b].data[y..y + n].copy_from_slice(&from[x..x + n]);
        self.table[a].data = from;
        let from = std::mem::take(&mut self.table[a].state);
        self.table[b].state[y..y + n].copy_from_slice(&from[x..x + n]);
        self.table[a].state = from;
        let from = std::mem::take(&mut self.table[a].loans);
        self.table[b].pointers(&from, x, y, n);
        self.table[a].loans = from;
        Ok(())
    }

    /// Whether a borrow of so many bytes may begin at an address: they are there, and at a multiple of what the type needs.
    pub fn borrowed(&self, address: Address, size: u64, align: u64) -> Answer<()> {
        if !address.is_multiple_of(align) {
            return Err(misaligned(address, align));
        }
        if size > 0 {
            let (i, at) = (self.find(address, size)?, address as u32 as usize);
            // The gaps are wider than most types, and a type that is wider has one at its end.
            if self.table[i].state[at] == GAP || self.table[i].state[at + size as usize - 1] == GAP {
                return Err(unwritten(GAP));
            }
        }
        Ok(())
    }

    /// Where a pointer leads that is moved by so many bytes. It stays in what it points into, or goes just behind it.
    pub fn moved(&self, address: Address, by: i64) -> Answer<Address> {
        let to = address.wrapping_add(by as u64);
        // A number is the address of a device, or of nothing.
        if by == 0 || !is_ours(address) {
            return Ok(to);
        }
        let a = &self.table[self.find(address, 0)?];
        let (from, end) = (address as u32 as i64, address as u32 as i64 + by);
        if end < 0 || end > a.data.len() as i64 {
            return Err(Wrong(format!("a pointer goes to offset {end} of an allocation of {} bytes", a.data.len())));
        }
        let first = from.min(end) as u64;
        let next = a.gaps.partition_point(|g| *g + GAP_SIZE <= first);
        if a.gaps.get(next).is_some_and(|g| *g < from.max(end) as u64) {
            return Err(Wrong("a pointer leaves the variable that it was made of".into()));
        }
        Ok(to)
    }

    // ---- several threads ----

    fn found<T>(&self, r: Result<T, Race>) -> Answer<T> {
        r.map_err(|r| {
            let wrong = Wrong(r.what());
            *self.race.borrow_mut() = Some(r);
            wrong
        })
    }
    fn seen(&self, index: usize, offset: u64, size: u64) -> Answer<()> {
        let a = &self.table[index];
        let mut shadow = a.shadow.borrow_mut();
        let s = shadow.get_or_insert_with(|| Shadow::before(a.data.len() as u64));
        self.found(self.order.borrow().read(s, offset, size))
    }
    fn written(&mut self, index: usize, offset: u64, size: u64, how: &'static str) -> Answer<()> {
        let a = &mut self.table[index];
        let s = a.shadow.get_mut().get_or_insert_with(|| Shadow::before(a.data.len() as u64));
        let done = self.order.get_mut().write(s, offset, size, how);
        self.found(done)
    }
    /// What two threads have done that nothing orders, if that is what was wrong.
    pub fn race(&self) -> Option<Race> {
        self.race.borrow_mut().take()
    }

    /// The program has one thread, which chooses the values that it loads with these dice, if there are any.
    pub fn alone(&mut self, dice: Option<Dice>) {
        self.watching = false;
        self.order = RefCell::new(Order::new(dice));
    }
    /// The running thread starts another.
    pub fn start(&mut self) {
        self.watching = true;
        self.order.get_mut().start();
    }
    pub fn turn_to(&mut self, thread: usize) {
        self.order.get_mut().turn_to(thread);
    }
    /// The running thread knows that another one has ended, and all that it has done.
    pub fn joined(&mut self, thread: usize) {
        self.order.get_mut().joined(thread);
    }
    /// What the running thread does next.
    pub fn at(&mut self, site: Site) {
        self.order.get_mut().site = site;
    }
    /// Does something that is not a deed of the running thread.
    pub fn quietly<T>(&mut self, f: impl FnOnce(&mut Memory) -> T) -> T {
        let before = self.watch(false);
        let done = f(self);
        self.watching = before;
        done
    }
    /// Whether accesses count from now on. Returns what was before.
    pub fn watch(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.watching, on)
    }

    fn atomic(&self, address: Address, size: u64) -> Answer<(usize, u64, u128)> {
        if !address.is_multiple_of(size) {
            return Err(Wrong(format!("an atomic access to {size} bytes at an address that is no multiple of {size}")));
        }
        let i = self.find(address, size)?;
        let at = address as u32 as usize;
        if self.table[i].state[at..at + size as usize].iter().any(|s| *s != WRITTEN) {
            return Err(unwritten(self.table[i].state[at]));
        }
        let mut value = [0; 16];
        value[..size as usize].copy_from_slice(&self.table[i].data[at..at + size as usize]);
        Ok((i, at as u64, u128::from_le_bytes(value)))
    }
    /// An atomic load. It may find an older value than the last one, unless that is what it has to find.
    pub fn load(&self, address: Address, size: u64, order: Ordering, last: bool) -> Answer<u128> {
        let (i, at, value) = self.atomic(address, size)?;
        if !self.watching {
            return Ok(value);
        }
        let a = &self.table[i];
        let mut shadow = a.shadow.borrow_mut();
        let s = shadow.get_or_insert_with(|| Shadow::before(a.data.len() as u64));
        self.found(self.order.borrow_mut().load(s, at, size as u32, value, order, last))
    }
    pub fn store(&mut self, address: Address, size: u64, order: Ordering, value: u128) -> Answer<()> {
        self.replace(address, size, order, value, false).map(|_| ())
    }
    /// Replaces a value at once. Returns the one before, which is always the last one.
    pub fn exchange(&mut self, address: Address, size: u64, order: Ordering, value: u128) -> Answer<u128> {
        self.replace(address, size, order, value, true)
    }
    fn replace(&mut self, address: Address, size: u64, order: Ordering, value: u128, after: bool) -> Answer<u128> {
        let (i, at, old) = self.atomic(address, size)?;
        let a = &mut self.table[i];
        if self.watching {
            let s = a.shadow.get_mut().get_or_insert_with(|| Shadow::before(a.data.len() as u64));
            let value = if size < 16 { value & ((1 << (8 * size)) - 1) } else { value };
            let done = self.order.get_mut().store(s, at, size as u32, (old, value), order, after);
            self.found(done)?;
        }
        let (at, n) = (at as usize, size as usize);
        self.table[i].data[at..at + n].copy_from_slice(&value.to_le_bytes()[..n]);
        self.table[i].no_pointer(at, n);
        if n >= 8 && is_ours(value as u64) {
            self.made_through(address, ANY);
        }
        Ok(old)
    }
    pub fn fence(&mut self, order: Ordering) {
        if self.watching {
            self.order.get_mut().fence(order);
        }
    }

    /// The start and the content of the allocation that an address is in.
    pub fn allocation(&self, address: Address) -> Answer<(Address, &[u8], u64)> {
        let i = self.find(address, 0)?;
        Ok((start(address), &self.table[i].data, self.table[i].align))
    }

    /// The number of allocations that have not ended.
    pub fn live(&self) -> usize {
        self.table.iter().filter(|a| a.live).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_accesses_are_noticed() {
        let mut m = Memory::default();
        let a = m.allocate(8, 8).unwrap();
        assert!(m.read(a, 4).is_err() && m.raw(a, 4).is_ok());
        assert!(is_ours(a) && start(a + 5) == a && m.write(a, 8, 7).is_ok() && m.read(a + 4, 4).is_ok_and(|v| v == 0));
        assert!(m.read(a + 5, 4).is_err() && m.read(0, 1).is_err() && m.read(16, 0).is_ok_and(|v| v == 0));
        // The same without its mark is no address.
        assert!(!is_ours(a & !(1 << 62)) && m.read(a & !(1 << 62), 1).is_err());
        assert!(m.release(a + 1).is_err() && m.release(a).is_ok());
        let b = m.allocate(8, 8).unwrap();
        assert!(m.read(a, 1).is_err() && m.write(b, 1, 0).is_ok() && m.read(b, 1).is_ok() && m.read(b + 1, 1).is_err());
        // The same place many times over.
        for _ in 0..1000 {
            let c = m.allocate(8, 8).unwrap();
            assert!(is_ours(c) && m.write(c, 8, 0).is_ok() && m.read(c, 8).is_ok() && m.release(c).is_ok() && m.read(c, 8).is_err());
        }
    }

    #[test]
    fn variables_are_apart() {
        let mut m = Memory::default();
        let a = m.allocate(48, 16).unwrap();
        m.separate(a, &[8].into());
        assert!(m.write(a, 8, 1).is_ok() && m.write(a + 40, 8, 1).is_ok() && m.write(a + 8, 1, 1).is_err() && m.read(a + 39, 2).is_err());
        assert!(m.moved(a, 8).is_ok() && m.moved(a, 9).is_err() && m.moved(a + 40, -1).is_err() && m.moved(a + 40, 8).is_ok() && m.moved(a + 40, 9).is_err());
        assert!(m.moved(a + 8, -8).is_ok() && m.moved(0x1000, 5).is_ok() && m.moved(a, 0).is_ok());
        assert!(m.borrowed(a, 8, 8).is_ok() && m.borrowed(a + 4, 4, 8).is_err() && m.borrowed(a + 4, 8, 4).is_err() && m.borrowed(a + 8, 0, 8).is_ok());
        assert!(m.copy(a + 40, a, 8).is_ok() && m.copy(a, a + 4, 8).is_err());
    }

    #[test]
    fn memory_has_an_end() {
        let mut m = Memory::default();
        assert!(m.allocate(MOST_MEMORY + 1, 1).is_none() && m.allocate(u64::MAX, 1).is_none());
        let a = m.allocate(1000, 1).unwrap();
        assert!(m.allocate(MOST_MEMORY - 999, 1).is_none());
        assert!(m.release(a).is_ok() && m.used == 0);
    }
}
