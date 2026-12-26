//! What a program sees of its host: the clock, the environment, and random
//! numbers.
//!
//! A plain run stays deterministic and touches nothing, as it does for files
//! and the network. Its clock counts from 0, one tick per read, so code that
//! measures time runs the same every time; its random numbers come from a
//! generator seeded with 0, or with the run's `--seed`; and it reads no
//! environment variable. A `--live` run reads the real clock and the
//! environment variables it was granted by name, `--grant-env HOME,PATH`, so
//! a program never sees a secret it was not handed.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The seed every run's generator starts from: 0, or the command line's
/// `--seed`. Configuration of the process, set once by the CLI before it
/// runs anything, so every way a program runs starts from the same seed.
static RUN_SEED: AtomicU64 = AtomicU64::new(0);

/// Start every later run's random generator at `seed`.
pub fn set_run_seed(seed: u64) {
    RUN_SEED.store(seed, Ordering::Relaxed);
}

pub(crate) struct Host {
    clock: Clock,
    /// The random generator's state (splitmix64): one step per number.
    random: Cell<u64>,
    /// The variables a `--live` run may read; `None` for a plain run.
    env: Option<Vec<String>>,
    /// The programs the run may start.
    run: Vec<String>,
}

enum Clock {
    /// A plain run's clock: the next reading, counting up from 0.
    Counting(Cell<i64>),
    /// A live run's clock, and the instant it started, for the monotonic one.
    Real(Instant),
}

impl Default for Host {
    /// A plain run's host.
    fn default() -> Self {
        Self {
            clock: Clock::Counting(Cell::new(0)),
            random: Cell::new(RUN_SEED.load(Ordering::Relaxed)),
            env: None,
            run: Vec::new(),
        }
    }
}

impl Host {
    /// A live run's host: the real clock and the granted variables.
    pub(crate) fn live(env: Vec<String>, run: Vec<String>) -> Self {
        Self {
            clock: Clock::Real(Instant::now()),
            env: Some(env),
            run,
            ..Self::default()
        }
    }

    /// Milliseconds since the Unix epoch, or the next count of a plain run.
    pub(crate) fn now_ms(&self) -> i64 {
        match &self.clock {
            Clock::Counting(next) => tick(next),
            Clock::Real(_) => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0),
        }
    }

    pub(crate) fn may_run(&self, program: &str) -> bool {
        self.run.iter().any(|allowed| allowed == program)
    }

    /// Wait `ms`; a plain run's clock moves on by it instead.
    pub(crate) fn sleep_ms(&self, ms: i64) {
        match &self.clock {
            Clock::Counting(next) => next.set(next.get().saturating_add(ms.max(0))),
            Clock::Real(_) => {
                std::thread::sleep(std::time::Duration::from_millis(ms.max(0) as u64));
            }
        }
    }

    /// Nanoseconds since the run started on a clock that only moves forward,
    /// or the next count of a plain run.
    pub(crate) fn monotonic_ns(&self) -> i64 {
        match &self.clock {
            Clock::Counting(next) => tick(next),
            Clock::Real(started) => started.elapsed().as_nanos().min(i64::MAX as u128) as i64,
        }
    }

    /// The variable `name`, or why the program may not read it.
    pub(crate) fn env_get(&self, name: &str) -> Result<Option<String>, String> {
        match &self.env {
            Some(granted) if granted.iter().any(|grant| grant == name) => {
                Ok(std::env::var(name).ok())
            }
            Some(_) => Err(format!(
                "environment variable '{name}' is not granted; add `--allow env:{name}`"
            )),
            None => Err(format!(
                "a plain run reads no environment variable; add `--allow env:{name}`"
            )),
        }
    }

    /// Restart the generator at `seed`.
    pub(crate) fn reseed(&self, seed: u64) {
        self.random.set(seed);
    }

    /// The next 64 random bits (splitmix64).
    pub(crate) fn next_u64(&self) -> u64 {
        let state = self.random.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
        self.random.set(state);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from `low` up to, not including, `high`, without the bias
    /// of a plain remainder.
    pub(crate) fn int_between(&self, low: i64, high: i64) -> Result<i64, String> {
        if high <= low {
            return Err(format!(
                "random_int needs low < high, and {low} is not below {high}"
            ));
        }
        let span = high.wrapping_sub(low) as u64;
        let zone = u64::MAX - (u64::MAX % span);
        loop {
            let bits = self.next_u64();
            if bits < zone {
                return Ok(low.wrapping_add((bits % span) as i64));
            }
        }
    }

    /// A float from 0 up to, not including, 1.
    pub(crate) fn unit_float(&self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn tick(next: &Cell<i64>) -> i64 {
    let now = next.get();
    next.set(now.saturating_add(1));
    now
}
