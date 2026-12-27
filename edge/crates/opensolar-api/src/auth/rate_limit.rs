#[allow(unused_imports)]
use super::*;

#[derive(Debug)]
pub(super) struct RateBucket {
    pub(super) failures: u32,
    pub(super) locked_until: Option<Instant>,
    pub(super) updated_at: Instant,
    /// Fixed-window attempt counter (Google sign-in start limit).
    pub(super) attempts: u32,
    pub(super) attempts_window_start: Option<Instant>,
}
impl RateBucket {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            failures: 0,
            locked_until: None,
            updated_at: now,
            attempts: 0,
            attempts_window_start: None,
        }
    }

    pub(super) fn is_locked(&self, now: Instant) -> bool {
        self.locked_until.map(|until| until > now).unwrap_or(false)
    }

    pub(super) fn is_expired(&self, now: Instant) -> bool {
        !self.is_locked(now) && now.duration_since(self.updated_at) >= RATE_LIMIT_BUCKET_TTL
    }
}
/// Per-IP and per-account exponential backoff lockout tracker.
/// Buckets are capped (`RATE_LIMIT_MAX_BUCKETS`) and expire after
/// `RATE_LIMIT_BUCKET_TTL` idle — a flood of distinct client IPs can
/// neither grow memory without bound nor evict an active lockout.
#[derive(Debug, Default)]
pub struct AuthRateLimiter {
    pub(super) buckets: Mutex<HashMap<String, RateBucket>>,
}
impl AuthRateLimiter {
    /// Makes room for `keys` in a full map, evicting in batches (down
    /// to `RATE_LIMIT_MAX_BUCKETS - 256`) so a flood cannot force a
    /// full scan per request. Eviction order: expired buckets first,
    /// then oldest unlocked, locked buckets only as a last resort.
    /// Keys in the current call are never evicted.
    pub(super) fn ensure_capacity(
        map: &mut HashMap<String, RateBucket>,
        keys: &[&str],
        now: Instant,
    ) {
        let new_keys = keys.iter().filter(|k| !map.contains_key(**k)).count();
        if map.len() + new_keys <= RATE_LIMIT_MAX_BUCKETS {
            return;
        }
        let target = RATE_LIMIT_MAX_BUCKETS - 256;
        let evict_count = (map.len() + new_keys).saturating_sub(target);
        let mut candidates: Vec<(u8, Instant, String)> = map
            .iter()
            .filter(|(k, _)| !keys.contains(&k.as_str()))
            .map(|(k, b)| {
                let priority = if b.is_expired(now) {
                    0
                } else if b.is_locked(now) {
                    2
                } else {
                    1
                };
                (priority, b.updated_at, k.clone())
            })
            .collect();
        candidates.sort();
        for (_, _, k) in candidates.into_iter().take(evict_count) {
            map.remove(&k);
        }
    }

    /// Returns `Ok(())` if the keys are allowed, or `Err(retry_after_secs)` if locked out.
    pub fn check(&self, keys: &[&str]) -> std::result::Result<(), u64> {
        let now = Instant::now();
        let map = self.buckets.lock().unwrap();
        let mut max_wait = 0u64;
        for k in keys {
            if let Some(b) = map.get(*k) {
                if let Some(until) = b.locked_until {
                    if until > now {
                        let rem = until.duration_since(now).as_secs().max(1);
                        max_wait = max_wait.max(rem);
                    }
                }
            }
        }
        if max_wait > 0 {
            Err(max_wait)
        } else {
            Ok(())
        }
    }

    /// Records a failed attempt across all keys and applies exponential backoff after 5 failures.
    pub fn record_failure(&self, keys: &[&str]) -> u32 {
        let now = Instant::now();
        let mut map = self.buckets.lock().unwrap();
        Self::ensure_capacity(&mut map, keys, now);
        let mut worst = 0u32;
        for k in keys {
            let entry = map
                .entry((*k).to_string())
                .or_insert_with(|| RateBucket::new(now));
            if entry.is_expired(now) {
                // Idle past the TTL: stale failures no longer count.
                entry.failures = 0;
                entry.locked_until = None;
            }
            entry.failures = entry.failures.saturating_add(1);
            entry.updated_at = now;
            if entry.failures >= RATE_LIMIT_FREE_ATTEMPTS {
                let exp = (entry.failures - RATE_LIMIT_FREE_ATTEMPTS).min(10);
                let delay_s = (5u64.saturating_mul(1u64 << exp)).min(RATE_LIMIT_MAX_BACKOFF_SECS);
                entry.locked_until = Some(now + StdDuration::from_secs(delay_s));
            }
            worst = worst.max(entry.failures);
        }
        worst
    }

    pub fn record_success(&self, keys: &[&str]) {
        let mut map = self.buckets.lock().unwrap();
        for k in keys {
            map.remove(*k);
        }
    }

    /// Fixed-window attempt limit (not a failure lockout): at most
    /// `max` attempts per `window` across each key. Returns
    /// `Err(retry_after_secs)` without counting the attempt when any
    /// key is already at the limit.
    pub fn check_attempt(
        &self,
        keys: &[&str],
        max: u32,
        window: StdDuration,
    ) -> std::result::Result<(), u64> {
        let now = Instant::now();
        let mut map = self.buckets.lock().unwrap();
        Self::ensure_capacity(&mut map, keys, now);
        for k in keys {
            if let Some(b) = map.get(*k) {
                if let Some(start) = b.attempts_window_start {
                    let elapsed = now.duration_since(start);
                    if elapsed < window && b.attempts >= max {
                        return Err((window - elapsed).as_secs().max(1));
                    }
                }
            }
        }
        for k in keys {
            let entry = map
                .entry((*k).to_string())
                .or_insert_with(|| RateBucket::new(now));
            let window_live = entry
                .attempts_window_start
                .map(|start| now.duration_since(start) < window)
                .unwrap_or(false);
            if !window_live {
                entry.attempts = 0;
                entry.attempts_window_start = Some(now);
            }
            entry.attempts = entry.attempts.saturating_add(1);
            entry.updated_at = now;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn bucket_count(&self) -> usize {
        self.buckets.lock().unwrap().len()
    }
}
