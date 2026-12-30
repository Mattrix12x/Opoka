use std::collections::HashMap;
use std::hash::Hash;
use std::io::Read;

const NOTHING: usize = usize::MAX;

struct Entry<K, V> {
    key: K,
    value: V,
    before: usize,
    after: usize,
}

struct Cache<K, V> {
    most: usize,
    places: HashMap<K, usize>,
    entries: Vec<Option<Entry<K, V>>>,
    free: Vec<usize>,
    first: usize,
    last: usize,
}

enum Put<K, V> {
    New,
    Changed(V),
    InsteadOf(K),
}

impl<K: Hash + Eq + Clone, V> Cache<K, V> {
    fn new(most: usize) -> Self {
        Cache { most, places: HashMap::new(), entries: Vec::new(), free: Vec::new(), first: NOTHING, last: NOTHING }
    }

    fn at(&mut self, i: usize) -> &mut Entry<K, V> {
        self.entries[i].as_mut().unwrap()
    }

    fn unlink(&mut self, i: usize) {
        let (before, after) = (self.at(i).before, self.at(i).after);
        if before == NOTHING { self.first = after } else { self.at(before).after = after }
        if after == NOTHING { self.last = before } else { self.at(after).before = before }
    }

    fn put_first(&mut self, i: usize) {
        let old = self.first;
        self.at(i).before = NOTHING;
        self.at(i).after = old;
        if old == NOTHING { self.last = i } else { self.at(old).before = i }
        self.first = i;
    }

    fn take(&mut self, i: usize) -> Entry<K, V> {
        self.unlink(i);
        let e = self.entries[i].take().unwrap();
        self.places.remove(&e.key);
        self.free.push(i);
        e
    }

    fn put(&mut self, key: K, value: V) -> Put<K, V> {
        if let Some(&i) = self.places.get(&key) {
            self.unlink(i);
            self.put_first(i);
            return Put::Changed(std::mem::replace(&mut self.at(i).value, value));
        }
        let result = if self.places.len() == self.most { Put::InsteadOf(self.take(self.last).key) } else { Put::New };
        let e = Some(Entry { key: key.clone(), value, before: NOTHING, after: NOTHING });
        let i = match self.free.pop() {
            Some(i) => {
                self.entries[i] = e;
                i
            }
            None => {
                self.entries.push(e);
                self.entries.len() - 1
            }
        };
        self.places.insert(key, i);
        self.put_first(i);
        result
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        let i = *self.places.get(key)?;
        self.unlink(i);
        self.put_first(i);
        Some(&self.at(i).value)
    }

    fn drop_key(&mut self, key: &K) -> Option<V> {
        let i = *self.places.get(key)?;
        Some(self.take(i).value)
    }

    fn list(&self) -> Vec<(&K, &V)> {
        let mut all = Vec::new();
        let mut i = self.first;
        while i != NOTHING {
            let e = self.entries[i].as_ref().unwrap();
            all.push((&e.key, &e.value));
            i = e.after;
        }
        all
    }
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut lines = text.lines();
    let mut cache: Cache<String, i64> = Cache::new(lines.next().unwrap().trim().parse().unwrap());
    for line in lines {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            [] => {}
            ["put", key, n] => match cache.put(key.to_string(), n.parse().unwrap()) {
                Put::New => println!("new"),
                Put::Changed(old) => println!("was {old}"),
                Put::InsteadOf(key) => println!("new, {key} left"),
            },
            ["get", key] => println!("{}", cache.get(&key.to_string()).map_or("none".to_string(), |v| v.to_string())),
            ["drop", key] => println!("{}", cache.drop_key(&key.to_string()).map_or("none".to_string(), |v| v.to_string())),
            _ => {
                let parts: Vec<String> = cache.list().iter().map(|(k, v)| format!("{k}={v}")).collect();
                println!("{}", if parts.is_empty() { "empty".to_string() } else { parts.join(" ") });
            }
        }
    }
}
