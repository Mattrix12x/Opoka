#[derive(Debug, Clone, PartialEq)]
pub enum OrderError {
    UnknownItem(String),
    NotEnough { item: String, left: u32 },
    BadNumber,
}

/// How many there are of each thing.
pub struct Stock {
    items: Vec<(String, u32)>,
}

impl Stock {
    pub fn new() -> Self {
        Stock { items: Vec::new() }
    }

    pub fn add(&mut self, name: &str, count: u32) {
        if let Some(entry) = self.items.iter_mut().find(|e| e.0 == name) {
            entry.1 += count;
        } else {
            self.items.push((name.to_string(), count));
        }
    }

    pub fn left(&self, name: &str) -> Option<u32> {
        self.items.iter().find(|e| e.0 == name).map(|e| e.1)
    }

    /// Takes what an order such as "apple 3, pear 2" asks for, and says how many things that are.
    /// If one of them cannot be had, nothing is taken.
    pub fn order(&mut self, text: &str) -> Result<u32, OrderError> {
        let mut wanted: Vec<(usize, u32)> = Vec::new();
        for part in text.split(',').map(|p| p.trim()).filter(|p| !p.is_empty()) {
            let (name, count) = part.split_once(' ').ok_or(OrderError::BadNumber)?;
            let count: u32 = count.trim().parse().map_err(|_| OrderError::BadNumber)?;
            let i = self
                .items
                .iter()
                .position(|e| e.0 == name)
                .ok_or_else(|| OrderError::UnknownItem(name.to_string()))?;
            let before: u32 = wanted.iter().filter(|w| w.0 == i).map(|w| w.1).sum();
            let left = self.items[i].1 - before;
            if count > left {
                return Err(OrderError::NotEnough { item: name.to_string(), left });
            }
            wanted.push((i, count));
        }
        let mut total = 0;
        for (i, count) in &wanted {
            self.items[*i].1 -= count;
            total += count;
        }
        Ok(total)
    }
}
