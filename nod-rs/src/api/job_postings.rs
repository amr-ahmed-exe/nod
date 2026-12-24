use super::job_import::asked_for;
use super::job_sources::{clean, job_url, job_url_key, link_id};
use super::job_text::{JobTexts, Signal};
use super::{jobs, text};
use crate::db::Store;
use crate::server::Live;
use crate::util::iso_now;
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) const TITLE_ONLY_MOST: f64 = 3.5;
const EXCERPT_CHARS: usize = 600;
const MOST_TEXTS: usize = 60;
const TEXT_TIMEOUT: Duration = Duration::from_secs(45);
const MOST_REFRESHED: usize = 200;
const REFRESH_TIMEOUT: Duration = Duration::from_secs(3 * 60);
const REFRESH_AFTER: Duration = Duration::from_secs(60);
const REFRESH_EVERY: Duration = Duration::from_secs(12 * 60 * 60);
const REFRESH_WAKE: Duration = Duration::from_secs(60);

fn waiting(posting: &Value) -> bool {
    matches!(text(posting, "status").as_str(), "new" | "shortlisted")
}

pub(super) fn closed(posting: &Value) -> bool {
    !text(posting, "closedAt").is_empty()
}

fn revised(posting: &mut Value) {
    posting["revision"] = json!(posting["revision"].as_i64().unwrap_or(0) + 1);
}

fn report_problem(problems: &[String]) {
    if let Some(problem) = problems.first() {
        eprintln!("Could not read a job's text: {problem}");
    }
}

pub(super) fn described(
    store: &Store,
    owner: &str,
    texts: Option<&dyn JobTexts>,
    mut rows: Vec<Value>,
    stopped: &(dyn Fn() -> bool + Sync),
) -> Vec<Value> {
    let Some(reader) = texts else {
        return rows;
    };
    let empty = |row: &Value, key: &str| clean(row[key].as_str().unwrap_or(""), 600).is_empty();
    let done = |key: &str| {
        let link = link_id(owner, key);
        store.exists(super::job_sources::DELETED_POSTINGS, &link)
            || store
                .get("job_posting_links", &link)
                .and_then(|link| store.get("job_postings", &text(&link, "postingId")))
                .is_some_and(|posting| {
                    !text(&posting, "excerpt").is_empty()
                        || text(&posting, "scoreKind") == "full"
                        || !waiting(&posting)
                })
    };
    let wanted: Vec<(usize, String)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| empty(row, "summary") && empty(row, "excerpt"))
        .filter_map(|(index, row)| {
            let raw = row["url"].as_str()?;
            let (url, key) = (job_url(raw)?, job_url_key(raw)?);
            (reader.reads(&url) && !done(&key)).then_some((index, url))
        })
        .collect();
    if wanted.is_empty() {
        return rows;
    }
    let urls: Vec<String> = wanted
        .iter()
        .take(MOST_TEXTS)
        .map(|(_, url)| url.clone())
        .collect();
    let read = reader.read(
        &urls,
        &Signal {
            deadline: Instant::now() + TEXT_TIMEOUT,
            stopped,
        },
    );
    report_problem(&read.problems);
    for (index, url) in wanted {
        if let Some(found) = read.texts.get(&url) {
            rows[index]["excerpt"] = json!(asked_for(found, EXCERPT_CHARS));
        }
    }
    rows
}

pub(super) fn learned(posting: &mut Value, excerpt: &str) -> Option<bool> {
    if excerpt.is_empty()
        || !text(posting, "excerpt").is_empty()
        || !waiting(posting)
        || text(posting, "scoreKind") == "full"
    {
        return None;
    }
    let again = text(posting, "status") == "new";
    posting["excerpt"] = json!(excerpt);
    posting["summary"] = json!("");
    if again {
        posting["score"] = Value::Null;
        posting["scoreKind"] = Value::Null;
    }
    revised(posting);
    Some(again)
}

fn readable(store: &Store, owner: &str, reader: &dyn JobTexts) -> Vec<(String, String)> {
    let mut postings: Vec<Value> = jobs::owned_docs(store, "job_postings", owner)
        .into_iter()
        .filter(waiting)
        .collect();
    postings.sort_by(|left, right| {
        let shortlisted = |posting: &Value| text(posting, "status") == "shortlisted";
        let score = |posting: &Value| posting["score"].as_f64().unwrap_or(-1.0);
        shortlisted(right)
            .cmp(&shortlisted(left))
            .then_with(|| {
                score(right)
                    .partial_cmp(&score(left))
                    .unwrap_or(Ordering::Equal)
            })
            .then_with(|| text(right, "firstSeenAt").cmp(&text(left, "firstSeenAt")))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    let links = jobs::owned_docs(store, "job_posting_links", owner);
    postings
        .iter()
        .filter_map(|posting| {
            let id = text(posting, "id");
            let sources = posting["sources"].as_array().into_iter().flatten();
            let linked = links.iter().filter(|link| text(link, "postingId") == id);
            std::iter::once(text(posting, "url"))
                .chain(sources.chain(linked).map(|entry| text(entry, "url")))
                .find(|url| reader.reads(url))
                .map(|url| (id, url))
        })
        .take(MOST_REFRESHED)
        .collect()
}

pub(super) fn refresh(store: &Store, owner: &str, reader: &dyn JobTexts) -> usize {
    let open = readable(store, owner, reader);
    if open.is_empty() {
        return 0;
    }
    let urls: Vec<String> = open.iter().map(|(_, url)| url.clone()).collect();
    let read = reader.read(
        &urls,
        &Signal {
            deadline: Instant::now() + REFRESH_TIMEOUT,
            stopped: &|| false,
        },
    );
    report_problem(&read.problems);
    let _guard = super::job_sources::import_guard();
    let mut changed = 0;
    for (id, url) in open {
        let gone = read.gone.contains(&url);
        let found = read.texts.get(&url);
        if !gone && found.is_none() {
            continue;
        }
        let Some(before) = jobs::owned_get(store, "job_postings", owner, &id).filter(waiting)
        else {
            continue;
        };
        let mut posting = before.clone();
        if gone != closed(&posting) {
            posting["closedAt"] = if gone { json!(iso_now()) } else { Value::Null };
            revised(&mut posting);
        }
        if let Some(found) = found {
            learned(&mut posting, &asked_for(found, EXCERPT_CHARS));
        }
        if posting == before {
            continue;
        }
        match store.save_changes("job_postings", &id, &before, &posting) {
            Ok(()) => changed += 1,
            Err(error) => eprintln!("Could not save what a job's hiring system says: {error}"),
        }
    }
    changed
}

pub fn setup(store: &Store, owner: &str) {
    for before in jobs::owned_docs(store, "job_postings", owner) {
        if text(&before, "scoreKind") != "short"
            || !text(&before, "excerpt").is_empty()
            || before["score"]
                .as_f64()
                .is_none_or(|score| score <= TITLE_ONLY_MOST)
        {
            continue;
        }
        let mut posting = before.clone();
        posting["score"] = json!(TITLE_ONLY_MOST);
        if let Err(error) =
            store.save_changes("job_postings", &text(&before, "id"), &before, &posting)
        {
            eprintln!("Could not lower the score of a job known only by its title: {error}");
        }
    }
}

pub fn watch(store: Arc<Store>, live: Arc<Live>) {
    std::thread::spawn(move || {
        let mut due = crate::util::now() + REFRESH_AFTER;
        loop {
            std::thread::sleep(REFRESH_WAKE);
            if crate::util::now() < due {
                continue;
            }
            due = crate::util::now() + REFRESH_EVERY;
            if let Some(reader) = live.job_texts()
                && refresh(&store, crate::api::OWNER, reader) > 0
            {
                live.notify("jobs");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::job_text::JobTextRead;
    use std::sync::Mutex;

    const OWNER: &str = crate::api::OWNER;

    #[derive(Default)]
    struct Fake {
        asked: Mutex<Vec<Vec<String>>>,
        texts: Mutex<Vec<(String, String)>>,
        gone: Mutex<Vec<String>>,
    }

    impl JobTexts for Fake {
        fn reads(&self, url: &str) -> bool {
            url.contains("jobs.ashbyhq.com")
        }

        fn read(&self, urls: &[String], _: &Signal) -> JobTextRead {
            self.asked.lock().unwrap().push(urls.to_vec());
            JobTextRead {
                texts: self.texts.lock().unwrap().iter().cloned().collect(),
                gone: self.gone.lock().unwrap().iter().cloned().collect(),
                problems: Vec::new(),
            }
        }
    }

    impl Fake {
        fn say(&self, names: &[&str], text: &str) {
            *self.texts.lock().unwrap() = names
                .iter()
                .map(|name| (link(name), text.to_string()))
                .collect();
        }

        fn close(&self, names: &[&str]) {
            *self.gone.lock().unwrap() = names.iter().map(|name| link(name)).collect();
        }
    }

    fn link(name: &str) -> String {
        format!("https://jobs.ashbyhq.com/example/{name}")
    }

    fn scan(store: &Store, reader: &Fake, names: &[&str]) -> Value {
        let rows = names
            .iter()
            .map(|name| json!({ "url": link(name), "title": format!("{name} engineer"), "company": "Example", "location": "Remote" }))
            .collect();
        let rows = described(store, OWNER, Some(reader), rows, &|| false);
        super::super::job_sources::import_rows(store, OWNER, "career-ops", "ashby", &rows)
            .to_value(50)
    }

    fn posting(store: &Store, name: &str) -> Value {
        store
            .all("job_postings")
            .into_iter()
            .find(|posting| posting["title"] == json!(format!("{name} engineer")))
            .unwrap()
    }

    fn set(store: &Store, name: &str, fields: Value) {
        let mut doc = posting(store, name);
        for (key, value) in fields.as_object().unwrap() {
            doc[key.as_str()] = value.clone();
        }
        store.put("job_postings", &text(&doc, "id"), &doc).unwrap();
    }

    #[test]
    fn a_jobs_text_is_read_before_it_is_scored() {
        let store = Store::open_in_memory().expect("store");
        let reader = Fake::default();
        let first = scan(&store, &reader, &["alpha", "beta"]);
        assert_eq!(
            *reader.asked.lock().unwrap().last().unwrap(),
            [link("alpha"), link("beta")]
        );
        assert_eq!(first["postings"][0]["excerpt"], json!(""));
        set(
            &store,
            "alpha",
            json!({ "score": 3.5, "scoreKind": "short" }),
        );
        set(&store, "beta", json!({ "score": 4.6, "scoreKind": "full" }));

        reader.say(
            &["alpha", "beta", "gamma"],
            "You need 4 years of experience.",
        );
        let second = scan(&store, &reader, &["alpha", "beta", "gamma"]);
        assert_eq!(
            *reader.asked.lock().unwrap().last().unwrap(),
            [link("alpha"), link("gamma")]
        );
        assert!(
            second["checkAgain"]
                .as_str()
                .unwrap()
                .contains("what 1 earlier postings ask for")
        );
        assert_eq!(
            second["postings"][0]["excerpt"],
            json!("You need 4 years of experience.")
        );
        let alpha = posting(&store, "alpha");
        assert_eq!(alpha["excerpt"], json!("You need 4 years of experience."));
        assert_eq!(alpha["score"], Value::Null);
        assert_eq!(posting(&store, "beta")["score"], json!(4.6));
        let third = scan(&store, &reader, &["alpha", "beta", "gamma"]);
        assert!(third.get("checkAgain").is_none());
        assert_eq!(reader.asked.lock().unwrap().len(), 2);

        set(
            &store,
            "alpha",
            json!({ "status": "applied", "appliedAt": iso_now() }),
        );
        let web = |suffix: &str| {
            let rows: Vec<Value> = ["alpha", "gamma"]
                .iter()
                .map(|name| json!({ "url": format!("https://jobs.example.test/{name}-{suffix}"), "title": format!("{name} engineer"), "company": "Example", "location": "Remote" }))
                .collect();
            super::super::job_sources::import_rows(&store, OWNER, "web", "web", &rows)
        };
        assert_eq!(web("again").merged, 2);
        let repeated = web("third");
        assert_eq!((repeated.merged, repeated.new), (1, 1));
        assert_eq!(repeated.created[0]["title"], json!("gamma engineer"));
    }

    #[test]
    fn a_job_that_left_its_hiring_system_is_marked_closed_and_reopens_when_it_is_back() {
        let store = Store::open_in_memory().expect("store");
        let reader = Fake::default();
        scan(
            &store,
            &reader,
            &["delta", "omega", "gamma", "alpha", "kept"],
        );
        set(
            &store,
            "delta",
            json!({ "score": 4.5, "scoreKind": "full" }),
        );
        set(
            &store,
            "omega",
            json!({ "score": 3.5, "scoreKind": "short", "status": "shortlisted" }),
        );
        set(&store, "kept", json!({ "status": "applied" }));
        reader.say(&["delta", "omega"], "You need 2 years.");
        reader.close(&["gamma", "kept"]);

        assert_eq!(refresh(&store, OWNER, &reader), 2);
        assert_eq!(
            reader.asked.lock().unwrap().last().unwrap()[0],
            link("omega")
        );
        assert!(
            !reader
                .asked
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .contains(&link("kept"))
        );
        let delta = posting(&store, "delta");
        assert_eq!(
            (delta["score"].clone(), delta["excerpt"].clone()),
            (json!(4.5), json!(""))
        );
        let omega = posting(&store, "omega");
        assert_eq!(
            (omega["score"].clone(), omega["excerpt"].clone()),
            (json!(3.5), json!("You need 2 years."))
        );
        assert!(closed(&posting(&store, "gamma")));
        assert!(!closed(&posting(&store, "alpha")));
        assert!(!closed(&posting(&store, "kept")));
        assert_eq!(refresh(&store, OWNER, &reader), 0);

        reader.close(&[]);
        assert_eq!(refresh(&store, OWNER, &reader), 0);
        assert!(closed(&posting(&store, "gamma")));
        reader.say(&["gamma"], "You need 4 years of experience.");
        assert_eq!(refresh(&store, OWNER, &reader), 1);
        assert!(!closed(&posting(&store, "gamma")));
    }

    #[test]
    fn an_earlier_high_quick_look_at_a_title_is_lowered_once_nod_starts() {
        let store = Store::open_in_memory().expect("store");
        let reader = Fake::default();
        scan(&store, &reader, &["delta", "omega"]);
        set(
            &store,
            "delta",
            json!({ "score": 4.5, "scoreKind": "short" }),
        );
        set(
            &store,
            "omega",
            json!({ "score": 4.5, "scoreKind": "full" }),
        );
        setup(&store, OWNER);
        assert_eq!(posting(&store, "delta")["score"], json!(3.5));
        assert_eq!(posting(&store, "omega")["score"], json!(4.5));
    }
}
