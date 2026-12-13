use super::text;
use crate::db::Store;
use crate::util::{iso, iso_now, sha256_hex};
use serde_json::json;
use std::collections::HashSet;

pub const EARLY_DRAFTS: i64 = 10;
const MAIL_KEPT_DAYS: i64 = 180;

fn draft_event(owner: &str, person: &str) -> String {
    sha256_hex(format!("{owner}\ndraft\n{person}").as_bytes())
        .chars()
        .take(40)
        .collect()
}

pub fn first_drafts(store: &Store, owner: &str) -> Option<HashSet<String>> {
    match store.job_events_oldest(owner, "draft", EARLY_DRAFTS) {
        Ok(events) => Some(
            events
                .iter()
                .map(|event| text(event, "sourceRef"))
                .collect(),
        ),
        Err(error) => {
            eprintln!("Could not read the first drafts: {error}");
            None
        }
    }
}

pub fn is_early_in(first: Option<&HashSet<String>>, person: &str) -> bool {
    first.is_some_and(|first| first.contains(person) || (first.len() as i64) < EARLY_DRAFTS)
}

pub fn is_early(store: &Store, owner: &str, person: &str) -> bool {
    is_early_in(first_drafts(store, owner).as_ref(), person)
}

pub fn record_draft(store: &Store, owner: &str, person: &str) {
    match first_drafts(store, owner) {
        Some(first) if (first.len() as i64) < EARLY_DRAFTS => {}
        _ => return,
    }
    let id = draft_event(owner, person);
    let event = json!({
        "id": id,
        "owner": owner,
        "kind": "draft",
        "source": "draft",
        "sourceRef": person,
        "personId": person,
        "createdAt": iso_now()
    });
    if let Err(error) = store.put_once("job_events", &id, &event) {
        eprintln!("Could not record the draft event: {error}");
    }
}

pub fn prune(store: &Store, owner: &str) {
    let before = iso(chrono::Utc::now() - chrono::Duration::days(MAIL_KEPT_DAYS));
    if let Err(error) = store.prune_job_events(owner, "gmail", &before) {
        eprintln!("Could not prune old job mail events: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_ten_drafts_are_early_and_the_ledger_stops_growing() {
        let store = Store::open_in_memory().expect("store");
        for index in 0..12 {
            let person = format!("p{index}");
            let early = is_early(&store, "owner", &person);
            assert_eq!(early, index < 10, "person {index}");
            record_draft(&store, "owner", &person);
        }
        assert!(is_early(&store, "owner", "p3"));
        assert!(!is_early(&store, "owner", "p11"));
        assert_eq!(
            store
                .job_events_oldest("owner", "draft", 50)
                .expect("events")
                .len(),
            10
        );
        assert!(is_early(&store, "someone-else", "p11"));
    }
}
