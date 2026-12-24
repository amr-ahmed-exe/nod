use super::job_sources::{clean, import_guard};
use super::{Ctx, Reply, jobs, text};
use crate::db::Store;
use crate::util::{iso_now, uuid};
use serde_json::{Value, json};

const MOST_ORIGINS: usize = 50;

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let rest = ctx.path.strip_prefix("/api/jobs/companies/")?;
    match (
        ctx.method,
        rest.split('/').collect::<Vec<&str>>().as_slice(),
    ) {
        ("POST", [id, "merge"]) => Some(change(ctx, id, "from", merge)),
        ("POST", [id, "apart"]) => Some(change(ctx, id, "name", keep_apart)),
        _ => None,
    }
}

type Change = fn(&Store, &str, Value, &str) -> Result<(), Box<Reply>>;

fn change(ctx: &Ctx, id: &str, field: &str, run: Change) -> Reply {
    let value = ctx
        .body
        .as_object()
        .filter(|body| body.len() == 1)
        .and_then(|body| body.get(field))
        .and_then(Value::as_str);
    let Some(value) = value else {
        return Reply::error(400, format!("This change needs {field} only."));
    };
    let _people = super::job_helper::write_lock();
    let _postings = import_guard();
    let Some(company) = jobs::owned_get(ctx.store, "job_companies", ctx.owner, id) else {
        return gone_company();
    };
    if let Err(reply) = run(ctx.store, ctx.owner, company, value) {
        return *reply;
    }
    ctx.live.notify("jobs");
    ctx.refresh();
    match jobs::company_detail(ctx.store, ctx.owner, id) {
        Some(detail) => Reply::ok(detail),
        None => gone_company(),
    }
}

fn gone_company() -> Reply {
    jobs::refused((404, "Company not found.".to_string()))
}

fn list(company: &Value, key: &str) -> Vec<Value> {
    company[key].as_array().cloned().unwrap_or_default()
}

pub(super) fn alias_keys(company: &Value) -> Vec<String> {
    list(company, "aliases")
        .iter()
        .map(|alias| text(alias, "key"))
        .collect()
}

pub(super) fn alias_names(company: &Value) -> Vec<String> {
    let own = text(company, "name");
    let mut names: Vec<String> = list(company, "aliases")
        .iter()
        .map(|alias| text(alias, "name"))
        .filter(|name| !name.is_empty() && *name != own)
        .collect();
    names.sort();
    names.dedup();
    names
}

fn short_key(name: &str) -> Option<String> {
    jobs::short_name(name).map(|(_, key)| key)
}

pub(super) fn find(companies: &[Value], name: &str, page: Option<&str>) -> Option<(String, bool)> {
    let key = jobs::employer_key(name);
    if key.is_empty() {
        return None;
    }
    let short = short_key(name);
    let wanted = |other: &str| other == key || short.as_deref() == Some(other);
    companies
        .iter()
        .filter_map(|company| {
            if text(company, "key") == key {
                return Some((0, company));
            }
            let slug = text(company, "linkedinSlug");
            let apart = list(company, "apart")
                .iter()
                .any(|other| other.as_str() == Some(&key));
            if apart || page.is_some_and(|page| !slug.is_empty() && slug != page) {
                return None;
            }
            if wanted(&text(company, "key"))
                || short_key(&text(company, "name")).is_some_and(|other| wanted(&other))
            {
                return Some((1, company));
            }
            alias_keys(company)
                .iter()
                .any(|other| wanted(other))
                .then_some((2, company))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(rank, company)| (text(company, "id"), rank == 0))
}

pub(super) fn find_page(companies: &[Value], slug: &str) -> Option<String> {
    companies
        .iter()
        .find(|company| {
            text(company, "linkedinSlug") == slug
                || list(company, "aliases")
                    .iter()
                    .any(|alias| text(alias, "slug") == slug)
        })
        .map(|company| text(company, "id"))
}

pub(super) fn add_alias(store: &Store, owner: &str, id: &str, name: &str) -> Result<(), String> {
    let name = clean(name, 160);
    let key = jobs::employer_key(&name);
    let companies = jobs::owned_docs(store, "job_companies", owner);
    let Some(mut company) = companies.iter().find(|c| text(c, "id") == id).cloned() else {
        return Ok(());
    };
    if key.is_empty()
        || companies.iter().any(|other| text(other, "key") == key)
        || alias_keys(&company).contains(&key)
        || list(&company, "apart")
            .iter()
            .any(|other| other.as_str() == Some(&key))
    {
        return Ok(());
    }
    let mut aliases = list(&company, "aliases");
    aliases.push(json!({ "name": name, "key": key }));
    company["aliases"] = json!(aliases);
    store.put("job_companies", id, &company)
}

pub(super) fn join(store: &Store, owner: &str, name: &str, page: Option<&str>) -> Option<String> {
    let name = clean(name, 160);
    let key = jobs::employer_key(&name);
    if key.is_empty() {
        return None;
    }
    let companies = jobs::owned_docs(store, "job_companies", owner);
    if let Some((id, exact)) = find(&companies, &name, page) {
        if !exact && let Err(error) = add_alias(store, owner, &id, &name) {
            eprintln!("Could not save another name of a company: {error}");
        }
        return Some(id);
    }
    let id = uuid();
    let now = iso_now();
    store
        .put(
            "job_companies",
            &id,
            &json!({
                "id": id,
                "owner": owner,
                "name": name,
                "key": key,
                "status": "auto",
                "linkedinSlug": "",
                "careersUrl": Value::Null,
                "revision": 0,
                "createdAt": now,
                "updatedAt": now
            }),
        )
        .ok()?;
    Some(id)
}

fn merge(store: &Store, owner: &str, mut keep: Value, from: &str) -> Result<(), Box<Reply>> {
    let failed = |error: String| Box::new(Reply::error(500, error));
    let id = text(&keep, "id");
    if id == from {
        return Err(Box::new(Reply::coded(
            400,
            "job_merge_same",
            "Choose another company to merge with.",
        )));
    }
    let Some(gone) = jobs::owned_get(store, "job_companies", owner, from) else {
        return Err(gone_company().into());
    };
    if jobs::apply_chat_busy(store, owner, &gone) {
        let name = text(&gone, "name");
        return Err(Box::new(Reply::json(
            409,
            json!({
                "error": format!("{name} has an open apply chat, so keep that one: open it and merge the other into it."),
                "code": "job_merge_apply_chat",
                "values": { "name": name }
            }),
        )));
    }
    for collection in ["job_people", "job_postings", "job_events"] {
        for mut doc in jobs::owned_docs(store, collection, owner) {
            if text(&doc, "companyId") != from {
                continue;
            }
            doc["companyId"] = json!(id);
            let doc_id = text(&doc, "id");
            store.put(collection, &doc_id, &doc).map_err(failed)?;
        }
    }
    let started = format!("apply-auto-{from}");
    if let Some(mut event) = store.get("job_events", &started) {
        let moved = format!("apply-auto-{id}");
        event["id"] = json!(moved);
        event["sourceRef"] = json!(id);
        store
            .put_once("job_events", &moved, &event)
            .map_err(failed)?;
        store.try_delete("job_events", &started).map_err(failed)?;
    }
    let mut taken: Vec<&str> = Vec::new();
    if matches!(text(&keep, "status").as_str(), "" | "auto") {
        taken.extend(["status", "noLuckAt", "noLuckBy"]);
    }
    if text(&keep, "applySessionId").is_empty() {
        taken.extend([
            "applySessionId",
            "applyStartedAt",
            "applyBy",
            "applyResumeAt",
        ]);
    }
    if text(&gone, "outcomeAt") > text(&keep, "outcomeAt") {
        taken.extend(["outcome", "outcomeAt"]);
    }
    taken.extend(
        ["careersUrl", "opening"]
            .into_iter()
            .filter(|field| keep[*field].is_null()),
    );
    for field in taken {
        keep[field] = gone[field].clone();
    }
    let mut origins = list(&keep, "applyOrigins");
    origins.extend(list(&gone, "applyOrigins"));
    origins.sort_by_key(|origin| origin.as_str().map(str::to_string));
    origins.dedup();
    origins.truncate(MOST_ORIGINS);
    keep["applyOrigins"] = json!(origins);
    let slug = text(&gone, "linkedinSlug");
    if text(&keep, "linkedinSlug").is_empty() {
        keep["linkedinSlug"] = json!(slug);
    }
    let mut aliases = list(&keep, "aliases");
    aliases.extend(list(&gone, "aliases"));
    aliases.push(json!({ "name": gone["name"], "key": gone["key"], "slug": slug }));
    let own = text(&keep, "key");
    let mut apart = list(&keep, "apart");
    apart.extend(list(&gone, "apart"));
    apart.retain(|key| {
        key.as_str() != Some(&own) && !aliases.iter().any(|alias| alias["key"] == *key)
    });
    keep["aliases"] = json!(aliases);
    keep["apart"] = json!(apart);
    keep["revision"] = json!(keep["revision"].as_i64().unwrap_or(0) + 1);
    keep["updatedAt"] = json!(iso_now());
    store.put("job_companies", &id, &keep).map_err(failed)?;
    store.try_delete("job_companies", from).map_err(failed)?;
    Ok(())
}

fn keep_apart(
    store: &Store,
    _owner: &str,
    mut company: Value,
    name: &str,
) -> Result<(), Box<Reply>> {
    let (other, kept): (Vec<Value>, Vec<Value>) = list(&company, "aliases")
        .into_iter()
        .partition(|alias| text(alias, "name") == name);
    if other.is_empty() {
        return Err(Box::new(Reply::coded(
            404,
            "job_no_such_name",
            "This company has no such other name. Reload the page.",
        )));
    }
    let mut apart = list(&company, "apart");
    for alias in &other {
        apart.push(alias["key"].clone());
        let slug = text(alias, "slug");
        if !slug.is_empty() && text(&company, "linkedinSlug") == slug {
            company["linkedinSlug"] = json!("");
        }
    }
    company["aliases"] = json!(kept);
    company["apart"] = json!(apart);
    company["revision"] = json!(company["revision"].as_i64().unwrap_or(0) + 1);
    company["updatedAt"] = json!(iso_now());
    let id = text(&company, "id");
    store
        .put("job_companies", &id, &company)
        .map_err(|error| Box::new(Reply::error(500, error)))
}
