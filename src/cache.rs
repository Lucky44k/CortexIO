use std::{
    collections::VecDeque,
    hash::Hash,
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Cache<K, V> {
    entries: VecDeque<(K, Arc<V>, usize, Instant)>,
    weight: usize,
    limit: usize,
    ttl: Duration,
}

impl<K: Eq + Hash, V> Cache<K, V> {
    pub fn new(limit: usize, ttl: Duration) -> Self {
        Self {
            entries: VecDeque::new(),
            weight: 0,
            limit,
            ttl,
        }
    }

    pub fn get(&mut self, key: &K) -> Option<Arc<V>> {
        let index = self
            .entries
            .iter()
            .position(|(existing, _, _, _)| existing == key)?;
        let item = self.entries.remove(index)?;
        if item.3.elapsed() > self.ttl {
            self.weight -= item.2;
            return None;
        }
        let value = item.1.clone();
        self.entries.push_back(item);
        Some(value)
    }

    pub fn insert(&mut self, key: K, value: Arc<V>, weight: usize) {
        self.invalidate(&key);
        if weight > self.limit {
            return;
        }
        while self.weight > self.limit - weight {
            if let Some((_, _, weight, _)) = self.entries.pop_front() {
                self.weight -= weight;
            }
        }
        self.entries.push_back((key, value, weight, Instant::now()));
        self.weight += weight;
    }

    pub fn invalidate(&mut self, key: &K) {
        if let Some(index) = self
            .entries
            .iter()
            .position(|(existing, _, _, _)| existing == key)
            && let Some((_, _, weight, _)) = self.entries.remove(index)
        {
            self.weight -= weight;
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.weight = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn honors_budget_and_invalidation() {
        let mut cache = Cache::new(4, Duration::from_secs(60));
        cache.insert("a", Arc::new(1), 2);
        cache.insert("b", Arc::new(2), 2);
        assert_eq!(*cache.get(&"a").unwrap(), 1);
        cache.insert("c", Arc::new(3), 2);
        assert!(cache.get(&"b").is_none());
        cache.invalidate(&"a");
        assert!(cache.get(&"a").is_none());
        assert_eq!(*cache.get(&"c").unwrap(), 3);
    }
}
