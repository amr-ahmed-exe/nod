use super::memory::learning;
use super::{bots, preferences_state, text};
use crate::db::Store;
use crate::server::Live;
use crate::util::{iso, iso_now, now, parse_iso, uuid};
use chrono::{Duration, NaiveTime, Timelike};
use serde_json::{Value, json};
use std::sync::Arc;

const SETTING: &str = "onboarding_offer";
const QUIET_MINUTES: i64 = 2;
const WINDOW_DAYS: i64 = 7;
const OFFER_LIMIT: usize = 3;

#[derive(Clone)]
struct Idea {
    title: &'static str,
    pitch: &'static str,
    source: &'static str,
    ongoing: bool,
    daily: bool,
}

const fn idea(
    title: &'static str,
    pitch: &'static str,
    source: &'static str,
    ongoing: bool,
    daily: bool,
) -> Idea {
    Idea {
        title,
        pitch,
        source,
        ongoing,
        daily,
    }
}

const COMMON: [Idea; 4] = [
    idea(
        "Brief me on my day every morning",
        "brief you on your day every morning",
        "web",
        true,
        true,
    ),
    idea(
        "Send me a recap every Friday",
        "send you a recap every Friday",
        "web",
        true,
        false,
    ),
    idea(
        "Scan news in my field every Monday",
        "scan news in your field every Monday",
        "web",
        true,
        false,
    ),
    idea(
        "Find a cheaper plan for a bill I pay",
        "find a cheaper plan for a bill you pay",
        "web",
        false,
        false,
    ),
];

const JOBS: [(&str, &str); 6] = [
    ("Stay on top of email and Slack", "email"),
    ("Manage my calendar", "calendar"),
    ("Prep my meetings and day", "meetings"),
    ("Handle bookings and errands online", "errands"),
    ("Research things for me", "research"),
    ("Take care of recurring tasks", "routines"),
];

fn job_idea(job: &str, email: bool) -> Option<Idea> {
    match job {
        "email" if email => Some(idea(
            "Summarize what needs my reply every evening",
            "summarize what needs your reply every evening",
            "email",
            true,
            true,
        )),
        "meetings" => Some(COMMON[0].clone()),
        "errands" => Some(idea(
            "Check my bills for cheaper plans every month",
            "check your bills for cheaper plans every month",
            "web",
            true,
            false,
        )),
        "research" => Some(COMMON[2].clone()),
        "routines" => Some(COMMON[1].clone()),
        _ => None,
    }
}

fn first_ideas(email: bool) -> Vec<Idea> {
    if email {
        vec![
            idea(
                "Draft replies waiting on me",
                "draft the replies waiting on you",
                "email",
                false,
                false,
            ),
            idea(
                "Brief me on new email every morning",
                "brief you on new email every morning",
                "email",
                true,
                true,
            ),
        ]
    } else {
        vec![
            idea(
                "Plan my next two weeks",
                "plan your next two weeks",
                "web",
                false,
                false,
            ),
            COMMON[2].clone(),
        ]
    }
}

fn chosen(email: bool, profile: &str, offered: &std::collections::HashSet<String>) -> Vec<Idea> {
    let mut picks = first_ideas(email);
    let mut wanted: Vec<(usize, Idea)> = JOBS
        .iter()
        .filter_map(|(label, job)| {
            let at = profile.find(label)?;
            job_idea(job, email).map(|found| (at, found))
        })
        .collect();
    wanted.sort_by_key(|(at, _)| *at);
    let third = wanted
        .into_iter()
        .map(|(_, found)| found)
        .chain(COMMON.iter().cloned())
        .find(|found| {
            found.ongoing
                && !picks
                    .iter()
                    .any(|pick| pick.title.eq_ignore_ascii_case(found.title))
        });
    picks.extend(third);
    picks.retain(|pick| !offered.contains(pick.title));
    picks.truncate(OFFER_LIMIT);
    picks
}

fn capitalised(value: &str) -> String {
    let mut characters = value.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + characters.as_str())
        .unwrap_or_default()
}

pub(crate) fn compose(
    connected: Option<&str>,
    email: bool,
    profile: &str,
    offered: &std::collections::HashSet<String>,
) -> Option<(String, String, Vec<Value>)> {
    let picks = chosen(email, profile, offered);
    let first = picks.first()?;
    let opening = connected.map(|name| format!("Done, {name} is connected."));
    let several = picks.len() > 1;
    let ask = if first.ongoing {
        "Want me to set it up?"
    } else {
        "Want me to start?"
    };
    let intro = if several {
        let count = if picks.len() == 2 { "two" } else { "three" };
        match &opening {
            Some(opening) => format!("{opening} Here are {count} things I can do:"),
            None => format!("Here are {count} things I can do:"),
        }
    } else {
        match &opening {
            Some(opening) => format!("{opening} I can {}. {ask}", first.pitch),
            None => format!("I can {}. {ask}", first.pitch),
        }
    };
    let items: Vec<String> = if several {
        picks.iter().map(|pick| capitalised(pick.pitch)).collect()
    } else {
        Vec::new()
    };
    let closing = several.then_some("Reply with a number and I\u{2019}ll get started.");
    let mut parts = vec![intro.clone()];
    if !items.is_empty() {
        parts.push(
            items
                .iter()
                .enumerate()
                .map(|(index, item)| format!("{}. {item}", index + 1))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    parts.extend(closing.map(str::to_string));
    let tasks = picks
        .iter()
        .map(|pick| {
            let mut task = json!({
                "id": uuid(),
                "title": pick.title,
                "source": pick.source,
                "kind": if pick.ongoing { "ongoing" } else { "now" },
                "pitch": pick.pitch,
                "origin": "fixed"
            });
            if pick.daily {
                task["daily"] = json!(true);
            }
            task
        })
        .collect();
    Some((parts.join("\n\n"), intro, tasks))
}

fn email_app(store: &Store) -> Option<&'static str> {
    store.all("apps").iter().find_map(|app| {
        if text(app, "status") != "connected" {
            return None;
        }
        match text(app, "slug").as_str() {
            "gmail" => Some("Gmail"),
            "outlook" => Some("Outlook"),
            _ => None,
        }
    })
}

fn quiet_now(store: &Store) -> bool {
    let preferences = preferences_state(store);
    if preferences.get("proactivePaused").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    if preferences
        .get("quietHoursEnabled")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return false;
    }
    let zone: chrono_tz::Tz = text(&preferences, "timeZone")
        .parse()
        .unwrap_or(chrono_tz::UTC);
    let clock = |key: &str, fallback: &str| {
        NaiveTime::parse_from_str(&text(&preferences, key), "%H:%M")
            .or_else(|_| NaiveTime::parse_from_str(fallback, "%H:%M"))
            .unwrap_or_default()
    };
    let (start, end) = (clock("quietStart", "22:00"), clock("quietEnd", "07:00"));
    let local = now().with_timezone(&zone).time();
    let local = NaiveTime::from_hms_opt(local.hour(), local.minute(), 0).unwrap_or(local);
    inside(start, end, local)
}

fn inside(start: NaiveTime, end: NaiveTime, local: NaiveTime) -> bool {
    if start <= end {
        local >= start && local < end
    } else {
        local >= start || local < end
    }
}

pub(crate) fn request(store: &Store) {
    if store.setting(SETTING).is_none() {
        store.set_setting(SETTING, &json!({ "requestedAt": iso_now() }));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Waiting,
    Closed,
    Posted,
}

pub(crate) fn offer_due(store: &Store) -> Outcome {
    let Some(state) = store.setting(SETTING) else {
        return Outcome::Closed;
    };
    if state.get("closedAt").is_some() {
        return Outcome::Closed;
    }
    let close = || {
        store.update_setting(SETTING, &json!({ "closedAt": iso_now() }));
        Outcome::Closed
    };
    let Some(requested) = parse_iso(&text(&state, "requestedAt")) else {
        return close();
    };
    if now() > requested + Duration::days(WINDOW_DAYS)
        || !store.newest_messages("user", 1).is_empty()
    {
        return close();
    }
    if now() < requested + Duration::minutes(QUIET_MINUTES) || quiet_now(store) {
        return Outcome::Waiting;
    }
    let Some(main) = bots::main_bot(store) else {
        return Outcome::Waiting;
    };
    let thread = text(&main, "threadId");
    if thread.is_empty() {
        return Outcome::Waiting;
    }
    let profile = store
        .get("memories", "onboarding")
        .map(|note| text(&note, "text"))
        .unwrap_or_default();
    let offered = learning::offered_titles(store);
    let app = email_app(store);
    let Some((body, intro, tasks)) = compose(app, app.is_some(), &profile, &offered) else {
        return close();
    };
    let id = uuid();
    let message = json!({
        "id": id,
        "owner": super::OWNER,
        "threadId": thread,
        "botId": bots::MAIN_BOT_ID,
        "botName": text(&main, "name"),
        "botRole": "main",
        "role": "assistant",
        "text": body,
        "processSteps": [],
        "createdAt": iso(now()),
        "attachments": [],
        "reaction": Value::Null,
        "suggestions": { "intro": intro, "tasks": tasks, "offer": true }
    });
    if store.put("messages", &id, &message).is_err() {
        return Outcome::Waiting;
    }
    let titles: Vec<String> = message["suggestions"]["tasks"]
        .as_array()
        .map(|list| list.iter().map(|task| text(task, "title")).collect())
        .unwrap_or_default();
    learning::remember_offered_titles(store, &titles);
    store.update_setting(
        SETTING,
        &json!({ "closedAt": iso_now(), "postedAt": iso_now() }),
    );
    Outcome::Posted
}

pub fn sweep(store: &Arc<Store>, live: &Arc<Live>) {
    if store.setting(SETTING).is_none() {
        return;
    }
    if offer_due(store) == Outcome::Posted {
        live.broadcast(&json!({ "type": "refresh" }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn main_thread(store: &Store) -> String {
        text(&bots::main_bot(store).unwrap(), "threadId")
    }

    #[test]
    fn the_offer_names_the_connected_email_and_only_up_to_three_ideas() {
        let none = HashSet::new();
        let (body, intro, tasks) = compose(Some("Gmail"), true, "", &none).unwrap();
        assert!(intro.starts_with("Done, Gmail is connected."));
        assert!(body.contains("1. Draft the replies waiting on you"));
        assert!(body.ends_with("Reply with a number and I\u{2019}ll get started."));
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0]["source"], json!("email"));
        let profile = "What they want off their plate first: Take care of recurring tasks.";
        let (_, _, picked) = compose(None, false, profile, &none).unwrap();
        assert_eq!(picked[2]["title"], json!("Send me a recap every Friday"));
        let tried: HashSet<String> = ["Plan my next two weeks".to_string()].into();
        let (_, _, fewer) = compose(None, false, "", &tried).unwrap();
        assert!(
            fewer
                .iter()
                .all(|task| task["title"] != json!("Plan my next two weeks"))
        );
    }

    #[test]
    fn quiet_hours_may_wrap_past_midnight() {
        let at = |hour| NaiveTime::from_hms_opt(hour, 0, 0).unwrap();
        assert!(inside(at(22), at(7), at(23)));
        assert!(inside(at(22), at(7), at(3)));
        assert!(!inside(at(22), at(7), at(12)));
        assert!(inside(at(9), at(17), at(12)));
        assert!(!inside(at(9), at(17), at(18)));
    }

    #[test]
    fn the_offer_waits_two_minutes_and_is_dropped_once_the_owner_writes() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(offer_due(&store), Outcome::Closed);
        request(&store);
        assert_eq!(offer_due(&store), Outcome::Waiting);
        let thread = main_thread(&store);
        assert!(store.thread_page("messages", &thread, None, 5).is_empty());

        store.set_setting(
            SETTING,
            &json!({ "requestedAt": iso(now() - Duration::minutes(3)) }),
        );
        assert_eq!(offer_due(&store), Outcome::Posted);
        let posted = store.thread_page("messages", &thread, None, 5);
        assert_eq!(posted.len(), 1);
        assert_eq!(posted[0]["suggestions"]["offer"], json!(true));
        assert_eq!(offer_due(&store), Outcome::Closed);
        assert_eq!(store.thread_page("messages", &thread, None, 5).len(), 1);
    }

    #[test]
    fn the_offer_is_skipped_after_the_owner_wrote_or_while_proactive_work_is_paused() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting(
            SETTING,
            &json!({ "requestedAt": iso(now() - Duration::minutes(5)) }),
        );
        store
            .put(
                "messages",
                "first",
                &json!({ "id": "first", "owner": super::super::OWNER, "threadId": "t", "role": "user",
                    "text": "Hello", "createdAt": iso_now() }),
            )
            .unwrap();
        assert_eq!(offer_due(&store), Outcome::Closed);

        let quiet = Store::open_in_memory().unwrap();
        quiet.set_setting(
            "preferences",
            &json!({ "timeZone": "UTC", "proactivePaused": true }),
        );
        quiet.set_setting(
            SETTING,
            &json!({ "requestedAt": iso(now() - Duration::minutes(5)) }),
        );
        assert_eq!(offer_due(&quiet), Outcome::Waiting);
        let thread = main_thread(&quiet);
        assert!(quiet.thread_page("messages", &thread, None, 5).is_empty());
    }
}
