//! Current time, replaceable in tests.

use std::time::{SystemTime, UNIX_EPOCH};

/// UTC milliseconds since the Unix epoch.
pub type UnixMillis = i64;

pub trait Clock: Send + Sync {
    fn now(&self) -> UnixMillis;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> UnixMillis {
        let since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        UnixMillis::try_from(since_epoch.as_millis()).unwrap_or(UnixMillis::MAX)
    }
}

/// A clock that moves only when told to.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct FakeClock(std::sync::atomic::AtomicI64);

#[cfg(any(test, feature = "test-support"))]
impl FakeClock {
    pub fn new(now: UnixMillis) -> Self {
        Self(now.into())
    }

    pub fn advance(&self, millis: UnixMillis) {
        self.0
            .fetch_add(millis, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Clock for FakeClock {
    fn now(&self) -> UnixMillis {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}
