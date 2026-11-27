// src/rotate.rs — thread-safe proxy rotation + quarantine. Rust 2021
use std::collections::HashMap;
use std::sync::Mutex;

use crate::model::Proxy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    Fastest,
    Random,
    RoundRobin,
}

impl Strategy {
    pub fn parse(s: &str) -> Strategy {
        match s {
            "random" => Strategy::Random,
            "round_robin" => Strategy::RoundRobin,
            _ => Strategy::Fastest,
        }
    }
}

/// Hands out live proxies by strategy and evicts ones that keep failing.
/// Self-contained — no external engine, safe to share across bridge tasks.
pub struct Rotator {
    strategy: Strategy,
    max_failures: u32,
    inner: Mutex<Inner>,
}

struct Inner {
    proxies: Vec<Proxy>,
    rr: usize,
    failures: HashMap<String, u32>,
    rng: u64,
}

impl Rotator {
    pub fn new(proxies: Vec<Proxy>, strategy: Strategy, max_failures: u32) -> Self {
        Rotator {
            strategy,
            max_failures,
            inner: Mutex::new(Inner {
                proxies,
                rr: 0,
                failures: HashMap::new(),
                rng: 0x9e37_79b9_7f4a_7c15,
            }),
        }
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().proxies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn strategy(&self) -> Strategy {
        self.strategy
    }

    pub fn get(&self) -> Option<Proxy> {
        let mut g = self.inner.lock().unwrap();
        let n = g.proxies.len();
        if n == 0 {
            return None;
        }
        let idx = match self.strategy {
            Strategy::Random => {
                // xorshift64 — no rand dependency needed for upstream selection
                let mut x = g.rng;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                g.rng = x;
                (x as usize) % n
            }
            // Fastest walks the latency-sorted pool in order (storage writes it fastest-first).
            Strategy::RoundRobin | Strategy::Fastest => {
                let i = g.rr % n;
                g.rr = g.rr.wrapping_add(1);
                i
            }
        };
        Some(g.proxies[idx].clone())
    }

    pub fn report_success(&self, p: &Proxy) {
        self.inner.lock().unwrap().failures.remove(&p.url());
    }

    pub fn report_failure(&self, p: &Proxy) {
        let mut g = self.inner.lock().unwrap();
        let key = p.url();
        let count = g.failures.entry(key.clone()).or_insert(0);
        *count += 1;
        if *count >= self.max_failures {
            g.failures.remove(&key);
            g.proxies.retain(|x| x.url() != key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Protocol, Proxy};

    fn pool() -> Vec<Proxy> {
        vec![
            Proxy::new("1.1.1.1", 80, Protocol::Http),
            Proxy::new("2.2.2.2", 80, Protocol::Http),
            Proxy::new("3.3.3.3", 80, Protocol::Http),
        ]
    }

    #[test]
    fn empty_pool_none() {
        assert!(Rotator::new(vec![], Strategy::Fastest, 3).get().is_none());
    }

    #[test]
    fn round_robin_cycles() {
        let r = Rotator::new(pool(), Strategy::RoundRobin, 3);
        let seen: Vec<String> = (0..6).map(|_| r.get().unwrap().address()).collect();
        assert_eq!(seen[..3], seen[3..]);
        let distinct: std::collections::HashSet<_> = seen.iter().collect();
        assert_eq!(distinct.len(), 3);
    }

    #[test]
    fn random_returns_members() {
        let r = Rotator::new(pool(), Strategy::Random, 3);
        for _ in 0..20 {
            let a = r.get().unwrap().address();
            assert!(["1.1.1.1:80", "2.2.2.2:80", "3.3.3.3:80"].contains(&a.as_str()));
        }
    }

    #[test]
    fn quarantine_after_max() {
        let r = Rotator::new(pool(), Strategy::Fastest, 2);
        let victim = Proxy::new("2.2.2.2", 80, Protocol::Http);
        assert_eq!(r.len(), 3);
        r.report_failure(&victim);
        assert_eq!(r.len(), 3);
        r.report_failure(&victim);
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn success_resets_failures() {
        let r = Rotator::new(pool(), Strategy::Fastest, 2);
        let victim = Proxy::new("2.2.2.2", 80, Protocol::Http);
        r.report_failure(&victim);
        r.report_success(&victim);
        r.report_failure(&victim);
        assert_eq!(r.len(), 3);
    }
}
