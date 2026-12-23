use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MOST_ENTRIES: usize = 16;
const FORGET_AFTER: Duration = Duration::from_secs(300);
const WINDOW: Duration = Duration::from_secs(60);
const MARGIN: Duration = if cfg!(test) {
    Duration::from_millis(5)
} else {
    Duration::from_millis(1500)
};
const MOST_PER_MINUTE: u32 = 600;
const CHAT_RESERVE: usize = 3;
const STARTUP_QUIET: Duration = Duration::from_secs(90);
const LONGEST_STATED_WAIT: Duration = Duration::from_secs(120);
pub const LONGEST_WAIT: Duration = Duration::from_secs(60);
pub const SWITCH_AFTER: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Chat,
    Background,
    Optional,
}

thread_local! {
    static CLASS: Cell<Class> = const { Cell::new(Class::Chat) };
    static ELSEWHERE: Cell<bool> = const { Cell::new(false) };
}

static STARTED: OnceLock<Instant> = OnceLock::new();

pub fn start_clock() {
    STARTED.get_or_init(Instant::now);
}

fn quiet_left(class: Class, started: Option<Instant>, now: Instant) -> Duration {
    match started {
        Some(started) if class != Class::Chat => {
            STARTUP_QUIET.saturating_sub(now.saturating_duration_since(started))
        }
        _ => Duration::ZERO,
    }
}

fn startup_wait(class: Class) -> Duration {
    quiet_left(class, STARTED.get().copied(), Instant::now())
}

pub fn elsewhere() -> bool {
    ELSEWHERE.with(Cell::get)
}

pub fn other_connection_follows<T>(follows: bool, work: impl FnOnce() -> T) -> T {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            ELSEWHERE.with(|flag| flag.set(self.0));
        }
    }
    let _back = Back(ELSEWHERE.with(|flag| flag.replace(follows)));
    work()
}

struct Restore(Class);

impl Drop for Restore {
    fn drop(&mut self) {
        CLASS.with(|class| class.set(self.0));
    }
}

pub fn as_class<T>(class: Class, work: impl FnOnce() -> T) -> T {
    let _restore = Restore(CLASS.with(|current| current.replace(class)));
    work()
}

pub fn background<T>(work: impl FnOnce() -> T) -> T {
    let class = match CLASS.with(Cell::get) {
        Class::Optional => Class::Optional,
        _ => Class::Background,
    };
    as_class(class, work)
}

struct Limit {
    per_minute: Option<u32>,
    blocked_until: Option<Instant>,
    sent: VecDeque<Instant>,
    limited_at: Instant,
    chat_at: Option<Instant>,
}

#[derive(Default)]
pub struct Gate {
    entries: HashMap<String, Limit>,
    recent: HashMap<String, VecDeque<Instant>>,
}

pub fn connection_key(url: &str, key: &str) -> String {
    static SEED: OnceLock<RandomState> = OnceLock::new();
    let origin = url
        .split_once("://")
        .map(|(scheme, rest)| {
            let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
            format!("{scheme}://{host}")
        })
        .unwrap_or_else(|| url.to_string())
        .to_lowercase();
    let mut hasher = SEED.get_or_init(RandomState::new).build_hasher();
    hasher.write(key.as_bytes());
    format!("{origin}#{:x}", hasher.finish())
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Go,
    Wait(Duration, Option<u32>),
}

pub fn per_minute_in(words: &str) -> Option<u32> {
    let lower = words.to_lowercase();
    let at = lower
        .find("per minute")
        .or_else(|| lower.find("a minute"))?;
    let before = lower[..at].trim_end();
    let before = ["requests", "request", "calls", "call"]
        .iter()
        .find_map(|noun| before.strip_suffix(noun))
        .unwrap_or(before)
        .trim_end();
    let token = before.rsplit(|c: char| !c.is_ascii_digit()).next()?;
    token
        .parse::<u32>()
        .ok()
        .filter(|count| (1..=MOST_PER_MINUTE).contains(count))
}

impl Gate {
    pub fn learn(&mut self, key: &str, wait: Option<Duration>, words: &str, now: Instant) {
        self.entries
            .retain(|_, limit| now.saturating_duration_since(limit.limited_at) < FORGET_AFTER);
        if !self.entries.contains_key(key) && self.entries.len() >= MOST_ENTRIES {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, limit)| limit.limited_at)
                .map(|(name, _)| name.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        let before: VecDeque<Instant> = self
            .recent
            .remove(key)
            .unwrap_or_default()
            .into_iter()
            .filter(|sent| now.saturating_duration_since(*sent) < WINDOW)
            .collect();
        let limit = self.entries.entry(key.to_string()).or_insert(Limit {
            per_minute: None,
            blocked_until: None,
            sent: before,
            limited_at: now,
            chat_at: None,
        });
        limit.limited_at = now;
        if let Some(count) = per_minute_in(words) {
            limit.per_minute = Some(count);
        }
        if let Some(wait) = wait {
            limit.blocked_until = Some(now + wait.min(LONGEST_STATED_WAIT) + MARGIN);
        }
    }

    fn note_send(&mut self, key: &str, now: Instant) {
        if !self.recent.contains_key(key) && self.recent.len() >= MOST_ENTRIES {
            let oldest = self
                .recent
                .iter()
                .min_by_key(|(_, sent)| sent.back().copied())
                .map(|(name, _)| name.clone());
            if let Some(oldest) = oldest {
                self.recent.remove(&oldest);
            }
        }
        let sent = self.recent.entry(key.to_string()).or_default();
        while sent
            .front()
            .is_some_and(|first| now.saturating_duration_since(*first) >= WINDOW)
        {
            sent.pop_front();
        }
        sent.push_back(now);
        if sent.len() > MOST_PER_MINUTE as usize {
            sent.pop_front();
        }
    }

    pub fn limit_of(&self, key: &str) -> Option<Option<u32>> {
        self.entries.get(key).map(|limit| limit.per_minute)
    }

    pub fn ask(&mut self, key: &str, class: Class, now: Instant) -> Verdict {
        let Some(limit) = self.entries.get_mut(key) else {
            self.note_send(key, now);
            return Verdict::Go;
        };
        if now.saturating_duration_since(limit.limited_at) >= FORGET_AFTER {
            self.entries.remove(key);
            return Verdict::Go;
        }
        while limit
            .sent
            .front()
            .is_some_and(|sent| now.saturating_duration_since(*sent) >= WINDOW)
        {
            limit.sent.pop_front();
        }
        let mut wait = Duration::ZERO;
        if let Some(until) = limit.blocked_until {
            wait = wait.max(until.saturating_duration_since(now));
        }
        if let Some(count) = limit.per_minute {
            let count = count as usize;
            let kept_for_chat = if class == Class::Chat {
                0
            } else {
                CHAT_RESERVE.min(count - 1)
            };
            let allowed = count - kept_for_chat;
            if limit.sent.len() >= allowed {
                let frees = limit.sent[limit.sent.len() - allowed] + WINDOW + MARGIN;
                wait = wait.max(frees.saturating_duration_since(now));
            }
        }
        if class == Class::Background
            && let Some(chat) = limit.chat_at
        {
            wait = wait.max((chat + WINDOW).saturating_duration_since(now));
        }
        if !wait.is_zero() {
            return Verdict::Wait(wait, limit.per_minute);
        }
        limit.sent.push_back(now);
        if limit.sent.len() > MOST_PER_MINUTE as usize {
            limit.sent.pop_front();
        }
        if class == Class::Chat {
            limit.chat_at = Some(now);
        }
        Verdict::Go
    }
}

fn shared() -> &'static Mutex<Gate> {
    static GATE: OnceLock<Mutex<Gate>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(Gate::default()))
}

fn locked() -> std::sync::MutexGuard<'static, Gate> {
    shared()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn limit_of(key: &str) -> Option<Option<u32>> {
    locked().limit_of(key)
}

pub fn learn(key: &str, wait: Option<Duration>, words: &str) {
    locked().learn(key, wait, words, Instant::now());
}

#[derive(Debug, PartialEq)]
pub enum Refusal {
    Stopped,
    Optional,
    TooLong(Duration, Option<u32>),
}

pub fn admit(
    key: &str,
    can_switch: bool,
    stopped: &dyn Fn() -> bool,
    announce: &mut dyn FnMut(Duration, Option<u32>),
) -> Result<(), Refusal> {
    let class = CLASS.with(Cell::get);
    let mut told = false;
    loop {
        if stopped() {
            return Err(Refusal::Stopped);
        }
        let quiet = startup_wait(class);
        let verdict = if quiet.is_zero() {
            locked().ask(key, class, Instant::now())
        } else {
            Verdict::Wait(quiet, None)
        };
        let Verdict::Wait(wait, limit) = verdict else {
            return Ok(());
        };
        if class == Class::Optional {
            return Err(Refusal::Optional);
        }
        let switch = can_switch && elsewhere();
        if class == Class::Chat && ((switch && wait > SWITCH_AFTER) || wait > LONGEST_WAIT) {
            return Err(Refusal::TooLong(wait, limit));
        }
        if !told {
            told = true;
            announce(wait, limit);
        }
        std::thread::sleep(wait.min(Duration::from_millis(200)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn the_stated_count_is_read_from_the_providers_words_in_both_orders() {
        assert_eq!(
            per_minute_in("Rate limit exceeded: maximum 4 requests per minute for this user."),
            Some(4)
        );
        assert_eq!(
            per_minute_in("You may send 20 requests a minute."),
            Some(20)
        );
        assert_eq!(per_minute_in("Too many requests, slow down."), None);
        assert_eq!(per_minute_in("maximum 0 requests per minute"), None);
        assert_eq!(per_minute_in("maximum 99999 requests per minute"), None);
    }

    #[test]
    fn nothing_is_held_back_until_the_provider_has_refused_and_the_stated_count_is_kept() {
        let start = Instant::now();
        let mut gate = Gate::default();
        for step in 0..20 {
            assert_eq!(gate.ask("a", Class::Chat, start + secs(step)), Verdict::Go);
        }
        gate.learn("a", None, "maximum 2 requests per minute", start + secs(30));
        let key = "a";
        match gate.ask(key, Class::Chat, start + secs(31)) {
            Verdict::Wait(wait, Some(2)) => {
                assert!(wait >= secs(46) && wait <= secs(48), "{wait:?}")
            }
            other => panic!("the sends of the last minute count: {other:?}"),
        }
        assert_eq!(gate.ask(key, Class::Chat, start + secs(83)), Verdict::Go);
        assert_eq!(gate.ask(key, Class::Chat, start + secs(84)), Verdict::Go);
        assert!(matches!(
            gate.ask(key, Class::Chat, start + secs(85)),
            Verdict::Wait(..)
        ));
        assert_eq!(gate.ask(key, Class::Chat, start + secs(150)), Verdict::Go);
        assert_eq!(
            gate.ask("other", Class::Chat, start + secs(33)),
            Verdict::Go
        );
    }

    #[test]
    fn a_stated_wait_blocks_every_caller_of_that_model_until_it_has_passed() {
        let start = Instant::now();
        let mut gate = Gate::default();
        gate.learn("a", Some(secs(44)), "Please retry in 44 seconds.", start);
        match gate.ask("a", Class::Chat, start + secs(4)) {
            Verdict::Wait(wait, None) => assert!(wait > secs(40) && wait < secs(43), "{wait:?}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            gate.ask("a", Class::Optional, start + secs(4)),
            Verdict::Wait(..)
        ));
        assert_eq!(gate.ask("a", Class::Chat, start + secs(47)), Verdict::Go);
    }

    #[test]
    fn background_work_waits_a_minute_after_a_chat_request_and_is_not_dropped() {
        let start = Instant::now();
        let mut gate = Gate::default();
        gate.learn("a", None, "maximum 4 requests per minute", start);
        assert_eq!(gate.ask("a", Class::Chat, start + secs(1)), Verdict::Go);
        match gate.ask("a", Class::Background, start + secs(20)) {
            Verdict::Wait(wait, _) => assert!(wait >= secs(40) && wait <= secs(42), "{wait:?}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            gate.ask("a", Class::Background, start + secs(62)),
            Verdict::Go
        );
    }

    #[test]
    fn background_work_leaves_the_last_slots_of_a_limited_minute_to_the_chat() {
        let start = Instant::now();
        let mut gate = Gate::default();
        gate.learn("a", None, "maximum 4 requests per minute", start);
        assert_eq!(
            gate.ask("a", Class::Background, start + secs(1)),
            Verdict::Go
        );
        assert!(matches!(
            gate.ask("a", Class::Background, start + secs(2)),
            Verdict::Wait(..)
        ));
        assert!(matches!(
            gate.ask("a", Class::Optional, start + secs(2)),
            Verdict::Wait(..)
        ));
        for step in 3..6 {
            assert_eq!(gate.ask("a", Class::Chat, start + secs(step)), Verdict::Go);
        }
        let mut single = Gate::default();
        single.learn("b", None, "maximum 1 requests per minute", start);
        assert_eq!(
            single.ask("b", Class::Background, start + secs(1)),
            Verdict::Go
        );
    }

    #[test]
    fn only_background_and_optional_work_wait_out_the_first_seconds_after_launch() {
        let start = Instant::now();
        assert_eq!(
            quiet_left(Class::Chat, Some(start), start + secs(1)),
            Duration::ZERO
        );
        assert_eq!(
            quiet_left(Class::Background, Some(start), start + secs(30)),
            secs(60)
        );
        assert_eq!(
            quiet_left(Class::Optional, Some(start), start + secs(91)),
            Duration::ZERO
        );
        assert_eq!(quiet_left(Class::Background, None, start), Duration::ZERO);
    }

    #[test]
    fn what_was_learned_is_forgotten_after_five_quiet_minutes_and_the_memory_is_bounded() {
        let start = Instant::now();
        let mut gate = Gate::default();
        gate.learn("a", Some(secs(10)), "", start);
        assert_eq!(gate.ask("a", Class::Chat, start + secs(301)), Verdict::Go);
        assert!(gate.entries.is_empty());
        for index in 0..40 {
            gate.learn(&format!("k{index}"), None, "", start + secs(index));
        }
        assert_eq!(gate.entries.len(), MOST_ENTRIES);
    }

    #[test]
    fn a_chat_with_a_backup_on_another_connection_is_refused_a_long_wait_and_optional_work_never_waits()
     {
        learn("long", Some(secs(44)), "maximum 4 requests per minute");
        let mut told = Vec::new();
        let refused = other_connection_follows(true, || {
            admit("long", true, &|| false, &mut |wait, limit| {
                told.push((wait, limit))
            })
        });
        assert!(
            matches!(refused, Err(Refusal::TooLong(wait, Some(4))) if wait > secs(40)),
            "{refused:?}"
        );
        assert!(told.is_empty());
        let optional = as_class(Class::Optional, || {
            admit("long", false, &|| false, &mut |_, _| {})
        });
        assert_eq!(optional, Err(Refusal::Optional));
        assert_eq!(
            admit("long", false, &|| true, &mut |_, _| {}),
            Err(Refusal::Stopped)
        );
    }

    #[test]
    fn connections_with_the_same_origin_and_key_are_one_and_no_key_is_kept_in_the_name() {
        let one = connection_key("https://api.example.com/v1/chat/completions", "sk-secret-1");
        let same = connection_key("https://API.example.com/other/path?x=1", "sk-secret-1");
        let other_key = connection_key("https://api.example.com/v1", "sk-secret-2");
        let other_host = connection_key("https://api.example.org/v1", "sk-secret-1");
        assert_eq!(one, same);
        assert_ne!(one, other_key);
        assert_ne!(one, other_host);
        assert!(!one.contains("secret"));
    }

    #[test]
    fn a_connection_that_never_limited_is_admitted_without_waiting() {
        let began = Instant::now();
        for _ in 0..200 {
            assert_eq!(
                admit("never-limited", true, &|| false, &mut |_, _| panic!()),
                Ok(())
            );
        }
        assert!(began.elapsed() < Duration::from_millis(500));
        assert_eq!(limit_of("never-limited"), None);
    }

    #[test]
    fn the_class_of_the_caller_is_restored_after_the_work_even_if_it_unwinds() {
        assert_eq!(CLASS.with(Cell::get), Class::Chat);
        as_class(Class::Background, || {
            assert_eq!(CLASS.with(Cell::get), Class::Background);
            as_class(Class::Optional, || {
                assert_eq!(CLASS.with(Cell::get), Class::Optional);
                background(|| assert_eq!(CLASS.with(Cell::get), Class::Optional));
            });
            assert_eq!(CLASS.with(Cell::get), Class::Background);
        });
        assert_eq!(CLASS.with(Cell::get), Class::Chat);
    }
}
