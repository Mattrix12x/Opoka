use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

struct Job<'a> {
    minutes: u64,
    waits_for: BTreeSet<&'a str>,
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut lines = text.lines();
    let workers: usize = lines.next().unwrap().trim().parse().unwrap();
    let mut order = Vec::new();
    let mut jobs = BTreeMap::new();
    for line in lines {
        let Some((head, needs)) = line.split_once(':') else { continue };
        let (name, minutes) = head.split_once(' ').unwrap();
        order.push((name, needs));
        jobs.insert(name, Job { minutes: minutes.trim().parse().unwrap(), waits_for: needs.split_whitespace().collect() });
    }
    for (name, needs) in &order {
        for need in needs.split_whitespace() {
            if !jobs.contains_key(need) {
                println!("error: {name} needs {need}");
                return;
            }
        }
    }
    let mut busy: Vec<Option<(u64, &str)>> = vec![None; workers];
    let mut left: BTreeSet<&str> = jobs.keys().copied().collect();
    let mut ready: BTreeSet<&str> = jobs.iter().filter(|(_, j)| j.waits_for.is_empty()).map(|(n, _)| *n).collect();
    let mut out = Vec::new();
    let mut now = 0;
    loop {
        for w in 0..workers {
            if busy[w].is_none() {
                let Some(name) = ready.pop_first() else { break };
                left.remove(name);
                out.push(format!("{now} {} {name}", w + 1));
                busy[w] = Some((now + jobs[name].minutes, name));
            }
        }
        let Some(end) = busy.iter().flatten().map(|b| b.0).min() else { break };
        now = end;
        for b in &mut busy {
            if let Some((time, done)) = *b && time == now {
                *b = None;
                for (name, job) in &mut jobs {
                    if job.waits_for.remove(done) && job.waits_for.is_empty() {
                        ready.insert(name);
                    }
                }
            }
        }
    }
    if !left.is_empty() {
        println!("error: never ready: {}", left.into_iter().collect::<Vec<_>>().join(" "));
        return;
    }
    for line in out {
        println!("{line}");
    }
    println!("done at {now}");
}
