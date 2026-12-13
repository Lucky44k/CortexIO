use std::{
    collections::VecDeque,
    hash::Hash,
    sync::Arc,
    time::{Duration, Instant},
};

/// A least recently used cache bounded by weight; each entry carries its own lifetime.
pub struct Cache<K, V> {
    entries: VecDeque<(K, Arc<V>, usize, Instant)>,
    weight: usize,
    limit: usize,
}

impl<K: Eq + Hash, V> Cache<K, V> {
    pub fn new(limit: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            weight: 0,
            limit,
        }
    }

    pub fn get(&mut self, key: &K) -> Option<Arc<V>> {
        let index = self
            .entries
            .iter()
            .position(|(existing, _, _, _)| existing == key)?;
        let item = self.entries.remove(index)?;
        if Instant::now() > item.3 {
            self.weight -= item.2;
            return None;
        }
        let value = item.1.clone();
        self.entries.push_back(item);
        Some(value)
    }

    pub fn insert(&mut self, key: K, value: Arc<V>, weight: usize, lifetime: Duration) {
        self.invalidate(&key);
        if weight > self.limit {
            return;
        }
        self.evict(self.limit - weight);
        self.entries
            .push_back((key, value, weight, Instant::now() + lifetime));
        self.weight += weight;
    }

    /// Change the budget, dropping the least recently used entries beyond it.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
        self.evict(limit);
    }

    fn evict(&mut self, limit: usize) {
        while self.weight > limit {
            if let Some((_, _, weight, _)) = self.entries.pop_front() {
                self.weight -= weight;
            }
        }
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

    pub fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        let mut dropped = 0;
        self.entries.retain(|(key, _, weight, _)| {
            keep(key) || {
                dropped += weight;
                false
            }
        });
        self.weight -= dropped;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn honors_budget_lifetime_and_invalidation() {
        let minute = Duration::from_secs(60);
        let mut cache = Cache::new(4);
        cache.insert("a", Arc::new(1), 2, minute);
        cache.insert("b", Arc::new(2), 2, minute);
        assert_eq!(*cache.get(&"a").unwrap(), 1);
        cache.insert("c", Arc::new(3), 2, minute);
        assert!(cache.get(&"b").is_none());
        cache.invalidate(&"a");
        assert!(cache.get(&"a").is_none());
        assert_eq!(*cache.get(&"c").unwrap(), 3);
        cache.insert("d", Arc::new(4), 2, Duration::ZERO);
        assert!(cache.get(&"d").is_none());
        cache.insert("e", Arc::new(5), 1, minute);
        cache.retain(|key| *key != "c");
        assert!(cache.get(&"c").is_none());
        assert_eq!(*cache.get(&"e").unwrap(), 5);
        cache.set_limit(0);
        assert!(cache.get(&"e").is_none());
    }
}
