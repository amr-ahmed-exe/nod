use super::{Ctx, Reply, bots};
use crate::db::Store;
use crate::util::iso_now;
use serde_json::{Value, json};

const PROFILE_SCOPES: [(&str, &str); 3] = [
    ("work", "Mostly work"),
    ("personal", "Mostly personal life"),
    ("both", "Both"),
];

const PROFILE_ROLES: [(&str, &str); 9] = [
    ("owner", "I run my own business"),
    ("freelance", "Freelance or consulting"),
    ("agency", "Agency"),
    ("engineering", "Engineering"),
    ("product", "Product or design"),
    ("gtm", "Sales, marketing or ops"),
    ("manager", "Manager or executive"),
    ("student", "Student"),
    ("not_working", "Not working right now"),
];

const PROFILE_WHO_FOR: [(&str, &str); 3] = [
    ("me", "For me"),
    ("clients", "For my clients"),
    ("both", "Both"),
];

const PROFILE_COMPANY_SIZES: [(&str, &str); 5] = [
    ("solo", "Just me"),
    ("2_10", "2-10"),
    ("11_100", "11-100"),
    ("101_1000", "101-1,000"),
    ("1000_plus", "More than 1,000"),
];

const PROFILE_JOBS: [(&str, &str); 6] = [
    ("email", "Stay on top of email and Slack"),
    ("calendar", "Manage my calendar"),
    ("meetings", "Prep my meetings and day"),
    ("errands", "Handle bookings and errands online"),
    ("research", "Research things for me"),
    ("routines", "Take care of recurring tasks"),
];

const NOTE_TEXT_CHARS: usize = 200;

struct Profile {
    scope: Option<String>,
    roles: Vec<String>,
    role_text: Option<String>,
    who_for: Option<String>,
    company_size: Option<String>,
    jobs: Vec<String>,
    jobs_text: Option<String>,
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    match (ctx.method, ctx.path) {
        ("POST", "/api/onboarding/profile") => Some(save_profile(ctx)),
        ("POST", "/api/onboarding/suggestions") => Some(request_offer(ctx)),
        ("POST", "/api/onboarding/updates-email") => Some(updates_email()),
        _ => None,
    }
}

fn label(list: &[(&str, &str)], id: &str) -> Option<String> {
    list.iter()
        .find(|(value, _)| *value == id)
        .map(|(_, label)| (*label).to_string())
}

fn allowed(list: &[(&str, &str)], id: &str) -> bool {
    list.iter().any(|(value, _)| *value == id)
}

fn asks_who_for(scope: Option<&str>, roles: &[String]) -> bool {
    let personal = scope == Some("personal");
    let business = roles
        .iter()
        .any(|role| matches!(role.as_str(), "owner" | "freelance" | "agency"));
    !personal && business
}

fn choice(
    object: &serde_json::Map<String, Value>,
    key: &str,
    list: &[(&str, &str)],
) -> Result<Option<String>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) if allowed(list, value) => Ok(Some(value.clone())),
        Some(_) => Err(format!("Choose a valid {key}.")),
    }
}

fn choices(
    object: &serde_json::Map<String, Value>,
    key: &str,
    list: &[(&str, &str)],
    label: &str,
) -> Result<Vec<String>, String> {
    let Some(Value::Array(items)) = object.get(key) else {
        return Err(format!("Send the {label} as a list."));
    };
    if items.len() > list.len() {
        return Err(format!("Choose at most {} {label}.", list.len()));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(value) = item.as_str() else {
            return Err(format!("A {label} value is not valid."));
        };
        if !allowed(list, value) {
            return Err(format!("Choose a valid {label} value."));
        }
        if out.iter().any(|known| known == value) {
            return Err(format!("Choose each {label} once."));
        }
        out.push(value.to_string());
    }
    Ok(out)
}

fn profile_text(
    object: &serde_json::Map<String, Value>,
    key: &str,
    label: &str,
) -> Result<Option<String>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => {
            let trimmed = value.trim();
            if trimmed.is_empty() || trimmed.chars().count() > NOTE_TEXT_CHARS {
                return Err(format!("{label} needs 1 to {NOTE_TEXT_CHARS} characters."));
            }
            if trimmed
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
            {
                return Err(format!("{label} can't contain control characters."));
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(format!("{label} must be text.")),
    }
}

fn parse_profile(body: &Value) -> Result<Profile, String> {
    let Some(object) = body.as_object() else {
        return Err("Send the profile as an object.".to_string());
    };
    const KEYS: [&str; 7] = [
        "scope",
        "roles",
        "roleText",
        "whoFor",
        "companySize",
        "jobs",
        "jobsText",
    ];
    if let Some(key) = object.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!("Unknown profile field '{key}'."));
    }
    let scope = choice(object, "scope", &PROFILE_SCOPES)?;
    let roles = choices(object, "roles", &PROFILE_ROLES, "role")?;
    let role_text = profile_text(object, "roleText", "Role detail")?;
    let who_for = choice(object, "whoFor", &PROFILE_WHO_FOR)?;
    let company_size = choice(object, "companySize", &PROFILE_COMPANY_SIZES)?;
    let jobs = choices(object, "jobs", &PROFILE_JOBS, "task")?;
    let jobs_text = profile_text(object, "jobsText", "Task detail")?;
    if scope.as_deref() != Some("personal")
        && roles
            .iter()
            .any(|role| matches!(role.as_str(), "student" | "not_working"))
    {
        return Err("Role is not available.".to_string());
    }
    if who_for.is_some() && !asks_who_for(scope.as_deref(), &roles) {
        return Err("Answer is not applicable.".to_string());
    }
    if scope.as_deref() == Some("personal") && company_size.is_some() {
        return Err("Answer is not applicable.".to_string());
    }
    Ok(Profile {
        scope,
        roles,
        role_text,
        who_for,
        company_size,
        jobs,
        jobs_text,
    })
}

fn save_profile(ctx: &Ctx) -> Reply {
    let profile = match parse_profile(&ctx.body) {
        Ok(profile) => profile,
        Err(error) => return Reply::error(400, error),
    };
    store_note(ctx.store, &profile_note(&profile));
    Reply::ok(json!({ "ok": true, "shared": false }))
}

fn request_offer(ctx: &Ctx) -> Reply {
    if ctx
        .body
        .as_object()
        .is_some_and(|object| !object.is_empty())
        || !(ctx.body.is_object() || ctx.body.is_null())
    {
        return Reply::error(400, "Send an empty object.");
    }
    super::onboarding_offer::request(ctx.store);
    Reply::json(202, json!({ "ok": true }))
}

fn updates_email() -> Reply {
    Reply::error(
        404,
        "Email updates aren't available in this version of Nod.",
    )
}

fn store_note(store: &Store, note: &str) {
    if note.is_empty() {
        store.delete("memories", "onboarding");
        return;
    }
    let now = iso_now();
    let created = store
        .get("memories", "onboarding")
        .and_then(|row| {
            row.get("createdAt")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| now.clone());
    let row = json!({
        "id": "onboarding",
        "botId": bots::MAIN_BOT_ID,
        "path": "about/onboarding",
        "area": "about",
        "text": note,
        "content": note,
        "status": "stated",
        "source": "onboarding",
        "expires": Value::Null,
        "updated": now,
        "createdAt": created,
        "updatedAt": now,
        "edited": now,
        "sources": []
    });
    let _ = store.put("memories", "onboarding", &row);
}

fn profile_note(profile: &Profile) -> String {
    let role_text = profile.role_text.as_deref();
    let jobs_text = profile.jobs_text.as_deref();
    let combined = format!(
        "{}{}",
        role_text.unwrap_or_default(),
        jobs_text.unwrap_or_default()
    );
    let split = secret_text(&combined)
        && !secret_text(role_text.unwrap_or_default())
        && !secret_text(jobs_text.unwrap_or_default());
    let own = |value: Option<&str>| -> Option<String> {
        let value = value?;
        if split || secret_text(value) {
            None
        } else {
            Some(value.to_string())
        }
    };

    let mut roles: Vec<String> = Vec::new();
    for role in &profile.roles {
        if let Some(name) = label(&PROFILE_ROLES, role)
            && !roles.iter().any(|known| known == &name)
        {
            roles.push(name);
        }
    }
    if let Some(name) = own(role_text) {
        roles.push(name);
    }

    let mut jobs: Vec<String> = Vec::new();
    for job in &profile.jobs {
        if let Some(name) = label(&PROFILE_JOBS, job)
            && !jobs.iter().any(|known| known == &name)
        {
            jobs.push(name);
        }
    }
    if let Some(name) = own(jobs_text) {
        jobs.push(name);
    }

    let mut parts: Vec<String> = Vec::new();
    if let Some(scope) = profile
        .scope
        .as_deref()
        .and_then(|scope| label(&PROFILE_SCOPES, scope))
    {
        parts.push(format!("Where they want Nod's help: {scope}."));
    }
    if !roles.is_empty() {
        parts.push(format!("What they do: {}.", roles.join("; ")));
    }
    if asks_who_for(profile.scope.as_deref(), &profile.roles)
        && let Some(who) = profile
            .who_for
            .as_deref()
            .and_then(|value| label(&PROFILE_WHO_FOR, value))
    {
        parts.push(format!("Who it's for: {who}."));
    }
    if let Some(size) = profile
        .company_size
        .as_deref()
        .and_then(|value| label(&PROFILE_COMPANY_SIZES, value))
    {
        parts.push(format!("Company size: {size}."));
    }
    if !jobs.is_empty() {
        parts.push(format!(
            "What they want off their plate first: {}.",
            jobs.join("; ")
        ));
    }
    parts.join(" ")
}

fn secret_text(value: &str) -> bool {
    !value.is_empty() && (secret_url(value) || secret_token(value) || card_number(value))
}

fn secret_url(value: &str) -> bool {
    let Some(scheme) = value.find("://") else {
        return false;
    };
    let rest = &value[scheme + 3..];
    let end = rest.find(['/', '?', '#', ' ']).unwrap_or(rest.len());
    let authority = &rest[..end];
    match authority.rfind('@') {
        Some(at) => authority[..at].contains(':'),
        None => false,
    }
}

fn token_after(value: &str, prefix: &str, min: usize) -> bool {
    let mut from = 0;
    while let Some(offset) = value[from..].find(prefix) {
        let start = from + offset;
        let before = value[..start].chars().next_back();
        let inside = before.is_some_and(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        });
        if !inside {
            let tail = &value[start + prefix.len()..];
            let count = tail
                .chars()
                .take_while(|character| {
                    character.is_ascii_alphanumeric() || *character == '_' || *character == '-'
                })
                .count();
            if count >= min {
                return true;
            }
        }
        from = start + prefix.len();
    }
    false
}

fn secret_token(value: &str) -> bool {
    if value.contains("PRIVATE KEY-----") && value.contains("-----BEGIN ") {
        return true;
    }
    if value.split('.').count() == 3 {
        let parts: Vec<&str> = value.split('.').collect();
        if parts[0].starts_with("eyJ")
            && parts.iter().all(|part| {
                !part.is_empty()
                    && part.chars().all(|character| {
                        character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                    })
            })
        {
            return true;
        }
    }
    [
        ("sk-", 12),
        ("ghp_", 16),
        ("gho_", 16),
        ("ghu_", 16),
        ("ghs_", 16),
        ("ghr_", 16),
        ("github_pat_", 20),
        ("xoxb-", 12),
        ("xoxa-", 12),
        ("xoxp-", 12),
        ("xoxr-", 12),
        ("xoxs-", 12),
        ("AKIA", 16),
        ("ASIA", 16),
        ("AIza", 30),
        ("glpat-", 20),
    ]
    .iter()
    .any(|(prefix, min)| token_after(value, prefix, *min))
}

fn luhn(digits: &str) -> bool {
    let mut sum = 0u32;
    for (index, byte) in digits.bytes().rev().enumerate() {
        let mut digit = u32::from(byte - b'0');
        if index % 2 == 1 {
            digit = if digit * 2 > 9 {
                digit * 2 - 9
            } else {
                digit * 2
            };
        }
        sum += digit;
    }
    sum.is_multiple_of(10)
}

fn card_issuer(digits: &str) -> bool {
    let bytes = digits.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let number = |length: usize| -> u32 {
        bytes
            .iter()
            .take(length)
            .fold(0, |value, byte| value * 10 + u32::from(byte - b'0'))
    };
    let one = u32::from(bytes[0] - b'0');
    let two = if bytes.len() >= 2 { number(2) } else { 0 };
    let three = if bytes.len() >= 3 { number(3) } else { 0 };
    let four = if bytes.len() >= 4 { number(4) } else { 0 };
    one == 4
        || (51..=55).contains(&two)
        || (2221..=2720).contains(&four)
        || two == 34
        || two == 37
        || (300..=305).contains(&three)
        || two == 36
        || two == 38
        || four == 6011
        || two == 65
        || (644..=649).contains(&three)
        || (3528..=3589).contains(&four)
        || two == 62
        || two == 50
        || (56..=69).contains(&two)
}

fn card_number(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let mut groups: Vec<String> = Vec::new();
        let mut current = String::new();
        loop {
            if index >= bytes.len() {
                break;
            }
            let byte = bytes[index];
            if byte.is_ascii_digit() {
                current.push(char::from(byte));
                index += 1;
            } else if (byte == b' ' || byte == b'-') && !current.is_empty() {
                groups.push(std::mem::take(&mut current));
                index += 1;
                while index < bytes.len() && (bytes[index] == b' ' || bytes[index] == b'-') {
                    index += 1;
                }
            } else {
                break;
            }
        }
        if !current.is_empty() {
            groups.push(current);
        }
        for start in 0..groups.len() {
            let mut digits = String::new();
            for group in &groups[start..] {
                digits.push_str(group);
                if digits.len() > 19 {
                    break;
                }
                if digits.len() >= 13 && card_issuer(&digits) && luhn(&digits) {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::secret_text;
    use crate::api::Ctx;
    use crate::db::Store;
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn answer(store: &Arc<Store>, body: Value) -> crate::api::Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        crate::api::dispatch(&Ctx {
            method: "POST",
            path: "/api/onboarding/profile",
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        })
    }

    fn note(store: &Store) -> String {
        store
            .get("memories", "onboarding")
            .map(|row| {
                row.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_profile_becomes_one_about_note() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let reply = answer(
            &store,
            json!({
                "scope": "work",
                "roles": ["owner", "engineering"],
                "roleText": " Building Nod ",
                "whoFor": "clients",
                "companySize": "2_10",
                "jobs": ["email", "research"],
                "jobsText": "Shipping faster"
            }),
        );
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(reply.body, json!({ "ok": true, "shared": false }));
        let row = store.get("memories", "onboarding").unwrap();
        assert_eq!(row["path"], json!("about/onboarding"));
        assert_eq!(row["area"], json!("about"));
        assert_eq!(
            row["text"],
            json!(
                "Where they want Nod's help: Mostly work. What they do: I run my own business; Engineering; Building Nod. Who it's for: For my clients. Company size: 2-10. What they want off their plate first: Stay on top of email and Slack; Research things for me; Shipping faster."
            )
        );
    }

    #[test]
    fn a_personal_profile_refuses_a_company_size() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let reply = answer(
            &store,
            json!({
                "scope": "personal",
                "roles": ["student"],
                "companySize": "solo",
                "jobs": []
            }),
        );
        assert_eq!(reply.status, 400);
        assert_eq!(reply.body["error"], json!("Answer is not applicable."));
        assert!(store.get("memories", "onboarding").is_none());
    }

    #[test]
    fn unknown_fields_and_roles_are_refused() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        assert_eq!(
            answer(&store, json!({ "roles": [], "jobs": [], "name": "Nod" })).status,
            400
        );
        assert_eq!(
            answer(&store, json!({ "roles": ["student"], "jobs": [] })).status,
            400
        );
        assert!(store.get("memories", "onboarding").is_none());
    }

    #[test]
    fn card_numbers_are_left_out_of_the_note() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let reply = answer(
            &store,
            json!({
                "scope": "work",
                "roles": ["owner"],
                "roleText": "4242 4242",
                "jobs": ["email"],
                "jobsText": "4242 4242"
            }),
        );
        assert_eq!(reply.status, 200);
        let text = note(&store);
        assert!(!text.contains("4242"), "{text}");
        assert_eq!(
            text,
            "Where they want Nod's help: Mostly work. What they do: I run my own business. What they want off their plate first: Stay on top of email and Slack."
        );
    }

    #[test]
    fn an_empty_profile_removes_the_note() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        assert_eq!(
            answer(&store, json!({ "roles": ["owner"], "jobs": [] })).status,
            200
        );
        assert!(!note(&store).is_empty());
        assert_eq!(
            answer(&store, json!({ "roles": [], "jobs": [] })).status,
            200
        );
        assert!(store.get("memories", "onboarding").is_none());
    }

    #[test]
    fn updates_email_is_not_available_here() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        let reply = crate::api::dispatch(&Ctx {
            method: "POST",
            path: "/api/onboarding/updates-email",
            query: &query,
            body: json!({ "email": "owner@example.com", "consent": true }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: "owner-test",
        });
        assert_eq!(reply.status, 404);
        assert_eq!(
            reply.body["error"],
            json!("Email updates aren't available in this version of Nod.")
        );
    }

    #[test]
    fn card_check_ignores_short_runs() {
        assert!(!secret_text("call 4242 4242 tomorrow"));
        assert!(secret_text("4242 4242 4242 4242"));
        assert!(secret_text("sk-ant-abcdefghijklmnop"));
        assert!(!secret_text("the sk- prefix is short"));
    }

    #[test]
    fn the_suggestions_request_is_accepted_once_and_takes_only_an_empty_body() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();
        let send = |body: Value| {
            crate::api::dispatch(&Ctx {
                method: "POST",
                path: "/api/onboarding/suggestions",
                query: &query,
                body,
                body_bytes: &[],
                content_type: "application/json",
                store: &store,
                live: &live,
                runtime: &runtime,
                owner: "owner-test",
            })
        };
        assert_eq!(send(json!({ "email": "a@b.c" })).status, 400);
        assert!(store.setting("onboarding_offer").is_none());
        let accepted = send(json!({}));
        assert_eq!(accepted.status, 202);
        let first = store.setting("onboarding_offer").unwrap();
        assert_eq!(send(json!({})).status, 202);
        assert_eq!(store.setting("onboarding_offer").unwrap(), first);
    }
}
