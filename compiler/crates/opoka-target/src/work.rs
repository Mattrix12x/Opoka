//! Work on all processors of the machine that the compiler runs on.

use std::sync::Mutex;

/// Does something with each of many things, on all processors, and gives the results in their order.
pub fn together<T: Send, R: Send>(all: Vec<T>, work: impl Fn(usize, T) -> R + Sync) -> Vec<R> {
    let others = std::thread::available_parallelism().map_or(1, usize::from).min(all.len());
    if others < 2 {
        return all.into_iter().enumerate().map(|(i, x)| work(i, x)).collect();
    }
    let done = Mutex::new((0..all.len()).map(|_| None).collect::<Vec<_>>());
    let open = Mutex::new(all.into_iter().enumerate());
    let next = || open.lock().expect("nobody panics with it").next();
    let one = || while let Some((i, x)) = next() {
        let r = work(i, x);
        done.lock().expect("nobody panics with it")[i] = Some(r);
    };
    std::thread::scope(|s| {
        (1..others).for_each(|_| drop(s.spawn(one)));
        one();
    });
    done.into_inner().expect("nobody panics with it").into_iter().map(|x| x.expect("all of it is done")).collect()
}
