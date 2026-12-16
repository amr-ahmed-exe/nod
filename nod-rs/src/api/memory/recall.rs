use super::learning::local_timestamp;
use super::*;
use chrono::{Duration, NaiveDate, TimeZone};

const NOTE_LIMIT: usize = 25;
const PAGE: usize = 20;
const SEARCH_LIMIT: usize = 200;
const WINDOW_SEARCH_LIMIT: usize = 3200;
const EXCERPT_CHARS: usize = 1200;
const CONTEXT: i64 = 5;

pub(crate) fn read(store: &Store, viewer_bot_id: &str, arguments: &Value) -> Value {
    let wanted = text(arguments, "path");
    let wanted = wanted.trim().trim_matches('/');
    if wanted.is_empty() || (!valid_area(wanted) && !valid_path(wanted)) {
        return json!({
            "ok": false,
            "error": "memory_read needs a path such as preferences/coffee or an area: about, preferences, people, routines or lessons."
        });
    }
    let names = bots::bot_names(store);
    let today = crate::util::today();
    let mut notes: Vec<Value> = bots::accessible_notes(store, viewer_bot_id)
        .into_iter()
        .filter(|(_, note)| {
            let path = text(note, "path");
            (path == wanted || text(note, "area") == wanted)
                && !bots::note_expired(note, &today)
                && !text(note, "text").trim().is_empty()
        })
        .map(|(owner_id, note)| {
            let status = parse_entry(&note).map_or("stated", |entry| status_of(&entry));
            json!({
                "path": text(&note, "path"),
                "area": text(&note, "area"),
                "text": text(&note, "text"),
                "status": status,
                "updated": text(&note, "updated"),
                "botId": owner_id,
                "botName": names.get(&owner_id).cloned().unwrap_or_else(|| owner_id.clone()),
            })
        })
        .collect();
    notes.sort_by(|left, right| {
        text(right, "updated")
            .cmp(&text(left, "updated"))
            .then_with(|| text(left, "path").cmp(&text(right, "path")))
    });
    let total = notes.len();
    notes.truncate(NOTE_LIMIT);
    let mut out =
        json!({ "ok": true, "notes": notes, "totalNotes": total, "complete": total <= NOTE_LIMIT });
    if total > NOTE_LIMIT {
        out["note"] = json!(format!(
            "Showing the {NOTE_LIMIT} most recently updated of {total} notes. Read a narrower path such as area/slug to see the others."
        ));
    }
    out
}

fn search_messages(
    store: &Store,
    thread_id: &str,
    query: &str,
    lower: Option<&str>,
    windowed: bool,
) -> Result<(Vec<Value>, bool), String> {
    let mut limit = SEARCH_LIMIT;
    loop {
        let hits = store.search("messages", thread_id, query, limit)?;
        let complete = hits.len() < limit
            || lower
                .zip(hits.last())
                .is_some_and(|(bound, (last, _))| text(last, "createdAt").as_str() < bound);
        if complete || !windowed || limit >= WINDOW_SEARCH_LIMIT {
            let messages = hits.into_iter().map(|(message, _)| message).collect();
            return Ok((messages, complete));
        }
        limit *= 2;
    }
}

fn day_start(zone: chrono_tz::Tz, value: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()?;
    let midnight = date.and_hms_opt(0, 0, 0)?;
    zone.from_local_datetime(&midnight)
        .earliest()
        .map(|moment| moment.with_timezone(&chrono::Utc))
}

fn history_failure(error: &str) -> Value {
    json!({
        "ok": false,
        "error": format!("history_search could not read the conversation: {error}")
    })
}

fn clip(body: &str) -> (String, bool) {
    if body.chars().count() <= EXCERPT_CHARS {
        return (body.to_string(), false);
    }
    (body.chars().take(EXCERPT_CHARS).collect(), true)
}

fn hit(message: &Value, zone: &str, names: &std::collections::HashMap<String, String>) -> Value {
    let (body, shortened) = clip(&text(message, "text"));
    let bot_id = text(message, "botId");
    let mut out = json!({
        "id": text(message, "id"),
        "role": text(message, "role"),
        "at": local_timestamp(&text(message, "createdAt"), zone),
        "text": body,
        "shortened": shortened
    });
    if let Some(name) = names.get(&bot_id).filter(|_| bots::MAIN_BOT_ID != bot_id) {
        out["chat"] = json!(name);
    }
    out
}

pub(super) fn usable(message: &Value) -> bool {
    let role = text(message, "role");
    (role == "user" || role == "assistant")
        && !text(message, "text").trim().is_empty()
        && !text(message, "streamId").starts_with("model-failure:")
        && message.get("hiddenAt").is_none_or(Value::is_null)
}

pub(crate) fn history(store: &Store, thread_id: &str, arguments: &Value) -> Value {
    let zone_name = text(&super::super::preferences_state(store), "timeZone");
    let zone: chrono_tz::Tz = zone_name.parse().unwrap_or(chrono_tz::UTC);
    let names = bots::bot_names(store);
    let around = text(arguments, "around");
    if !around.is_empty() {
        let Some(center) = store
            .get("messages", &around)
            .filter(|message| text(message, "threadId") == thread_id && usable(message))
        else {
            return json!({
                "ok": false,
                "error": "history_search around needs the id of a message in this conversation."
            });
        };
        let at = text(&center, "createdAt");
        let mut before =
            match store.thread_page("messages", thread_id, Some((&at, Some(&around))), CONTEXT) {
                Ok(rows) => rows,
                Err(error) => return history_failure(&error),
            };
        before.reverse();
        let following =
            match store.thread_window(thread_id, (Some(&at), None), false, CONTEXT + 4, 0) {
                Ok(rows) => rows,
                Err(error) => return history_failure(&error),
            };
        let after: Vec<Value> = following
            .into_iter()
            .filter(|message| {
                (text(message, "createdAt"), text(message, "id")) > (at.clone(), around.clone())
            })
            .take(CONTEXT as usize)
            .collect();
        let rows: Vec<Value> = before
            .iter()
            .chain(std::iter::once(&center))
            .chain(after.iter())
            .filter(|message| usable(message))
            .map(|message| hit(message, &zone_name, &names))
            .collect();
        return json!({ "ok": true, "around": around, "messages": rows });
    }
    let query = text(arguments, "query");
    let query = query.trim();
    let from = text(arguments, "from");
    let to = text(arguments, "to");
    let before = text(arguments, "before");
    let mut lower: Option<String> = None;
    let mut upper: Option<String> = None;
    for (label, value) in [("from", &from), ("to", &to), ("before", &before)] {
        if value.is_empty() {
            continue;
        }
        let Some(start) = day_start(zone, value) else {
            return json!({
                "ok": false,
                "error": format!("history_search {label} must be a date written YYYY-MM-DD.")
            });
        };
        let bound = match label {
            "to" => crate::util::iso(start + Duration::days(1)),
            _ => crate::util::iso(start),
        };
        if label == "from" {
            lower = Some(bound);
        } else if upper
            .as_deref()
            .is_none_or(|current| bound.as_str() < current)
        {
            upper = Some(bound);
        }
    }
    let newest = text(arguments, "order") != "relevance" || query.is_empty();
    let offset = text(arguments, "cursor").parse::<usize>().unwrap_or(0);
    let window = (lower.as_deref(), upper.as_deref());
    let (rows, complete, total, next) = if query.is_empty() {
        if lower.is_none() && upper.is_none() {
            return json!({
                "ok": false,
                "error": "history_search needs a query, a date range or an around message id."
            });
        }
        let fetched = match store.thread_window(
            thread_id,
            window,
            newest,
            (PAGE + 1) as i64,
            offset as i64,
        ) {
            Ok(rows) => rows,
            Err(error) => return history_failure(&error),
        };
        let more = fetched.len() > PAGE;
        let taken = fetched.len().min(PAGE);
        let rows: Vec<Value> = fetched.into_iter().take(PAGE).filter(usable).collect();
        let total = offset + taken + usize::from(more);
        (
            rows,
            !more,
            total,
            more.then(|| (offset + PAGE).to_string()),
        )
    } else {
        let (hits, searched_all) = match search_messages(
            store,
            thread_id,
            query,
            lower.as_deref(),
            lower.is_some() || upper.is_some(),
        ) {
            Ok(result) => result,
            Err(error) => return history_failure(&error),
        };
        let mut found: Vec<Value> = hits
            .into_iter()
            .filter(usable)
            .filter(|message| {
                let at = text(message, "createdAt");
                lower.as_deref().is_none_or(|bound| at.as_str() >= bound)
                    && upper.as_deref().is_none_or(|bound| at.as_str() < bound)
            })
            .collect();
        if !newest {
            let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
            let score = |message: &Value| {
                let body = text(message, "text").to_lowercase();
                words
                    .iter()
                    .filter(|word| body.contains(word.as_str()))
                    .count()
            };
            found.sort_by_key(|message| std::cmp::Reverse(score(message)));
        }
        let total = found.len();
        let page: Vec<Value> = found.into_iter().skip(offset).take(PAGE).collect();
        let shown = offset + page.len();
        let next = (shown < total).then(|| shown.to_string());
        (page, searched_all, total, next)
    };
    let mut note =
        "Dates filter when messages were sent, not when their events happened.".to_string();
    if !complete && !query.is_empty() {
        note.push_str(" The search stopped at its limit, so matches may be missing. Narrow the words or the dates.");
    }
    json!({
        "ok": true,
        "messages": rows.iter().map(|message| hit(message, &zone_name, &names)).collect::<Vec<_>>(),
        "totalMatches": total,
        "nextCursor": next,
        "complete": complete,
        "note": note
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOT_A: &str = "00000000-0000-4000-8000-0000000000a1";
    const BOT_B: &str = "00000000-0000-4000-8000-0000000000b1";

    fn note(store: &Store, agent: &str, slug: &str, body: &str) {
        let entry = Entry {
            area: "preferences".to_string(),
            slug: slug.to_string(),
            text: body.to_string(),
            abstract_text: None,
            origin: "stated".to_string(),
            updated: iso_now(),
            edited: Some(iso_now()),
            sources: Vec::new(),
            expires: None,
            fact: None,
            quote: None,
            bot: None,
        };
        let id = (!agent.is_empty()).then_some(agent);
        store
            .put(
                entry_collection(id),
                &entry_key(id, &entry_path(&entry)),
                &entry_doc(OWNER, id, &entry),
            )
            .unwrap();
    }

    fn bot(store: &Store, id: &str, name: &str, mode: &str) {
        store
            .put(
                "bots",
                id,
                &json!({ "id": id, "name": name, "role": "secondary", "memoryMode": mode, "archivedAt": Value::Null }),
            )
            .unwrap();
    }

    fn message(store: &Store, id: &str, role: &str, body: &str, at: &str, thread: &str) {
        store
            .put(
                "messages",
                id,
                &json!({ "id": id, "owner": OWNER, "threadId": thread, "role": role, "text": body, "createdAt": at }),
            )
            .unwrap();
    }

    #[test]
    fn memory_read_stays_inside_the_bots_notes_and_names_the_bot() {
        let store = Store::open_in_memory().unwrap();
        bot(&store, BOT_A, "Cook", "own");
        bot(&store, BOT_B, "Coach", "own");
        note(&store, "", "tea", "Likes green tea");
        note(&store, BOT_A, "salt", "Uses little salt");
        note(&store, BOT_B, "gym", "Trains at six");
        let own = read(&store, BOT_A, &json!({ "path": "preferences" }));
        let texts: Vec<String> = own["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| text(item, "text"))
            .collect();
        assert_eq!(texts, vec!["Uses little salt".to_string()]);
        assert_eq!(own["notes"][0]["botName"], json!("Cook"));
        let main = read(
            &store,
            bots::MAIN_BOT_ID,
            &json!({ "path": "preferences/gym" }),
        );
        assert_eq!(main["notes"][0]["botName"], json!("Coach"));
        assert_eq!(main["notes"][0]["status"], json!("stated"));
        let bad = read(&store, BOT_A, &json!({ "path": "secrets/anything" }));
        assert_eq!(bad["ok"], json!(false));
    }

    #[test]
    fn history_search_reads_one_conversation_by_words_dates_and_neighbours() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting("preferences", &json!({ "timeZone": "UTC" }));
        message(
            &store,
            "m1",
            "user",
            "Book the dentist for Tuesday",
            "2026-03-01T09:00:00.000Z",
            "t1",
        );
        message(
            &store,
            "m2",
            "assistant",
            "Dentist booked",
            "2026-03-01T09:01:00.000Z",
            "t1",
        );
        message(
            &store,
            "m3",
            "user",
            "Thanks, now the plumber",
            "2026-03-02T09:00:00.000Z",
            "t1",
        );
        message(
            &store,
            "m4",
            "user",
            "Dentist notes from another chat",
            "2026-03-01T10:00:00.000Z",
            "t2",
        );
        let found = history(&store, "t1", &json!({ "query": "dentist" }));
        let ids: Vec<String> = found["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| text(item, "id"))
            .collect();
        assert_eq!(ids, vec!["m2".to_string(), "m1".to_string()]);
        assert_eq!(found["complete"], json!(true));
        let day = history(
            &store,
            "t1",
            &json!({ "from": "2026-03-02", "to": "2026-03-02" }),
        );
        assert_eq!(day["messages"].as_array().unwrap().len(), 1);
        assert_eq!(day["messages"][0]["id"], json!("m3"));
        let context = history(&store, "t1", &json!({ "around": "m2" }));
        assert_eq!(context["messages"].as_array().unwrap().len(), 3);
        let foreign = history(&store, "t1", &json!({ "around": "m4" }));
        assert_eq!(foreign["ok"], json!(false));
        let invalid = history(&store, "t1", &json!({ "query": "x", "from": "yesterday" }));
        assert_eq!(invalid["ok"], json!(false));
    }

    #[test]
    fn memory_read_says_when_notes_were_left_out() {
        let store = Store::open_in_memory().unwrap();
        for index in 0..NOTE_LIMIT + 2 {
            note(&store, "", &format!("item-{index:02}"), "Likes tea");
        }
        let found = read(&store, bots::MAIN_BOT_ID, &json!({ "path": "preferences" }));
        assert_eq!(found["notes"].as_array().unwrap().len(), NOTE_LIMIT);
        assert_eq!(found["totalNotes"], json!(NOTE_LIMIT + 2));
        assert_eq!(found["complete"], json!(false));
        assert!(found["note"].as_str().unwrap().contains("narrower path"));
        let one = read(
            &store,
            bots::MAIN_BOT_ID,
            &json!({ "path": "preferences/item-00" }),
        );
        assert_eq!(one["complete"], json!(true));
        assert!(one.get("note").is_none());
    }

    #[test]
    fn a_dated_history_search_finds_matches_older_than_the_newest_search_page() {
        let store = Store::open_in_memory().unwrap();
        store.set_setting("preferences", &json!({ "timeZone": "UTC" }));
        for index in 0..SEARCH_LIMIT + 20 {
            let at = if index < 5 {
                format!("2026-01-0{}T09:00:00.000Z", index + 1)
            } else {
                format!("2026-03-01T09:{:02}:{:02}.000Z", index / 60, index % 60)
            };
            message(
                &store,
                &format!("m{index}"),
                "user",
                "dentist visit",
                &at,
                "t1",
            );
        }
        let old = history(
            &store,
            "t1",
            &json!({ "query": "dentist", "from": "2026-01-01", "to": "2026-01-31" }),
        );
        assert_eq!(old["totalMatches"], json!(5));
        assert_eq!(old["complete"], json!(true));
        let everything = history(&store, "t1", &json!({ "query": "dentist" }));
        assert_eq!(everything["complete"], json!(false));
        assert!(everything["note"].as_str().unwrap().contains("limit"));
    }
}
