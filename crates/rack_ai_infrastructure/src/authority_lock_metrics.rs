use std::{
    fs::File,
    path::Path,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};

const HISTOGRAM_BUCKETS: usize = 32;

#[derive(Default)]
struct DurationHistogram([AtomicU64; HISTOGRAM_BUCKETS]);

impl DurationHistogram {
    fn record(&self, duration: Duration) {
        let micros = duration.as_micros().min(u32::MAX.into()) as u32;
        let bucket = micros.checked_ilog2().unwrap_or(0) as usize;
        self.0[bucket].fetch_add(1, Relaxed);
    }

    fn snapshot(&self) -> Vec<u64> {
        self.0.iter().map(|count| count.load(Relaxed)).collect()
    }
}

#[derive(Default)]
pub(crate) struct AuthorityLockMetrics {
    timeouts: AtomicU64,
    wait: DurationHistogram,
    hold: DurationHistogram,
    last_hold_ms: AtomicU64,
    last_serialization_ms: AtomicU64,
    last_persistence_ms: AtomicU64,
}

impl AuthorityLockMetrics {
    pub(crate) fn guard(&self, file: File, wait: Duration) -> TimedAuthorityLock<'_> {
        self.wait.record(wait);
        TimedAuthorityLock {
            _file: file,
            metrics: self,
            acquired: Instant::now(),
            serialization: Duration::ZERO,
            persistence: Duration::ZERO,
        }
    }

    pub(crate) fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "authority_lock_timeouts": self.timeouts.load(Relaxed),
            "histogram_unit": "microseconds",
            "histogram_bucket_upper_bound": "2^(index+1)-1, final bucket includes overflow",
            "successful_acquisition_wait": self.wait.snapshot(),
            "hold": self.hold.snapshot()
        })
    }

    pub(crate) fn timeout(
        &self,
        operation: &std::panic::Location<'_>,
        evidence: (Duration, &Path),
    ) {
        let count = self.timeouts.fetch_add(1, Relaxed) + 1;
        if count <= 4 || count.is_power_of_two() {
            let (wait, document) = evidence;
            eprintln!(
                "WARN authority_lock_timeout operation={operation} wait_ms={} last_hold_ms={} authority_bytes={} last_serialization_ms={} last_persistence_ms={} timeout_count={count}",
                wait.as_millis(),
                self.last_hold_ms.load(Relaxed),
                document
                    .metadata()
                    .map(|meta| meta.len())
                    .unwrap_or_default(),
                self.last_serialization_ms.load(Relaxed),
                self.last_persistence_ms.load(Relaxed),
            );
        }
    }
}

pub(crate) struct TimedAuthorityLock<'a> {
    _file: File,
    metrics: &'a AuthorityLockMetrics,
    acquired: Instant,
    pub(crate) serialization: Duration,
    pub(crate) persistence: Duration,
}

impl Drop for TimedAuthorityLock<'_> {
    fn drop(&mut self) {
        let hold = self.acquired.elapsed();
        self.metrics.hold.record(hold);
        self.metrics
            .last_hold_ms
            .store(hold.as_millis() as u64, Relaxed);
        self.metrics
            .last_serialization_ms
            .store(self.serialization.as_millis() as u64, Relaxed);
        self.metrics
            .last_persistence_ms
            .store(self.persistence.as_millis() as u64, Relaxed);
    }
}
