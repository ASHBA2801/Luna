//! Offline admission policy. It does not measure processes or enforce OS limits.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const APP_CEILING: u64 = 4_000_000_000;
pub const LOW_MEMORY_PEAK: u64 = 768 * 1024 * 1024;
pub const LOW_MEMORY_STEADY: u64 = 512 * 1024 * 1024;
pub const LOW_MEMORY_INSTALLED: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Low,
    Standard,
}
impl Mode {
    pub fn from_installed_bytes(bytes: u64) -> Self {
        if bytes <= LOW_MEMORY_INSTALLED {
            Self::Low
        } else {
            Self::Standard
        }
    }
    pub fn ceiling(self) -> u64 {
        match self {
            Self::Low => LOW_MEMORY_PEAK,
            Self::Standard => APP_CEILING,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    View,
    Restore,
    Buffer,
    Document,
    Worker,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReservationId(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denied {
    Pressure,
    IncompleteMeasurement,
    Budget,
    Concurrency,
    InvalidReservation,
}

/// The caller supplies the total measured working set of all uniquely owned PIDs.
/// `unmaterialized` reservations must exclude allocations already in that sample.
/// A reservation remains charged until explicitly adjusted or released after cleanup.
pub struct Budget {
    mode: Mode,
    measured: Option<u64>,
    pressure: bool,
    healthy_since: Option<Instant>,
    next_id: u64,
    reservations: BTreeMap<ReservationId, (Work, u64)>,
}
impl Budget {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            measured: None,
            pressure: false,
            healthy_since: None,
            next_id: 0,
            reservations: BTreeMap::new(),
        }
    }
    pub fn update_measurement(&mut self, working_set: Option<u64>) {
        self.measured = working_set;
    }
    pub fn signal_pressure(&mut self) {
        self.pressure = true;
        self.healthy_since = None;
    }
    /// Recovery must be observed continuously for the caller-selected interval.
    pub fn observe_healthy(&mut self, now: Instant, recovery: Duration) {
        if self.pressure {
            let start = *self.healthy_since.get_or_insert(now);
            if now
                .checked_duration_since(start)
                .is_some_and(|elapsed| elapsed >= recovery)
            {
                self.pressure = false;
                self.healthy_since = None;
            }
        }
    }
    pub fn reserve(&mut self, work: Work, unmaterialized: u64) -> Result<ReservationId, Denied> {
        if unmaterialized == 0 {
            return Err(Denied::InvalidReservation);
        }
        if self.pressure {
            return Err(Denied::Pressure);
        }
        let measured = self.measured.ok_or(Denied::IncompleteMeasurement)?;
        if self.mode == Mode::Low
            && matches!(work, Work::View | Work::Restore)
            && self
                .reservations
                .values()
                .any(|(existing, _)| *existing == work)
        {
            return Err(Denied::Concurrency);
        }
        let total = self
            .reservations
            .values()
            .try_fold(measured, |sum, (_, bytes)| sum.checked_add(*bytes))
            .and_then(|sum| sum.checked_add(unmaterialized))
            .ok_or(Denied::Budget)?;
        if total > self.mode.ceiling() {
            return Err(Denied::Budget);
        }
        let id = ReservationId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(Denied::InvalidReservation)?;
        self.reservations.insert(id, (work, unmaterialized));
        Ok(id)
    }
    /// Lower the outstanding estimate only after a fresh measurement includes it.
    pub fn update_unmaterialized(&mut self, id: ReservationId, bytes: u64) -> Result<(), Denied> {
        let (_, remaining) = self
            .reservations
            .get_mut(&id)
            .ok_or(Denied::InvalidReservation)?;
        if bytes > *remaining {
            return Err(Denied::InvalidReservation);
        }
        *remaining = bytes;
        Ok(())
    }
    /// Call only after the underlying resources have actually been released.
    pub fn release(&mut self, id: ReservationId) -> Result<(), Denied> {
        self.reservations
            .remove(&id)
            .map(|_| ())
            .ok_or(Denied::InvalidReservation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admission_is_fail_closed_and_counts_outstanding_work() {
        let mut budget = Budget::new(Mode::Standard);
        assert_eq!(
            budget.reserve(Work::Buffer, 1),
            Err(Denied::IncompleteMeasurement)
        );
        budget.update_measurement(Some(APP_CEILING - 100));
        let a = budget.reserve(Work::Buffer, 60).unwrap();
        assert_eq!(budget.reserve(Work::Worker, 41), Err(Denied::Budget));
        budget.release(a).unwrap();
        assert!(budget.reserve(Work::Worker, 100).is_ok());
        assert_eq!(budget.reserve(Work::Worker, u64::MAX), Err(Denied::Budget));
    }
    #[test]
    fn low_mode_limits_and_pressure_recovery() {
        assert_eq!(Mode::from_installed_bytes(LOW_MEMORY_INSTALLED), Mode::Low);
        assert_eq!(
            Mode::from_installed_bytes(LOW_MEMORY_INSTALLED + 1),
            Mode::Standard
        );
        let mut budget = Budget::new(Mode::Low);
        budget.update_measurement(Some(1));
        let view = budget.reserve(Work::View, 1).unwrap();
        assert_eq!(budget.reserve(Work::View, 1), Err(Denied::Concurrency));
        let restore = budget.reserve(Work::Restore, 1).unwrap();
        assert_eq!(budget.reserve(Work::Restore, 1), Err(Denied::Concurrency));
        budget.signal_pressure();
        let now = Instant::now();
        budget.observe_healthy(now, Duration::from_secs(10));
        budget.observe_healthy(now + Duration::from_secs(9), Duration::from_secs(10));
        assert_eq!(budget.reserve(Work::Buffer, 1), Err(Denied::Pressure));
        budget.signal_pressure();
        budget.observe_healthy(now + Duration::from_secs(10), Duration::from_secs(10));
        budget.observe_healthy(now + Duration::from_secs(20), Duration::from_secs(10));
        assert!(budget.reserve(Work::Buffer, 1).is_ok());
        budget.release(view).unwrap();
        budget.release(restore).unwrap();
    }
    #[test]
    fn materialized_work_and_invalid_releases_are_explicit() {
        let mut budget = Budget::new(Mode::Standard);
        budget.update_measurement(Some(100));
        let id = budget.reserve(Work::Document, 100).unwrap();
        assert_eq!(
            budget.update_unmaterialized(id, 101),
            Err(Denied::InvalidReservation)
        );
        budget.update_measurement(Some(200));
        budget.update_unmaterialized(id, 0).unwrap();
        budget.release(id).unwrap();
        assert_eq!(budget.release(id), Err(Denied::InvalidReservation));
    }
}
