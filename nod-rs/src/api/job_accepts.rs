use super::job_sources::fold;
use super::{Ctx, Reply, jobs, text};
use crate::db::Store;
use crate::util::{iso, parse_iso};
use serde_json::{Value, json};

const COLLECTION: &str = "job_unmatched_accepts";
const KEPT_DAYS: i64 = 30;
const GONE: &str = "This accept is no longer waiting. Reload the page.";

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.path == "/api/jobs/accepts" {
        return (ctx.method == "GET").then(|| Reply::ok(view(ctx.store, ctx.owner)));
    }
    let id = ctx.path.strip_prefix("/api/jobs/accepts/")?;
    match ctx.method {
        "POST" => Some(resolve(ctx, id)),
        "DELETE" => Some(dismiss(ctx, id)),
        _ => None,
    }
}

pub fn same_start(name: &str, key: &str) -> bool {
    !key.is_empty() && format!("{} ", fold(name)).starts_with(&format!("{key} "))
}

fn cutoff() -> String {
    iso(chrono::Utc::now() - chrono::Duration::days(KEPT_DAYS))
}

pub fn waiting(store: &Store, owner: &str) -> Vec<Value> {
    let since = cutoff();
    let mut rows = jobs::owned_docs(store, COLLECTION, owner);
    rows.retain(|row| text(row, "at") > since);
    rows.sort_by(|left, right| {
        text(right, "at")
            .cmp(&text(left, "at"))
            .then_with(|| text(left, "id").cmp(&text(right, "id")))
    });
    rows
}

pub fn keep_accept(store: &Store, owner: &str, id: &str, name: &str, at: &str, links: &[String]) {
    let entry = json!({ "id": id, "owner": owner, "name": name, "at": at, "links": links });
    if let Err(error) = store.put(COLLECTION, id, &entry) {
        eprintln!("Could not keep an accept for the owner: {error}");
    }
}

pub fn drop_old_accepts(store: &Store, owner: &str) {
    let since = cutoff();
    for row in jobs::owned_docs(store, COLLECTION, owner) {
        if text(&row, "at") <= since {
            store.delete(COLLECTION, &text(&row, "id"));
        }
    }
}

pub fn take_accept(store: &Store, id: &str) -> bool {
    store.delete(COLLECTION, id)
}

pub fn forget_accept(store: &Store, owner: &str, person: &Value) {
    let millis = |value: &str| parse_iso(value).map(|at| at.timestamp_millis());
    let at = person
        .pointer("/times/accepted")
        .and_then(Value::as_str)
        .and_then(millis)
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
    let name = text(person, "name");
    let nearest = waiting(store, owner)
        .into_iter()
        .filter(|row| same_start(&name, &fold(&text(row, "name"))))
        .min_by_key(|row| millis(&text(row, "at")).map_or(i64::MAX, |when| (when - at).abs()));
    if let Some(row) = nearest {
        take_accept(store, &text(&row, "id"));
    }
}

fn view(store: &Store, owner: &str) -> Value {
    let accepts: Vec<Value> = waiting(store, owner)
        .iter()
        .map(|row| json!({ "id": text(row, "id"), "name": text(row, "name"), "at": text(row, "at") }))
        .collect();
    let mut people: Vec<Value> = Vec::new();
    if !accepts.is_empty() {
        for person in jobs::owned_docs(store, "job_people", owner) {
            if text(&person, "status") != "invited" {
                continue;
            }
            let name = Some(text(&person, "name"))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| text(&person, "profileKey"));
            let company = store
                .get("job_companies", &text(&person, "companyId"))
                .map(|company| text(&company, "name"))
                .unwrap_or_default();
            people.push(json!({ "id": text(&person, "id"), "name": name, "company": company }));
        }
        people.sort_by_key(|person| (text(person, "name").to_lowercase(), text(person, "id")));
    }
    json!({ "accepts": accepts, "people": people })
}

fn resolve(ctx: &Ctx, id: &str) -> Reply {
    let person_id = ctx
        .body
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("personId"))
        .and_then(Value::as_str);
    let Some(person_id) = person_id else {
        return Reply::error(400, "The person who accepted needs personId only.");
    };
    let Some(accept) = jobs::owned_get(ctx.store, COLLECTION, ctx.owner, id) else {
        return Reply::error(404, GONE);
    };
    let Some(person) = jobs::owned_get(ctx.store, "job_people", ctx.owner, person_id) else {
        return Reply::error(404, "Person not found.");
    };
    if text(&person, "status") != "invited" {
        let name = Some(text(&person, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| text(&person, "profileKey"));
        return Reply::error(
            409,
            format!(
                "{name} is already {}, so this accept stays in the list. Choose someone still invited, or dismiss it.",
                text(&person, "status")
            ),
        );
    }
    if !take_accept(ctx.store, id) {
        return Reply::error(404, GONE);
    }
    super::job_mail_scan::settle_accept(
        ctx.store,
        ctx.owner,
        id,
        "owner",
        &person,
        &text(&accept, "at"),
    );
    ctx.live.notify("jobs");
    ctx.refresh();
    Reply::ok(view(ctx.store, ctx.owner))
}

fn dismiss(ctx: &Ctx, id: &str) -> Reply {
    if jobs::owned_get(ctx.store, COLLECTION, ctx.owner, id).is_none()
        || !take_accept(ctx.store, id)
    {
        return Reply::error(404, GONE);
    }
    ctx.live.notify("jobs");
    ctx.refresh();
    Reply::ok(view(ctx.store, ctx.owner))
}
