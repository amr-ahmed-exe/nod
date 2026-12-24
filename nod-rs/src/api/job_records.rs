use super::job_sources::{DELETED_POSTINGS, import_guard, link_id};
use super::job_tool::{profile_slug, update_people};
use super::{Ctx, Reply, job_accepts, job_mail_scan, job_openings, jobs, text};
use crate::db::Store;
use crate::util::{iso, iso_now, sha256_hex};
use serde_json::{Value, json};
use std::collections::HashSet;

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let rest = ctx.path.strip_prefix("/api/jobs/")?;
    match (
        ctx.method,
        rest.split('/').collect::<Vec<&str>>().as_slice(),
    ) {
        ("POST", ["people"]) => Some(add_person(ctx)),
        ("DELETE", [kind @ ("people" | "companies" | "postings"), id]) => {
            Some(delete(ctx, kind, id))
        }
        _ => None,
    }
}

fn delete(ctx: &Ctx, kind: &str, id: &str) -> Reply {
    let (store, owner) = (ctx.store, ctx.owner);
    let _people = super::job_helper::write_lock();
    let _postings = import_guard();
    let collection = format!("job_{kind}");
    let Some(record) = jobs::owned_get(store, &collection, owner, id) else {
        return Reply::coded(404, "job_gone", "This is no longer there. Reload the page.");
    };
    let removed = match kind {
        "people" => remove_people(store, owner, &[record]),
        "postings" => remove_postings(store, owner, &[record]),
        _ if jobs::apply_chat_busy(store, owner, &record) => {
            return Reply::coded(
                409,
                "job_apply_chat_open",
                "The apply chat for this company is still open. Tell Nod there to stop, then delete the company.",
            );
        }
        _ => remove_company(store, owner, id),
    };
    if let Err(error) = removed {
        return Reply::error(500, error);
    }
    ctx.live.notify("jobs");
    ctx.refresh();
    Reply::ok(json!({ "ok": true }))
}

fn of_company(store: &Store, owner: &str, collection: &str, id: &str) -> Vec<Value> {
    jobs::owned_docs(store, collection, owner)
        .into_iter()
        .filter(|doc| text(doc, "companyId") == id)
        .collect()
}

fn ids(docs: &[Value]) -> HashSet<String> {
    docs.iter().map(|doc| text(doc, "id")).collect()
}

fn unlink_events(
    store: &Store,
    owner: &str,
    key: &str,
    ids: &HashSet<String>,
) -> Result<(), String> {
    for mut event in jobs::owned_docs(store, "job_events", owner) {
        if !ids.contains(&text(&event, key)) {
            continue;
        }
        let id = text(&event, "id");
        if text(&event, "kind") == "draft" {
            store.try_delete("job_events", &id)?;
        } else {
            event[key] = Value::Null;
            store.put("job_events", &id, &event)?;
        }
    }
    Ok(())
}

fn remove_company(store: &Store, owner: &str, id: &str) -> Result<(), String> {
    remove_people(store, owner, &of_company(store, owner, "job_people", id))?;
    remove_postings(store, owner, &of_company(store, owner, "job_postings", id))?;
    unlink_events(store, owner, "companyId", &HashSet::from([id.to_string()]))?;
    store.try_delete("job_companies", id)?;
    Ok(())
}

fn remove_people(store: &Store, owner: &str, people: &[Value]) -> Result<(), String> {
    let week = crate::util::now() - chrono::Duration::days(8);
    for person in people {
        let id = text(person, "id");
        if let Some(invited) = jobs::person_time(person, "invited")
            .and_then(chrono::DateTime::from_timestamp_millis)
            .filter(|invited| *invited > week)
        {
            let event =
                sha256_hex(format!("{owner}\ndeleted_invite\n{id}").as_bytes())[..40].to_string();
            store.put_once(
                "job_events",
                &event,
                &json!({
                    "id": event,
                    "owner": owner,
                    "kind": "deleted_invite",
                    "source": "deleted-invite",
                    "sourceRef": id,
                    "createdAt": iso(invited)
                }),
            )?;
        }
        for accept in job_accepts::waiting(store, owner) {
            let links: Vec<String> = accept["links"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|link| link.as_str().map(str::to_string))
                .collect();
            let (slugs, members) = job_mail_scan::profile_keys(&links);
            if slugs.contains(&text(person, "profileKey"))
                || members.contains(&text(person, "memberUrn"))
            {
                job_accepts::take_accept(store, &text(&accept, "id"));
            }
        }
    }
    unlink_events(store, owner, "personId", &ids(people))?;
    for person in people {
        store.try_delete("job_people", &text(person, "id"))?;
    }
    Ok(())
}

fn remove_postings(store: &Store, owner: &str, postings: &[Value]) -> Result<(), String> {
    let gone = ids(postings);
    let links: Vec<Value> = jobs::owned_docs(store, "job_posting_links", owner)
        .into_iter()
        .filter(|link| gone.contains(&text(link, "postingId")))
        .collect();
    let now = iso_now();
    for posting in postings {
        let id = text(posting, "id");
        let keys = links
            .iter()
            .filter(|link| text(link, "postingId") == id)
            .map(|link| text(link, "urlKey"))
            .chain([text(posting, "urlKey")])
            .filter(|key| !key.is_empty());
        for key in keys {
            let deleted = link_id(owner, &key);
            store.put(
                DELETED_POSTINGS,
                &deleted,
                &json!({
                    "id": deleted,
                    "owner": owner,
                    "fingerprint": posting["fingerprint"],
                    "deletedAt": now
                }),
            )?;
        }
    }
    for link in &links {
        store.try_delete("job_posting_links", &text(link, "id"))?;
    }
    unlink_events(store, owner, "postingId", &gone)?;
    for posting in postings {
        store.try_delete("job_postings", &text(posting, "id"))?;
    }
    forget_openings(store, owner, &gone)?;
    let kept: HashSet<String> = jobs::owned_docs(store, "job_postings", owner)
        .iter()
        .map(|posting| text(posting, "tailoredCvId"))
        .collect();
    let files: Vec<Option<String>> = postings
        .iter()
        .map(|posting| text(posting, "tailoredCvId"))
        .filter(|file| !file.is_empty() && !kept.contains(file))
        .map(Some)
        .collect();
    jobs::expire_artifacts(store, owner, &files, "");
    Ok(())
}

fn forget_openings(store: &Store, owner: &str, gone: &HashSet<String>) -> Result<(), String> {
    let lost = |doc: &Value, key: &str| gone.contains(&text(&doc[key], "postingId"));
    for mut company in jobs::owned_docs(store, "job_companies", owner) {
        if lost(&company, "opening") {
            company["opening"] = Value::Null;
            store.put("job_companies", &text(&company, "id"), &company)?;
        }
    }
    for person in jobs::owned_docs(store, "job_people", owner) {
        if !lost(&person, "opening") && !lost(&person, "draftInputs") {
            continue;
        }
        let mut updated = person.clone();
        if let Some(inputs) = updated["draftInputs"].as_object_mut() {
            inputs.remove("postingId");
        }
        if matches!(text(&person, "status").as_str(), "invited" | "accepted") {
            updated["opening"] =
                job_openings::for_company(store, owner, &text(&person, "companyId"))
                    .map_or(Value::Null, |opening| opening.value());
        } else if let Some(opening) = updated["opening"].as_object_mut() {
            opening.remove("postingId");
        }
        updated["revision"] = json!(person["revision"].as_i64().unwrap_or(0) + 1);
        updated["updatedAt"] = json!(iso_now());
        store.put("job_people", &text(&person, "id"), &updated)?;
        jobs::draft_after_change(store, owner, &person, &updated, false);
    }
    Ok(())
}

fn add_person(ctx: &Ctx) -> Reply {
    const KEYS: [&str; 5] = ["profileUrl", "company", "companyId", "name", "status"];
    let Some(body) = ctx.body.as_object().filter(|body| {
        body.iter()
            .all(|(key, value)| KEYS.contains(&key.as_str()) && value.is_string())
    }) else {
        return Reply::error(
            400,
            "The new person needs profileUrl with company or companyId.",
        );
    };
    let field = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let link = field("profileUrl");
    let link = if link.contains("://") {
        link.to_string()
    } else {
        format!("https://{link}")
    };
    let Some(slug) = profile_slug(&link) else {
        return Reply::coded(
            400,
            "job_not_profile_link",
            "That isn't a LinkedIn profile link. Copy it from the person's profile, such as https://www.linkedin.com/in/example-name.",
        );
    };
    let (company, company_id) = (field("company"), field("companyId"));
    if company.is_empty() == company_id.is_empty() {
        return Reply::coded(400, "job_company_needed", "Enter the company they work at.");
    }
    let status = match field("status") {
        "" => "invited",
        status @ ("invited" | "accepted") => status,
        _ => return Reply::error(400, "A new person is invited or accepted."),
    };
    let _guard = super::job_helper::write_lock();
    let known = jobs::owned_docs(ctx.store, "job_people", ctx.owner)
        .into_iter()
        .find(|person| text(person, "profileKey") == slug);
    if let Some(person) = known {
        let name = Some(text(&person, "name"))
            .filter(|name| !name.is_empty())
            .unwrap_or(slug);
        let at = jobs::owned_get(
            ctx.store,
            "job_companies",
            ctx.owner,
            &text(&person, "companyId"),
        )
        .map(|company| text(&company, "name"))
        .unwrap_or_default();
        let status = text(&person, "status");
        return Reply::json(
            409,
            json!({
                "error": format!("{name} is already in your list, at {at} ({status}). Change them there."),
                "code": "job_person_known",
                "values": { "name": name, "company": at, "status": status }
            }),
        );
    }
    let mut entry = json!({ "profileUrl": link, "name": field("name"), "status": status });
    if company_id.is_empty() {
        entry["company"] = json!(company);
    } else if jobs::owned_get(ctx.store, "job_companies", ctx.owner, company_id).is_some() {
        entry["companyId"] = json!(company_id);
    } else {
        return Reply::coded(404, "job_company_gone", "Company not found.");
    }
    let saved = match update_people(ctx.store, ctx.owner, &json!({ "people": [entry] })) {
        Ok(saved) => saved,
        Err(error) => return jobs::refused((400, error)),
    };
    ctx.live.notify("jobs");
    ctx.refresh();
    match jobs::owned_get(
        ctx.store,
        "job_people",
        ctx.owner,
        &text(&saved["people"][0], "id"),
    ) {
        Some(person) => Reply::ok(jobs::person_view(ctx.store, &person)),
        None => Reply::error(500, "Nod could not read the person it just saved."),
    }
}
