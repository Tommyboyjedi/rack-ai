//! Managed claims extend the canonical authority, using the same lock as legacy leases.
use crate::authority_lock_metrics::AuthorityLockMetrics;
use crate::resource_reservations::{
    LOCK_TIMEOUT, ResourceReservations, lock_contended, lock_with_timeout,
};
use rack_ai_application::durable_file::atomic_write;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
const COMPLETION_LOCK_RETRIES: usize = 2;
pub const MAX_AUTHORITY_BYTES: u64 = 32 * 1024 * 1024;
use std::{collections::BTreeMap, fs, path::Path, time::Instant};
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct AuthorityDocument<T> {
    pub claims: BTreeMap<String, String>,
    pub data: T,
}
#[derive(Deserialize)]
struct ClaimHeader {
    claims: BTreeMap<String, String>,
}
pub fn read_claims(root: &Path) -> Result<BTreeMap<String, String>, String> {
    match fs::read_to_string(root.join("managed.json")) {
        Ok(raw) => serde_json::from_str::<ClaimHeader>(&raw)
            .map(|v| v.claims)
            .map_err(|e| format!("managed authority corrupt: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.to_string()),
    }
}
pub struct ManagedAuthority<T> {
    pub resources: ResourceReservations,
    marker: std::marker::PhantomData<T>,
    metrics: AuthorityLockMetrics,
}
impl<T: Default + DeserializeOwned + Serialize> ManagedAuthority<T> {
    pub fn new(root: std::path::PathBuf) -> Self {
        Self {
            resources: ResourceReservations::new(root),
            marker: std::marker::PhantomData,
            metrics: AuthorityLockMetrics::default(),
        }
    }
    pub fn lock_metrics(&self) -> serde_json::Value {
        self.metrics.snapshot()
    }
    pub fn read<R>(
        &self,
        action: impl FnOnce(&AuthorityDocument<T>) -> Result<R, String>,
    ) -> Result<R, String> {
        let (state, _) = self.load()?;
        action(&state)
    }
    fn load(&self) -> Result<(AuthorityDocument<T>, Vec<u8>), String> {
        use std::io::Read;
        let path = self.resources.root().join("managed.json");
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((AuthorityDocument::default(), Vec::new()));
            }
            Err(e) => return Err(e.to_string()),
        };
        let mut raw = Vec::new();
        file.take(MAX_AUTHORITY_BYTES + 1)
            .read_to_end(&mut raw)
            .map_err(|e| e.to_string())?;
        if raw.len() as u64 > MAX_AUTHORITY_BYTES {
            return Err("managed authority exceeds storage bound".into());
        }
        let state =
            serde_json::from_slice(&raw).map_err(|e| format!("managed authority corrupt: {e}"))?;
        Ok((state, raw))
    }
    #[track_caller]
    pub fn update<R>(
        &self,
        action: impl FnOnce(&mut AuthorityDocument<T>) -> Result<R, String>,
    ) -> Result<R, String> {
        self.update_with_lock_retries((0, None, std::panic::Location::caller()), action)
    }

    /// Bound a series of authority writes by a shared deadline.
    #[track_caller]
    pub fn update_before<R>(
        &self,
        deadline: Instant,
        action: impl FnOnce(&mut AuthorityDocument<T>) -> Result<R, String>,
    ) -> Result<R, String> {
        self.update_with_lock_retries((0, Some(deadline), std::panic::Location::caller()), action)
    }

    /// Retry only lock acquisition, before the completion closure can have effects.
    #[track_caller]
    pub fn commit_completion<R>(
        &self,
        action: impl FnOnce(&mut AuthorityDocument<T>) -> Result<R, String>,
    ) -> Result<R, String> {
        self.update_with_lock_retries(
            (
                COMPLETION_LOCK_RETRIES,
                None,
                std::panic::Location::caller(),
            ),
            action,
        )
    }

    fn update_with_lock_retries<R>(
        &self,
        limits: (usize, Option<Instant>, &std::panic::Location<'_>),
        action: impl FnOnce(&mut AuthorityDocument<T>) -> Result<R, String>,
    ) -> Result<R, String> {
        let (mut retries, deadline, operation) = limits;
        let lock_path = self.resources.root().join("authority.lock");
        let path = self.resources.root().join("managed.json");
        let mut timing = loop {
            let started = Instant::now();
            let timeout = deadline
                .map(|deadline| {
                    deadline
                        .saturating_duration_since(started)
                        .min(LOCK_TIMEOUT)
                })
                .unwrap_or(LOCK_TIMEOUT);
            match lock_with_timeout(&lock_path, timeout) {
                Ok(file) => break self.metrics.guard(file, started.elapsed()),
                Err(error) if lock_contended(&error) => {
                    self.metrics.timeout(operation, (started.elapsed(), &path));
                    if retries == 0 {
                        return Err(error);
                    }
                    retries -= 1;
                }
                Err(error) => return Err(error),
            }
        };
        let (mut state, before) = self.load()?;
        let result = action(&mut state)?;
        let serialization = Instant::now();
        let encoded = serde_json::to_string(&state).map_err(|e| e.to_string())?;
        timing.serialization = serialization.elapsed();
        if encoded.len() as u64 > MAX_AUTHORITY_BYTES {
            return Err("managed authority retention full".into());
        }
        if encoded.as_bytes() != before {
            let persistence = Instant::now();
            let saved = atomic_write(&path, &encoded);
            timing.persistence = persistence.elapsed();
            saved?;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    #[test]
    fn updates_share_a_bounded_deadline() {
        let root = std::env::temp_dir().join(format!(
            "rack-authority-deadline-{}",
            crate::resource_reservations::new_identity().unwrap()
        ));
        let file = lock_with_timeout(&root.join("authority.lock"), LOCK_TIMEOUT).unwrap();
        let authority = ManagedAuthority::<String>::new(root.clone());
        let error = authority
            .update_before::<()>(Instant::now(), |_| panic!("lock was unavailable"))
            .unwrap_err();
        assert!(lock_contended(&error));
        drop(file);
        authority.update(|_| Ok(())).unwrap();
        let metrics = authority.lock_metrics();
        assert_eq!(metrics["authority_lock_timeouts"], 1);
        for histogram in ["successful_acquisition_wait", "hold"] {
            let count: u64 = metrics[histogram]
                .as_array()
                .unwrap()
                .iter()
                .map(|bucket| bucket.as_u64().unwrap())
                .sum();
            assert_eq!(count, 1);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn read_only_snapshot_and_hard_retention_failure_preserve_evidence() {
        let root = std::env::temp_dir().join(format!(
            "rack-authority-bound-{}",
            crate::resource_reservations::new_identity().unwrap()
        ));
        fs::create_dir_all(&root).unwrap();
        let authority = ManagedAuthority::<String>::new(root.clone());
        authority
            .update(|s| {
                s.data = "x".repeat(MAX_AUTHORITY_BYTES as usize - 65536);
                Ok(())
            })
            .unwrap();
        let path = root.join("managed.json");
        let inode = fs::metadata(&path).unwrap().ino();
        let length = authority.read(|s| Ok(s.data.len())).unwrap();
        authority
            .read(|s| {
                assert_eq!(s.data.len(), length);
                Ok(())
            })
            .unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        assert!(
            authority
                .update(|s| {
                    s.data.push_str(&"y".repeat(65536));
                    Ok(())
                })
                .unwrap_err()
                .contains("retention full")
        );
        assert_eq!(authority.read(|s| Ok(s.data.len())).unwrap(), length);
        // A bounded cleanup transition still fits without deleting the retained evidence.
        authority
            .update(|s| {
                s.data.push_str(" terminal cleanup");
                Ok(())
            })
            .unwrap();
        assert!(
            authority
                .read(|s| Ok(s.data.starts_with(&"x".repeat(length))))
                .unwrap()
        );
        fs::remove_dir_all(root).unwrap();
    }
}
