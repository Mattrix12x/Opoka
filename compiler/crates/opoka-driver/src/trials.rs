//! `opc test` and `opc bench`: run single functions of a program, several at a time or many times over, and say what
//! came of it, for people or for tools.

use crate::make::{compile, how, How, Make};
use crate::{here, open, plural, sound, why, Done, Scratch, System};
use opoka_interp::{Limits, Outcome};
use opoka_protocol::Workspace;
use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Which functions are run, and what is said about them.
#[derive(Default)]
struct Wish {
    /// Parts of names. With none, all are meant.
    only: Vec<String>,
    list: bool,
    json: bool,
    show: bool,
    jobs: Option<usize>,
    timeout: Option<u64>,
    save: Option<String>,
    against: Option<String>,
    samples: Option<u64>,
    micros: Option<u64>,
}

impl Wish {
    fn wants(&self, name: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|o| name.contains(o.as_str()))
    }
}

/// Takes the options out of the arguments that belong to `test`, or to `bench`.
fn wish(args: &[String], bench: bool) -> Result<(Wish, Vec<String>), String> {
    let (mut w, mut rest) = (Wish::default(), Vec::new());
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().cloned().ok_or_else(|| format!("`{a}` needs a value"));
        let number = |v: String| v.parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(|| format!("`{a}` needs a number, and this is `{v}`"));
        match a.as_str() {
            "--only" => w.only.push(value()?),
            "--list" => w.list = true,
            "--json" => w.json = true,
            "--show" if !bench => w.show = true,
            "--jobs" if !bench => w.jobs = Some(number(value()?)? as usize),
            "--timeout" if !bench => w.timeout = Some(number(value()?)?),
            "--save" if bench => w.save = Some(value()?),
            "--against" if bench => w.against = Some(value()?),
            "--samples" if bench => w.samples = Some(number(value()?)?),
            "--micros" if bench => w.micros = Some(number(value()?)?),
            _ => rest.push(a.clone()),
        }
    }
    Ok((w, rest))
}

/// How a test ended.
struct Ended {
    ok: bool,
    /// What it wrote, and why it stopped.
    said: String,
    took: Duration,
    /// The order of threads in which it went wrong, if that was not the usual one.
    order: Option<u64>,
}

pub fn test(args: &[String]) -> Done {
    let (wish, args) = wish(args, false)?;
    let (mut how, files) = how(&args)?;
    let (ws, names) = open(&here("test", files)?, &how.build.clone().unwrap_or_default(), &how.wanted)?;
    how.needs(&ws.libraries);
    if !sound(&ws, &names) {
        return Ok(false);
    }
    let limit = Duration::from_secs(wish.timeout.unwrap_or(60));
    let jobs = wish.jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let report = Report::new(&wish);
    if how.native {
        let dir = Scratch::new()?;
        let (out, mut tests) = (dir.0.join("tests.exe"), Vec::new());
        compile(&ws, &names, &out, Make::Tests("test", &mut tests), &how, None)?;
        let chosen: Vec<usize> = (0..tests.len()).filter(|i| wish.wants(&tests[*i])).collect();
        report.begin(chosen.iter().map(|i| tests[*i].clone()).collect(), tests.len());
        if !wish.list {
            let next = AtomicUsize::new(0);
            let problem = Mutex::new(None);
            std::thread::scope(|s| {
                for _ in 0..jobs.min(chosen.len()) {
                    s.spawn(|| {
                        while let Some(i) = chosen.get(next.fetch_add(1, Ordering::Relaxed)) {
                            let k = chosen.iter().position(|x| x == i).expect("it is one of them");
                            match how.start(ws.build.target, &out).and_then(|mut c| process(c.arg(i.to_string()), limit)) {
                                Ok(e) => report.ended(k, e),
                                Err(e) => return *problem.lock().unwrap() = Some(e),
                            }
                        }
                    });
                }
            });
            if let Some(e) = problem.into_inner().unwrap() {
                return Err(e);
            }
        }
    } else {
        interpreted(&ws, &names, &how, &wish, limit, jobs, &report);
    }
    Ok(report.finish())
}

/// Runs tests in the interpreter. The first worker begins at once. The others need a program of their own, which takes
/// a while to check, so they come only if there is still something to do then.
fn interpreted(ws: &Workspace, names: &[(String, String)], how: &How, wish: &Wish, limit: Duration, jobs: usize, report: &Report) {
    let next = AtomicUsize::new(0);
    let (done, inputs, build) = (Mutex::new(false), ws.inputs(), ws.build.with_tests(true));
    let bell = std::sync::Condvar::new();
    let work = |first: bool| {
        opoka_query::with_program(&inputs, &build, |p| {
            let all: Vec<_> = names.iter().flat_map(|n| opoka_interp::marked(p, &n.0, "test")).collect();
            let count = all.len();
            let chosen: Vec<_> = all.into_iter().map(|t| (t, p.cx.path(t))).filter(|t| wish.wants(&t.1)).collect();
            if first {
                report.begin(chosen.iter().map(|t| t.1.clone()).collect(), count);
            }
            loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some((t, path)) = chosen.get(k).filter(|_| !wish.list) else { break };
                let start = Instant::now();
                let limits = |order: u64| Limits { order, until: Some(start + limit), ..Limits::default() };
                let mut system = System::kept();
                let mut ran = opoka_interp::run_within(p, *t, &mut system, limits(how.order.unwrap_or(0)));
                let (mut said, mut wrong) = (String::new(), None);
                let more = ran.several && ran.outcome == Outcome::Returned && how.order.is_none();
                if let Some((order, _)) = more.then(|| opoka_interp::wrong_order(p, *t, u64::MAX, how.orders.unwrap_or(opoka_interp::ORDERS))).flatten() {
                    said = format!("{path} goes wrong if its threads run in another order; `--order {order}` repeats it:\n");
                    system = System::kept();
                    ran = opoka_interp::run_within(p, *t, &mut system, limits(order));
                    wrong = Some(order);
                }
                said += &system.said();
                if let (_, Some(text)) = why(&ran.outcome) {
                    said += &text;
                    said.push('\n');
                }
                report.ended(k, Ended { ok: ran.outcome == Outcome::Returned, said, took: start.elapsed(), order: wrong });
            }
        });
        *done.lock().unwrap() = true;
        bell.notify_all();
    };
    std::thread::scope(|s| {
        s.spawn(|| work(true));
        let still = done.lock().unwrap();
        let (still, _) = bell.wait_timeout_while(still, Duration::from_millis(300), |d| !*d).unwrap();
        let left = report.waiting(next.load(Ordering::Relaxed));
        if !*still {
            for _ in 1..jobs.min(left + 1) {
                s.spawn(|| work(false));
            }
        }
    });
}

/// Runs a program, takes what it writes, and stops it if it does not end in time.
fn process(c: &mut Command, limit: Duration) -> Result<Ended, String> {
    let start = Instant::now();
    let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let (mut out, mut err) = (child.stdout.take().expect("it is a pipe"), child.stderr.take().expect("it is a pipe"));
    let read = |r: &mut dyn Read| {
        let mut bytes = Vec::new();
        let _ = r.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    };
    std::thread::scope(|s| {
        let out = s.spawn(move || read(&mut out));
        let err = s.spawn(move || read(&mut err));
        let mut pause = Duration::from_micros(200);
        let (ok, why) = loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(s) if s.success() => break (true, String::new()),
                Some(s) => break (false, format!("it ended with {s}\n")),
                None if start.elapsed() > limit => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break (false, format!("it was stopped after {} seconds\n", limit.as_secs()));
                }
                None => std::thread::sleep(pause),
            }
            pause = (pause * 2).min(Duration::from_millis(20));
        };
        let took = start.elapsed();
        let mut said = out.join().unwrap_or_default();
        // An emulator adds a line of its own when a program ends with a signal.
        said.extend(err.join().unwrap_or_default().split_inclusive('\n').filter(|l| !l.starts_with("qemu: uncaught target signal")));
        // A test that traps or fails has said why.
        if said.is_empty() || !why.starts_with("it ended") {
            said += &why;
        }
        Ok(Ended { ok, said, took, order: None })
    })
}

/// Collects how tests end, which can be in any order, and tells it in the order in which they stand in the files.
struct Report<'w> {
    wish: &'w Wish,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    names: Vec<String>,
    ended: Vec<Option<Ended>>,
    told: usize,
    left_out: usize,
    began: Option<Instant>,
}

impl Report<'_> {
    fn new(wish: &Wish) -> Report<'_> {
        Report { wish, state: Mutex::default() }
    }
    fn begin(&self, names: Vec<String>, all: usize) {
        let mut s = self.state.lock().unwrap();
        s.left_out = all - names.len();
        s.ended = names.iter().map(|_| None).collect();
        s.names = names;
        s.began = Some(Instant::now());
        if self.wish.list && !self.wish.json {
            s.names.iter().for_each(|n| println!("{n}"));
        }
    }
    /// How many tests nobody has begun, or 0 if it is not known yet which there are.
    fn waiting(&self, next: usize) -> usize {
        self.state.lock().unwrap().names.len().saturating_sub(next)
    }
    fn ended(&self, k: usize, e: Ended) {
        let mut s = self.state.lock().unwrap();
        s.ended[k] = Some(e);
        if self.wish.json {
            return;
        }
        while let Some(Some(e)) = s.ended.get(s.told) {
            println!("test {} ... {}", s.names[s.told], if e.ok { "ok" } else { "FAILED" });
            // What a test says matters if it goes wrong.
            if !e.said.is_empty() && (!e.ok || self.wish.show) {
                e.said.lines().for_each(|l| println!("  {l}"));
            }
            s.told += 1;
        }
    }
    fn finish(self) -> bool {
        let s = self.state.into_inner().unwrap();
        if self.wish.list {
            if self.wish.json {
                println!("{}", json!({"tests": s.names, "left_out": s.left_out}));
            }
            return true;
        }
        let passed = s.ended.iter().flatten().filter(|e| e.ok).count();
        let failed = s.names.len() - passed;
        if self.wish.json {
            let tests: Vec<Value> = s.names.iter().zip(&s.ended).filter_map(|(n, e)| {
                let e = e.as_ref()?;
                let mut v = json!({"name": n, "ok": e.ok, "seconds": e.took.as_secs_f64(), "output": e.said});
                if let Some(o) = e.order {
                    v["order"] = json!(o);
                }
                Some(v)
            }).collect();
            println!("{}", json!({"passed": passed, "failed": failed, "left_out": s.left_out, "tests": tests}));
        } else {
            let more = if s.left_out == 0 { String::new() } else { format!(", {} left out", s.left_out) };
            println!("{passed} passed, {failed} failed{more}");
        }
        failed == 0
    }
}

/// What was measured under one name: nanoseconds for one run, from each sample.
type Measured = Vec<(String, Vec<f64>)>;

/// How often all measurements are gone through. What disturbs a machine for a while then does not hit one of them alone.
const ROUNDS: u64 = 3;

pub fn bench(args: &[String]) -> Done {
    let (wish, args) = wish(args, true)?;
    let (mut how, files) = how(&args)?;
    // Nobody wants to know how fast code is that has not been optimised, unless they say so.
    if !how.native {
        (how.native, how.release) = (true, true);
    }
    let (ws, names) = open(&here("bench", files)?, &how.build.clone().unwrap_or_default(), &how.wanted)?;
    how.needs(&ws.libraries);
    if !sound(&ws, &names) {
        return Ok(false);
    }
    let before = wish.against.as_deref().map(saved).transpose()?;
    let dir = Scratch::new()?;
    let (out, mut all) = (dir.0.join("benches.exe"), Vec::new());
    compile(&ws, &names, &out, Make::Tests("bench", &mut all), &how, None)?;
    let chosen: Vec<usize> = (0..all.len()).filter(|i| wish.wants(&all[*i])).collect();
    if wish.list {
        match wish.json {
            true => println!("{}", json!({"benches": chosen.iter().map(|i| &all[*i]).collect::<Vec<_>>()})),
            false => chosen.iter().for_each(|i| println!("{}", all[*i])),
        }
        return Ok(true);
    }
    if chosen.is_empty() {
        return Err("there is nothing to measure; a function with `@bench` calls `std.bench.measure`".into());
    }
    let mut measured: Measured = Vec::new();
    let samples = wish.samples.unwrap_or(30).div_ceil(ROUNDS);
    for round in 0..ROUNDS {
        for i in &chosen {
            let file = dir.0.join(format!("{round}-{i}"));
            let mut c = how.start(ws.build.target, &out)?;
            c.arg(i.to_string()).env("OPC_BENCH", &file).env("OPC_BENCH_SAMPLES", samples.to_string()).env("OPC_BENCH_MICROS", wish.micros.unwrap_or(5000).to_string());
            let e = process(&mut c, Duration::from_secs(3600))?;
            if !e.ok {
                println!("{} went wrong:\n{}", all[*i], e.said);
                return Ok(false);
            }
            let text = std::fs::read_to_string(&file).map_err(|_| format!("`{}` measures nothing: it does not call `std.bench.measure`", all[*i]))?;
            for (name, list) in text.lines().filter_map(taken) {
                let name = format!("{}: {name}", all[*i]);
                match measured.iter_mut().find(|m| m.0 == name) {
                    Some(m) => m.1.extend(list),
                    None => measured.push((name, list)),
                }
            }
        }
    }
    let rows: Vec<(String, Facts, Option<Change>)> = measured.iter().map(|(name, list)| {
        let old = before.as_ref().and_then(|b| b.iter().find(|b| b.0 == *name));
        (name.clone(), Facts::of(list), old.map(|o| Change::between(&o.1, list)))
    }).collect();
    if let Some(path) = &wish.save {
        let list: Vec<Value> = measured.iter().map(|(name, list)| json!({"name": name, "nanoseconds": list})).collect();
        crate::write(path, &format!("{}\n", json!({"measured": list})))?;
    }
    if wish.json {
        let list: Vec<Value> = rows.iter().map(|(name, f, c)| {
            let mut v = json!({"name": name, "samples": f.count, "median_ns": f.median, "low_ns": f.low, "high_ns": f.high, "least_ns": f.least});
            if let Some(c) = c {
                v["change"] = json!({"verdict": c.verdict(), "factor": c.factor, "chance": c.chance});
            }
            v
        }).collect();
        println!("{}", json!({"measured": list}));
        return Ok(true);
    }
    let width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    for (name, f, change) in &rows {
        let more = change.as_ref().map_or(String::new(), |c| match c.verdict() {
            "same" => "   no change".into(),
            v => format!("   {v}: {:+.1} % time", (c.factor - 1.0) * 100.0),
        });
        println!("{name:width$}  {:>10}  ({} to {}){more}", time(f.median), time(f.low), time(f.high));
    }
    println!("{} measured, {} samples each: the median, and where it lies with 95 % certainty", plural(rows.len(), "piece"), samples * ROUNDS);
    Ok(true)
}

/// A line that `std.bench` has written: a name, how many runs a sample has, and how long the samples took.
fn taken(line: &str) -> Option<(String, Vec<f64>)> {
    let mut parts = line.rsplitn(3, '\t');
    let (list, count, name) = (parts.next()?, parts.next()?.parse::<f64>().ok()?, parts.next()?);
    Some((name.to_string(), list.split_whitespace().filter_map(|n| Some(n.parse::<f64>().ok()? / count)).collect()))
}

/// What an earlier run has written with `--save`.
fn saved(path: &str) -> Result<Measured, String> {
    let wrong = || format!("{path} is not what `opc bench --save` writes");
    let v: Value = serde_json::from_str(&crate::read(path)?).map_err(|_| wrong())?;
    v["measured"].as_array().ok_or_else(wrong)?.iter().map(|m| {
        let list = m["nanoseconds"].as_array().ok_or_else(wrong)?.iter().filter_map(Value::as_f64).collect();
        Ok((m["name"].as_str().ok_or_else(wrong)?.to_string(), list))
    }).collect()
}

fn time(ns: f64) -> String {
    match ns {
        n if n < 1e3 => format!("{n:.2} ns"),
        n if n < 1e6 => format!("{:.2} us", n / 1e3),
        n if n < 1e9 => format!("{:.2} ms", n / 1e6),
        n => format!("{:.2} s", n / 1e9),
    }
}

struct Facts {
    count: usize,
    median: f64,
    /// Where the median of all runs lies with a certainty of 95 %, whatever shape the numbers have.
    low: f64,
    high: f64,
    least: f64,
}

impl Facts {
    fn of(list: &[f64]) -> Facts {
        let mut v = list.to_vec();
        v.sort_by(f64::total_cmp);
        let n = v.len();
        if n == 0 {
            return Facts { count: 0, median: 0.0, low: 0.0, high: 0.0, least: 0.0 };
        }
        // The number of samples below the median is binomial, so the places are half of `n` and about 0.98 roots of it.
        let off = 0.98 * (n as f64).sqrt();
        let place = |x: f64| v[(x.max(0.0) as usize).min(n - 1)];
        let median = if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 };
        Facts { count: n, median, low: place((n as f64 / 2.0 - off).floor()), high: place((n as f64 / 2.0 + off).ceil()), least: v[0] }
    }
}

struct Change {
    /// How many times as long it takes.
    factor: f64,
    /// The same for the time that a quarter of the samples stay below. What disturbs a machine makes the others slower.
    quiet: f64,
    /// How likely such a difference is if nothing has changed.
    chance: f64,
}

impl Change {
    /// Compares by ranks (Mann and Whitney), which a few disturbed samples do not change.
    fn between(old: &[f64], new: &[f64]) -> Change {
        let factor = Facts::of(new).median / Facts::of(old).median;
        let quarter = |l: &[f64]| {
            let mut v = l.to_vec();
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 4).copied().unwrap_or(1.0)
        };
        let quiet = quarter(new) / quarter(old);
        let (a, b) = (old.len() as f64, new.len() as f64);
        if a * b == 0.0 {
            return Change { factor: 1.0, quiet, chance: 1.0 };
        }
        let u: f64 = old.iter().map(|x| new.iter().map(|y| if y > x { 1.0 } else if y == x { 0.5 } else { 0.0 }).sum::<f64>()).sum();
        let z = (u - a * b / 2.0).abs() / (a * b * (a + b + 1.0) / 12.0).sqrt();
        Change { factor, quiet, chance: tails(z) }
    }
    /// A small difference can come from where the code happens to lie in memory, so it does not count.
    fn verdict(&self) -> &'static str {
        let certain = self.chance < 0.001;
        match (self.factor, self.quiet) {
            (f, q) if certain && f < 0.97 && q < 0.97 => "faster",
            (f, q) if certain && f > 1.03 && q > 1.03 => "slower",
            _ => "same",
        }
    }
}

/// How much of the normal distribution lies further from its middle than `z` (Abramowitz and Stegun, 26.2.17).
fn tails(z: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.2316419 * z);
    let sum = t * (0.319381530 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
    (2.0 * (-z * z / 2.0).exp() / (2.0 * std::f64::consts::PI).sqrt() * sum).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_and_where_it_lies() {
        let list: Vec<f64> = (1..=25).rev().map(f64::from).collect();
        let f = Facts::of(&list);
        assert_eq!((f.count, f.median, f.least), (25, 13.0, 1.0));
        assert!(f.low == 8.0 && f.high == 19.0, "{} {}", f.low, f.high);
        assert_eq!(Facts::of(&[1.0, 2.0]).median, 1.5);
    }

    #[test]
    fn changes_need_certainty_and_size() {
        let list = |from: f64| (0..30).map(|i| from + f64::from(i % 7)).collect::<Vec<f64>>();
        assert_eq!(Change::between(&list(100.0), &list(100.0)).verdict(), "same");
        assert_eq!(Change::between(&list(100.0), &list(120.0)).verdict(), "slower");
        assert_eq!(Change::between(&list(120.0), &list(100.0)).verdict(), "faster");
        // Certain, and too small to mean something.
        assert_eq!(Change::between(&list(1000.0), &list(1010.0)).verdict(), "same");
        // Large, and only one sample says so.
        let mut odd = list(100.0);
        odd[3] = 900.0;
        assert_eq!(Change::between(&list(100.0), &odd).verdict(), "same");
        assert!((tails(1.96) - 0.05).abs() < 0.001);
    }

    #[test]
    fn lines_of_the_library_are_read() {
        assert_eq!(taken("a name\t10\t100 250 "), Some(("a name".into(), vec![10.0, 25.0])));
        assert_eq!(taken("nothing"), None);
    }
}
