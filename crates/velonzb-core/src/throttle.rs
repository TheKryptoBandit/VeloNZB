use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct BucketState {
    tokens: f64,
    last_refill: Instant,
}

/// Lock-free bypass token-bucket rate limiter supporting dynamic runtime rate updates.
pub struct BandwidthLimiter {
    rate_bps: AtomicU64,
    state: Mutex<BucketState>,
}

impl BandwidthLimiter {
    /// Creates a new limiter. `0` means unlimited (zero-overhead atomic load bypass).
    pub fn new(rate_bps: u64) -> Self {
        Self {
            rate_bps: AtomicU64::new(rate_bps),
            state: Mutex::new(BucketState {
                tokens: rate_bps as f64,
                last_refill: Instant::now(),
            }),
        }
    }

    pub fn set_rate_bps(&self, rate_bps: u64) {
        self.rate_bps.store(rate_bps, Ordering::Relaxed);
        let mut guard = self.state.lock();
        guard.last_refill = Instant::now();
        guard.tokens = (rate_bps as f64 * 0.25).max(64.0 * 1024.0);
    }

    pub fn rate_bps(&self) -> u64 {
        self.rate_bps.load(Ordering::Relaxed)
    }

    /// Acquires permission to transfer `bytes`. Sleeps smoothly if exceeding the configured rate.
    pub async fn acquire(&self, bytes: usize) {
        let mut remaining = bytes as f64;
        while remaining > 0.0 {
            let rate = self.rate_bps.load(Ordering::Relaxed);
            if rate == 0 {
                return;
            }
            let rate_f = rate as f64;
            // Allow short bursts up to 250ms of traffic (min 128 KiB) for high TCP efficiency
            let burst = (rate_f * 0.25).max(128.0 * 1024.0);
            let chunk = remaining.min(burst);

            let wait = {
                let mut guard = self.state.lock();
                let now = Instant::now();
                let elapsed = now.duration_since(guard.last_refill).as_secs_f64();
                guard.last_refill = now;
                guard.tokens = (guard.tokens + elapsed * rate_f).min(burst);

                guard.tokens -= chunk;
                remaining -= chunk;
                if guard.tokens >= 0.0 {
                    None
                } else {
                    let wait_secs = (-guard.tokens) / rate_f;
                    Some(Duration::from_secs_f64(wait_secs.min(2.0)))
                }
            };

            if let Some(d) = wait {
                tokio::time::sleep(d).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unlimited_returns_immediately() {
        let limiter = BandwidthLimiter::new(0);
        let start = Instant::now();
        limiter.acquire(50 * 1024 * 1024).await;
        assert!(start.elapsed() < Duration::from_millis(20));
    }

    #[tokio::test]
    async fn throttles_over_burst() {
        let limiter = BandwidthLimiter::new(512 * 1024); // 512 KiB/s
        // Drain initial burst
        limiter.acquire(256 * 1024).await;
        let start = Instant::now();
        limiter.acquire(128 * 1024).await;
        assert!(start.elapsed() >= Duration::from_millis(120));
    }
}
