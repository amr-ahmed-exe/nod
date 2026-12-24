use super::job_tool::{profile_slug, update_people};
use super::{Ctx, Reply, jobs, text};
use serde_json::{Value, json};

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    match (ctx.method, ctx.path) {
        ("POST", "/api/jobs/people") => Some(add_person(ctx)),
        _ => None,
    }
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
        return Reply::error(
            400,
            "That isn't a LinkedIn profile link. Copy it from the person's profile, such as https://www.linkedin.com/in/example-name.",
        );
    };
    let (company, company_id) = (field("company"), field("companyId"));
    if company.is_empty() == company_id.is_empty() {
        return Reply::error(400, "Enter the company they work at.");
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
        return Reply::error(
            409,
            format!(
                "{name} is already in your list, at {at} ({}). Change them there.",
                text(&person, "status")
            ),
        );
    }
    let mut entry = json!({ "profileUrl": link, "name": field("name"), "status": status });
    if company_id.is_empty() {
        entry["company"] = json!(company);
    } else if jobs::owned_get(ctx.store, "job_companies", ctx.owner, company_id).is_some() {
        entry["companyId"] = json!(company_id);
    } else {
        return Reply::error(404, "Company not found.");
    }
    let saved = match update_people(ctx.store, ctx.owner, &json!({ "people": [entry] })) {
        Ok(saved) => saved,
        Err(error) => return Reply::error(400, error),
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
