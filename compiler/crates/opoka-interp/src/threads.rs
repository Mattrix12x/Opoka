//! The threads of an interpreted program. One runs at a time, and before every operation that others can notice another
//! one may have its turn. So a run is one of the orders in which these operations can happen, and the same number
//! gives the same order again.

use crate::machine::{Fault, Frame, Machine, Stop};
use crate::memory::{Address, Wrong};
use crate::order::{Dice, Ordering};
use opoka_target::Arch;

#[derive(Default)]
pub(crate) struct Thread {
    /// The functions that it is in. The last one runs.
    pub stack: Vec<Frame>,
    pub state: State,
    /// Where the result of its first function goes.
    result: Address,
    /// The operation before which it has given way is next, and does not ask again.
    asked: bool,
    /// Nobody may wait for its end any more.
    detached: bool,
    /// In some orders, the thread with the highest rank runs, for as long as it can.
    rank: i64,
    /// The thread that has started it, as long as it has not run.
    new_from: Option<usize>,
}

#[derive(Default)]
pub(crate) enum State {
    #[default]
    Ready,
    Asleep(Sleep),
    /// It waits for the end of a thread, whose result goes to `value` and a zero to `to`.
    Joins { thread: usize, value: Address, to: Address },
    Ended,
}

pub(crate) struct Sleep {
    /// The address that others wake it at.
    at: Option<Address>,
    until: Option<u64>,
    /// Where the answer of the call goes, and what it is if the time is over: the value, its size and the error.
    to: Address,
    late: (u128, u64, u32),
    /// How many times threads had waited before.
    number: u64,
}

/// Why a thread stops running for now.
pub(crate) enum Pause {
    Turn,
    /// Its first function has returned, or failed.
    Returned(bool),
}

/// What comes of a call to the system.
pub(crate) enum Called {
    /// A value of this size.
    Gives(u128, u64),
    Waits(State),
}

type Answer<T> = Result<T, Stop>;

/// How long a thread runs at most before another one has its turn, in steps.
const TURN: u64 = 2000;
const MOST_THREADS: usize = 4096;
/// The time that a step takes for the program, in nanoseconds.
const STEP: u64 = 10;
const SECOND: u64 = 1_000_000_000;

// Numbers of Linux.
const AGAIN: u32 = 11;
const TIMED_OUT: u32 = 110;
const FUTEX_WAIT: u32 = 0;
const FUTEX_WAKE: u32 = 1;
const FUTEX_PRIVATE: u32 = 128;
const PROCESSORS_ONLINE: u32 = 84;
const CLOCK_MONOTONIC: u32 = 1;

fn wrong(what: &str) -> Fault {
    Fault::Wrong(Wrong(what.into()))
}

impl Machine<'_, '_, '_> {
    /// Runs until the frame returns, with `true` if it failed.
    pub(crate) fn go(&mut self, first: Frame) -> Answer<bool> {
        let mut main = Thread { stack: vec![first], rank: i64::MAX / 2, ..Thread::default() };
        if self.constant_depth > 0 {
            loop {
                if let Pause::Returned(failed) = self.run(&mut main)? {
                    return Ok(failed);
                }
            }
        }
        let dice = |n: u64| (self.order > 0).then_some(Dice(n));
        let (turns, values) = (dice(self.order), dice(!self.order));
        self.dice = turns;
        self.memory.alone(values);
        self.threads = vec![main];
        self.now = 0;
        (self.news, self.lowest) = (false, 0);
        self.errors.clear();
        let done = loop {
            let mut t = std::mem::take(&mut self.threads[self.now]);
            self.memory.turn_to(self.now);
            let pause = self.run(&mut t);
            self.threads[self.now] = t;
            match pause {
                Err(s) => break Err(s),
                Ok(Pause::Returned(failed)) if self.now == 0 => break Ok(failed),
                Ok(Pause::Returned(_)) => self.threads[self.now].state = State::Ended,
                Ok(Pause::Turn) => {}
            }
            if let Err(s) = self.next() {
                break Err(s);
            }
        };
        self.several |= self.threads.len() > 1;
        // The other threads end with the first one.
        self.threads.clear();
        self.memory.alone(None);
        done
    }

    /// Whether another thread has its turn before the next operation that matters to others. Some orders change threads
    /// often, and some seldom: each finds what the others miss. The last kind gives every thread a rank. Then a thread
    /// that has just begun does all of its work before the others go on, or none of it, and only a few times the one
    /// that runs becomes the last.
    pub(crate) fn gives_way(&mut self, t: &mut Thread) -> bool {
        if std::mem::take(&mut t.asked) {
            return false;
        }
        let news = std::mem::take(&mut self.news);
        let Some(d) = &mut self.dice else { return false };
        t.asked = match self.order % 4 {
            3 if d.below(50) == 0 => {
                t.rank = self.last();
                true
            }
            3 => news,
            _ if news => d.below(2) == 0,
            k => d.below([2, 8, 40][k as usize]) == 0,
        };
        t.asked
    }

    /// A rank below all others.
    fn last(&mut self) -> i64 {
        self.lowest -= 1;
        self.lowest
    }

    fn time(&self) -> u64 {
        self.slept + self.steps * STEP
    }

    /// Chooses the thread that runs next.
    fn next(&mut self) -> Answer<()> {
        self.turn = TURN;
        // One that waits in a loop, or that has run for very long, lets the others go on.
        let tired = !self.threads[self.now].asked;
        if tired {
            self.threads[self.now].rank = self.last();
            let now = self.now;
            self.threads.iter_mut().filter(|t| t.new_from == Some(now)).for_each(|t| t.new_from = None);
        }
        loop {
            let time = self.time();
            let ready = |t: &Thread| match &t.state {
                State::Ready => true,
                State::Asleep(s) => s.until.is_some_and(|u| u <= time),
                State::Joins { thread, .. } => matches!(self.threads[*thread].state, State::Ended),
                State::Ended => false,
            };
            let mut ready: Vec<usize> = (0..self.threads.len()).filter(|i| ready(&self.threads[*i])).collect();
            if !ready.is_empty() {
                // In half of the orders, the threads that one starts begin when it waits, and so at the same time.
                // Otherwise the first of them has often ended before there is another one.
                if self.order % 8 >= 4 {
                    let all = ready.clone();
                    ready.retain(|i| !self.threads[*i].new_from.is_some_and(|from| all.contains(&from)));
                }
                self.now = match &mut self.dice {
                    Some(_) if self.order % 4 == 3 => *ready.iter().max_by_key(|i| self.threads[**i].rank).expect("one is ready"),
                    Some(d) => {
                        // It has given way, so another one goes on, if there is one.
                        if ready.len() > 1 {
                            ready.retain(|i| *i != self.now);
                        }
                        ready[d.below(ready.len())]
                    }
                    None => *ready.iter().find(|i| **i > self.now).unwrap_or(&ready[0]),
                };
                self.threads[self.now].new_from = None;
                return self.wake().map_err(|f| match f {
                    Fault::Stop(s) => s,
                    Fault::Wrong(w) => Stop::Undefined { what: w.0, function: self.where_is(self.now) },
                });
            }
            // Time passes until the first one wakes up.
            let first = self.threads.iter().filter_map(|t| if let State::Asleep(s) = &t.state { s.until } else { None }).min();
            let Some(first) = first else {
                let waits = |i: &usize| !matches!(self.threads[*i].state, State::Ended);
                return Err(Stop::Stuck { threads: (0..self.threads.len()).filter(waits).map(|i| self.where_is(i)).collect() });
            };
            self.slept += first - time;
        }
    }

    /// What a thread is doing, for a message.
    fn where_is(&self, thread: usize) -> String {
        let who = if thread == 0 { "the first thread".to_string() } else { format!("thread {thread}") };
        let names: Vec<String> = self.threads[thread].stack.iter().rev().take(6).map(|f| format!("`{}`", f.code.name)).collect();
        format!("{who} in {}", names.join(", called by "))
    }

    /// The thread whose turn it is has what it waited for.
    fn wake(&mut self) -> Result<(), Fault> {
        match std::mem::take(&mut self.threads[self.now].state) {
            State::Asleep(s) => {
                let (value, size, error) = s.late;
                if error != 0 {
                    self.fails(error)?;
                }
                self.memory.quietly(|m| m.write(s.to, size, value))?;
            }
            State::Joins { thread, value, to } => {
                self.memory.turn_to(self.now);
                self.memory.joined(thread);
                if value != 0 {
                    self.memory.copy(value, self.threads[thread].result, 8)?;
                }
                self.memory.write(to, 4, 0)?;
            }
            s => self.threads[self.now].state = s,
        }
        Ok(())
    }

    /// The place of the number of the last error of the thread that runs, as C keeps it.
    fn error_place(&mut self) -> Answer<Address> {
        if let Some(a) = self.errors.get(&self.now) {
            return Ok(*a);
        }
        let a = self.room(4, 4)?;
        self.errors.insert(self.now, a);
        Ok(a)
    }
    pub(crate) fn fails(&mut self, error: u32) -> Result<(), Fault> {
        let a = self.error_place().map_err(Fault::Stop)?;
        Ok(self.memory.quietly(|m| m.write(a, 4, error as u128))?)
    }

    /// The nanoseconds in a `struct timespec`.
    fn duration(&self, at: Address) -> Result<u64, Fault> {
        let (seconds, rest) = (self.memory.read(at, 8)? as i64, self.memory.read(at + 8, 8)? as i64);
        if seconds < 0 || !(0..SECOND as i64).contains(&rest) {
            return Err(wrong("a time to wait that is no time"));
        }
        Ok((seconds as u64).saturating_mul(SECOND).saturating_add(rest as u64))
    }
    fn sleep(&mut self, at: Option<Address>, time: Option<u64>, to: Address, late: (u128, u64, u32)) -> Called {
        self.waits += 1;
        let until = time.map(|t| self.time().saturating_add(t));
        Called::Waits(State::Asleep(Sleep { at, until, to, late, number: self.waits }))
    }

    /// The functions about threads and time that the library declares. What one gives goes to `to`.
    pub(crate) fn thread_call(&mut self, name: &str, args: &[u128], to: Address) -> Result<Option<Called>, Fault> {
        let word = |i: usize| args[i] as u64;
        Ok(Some(match (name, args.len()) {
            ("pthread_create", 4) => {
                let f = self.function_at(args[2]).map_err(Fault::Stop)?;
                let code = self.code(f).map_err(Fault::Stop)?;
                if code.params.len() != 1 || code.params[0].1 != 8 {
                    return Err(wrong("a thread begins with a function that does not take one pointer"));
                }
                let number = self.threads.len();
                if number >= MOST_THREADS {
                    return Ok(Some(Called::Gives(AGAIN as u128, 4)));
                }
                let base = self.frame(&code, &code.name).map_err(Fault::Stop)?;
                self.memory.write(base + code.params[0].0, 8, args[3])?;
                self.memory.made_through(base + code.params[0].0, crate::loans::ANY);
                let result = self.room(16, 16).map_err(Fault::Stop)?;
                self.memory.start();
                // The new thread may run before this, so it must not look there.
                self.memory.write(word(0), 8, number as u128)?;
                let first = Frame::new(code, base, result, None, None);
                let rank = self.dice.as_mut().map_or(0, |d| (d.next() >> 1) as i64);
                self.threads.push(Thread { stack: vec![first], result, rank, new_from: Some(self.now), ..Thread::default() });
                self.turn = TURN;
                self.news = true;
                Called::Gives(0, 4)
            }
            ("pthread_join", 2) => {
                let thread = args[0] as usize;
                let Some(t) = self.threads.get_mut(thread).filter(|t| !t.detached && thread != self.now) else {
                    return Err(wrong("a program waits for the end of a thread that does not exist, or that nobody can wait for any more"));
                };
                t.detached = true;
                Called::Waits(State::Joins { thread, value: word(1), to })
            }
            ("pthread_detach", 1) => {
                let Some(t) = self.threads.get_mut(args[0] as usize).filter(|t| !t.detached) else {
                    return Err(wrong("a thread is detached that does not exist, or that is detached already"));
                };
                t.detached = true;
                Called::Gives(0, 4)
            }
            ("pthread_self", 0) => Called::Gives(self.now as u128, 8),
            ("sched_yield", 0) => {
                self.turn = 0;
                Called::Gives(0, 4)
            }
            ("sysconf", 1) => Called::Gives(if args[0] as u32 == PROCESSORS_ONLINE { 4 } else { u64::MAX as u128 }, 8),
            ("__errno_location" | "__error", 0) => Called::Gives(self.error_place().map_err(Fault::Stop)? as u128, 8),
            ("clock_gettime", 2) if args[0] as u32 == CLOCK_MONOTONIC => {
                let time = self.time();
                self.memory.write(word(1), 8, (time / SECOND) as u128)?;
                self.memory.write(word(1) + 8, 8, (time % SECOND) as u128)?;
                Called::Gives(0, 4)
            }
            ("nanosleep", 2) => {
                let time = self.duration(word(0))?;
                self.sleep(None, Some(time), to, (0, 4, 0))
            }
            ("syscall", 4..) if args[0] as u32 == self.futex_number() => self.futex(args, to)?,
            _ => return Ok(None),
        }))
    }

    fn futex_number(&self) -> u32 {
        match self.layouts.cx.build.target.arch {
            Arch::X86_64 => 202,
            Arch::Aarch64 => 98,
            // It has no system, so nothing calls one.
            Arch::Wasm64 => u32::MAX,
        }
    }

    /// Waits at an address, or wakes those who do. Neither says what happened before what: only the atomic operations
    /// around it do.
    fn futex(&mut self, args: &[u128], to: Address) -> Result<Called, Fault> {
        let (at, count) = (args[1] as u64, args[3] as u32);
        match (args[2] as u32 & !FUTEX_PRIVATE, args.get(4)) {
            (FUTEX_WAIT, Some(time)) => {
                if self.memory.load(at, 4, Ordering::Relaxed, true)? as u32 != count {
                    self.fails(AGAIN)?;
                    return Ok(Called::Gives(u64::MAX as u128, 8));
                }
                let time = if *time == 0 { None } else { Some(self.duration(*time as u64)?) };
                Ok(self.sleep(Some(at), time, to, (u64::MAX as u128, 8, TIMED_OUT)))
            }
            (FUTEX_WAKE, _) => {
                let mut woken = 0;
                while woken < count {
                    let number = |t: &Thread| if let State::Asleep(Sleep { at: Some(a), number, .. }) = &t.state { (*a == at).then_some(*number) } else { None };
                    let mut there: Vec<(u64, usize)> = self.threads.iter().enumerate().filter_map(|(i, t)| Some((number(t)?, i))).collect();
                    if there.is_empty() {
                        break;
                    }
                    there.sort_unstable();
                    let i = there[self.dice.as_mut().map_or(0, |d| d.below(there.len()))].1;
                    if let State::Asleep(s) = std::mem::take(&mut self.threads[i].state) {
                        self.memory.quietly(|m| m.write(s.to, 8, 0))?;
                    }
                    woken += 1;
                    self.news = true;
                }
                Ok(Called::Gives(woken as u128, 8))
            }
            _ => Err(wrong("a request about a futex that the interpreter does not know")),
        }
    }
}
