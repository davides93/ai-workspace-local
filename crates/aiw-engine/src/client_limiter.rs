//! Per-client sliding-window rate limiter shared by pairing and bearer-token guards.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Client {
    failures: VecDeque<Instant>,
    locked_until: Option<Instant>,
}

/// Drops failure timestamps that have aged out of `window` at `now`.
pub(crate) fn prune_window(failures: &mut VecDeque<Instant>, window: Duration, now: Instant) {
    while failures.front().is_some_and(|t| now.duration_since(*t) >= window) {
        failures.pop_front();
    }
}

/// Bounded per-client sliding-window failure tracker with temporary lockouts.
pub(crate) struct ClientRateLimiter {
    window: Duration,
    max_failures: usize,
    lockout: Duration,
    max_tracked: usize,
    clients: HashMap<String, Client>,
}

impl ClientRateLimiter {
    pub fn new(window: Duration, max_failures: usize, lockout: Duration, max_tracked: usize) -> Self {
        Self { window, max_failures, lockout, max_tracked, clients: HashMap::new() }
    }

    /// `Some(wait)` while `client` is locked out.
    pub fn check(&mut self, client: &str, now: Instant) -> Option<Duration> {
        let c = self.clients.get_mut(client)?;
        match c.locked_until {
            Some(until) if until > now => Some(until - now),
            Some(_) => {
                c.locked_until = None;
                None
            }
            None => None,
        }
    }

    /// Records a failure for `client`. Returns `true` when this failure tripped the lockout.
    ///
    /// When the table is at capacity and stale-entry eviction does not free a slot, returns
    /// `false` without inserting `client`.
    pub fn record_failure(&mut self, client: &str, now: Instant) -> bool {
        if self.clients.len() >= self.max_tracked && !self.clients.contains_key(client) {
            self.clients.retain(|_, c| {
                prune_window(&mut c.failures, self.window, now);
                !c.failures.is_empty() || c.locked_until.is_some_and(|u| u > now)
            });
            if self.clients.len() >= self.max_tracked {
                return false;
            }
        }
        let c = self.clients.entry(client.to_string()).or_default();
        prune_window(&mut c.failures, self.window, now);
        c.failures.push_back(now);
        if c.failures.len() >= self.max_failures {
            c.locked_until = Some(now + self.lockout);
            c.failures.clear();
            return true;
        }
        false
    }

    /// Forgets all tracked state for `client`.
    pub fn remove(&mut self, client: &str) {
        self.clients.remove(client);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.clients.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Duration = Duration::from_secs(600);
    const LOCKOUT: Duration = Duration::from_secs(300);

    #[test]
    fn lockout_trips_and_expires() {
        let mut limiter = ClientRateLimiter::new(WINDOW, 3, LOCKOUT, 16);
        let t0 = Instant::now();

        assert!(!limiter.record_failure("10.0.0.1", t0));
        assert!(!limiter.record_failure("10.0.0.1", t0));
        assert_eq!(limiter.check("10.0.0.1", t0), None);

        assert!(limiter.record_failure("10.0.0.1", t0));
        assert_eq!(limiter.check("10.0.0.1", t0), Some(LOCKOUT));
        assert_eq!(limiter.check("10.0.0.1", t0 + Duration::from_secs(100)), Some(LOCKOUT - Duration::from_secs(100)));
        assert_eq!(limiter.check("10.0.0.2", t0), None);

        assert_eq!(limiter.check("10.0.0.1", t0 + LOCKOUT), None);
        assert_eq!(limiter.check("10.0.0.1", t0 + LOCKOUT + Duration::from_secs(1)), None);
    }

    #[test]
    fn failures_age_out_of_window() {
        let mut limiter = ClientRateLimiter::new(WINDOW, 3, LOCKOUT, 16);
        let t0 = Instant::now();

        assert!(!limiter.record_failure("10.0.0.1", t0));
        assert!(!limiter.record_failure("10.0.0.1", t0 + Duration::from_secs(10)));
        // Past the window for the first two failures, so this starts fresh.
        assert!(!limiter.record_failure("10.0.0.1", t0 + WINDOW + Duration::from_secs(10)));
        assert_eq!(limiter.check("10.0.0.1", t0 + WINDOW + Duration::from_secs(10)), None);
    }

    #[test]
    fn capacity_evicts_stale_entries() {
        let mut limiter = ClientRateLimiter::new(WINDOW, 2, LOCKOUT, 2);
        let t0 = Instant::now();

        // c1 is locked out; c2 only has one failure that will age out after WINDOW.
        assert!(!limiter.record_failure("c1", t0));
        assert!(limiter.record_failure("c1", t0));
        assert!(!limiter.record_failure("c2", t0));
        assert_eq!(limiter.len(), 2);

        // After LOCKOUT (but before WINDOW), c1's lockout expired and its failures were cleared, so c1 is stale.
        let t1 = t0 + LOCKOUT;
        assert!(!limiter.record_failure("c3", t1));
        assert_eq!(limiter.len(), 2);
        assert!(limiter.clients.contains_key("c2"));
        assert!(limiter.clients.contains_key("c3"));
        assert!(!limiter.clients.contains_key("c1"));
    }

    #[test]
    fn full_table_rejects_new_clients_without_inserting() {
        let mut limiter = ClientRateLimiter::new(WINDOW, 2, LOCKOUT, 2);
        let t0 = Instant::now();

        assert!(!limiter.record_failure("c1", t0));
        assert!(!limiter.record_failure("c2", t0));
        assert_eq!(limiter.len(), 2);

        // Both entries are active, so a new client is rejected without being inserted.
        assert!(!limiter.record_failure("c3", t0));
        assert_eq!(limiter.len(), 2);
        assert!(!limiter.clients.contains_key("c3"));

        // Existing tracked clients still accumulate failures and lock out.
        assert!(limiter.record_failure("c1", t0));
        assert_eq!(limiter.check("c1", t0), Some(LOCKOUT));
    }

    #[test]
    fn remove_clears_client_state() {
        let mut limiter = ClientRateLimiter::new(WINDOW, 2, LOCKOUT, 16);
        let t0 = Instant::now();

        assert!(!limiter.record_failure("c1", t0));
        assert!(limiter.record_failure("c1", t0));
        assert_eq!(limiter.check("c1", t0), Some(LOCKOUT));

        limiter.remove("c1");
        assert_eq!(limiter.len(), 0);
        assert_eq!(limiter.check("c1", t0), None);
        assert!(!limiter.record_failure("c1", t0));
    }
}
