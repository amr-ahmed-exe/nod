use super::mail_screen::{Email, Verdict};
use crate::db::Store;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const STILL_WAITING: &str =
    "the check model hit its rate limit (HTTP 429), so this email still waits for its check";

struct Patience {
    each_read: Duration,
    without_progress: Duration,
    between: Duration,
    rest: Duration,
    together: usize,
}

const fn time(in_use: u64, in_tests: u64) -> Duration {
    Duration::from_millis(if cfg!(test) { in_tests } else { in_use })
}

const PATIENCE: Patience = Patience {
    each_read: time(150_000, 5_000),
    without_progress: time(75_000, 2_000),
    between: time(10_000, 20),
    rest: time(300_000, 60_000),
    together: 3,
};

pub struct ReadClock {
    started: Instant,
    limited: AtomicBool,
}

impl ReadClock {
    pub fn start() -> Self {
        Self {
            started: Instant::now(),
            limited: AtomicBool::new(false),
        }
    }

    pub fn saw_limit(&self) {
        self.limited.store(true, Ordering::SeqCst);
    }

    pub fn out_of_time(&self) -> bool {
        self.limited.load(Ordering::SeqCst) && self.left().is_zero()
    }

    fn left(&self) -> Duration {
        PATIENCE.each_read.saturating_sub(self.started.elapsed())
    }
}

pub fn halted(store: &Store, turn_id: &str) -> bool {
    store.exists("stopped-turns", turn_id) || super::turn_pause::owner_asked(turn_id)
}

fn resting() -> std::sync::MutexGuard<'static, HashMap<String, Instant>> {
    static RESTING: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    RESTING
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn pause(store: &Store, turn_id: &str, time: Duration) {
    let until = Instant::now() + time;
    while let Some(left) = until.checked_duration_since(Instant::now())
        && !halted(store, turn_id)
    {
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

pub fn patient(
    store: &Store,
    turn_id: &str,
    emails: &[Email],
    check: &dyn Fn(&[Email], &ReadClock) -> Vec<Verdict>,
) -> Vec<Verdict> {
    let clock = ReadClock::start();
    let answered = |verdict: &Verdict| matches!(verdict, Verdict::Plain | Verdict::Secret);
    let waits = |verdict: &Verdict| matches!(verdict, Verdict::Unchecked(reason) if reason == STILL_WAITING);
    let mut verdicts = check(emails, &clock);
    let mut progress = if verdicts.iter().any(answered) {
        Instant::now()
    } else {
        clock.started
    };
    loop {
        let again: Vec<usize> = (0..verdicts.len())
            .filter(|index| waits(&verdicts[*index]))
            .take(PATIENCE.together)
            .collect();
        let scope = store.cache_scope();
        if again.is_empty()
            || halted(store, turn_id)
            || clock.left().is_zero()
            || resting()
                .get(&scope)
                .is_some_and(|until| Instant::now() < *until)
        {
            break;
        }
        if progress.elapsed() >= PATIENCE.without_progress {
            resting().insert(scope, Instant::now() + PATIENCE.rest);
            break;
        }
        let began = Instant::now();
        let subset: Vec<Email> = again.iter().map(|index| emails[*index].clone()).collect();
        let answers = check(&subset, &clock);
        if answers.iter().any(answered) {
            progress = Instant::now();
        } else {
            let between = PATIENCE.between.saturating_sub(began.elapsed());
            pause(store, turn_id, between.min(clock.left()));
        }
        for (index, answer) in again.into_iter().zip(answers) {
            verdicts[index] = answer;
        }
    }
    verdicts
}
