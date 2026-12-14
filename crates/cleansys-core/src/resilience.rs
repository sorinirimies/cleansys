//! The [church](https://github.com/sorinirimies/church) building blocks cleansys uses,
//! from synchronous code:
//!
//! - a **clock passed in** ([`SharedClock`](crate::resilience::SharedClock)): code that looks at the time takes one, so a
//!   test moves a [`ManualClock`](crate::resilience::ManualClock) instead of sleeping;
//! - the **circuit breaker** of the sudo gate ([`crate::auth::SudoGate`]);
//! - the **cache** with a time to live and a size limit (folder sizes, git-tracked folders);
//! - **sagas** whose steps undo themselves when a later one fails (installing a schedule).
//!
//! church's patterns are `async`, but runtime-free: with synchronous steps their futures
//! finish on the first poll. [`run_now`](crate::resilience::run_now) polls exactly once, so no executor (and no tokio)
//! is needed in the core.

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

pub use church_clock::{Clock, ManualClock, SystemClock};
pub use church_resilience::{
    Cache, CacheConfig, CacheStatistics, CircuitBreaker, CircuitBreakerConfig, CircuitState,
    EvictionStrategy, Policy, Rejected,
};
pub use church_saga::{
    DurableSaga, FileSagaLog, LogEvent, MemoryLog, Persist, RecoveryStatus, Saga, SagaLog,
};

/// A clock shared by the parts that read it.
pub type SharedClock = Arc<dyn Clock>;

/// The real (monotonic) clock.
pub fn system_clock() -> SharedClock {
    Arc::new(SystemClock::default())
}

/// A clock a test moves by hand, and the same clock as a [`SharedClock`].
pub fn manual_clock() -> (ManualClock, SharedClock) {
    let c = ManualClock::new();
    let shared: SharedClock = Arc::new(c.clone());
    (c, shared)
}

/// Run a future whose every step is synchronous: it is polled once and must be done.
///
/// # Panics
///
/// When the future waits for something (a timer, a lock held across an await): that is a
/// programming error here, every use in the core is synchronous.
pub fn run_now<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("run_now: a synchronous step waited"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn run_now_finishes_ready_futures_and_refuses_waiting_ones() {
        assert_eq!(run_now(async { 6 * 7 }), 42);
        let waits = std::panic::catch_unwind(|| run_now(std::future::pending::<()>()));
        assert!(waits.is_err());
    }

    #[test]
    fn a_breaker_and_a_saga_run_synchronously_on_a_manual_clock() {
        let (clock, shared) = manual_clock();
        let b = CircuitBreaker::new(
            CircuitBreakerConfig {
                failure_threshold: 2,
                reset_timeout: Duration::from_secs(30),
                half_open_success_threshold: 1,
                half_open_max_calls: 1,
            },
            shared,
        );
        for _ in 0..2 {
            let r: Result<(), Rejected<()>> =
                run_now(b.execute(|| async { Err(Rejected::Failed(())) }));
            assert!(matches!(r, Err(Rejected::Failed(()))));
        }
        assert_eq!(b.state(), CircuitState::Open);
        clock.advance_ms(30_000);
        let r: Result<u8, Rejected<()>> = run_now(b.execute(|| async { Ok(1) }));
        assert_eq!(r.ok(), Some(1));
        assert_eq!(b.state(), CircuitState::Closed);

        let o = run_now(
            Saga::start(
                "a",
                |()| async { Ok::<_, String>(1u8) },
                |_| async { Ok(()) },
            )
            .then(
                "b",
                |_| async { Err::<u8, _>("no".to_string()) },
                |_| async { Ok(()) },
            )
            .run(()),
        );
        assert_eq!(o.failure().map(|f| f.step), Some("b"));
        assert_eq!(o.compensated, ["a"]);
    }
}
