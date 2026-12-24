use super::text;
use crate::util::{iso_now, parse_iso};
use serde_json::{Map, Value, json};

const ORDER: [&str; 6] = [
    "invited", "accepted", "asked", "replied", "declined", "referred",
];

fn stage(status: &str) -> u8 {
    match status {
        "accepted" => 1,
        "asked" => 2,
        "replied" | "declined" => 3,
        "referred" => 4,
        _ => 0,
    }
}

fn later(status: &str) -> &'static [&'static str] {
    ORDER
        .iter()
        .position(|name| *name == status)
        .map_or(&[], |place| &ORDER[place + 1..])
}

pub fn goes_back(current: &str, status: &str) -> bool {
    stage(status) < stage(current)
}

pub fn set_status(person: &mut Value, status: &str, at: Option<&str>) {
    let current = text(person, "status");
    let mut times: Map<String, Value> = person
        .get("times")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let undone: &[&str] = if later(status).contains(&current.as_str()) {
        later(status)
    } else {
        &[]
    };
    let recorded = |name: &str| {
        times
            .get(name)
            .and_then(Value::as_str)
            .or_else(|| person.get(format!("{name}At")).and_then(Value::as_str))
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let value = at.map(str::to_string).or_else(|| {
        if undone.is_empty() {
            return Some(iso_now());
        }
        if status == "invited" {
            return recorded(status);
        }
        let earliest = || {
            undone
                .iter()
                .filter_map(|name| recorded(name))
                .min_by_key(|value| parse_iso(value).map(|at| at.timestamp_millis()))
        };
        recorded(status)
            .or_else(|| (stage(status) != stage(&current)).then(earliest).flatten())
            .or_else(|| Some(iso_now()))
    });
    for name in undone {
        times.remove(*name);
        if let Some(object) = person.as_object_mut() {
            object.remove(&format!("{name}At"));
        }
    }
    match value {
        Some(value) => times.insert(status.to_string(), json!(value)),
        None => times.remove(status),
    };
    person["status"] = json!(status);
    person["times"] = Value::Object(times);
    if undone.contains(&"asked")
        && let Some(object) = person.as_object_mut()
    {
        object.remove("followUp");
        object.remove("followUpAt");
    }
    if undone.contains(&"accepted") {
        unaccept(person);
    }
}

fn unaccept(person: &mut Value) {
    let state = text(person, "draftState");
    if state.is_empty() || (state == "edited" && text(person, "draftEditedBy") != "nod") {
        return;
    }
    let revision = person["draftRevision"].as_i64().unwrap_or(0);
    for key in [
        "draft",
        "draftState",
        "draftReason",
        "draftNote",
        "draftLanguage",
    ] {
        person[key] = json!("");
    }
    for key in [
        "draftLanguageBy",
        "draftTemplateRevision",
        "draftAt",
        "draftEditedBy",
    ] {
        person[key] = Value::Null;
    }
    person["draftMissing"] = json!([]);
    person["draftRevision"] = json!(revision + 1);
}

#[cfg(test)]
mod tests {
    use crate::api::job_tool::{ToolCtx, run};
    use crate::api::{Ctx, OWNER, Reply, dispatch};
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    const COMPANY: &str = "50000000-0000-4000-8000-000000000001";
    const PERSON: &str = "60000000-0000-4000-8000-000000000001";

    fn ago(days: i64) -> String {
        crate::util::iso(chrono::Utc::now() - chrono::Duration::days(days))
    }

    fn send(store: &Arc<Store>, method: &str, path: &str, body: Value) -> Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        dispatch(&Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        })
    }

    fn seeded(status: &str, times: Value) -> Arc<Store> {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store
            .put(
                "job_companies",
                COMPANY,
                &json!({ "id": COMPANY, "owner": OWNER, "name": "Example Works", "key": "example works" }),
            )
            .unwrap();
        store
            .put(
                "job_people",
                PERSON,
                &json!({
                    "id": PERSON, "owner": OWNER, "companyId": COMPANY, "profileKey": "sam-example",
                    "name": "Sam Example", "status": status, "times": times, "revision": 0,
                    "createdAt": ago(10)
                }),
            )
            .unwrap();
        let saved = send(
            &store,
            "PUT",
            "/api/jobs/templates",
            json!({ "revision": 0, "templates": [{
                "language": "en",
                "body": "{greeting} {first_name}, a synthetic request at {company}.",
                "greetings": { "default": "Hi" }
            }] }),
        );
        assert_eq!(saved.status, 200, "{}", saved.body);
        store
    }

    fn view(store: &Arc<Store>) -> Value {
        send(
            store,
            "GET",
            &format!("/api/jobs/companies/{COMPANY}"),
            json!({}),
        )
        .body
    }

    fn move_to(store: &Arc<Store>, status: &str) -> Value {
        let revision = view(store)["people"][0]["revision"].clone();
        let reply = send(
            store,
            "PATCH",
            &format!("/api/jobs/people/{PERSON}"),
            json!({ "status": status, "revision": revision }),
        );
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.body
    }

    fn dates(person: &Value) -> Vec<String> {
        person["times"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    #[test]
    fn going_back_to_an_earlier_status_undoes_the_later_ones() {
        let invited = ago(10);
        let store = seeded("invited", json!({ "invited": invited }));
        let accepted = move_to(&store, "accepted");
        assert!(
            accepted["draft"]
                .as_str()
                .unwrap()
                .contains("Example Works")
        );
        move_to(&store, "asked");
        let done = send(
            &store,
            "PUT",
            &format!("/api/jobs/people/{PERSON}/follow-up"),
            json!({ "state": "done" }),
        );
        assert_eq!(done.status, 200, "{}", done.body);
        move_to(&store, "declined");
        let asked = move_to(&store, "asked");
        assert_eq!(dates(&asked), ["accepted", "asked", "invited"]);
        assert_eq!(asked["followUp"]["state"], "done");
        assert_eq!(asked["draft"], accepted["draft"]);
        let back = move_to(&store, "invited");
        assert_eq!(back["times"], json!({ "invited": invited }));
        assert_eq!(
            json!([back["draft"], back["draftInfo"], back["followUp"]]),
            json!(["", null, null])
        );
        assert_ne!(move_to(&store, "accepted")["draft"], "");
        let again = move_to(&store, "asked");
        assert_eq!(again["followUp"]["state"], "waiting");
        let edited = send(
            &store,
            "PUT",
            &format!("/api/jobs/people/{PERSON}/draft"),
            json!({ "text": "My own words.", "draftRevision": again["draftRevision"] }),
        );
        assert_eq!(edited.status, 200, "{}", edited.body);
        assert_eq!(move_to(&store, "invited")["draft"], "My own words.");
    }

    #[test]
    fn undoing_an_accept_never_counts_as_an_invite_today() {
        let invited = ago(10);
        let store = seeded(
            "accepted",
            json!({ "invited": invited, "accepted": ago(1) }),
        );
        let back = move_to(&store, "invited");
        assert_eq!(back["times"]["invited"], json!(invited));
        assert_eq!(view(&store)["waves"]["today"], 0);

        let store = seeded("accepted", json!({ "accepted": ago(1) }));
        for index in 0..4 {
            let id = format!("other-{index}");
            store
                .put(
                    "job_people",
                    &id,
                    &json!({ "id": id, "owner": OWNER, "companyId": COMPANY, "status": "invited", "times": { "invited": ago(30) } }),
                )
                .unwrap();
        }
        let revision = 0;
        let reply = send(
            &store,
            "PATCH",
            &format!("/api/jobs/people/{PERSON}"),
            json!({ "status": "invited", "revision": revision }),
        );
        assert_eq!(reply.body["times"], json!({}), "{}", reply.body);
        assert_eq!(reply.body["statusAt"], Value::Null);
        let waves = view(&store)["waves"].clone();
        assert_eq!(waves["today"], 0);
        assert_eq!(waves["state"], "next", "{waves}");
    }

    #[test]
    fn a_chat_moves_someone_back_only_to_undo_a_mistake() {
        let invited = ago(4);
        let store = seeded("invited", json!({ "invited": invited }));
        let live = Live::default();
        let chat = ToolCtx {
            store: &store,
            live: &live,
            thread: "t",
            turn_id: "u",
            owner_started: true,
            schedule_id: None,
            owner_prompt: "",
        };
        let update = |people: Value| {
            run(
                &chat,
                &json!({ "action": "person_update", "people": people }),
            )
        };
        let saved = || store.get("job_people", PERSON).unwrap();
        for status in ["accepted", "asked"] {
            let moved = update(json!([{ "id": PERSON, "status": status }]));
            assert!(!moved.is_error, "{}", moved.content);
        }
        let before = saved();
        assert_ne!(before["draft"], "");
        for earlier in ["invited", "accepted"] {
            let refused = update(json!([
                { "profileUrl": "https://www.linkedin.com/in/new-example", "company": "Example Works" },
                { "id": PERSON, "status": earlier }
            ]));
            assert!(
                refused.is_error && refused.content.contains("already asked"),
                "{}",
                refused.content
            );
            assert!(refused.content.contains("undo: true"));
        }
        assert_eq!(saved(), before);
        assert_eq!(store.all("job_people").len(), 1);
        assert!(!update(json!([{ "id": PERSON, "headline": "Analyst" }])).is_error);
        assert_eq!(saved()["status"], "asked");
        let undone = update(json!([{ "id": PERSON, "status": "invited", "undo": true }]));
        assert!(!undone.is_error, "{}", undone.content);
        let back = saved();
        assert_eq!(back["status"], "invited");
        assert_eq!(back["times"], json!({ "invited": invited }));
        assert_eq!(back["draft"], "");
        assert!(!update(json!([{ "id": PERSON, "status": "declined", "at": ago(1) }])).is_error);
        assert!(!update(json!([{ "id": PERSON, "status": "replied" }])).is_error);
        let replied = saved();
        let keys: Vec<&String> = replied["times"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["invited", "replied"]);
        assert!(replied["times"]["replied"].as_str().unwrap() > ago(1).as_str());
    }
}
