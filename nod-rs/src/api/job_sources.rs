use super::{job_postings, text};
use crate::db::Store;
use crate::runtime::outbound::{self, RequestClass, SystemDnsResolver};
use crate::util::{iso_now, parse_iso, sha256_hex, uuid};
use serde_json::{Value, json};
use std::sync::Mutex;

pub const PAGE_BYTES: usize = 1024 * 1024;
const MOST_CANDIDATES: usize = 100;
const DELETED_TWIN_DAYS: i64 = 90;
pub(super) const DELETED_POSTINGS: &str = "job_deleted_postings";
const TRACKING: [&str; 33] = [
    "gh_src",
    "fbclid",
    "gclid",
    "yclid",
    "mc_cid",
    "mc_eid",
    "igshid",
    "_hsenc",
    "_hsmi",
    "trk",
    "trkinfo",
    "trackingid",
    "refid",
    "ref",
    "referrer",
    "src",
    "source",
    "lever-origin",
    "lever-source",
    "rltr",
    "language",
    "lang",
    "locale",
    "campaign",
    "eid",
    "midtoken",
    "midsig",
    "lipi",
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
];
const PLACEHOLDER_COMPANIES: [&str; 20] = [
    "anonymous",
    "company confidential",
    "confidential",
    "confidential client",
    "hidden",
    "multiple companies",
    "n a",
    "na",
    "none",
    "not disclosed",
    "not specified",
    "private",
    "tba",
    "tbd",
    "undisclosed",
    "unknown",
    "various",
    "various companies",
    "tbc",
    "anon",
];
const SOCIAL_HOSTS: [&str; 17] = [
    "facebook.com",
    "fb.com",
    "instagram.com",
    "twitter.com",
    "x.com",
    "youtube.com",
    "youtu.be",
    "tiktok.com",
    "threads.net",
    "t.me",
    "telegram.me",
    "telegram.org",
    "whatsapp.com",
    "wa.me",
    "play.google.com",
    "apps.apple.com",
    "itunes.apple.com",
];
const NOT_JOB_PATHS: [&str; 15] = [
    "unsubscribe",
    "unsub",
    "settings",
    "preferences",
    "notifications",
    "help",
    "support",
    "privacy",
    "legal",
    "terms",
    "cookies",
    "account",
    "login",
    "signin",
    "feedback",
];
const JOB_WORDS: [&str; 12] = [
    "job",
    "jobs",
    "vacancy",
    "vacancies",
    "position",
    "positions",
    "opening",
    "openings",
    "career",
    "careers",
    "apply",
    "postings",
];

static IMPORT_GUARD: Mutex<()> = Mutex::new(());

pub fn clean(value: &str, max: usize) -> String {
    let spaced: String = value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    spaced
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

pub fn fold(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let folded: String = value
        .nfkd()
        .filter(|character| !is_mark(*character))
        .collect::<String>()
        .to_lowercase();
    folded
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<&str>>()
        .join(" ")
}

fn is_mark(character: char) -> bool {
    matches!(character, '\u{0300}'..='\u{036f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

struct Parts {
    scheme: String,
    host: String,
    port: Option<String>,
    path: String,
    query: Vec<(String, String)>,
    fragment: String,
}

fn parse_parts(raw: &str) -> Option<Parts> {
    let raw = raw.trim();
    let (scheme, rest) = raw.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let (rest, fragment) = match rest.split_once('#') {
        Some((before, after)) => (before, after.to_string()),
        None => (rest, String::new()),
    };
    let (rest, query_text) = match rest.split_once('?') {
        Some((before, after)) => (before, after),
        None => (rest, ""),
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], rest[index..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.contains('@') || authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|character| character.is_ascii_digit()) => {
            (host, Some(port.to_string()))
        }
        _ => (authority, None),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let query = query_text
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((name, value)) => (name.to_string(), value.to_string()),
            None => (pair.to_string(), String::new()),
        })
        .collect();
    Some(Parts {
        scheme,
        host,
        port,
        path,
        query,
        fragment,
    })
}

fn ends_with_host(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

fn query_value<'a>(parts: &'a Parts, name: &str) -> Option<&'a str> {
    parts
        .query
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn linkedin_job(parts: &Parts) -> Option<String> {
    if !ends_with_host(&parts.host, "linkedin.com") {
        return None;
    }
    let path = parts.path.trim_end_matches('/');
    let path = path.strip_prefix("/comm").unwrap_or(path);
    if let Some(segment) = path.strip_prefix("/jobs/view/")
        && !segment.contains('/')
        && let Some(last) = segment.rsplit('-').next()
        && !last.is_empty()
        && last.chars().all(|character| character.is_ascii_digit())
    {
        return Some(last.to_string());
    }
    query_value(parts, "currentJobId")
        .filter(|value| !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

fn indeed_job(parts: &Parts) -> Option<String> {
    let labels: Vec<&str> = parts.host.split('.').collect();
    if !labels.contains(&"indeed") {
        return None;
    }
    query_value(parts, "jk")
        .or_else(|| query_value(parts, "vjk"))
        .filter(|value| {
            !value.is_empty()
                && value
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || "_-".contains(character))
        })
        .map(str::to_string)
}

fn greenhouse_job(parts: &Parts) -> Option<String> {
    let host = parts.host.as_str();
    let board = matches!(
        host,
        "boards.greenhouse.io"
            | "job-boards.greenhouse.io"
            | "boards.eu.greenhouse.io"
            | "job-boards.eu.greenhouse.io"
            | "boards-api.greenhouse.io"
    );
    if board {
        let path = parts.path.trim_end_matches('/');
        if let Some(index) = path.rfind("/jobs/") {
            let id = &path[index + 6..];
            if !id.is_empty() && id.chars().all(|character| character.is_ascii_digit()) {
                return Some(id.to_string());
            }
        }
    }
    query_value(parts, "gh_jid")
        .filter(|value| !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

fn fragment_job(fragment: &str) -> Option<String> {
    let lower = fragment.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("/jobs/")
        .or_else(|| lower.strip_prefix("/job/"))?;
    let segment: String = rest
        .chars()
        .take_while(|character| !"/?#".contains(*character))
        .collect();
    if segment.is_empty() {
        None
    } else {
        Some(format!(
            "#{}",
            &fragment[..fragment.len() - rest.len() + segment.len()]
        ))
    }
}

fn cleaned_path(parts: &Parts) -> String {
    if parts.path.len() > 1 {
        let trimmed = parts.path.trim_end_matches('/');
        if trimmed.is_empty() {
            "/".to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        parts.path.clone()
    }
}

fn kept_query(parts: &Parts) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = parts
        .query
        .iter()
        .filter(|(name, _)| !TRACKING.contains(&name.to_ascii_lowercase().as_str()))
        .filter(|(name, _)| !name.to_ascii_lowercase().starts_with("utm_"))
        .cloned()
        .collect();
    kept.sort();
    kept
}

fn query_text(query: &[(String, String)]) -> String {
    if query.is_empty() {
        return String::new();
    }
    let joined: Vec<String> = query
        .iter()
        .map(|(name, value)| {
            if value.is_empty() {
                name.clone()
            } else {
                format!("{name}={value}")
            }
        })
        .collect();
    format!("?{}", joined.join("&"))
}

pub fn job_url(raw: &str) -> Option<String> {
    let parts = parse_parts(raw)?;
    if let Some(id) = linkedin_job(&parts) {
        return Some(format!("https://www.linkedin.com/jobs/view/{id}"));
    }
    let query = kept_query(&parts);
    let fragment = fragment_job(&parts.fragment)
        .map(|value| value.to_string())
        .unwrap_or_default();
    let port = parts
        .port
        .as_ref()
        .map(|value| format!(":{value}"))
        .unwrap_or_default();
    Some(format!(
        "{}://{}{}{}{}{}",
        parts.scheme,
        parts.host,
        port,
        cleaned_path(&parts),
        query_text(&query),
        fragment
    ))
}

pub fn job_url_key(raw: &str) -> Option<String> {
    let parts = parse_parts(raw)?;
    if let Some(id) = linkedin_job(&parts) {
        return Some(format!("linkedin.com:{id}"));
    }
    if let Some(id) = indeed_job(&parts) {
        return Some(format!("indeed:{id}"));
    }
    if let Some(id) = greenhouse_job(&parts) {
        return Some(format!("greenhouse:{id}"));
    }
    let mut query = kept_query(&parts);
    if let Some(fragment) = fragment_job(&parts.fragment) {
        query.push(("_fragment".to_string(), fragment));
        query.sort();
    }
    let host = parts.host.trim_start_matches("www.");
    let path = cleaned_path(&parts);
    let path = if path.len() > 1 { path } else { String::new() };
    Some(format!("{host}{path}{}", query_text(&query)))
}

pub fn site_of(raw: &str) -> String {
    let Some(parts) = parse_parts(raw) else {
        return String::new();
    };
    let host = parts.host.trim_start_matches("www.").to_string();
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        return host;
    }
    let short = labels.len() > 2
        && matches!(
            labels[labels.len() - 2],
            "co" | "com" | "org" | "net" | "gov" | "edu" | "ac"
        );
    let take = if short { 3 } else { 2 };
    labels[labels.len() - take..].join(".")
}

const TENANT_HOSTS: [&str; 8] = [
    ".myworkdayjobs.com",
    ".icims.com",
    ".taleo.net",
    ".bamboohr.com",
    ".recruitee.com",
    ".teamtailor.com",
    ".breezy.hr",
    ".applytojob.com",
];
const GREENHOUSE_HOSTS: [&str; 3] = [
    "boards.greenhouse.io",
    "job-boards.greenhouse.io",
    "job-boards.eu.greenhouse.io",
];
const NOT_TENANTS: [&str; 2] = ["embed", "j"];
const GENERIC_WORDS: [&str; 6] = ["recruiting", "apply", "jobs", "careers", "career", "public"];

pub fn apply_site(raw: &str) -> Option<String> {
    let site = apply_site_of(raw)?;
    let rest = site.split_once("://")?.1;
    let valid = rest.split('/').all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| !c.is_whitespace() && !matches!(c, '`' | '%'))
    }) && rest.split('/').count() <= 3;
    valid.then_some(site)
}

fn apply_site_of(raw: &str) -> Option<String> {
    let parts = parse_parts(raw)?;
    let default_port = match parts.scheme.as_str() {
        "https" => "443",
        _ => "80",
    };
    let authority = match parts.port.as_deref() {
        Some(port) if port != default_port => format!("{}:{port}", parts.host),
        _ => parts.host.clone(),
    };
    let origin = format!("{}://{authority}", parts.scheme);
    if TENANT_HOSTS
        .iter()
        .any(|suffix| parts.host.ends_with(suffix))
    {
        return Some(origin);
    }
    let segments: Vec<String> = parts
        .path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let named = |key: &str| {
        parts
            .query
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.to_ascii_lowercase())
            .filter(|value| {
                (1..=100).contains(&value.len())
                    && value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            })
            .map(|tenant| format!("{origin}/{tenant}"))
    };
    let first = segments.first().map(String::as_str);
    let second = segments.get(1).map(String::as_str);
    if GREENHOUSE_HOSTS.contains(&parts.host.as_str()) && first == Some("embed") {
        return named("for");
    }
    let successfactors = parts.host.rsplit_once('.').is_some_and(|(rest, tld)| {
        matches!(tld, "com" | "eu")
            && (rest == "successfactors" || rest.ends_with(".successfactors"))
    });
    if successfactors {
        return named("company");
    }
    if first.is_some_and(|word| NOT_TENANTS.contains(&word)) {
        return None;
    }
    match (first, second) {
        (Some(first), Some(second)) if GENERIC_WORDS.contains(&first) => {
            Some(format!("{origin}/{first}/{second}"))
        }
        (Some(first), _) => Some(format!("{origin}/{first}")),
        _ => Some(origin),
    }
}

pub fn host_of(raw: &str) -> String {
    parse_parts(raw).map(|parts| parts.host).unwrap_or_default()
}

pub fn company_key(name: &str) -> String {
    super::jobs::company_key(name)
}

pub(super) fn placeholder_company(name: &str) -> bool {
    let folded = fold(name);
    folded.is_empty() || PLACEHOLDER_COMPANIES.contains(&folded.as_str())
}

pub fn fingerprint(company: &str, title: &str, location: &str) -> Option<String> {
    let name = company_key(company);
    let role = fold(title);
    if name.is_empty() || role.is_empty() {
        return None;
    }
    let place_source = location
        .split(|character: char| ",|/(·•–—".contains(character))
        .next()
        .unwrap_or("");
    let place_source = place_source.split(" - ").next().unwrap_or("");
    let place = fold(place_source);
    let digest = sha256_hex(json!([name, role, place]).to_string().as_bytes());
    Some(digest.chars().take(32).collect())
}

fn iso_date(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }
    if let Some(parsed) = parse_iso(value) {
        return Some(crate::util::iso(parsed));
    }
    let day: Vec<&str> = value.get(..10)?.split('-').collect();
    if day.len() == 3 {
        let stamped = format!("{}T00:00:00.000Z", value.get(..10)?);
        return parse_iso(&stamped).map(crate::util::iso);
    }
    None
}

pub struct Candidate {
    pub url: String,
    pub url_key: String,
    pub title: String,
    pub company: String,
    pub location: String,
    pub posted_at: Option<String>,
    pub excerpt: String,
    pub detail: String,
}

pub fn candidate_from(row: &Value, detail: &str) -> Result<Candidate, String> {
    let raw_url = row.get("url").and_then(Value::as_str).unwrap_or("");
    if raw_url.chars().count() > 2048 {
        return Err("url is longer than 2048 characters".to_string());
    }
    let (Some(url), Some(url_key)) = (job_url(raw_url), job_url_key(raw_url)) else {
        return Err("url needs a public http or https link".to_string());
    };
    let field =
        |name: &str, max: usize| clean(row.get(name).and_then(Value::as_str).unwrap_or(""), max);
    let title = field("title", 200);
    if title.is_empty() {
        return Err("title needs a title".to_string());
    }
    let excerpt = {
        let summary = field("summary", 600);
        if summary.is_empty() {
            field("excerpt", 600)
        } else {
            summary
        }
    };
    let row_detail = field("detail", 80);
    Ok(Candidate {
        url,
        url_key,
        title,
        company: field("company", 160),
        location: field("location", 160),
        posted_at: iso_date(row.get("postedAt").and_then(Value::as_str)),
        excerpt,
        detail: if row_detail.is_empty() {
            clean(detail, 80)
        } else {
            row_detail
        },
    })
}

pub fn ensure_company(store: &Store, owner: &str, name: &str) -> Option<String> {
    let name = clean(name, 160);
    if placeholder_company(&name) {
        return None;
    }
    let key = company_key(&name);
    if key.is_empty() {
        return None;
    }
    let existing = store
        .matching_field("job_companies", "key", std::slice::from_ref(&key))
        .into_iter()
        .find(|company| {
            company
                .get("owner")
                .and_then(Value::as_str)
                .is_none_or(|value| value.is_empty() || value == owner)
        });
    if let Some(company) = existing {
        return Some(text(&company, "id"));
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

pub(super) fn import_guard() -> std::sync::MutexGuard<'static, ()> {
    IMPORT_GUARD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn link_id(owner: &str, url_key: &str) -> String {
    sha256_hex(format!("{owner}\n{url_key}").as_bytes())
        .chars()
        .take(40)
        .collect()
}

pub struct ImportReport {
    pub read: usize,
    pub new: usize,
    pub known: usize,
    pub merged: usize,
    pub skipped: usize,
    pub again: usize,
    pub deleted: usize,
    pub problems: Vec<String>,
    pub created: Vec<Value>,
}

impl ImportReport {
    pub fn to_value(&self, shown: usize) -> Value {
        let mut value = json!({
            "read": self.read,
            "new": self.new,
            "known": self.known,
            "merged": self.merged,
            "skipped": self.skipped,
            "postings": self.created.iter().take(shown).cloned().collect::<Vec<Value>>()
        });
        if self.again > 0 {
            value["checkAgain"] = json!(format!(
                "Nod can now read what {} earlier postings ask for, so they need a new short check: jobs list {{scored:'none'}}.",
                self.again
            ));
        }
        if self.deleted > 0 {
            value["deletedByOwner"] = json!(self.deleted);
        }
        if !self.problems.is_empty() {
            value["problems"] = json!(self.problems);
        }
        if self.created.len() > shown {
            value["more"] = json!(format!(
                "{} more new postings; read them with jobs list {{status:'new', scored:'none'}}.",
                self.created.len() - shown
            ));
        }
        value
    }
}

pub fn import_rows(
    store: &Store,
    owner: &str,
    kind: &str,
    detail: &str,
    rows: &[Value],
) -> ImportReport {
    let _guard = import_guard();
    let mut report = ImportReport {
        read: rows.len(),
        new: 0,
        known: 0,
        merged: 0,
        skipped: 0,
        again: 0,
        deleted: 0,
        problems: Vec::new(),
        created: Vec::new(),
    };
    let mut seen = std::collections::HashSet::new();
    let now = iso_now();
    for (index, raw) in rows.iter().enumerate() {
        let row = match candidate_from(raw, detail) {
            Ok(row) => row,
            Err(problem) => {
                report.skipped += 1;
                if report.problems.len() < 5 {
                    report
                        .problems
                        .push(format!("row {} ({problem})", index + 1));
                }
                continue;
            }
        };
        if !seen.insert(row.url_key.clone()) {
            report.known += 1;
            continue;
        }
        let link = link_id(owner, &row.url_key);
        if let Some(mut known) = store.get("job_posting_links", &link) {
            known["lastSeenAt"] = json!(now);
            let _ = store.put("job_posting_links", &link, &known);
            if let Some(mut posting) = store.get("job_postings", &text(&known, "postingId")) {
                posting["lastSeenAt"] = json!(now);
                if job_postings::learned(&mut posting, &row.excerpt) == Some(true) {
                    report.again += 1;
                }
                let _ = store.put("job_postings", &text(&posting, "id"), &posting);
            }
            report.known += 1;
            continue;
        }
        let print = fingerprint(&row.company, &row.title, &row.location);
        let applied_since =
            crate::util::iso(crate::util::now() - chrono::Duration::days(DELETED_TWIN_DAYS));
        if deleted_by_owner(store, owner, &link, print.as_deref(), &applied_since) {
            report.known += 1;
            report.deleted += 1;
            continue;
        }
        let applied = |posting: &Value| text(posting, "status") == "applied";
        let twin = print.as_ref().and_then(|value| {
            store
                .matching_field("job_postings", "fingerprint", std::slice::from_ref(value))
                .into_iter()
                .filter(|posting| {
                    posting
                        .get("owner")
                        .and_then(Value::as_str)
                        .is_none_or(|stored| stored == owner)
                        && (applied(posting) && text(posting, "appliedAt") > applied_since
                            || !posting
                                .get("sources")
                                .and_then(Value::as_array)
                                .is_some_and(|sources| {
                                    sources.iter().any(|source| {
                                        text(source, "kind") == kind
                                            && text(source, "detail") == detail
                                    })
                                }))
                })
                .min_by_key(|posting| {
                    (
                        !applied(posting),
                        text(posting, "firstSeenAt"),
                        text(posting, "id"),
                    )
                })
        });
        let id = match twin {
            Some(mut posting) => {
                let id = text(&posting, "id");
                posting["lastSeenAt"] = json!(now);
                if posting.get("postedAt").is_none_or(Value::is_null) {
                    posting["postedAt"] = row.posted_at.clone().map_or(Value::Null, Value::from);
                }
                if text(&posting, "excerpt").is_empty() {
                    posting["excerpt"] = json!(row.excerpt);
                }
                push_source(&mut posting, kind, &row.detail, &row.url);
                let _ = store.put("job_postings", &id, &posting);
                report.merged += 1;
                id
            }
            None => {
                let id = uuid();
                let company_id = ensure_company(store, owner, &row.company);
                let posting = json!({
                    "id": id,
                    "owner": owner,
                    "urlKey": row.url_key,
                    "url": row.url,
                    "fingerprint": print,
                    "title": row.title,
                    "company": row.company,
                    "companyId": company_id,
                    "location": row.location,
                    "postedAt": row.posted_at,
                    "excerpt": row.excerpt,
                    "score": Value::Null,
                    "scoreKind": Value::Null,
                    "summary": "",
                    "status": "new",
                    "programme": "",
                    "track": "",
                    "appliedAt": Value::Null,
                    "applicationRef": "",
                    "tailoredCvId": Value::Null,
                    "applySessionId": Value::Null,
                    "sources": [{ "kind": kind, "detail": row.detail, "url": row.url }],
                    "revision": 0,
                    "firstSeenAt": now,
                    "lastSeenAt": now,
                    "updatedAt": now
                });
                if let Err(problem) = store.put("job_postings", &id, &posting) {
                    report.skipped += 1;
                    if report.problems.len() < 5 {
                        report
                            .problems
                            .push(format!("row {} ({problem})", index + 1));
                    }
                    continue;
                }
                report.new += 1;
                report.created.push(json!({
                    "id": id,
                    "source": kind,
                    "detail": row.detail,
                    "company": row.company,
                    "title": row.title,
                    "location": row.location,
                    "url": row.url,
                    "postedAt": row.posted_at,
                    "excerpt": row.excerpt
                }));
                id
            }
        };
        let _ = store.put(
            "job_posting_links",
            &link,
            &json!({
                "id": link,
                "owner": owner,
                "urlKey": row.url_key,
                "postingId": id,
                "source": kind,
                "detail": row.detail,
                "url": row.url,
                "lastSeenAt": now
            }),
        );
    }
    report
}

fn deleted_by_owner(
    store: &Store,
    owner: &str,
    link: &str,
    print: Option<&str>,
    since: &str,
) -> bool {
    if store.exists(DELETED_POSTINGS, link) {
        return true;
    }
    let Some(print) = print else {
        return false;
    };
    let same = |collection| {
        store
            .matching_field(collection, "fingerprint", &[print.to_string()])
            .into_iter()
            .filter(|doc| doc["owner"].as_str().is_none_or(|stored| stored == owner))
    };
    same(DELETED_POSTINGS).any(|doc| text(&doc, "deletedAt").as_str() > since)
        && same("job_postings").next().is_none()
}

fn push_source(posting: &mut Value, kind: &str, detail: &str, url: &str) {
    let entry = json!({ "kind": kind, "detail": detail, "url": url });
    match posting.get_mut("sources").and_then(Value::as_array_mut) {
        Some(sources) => {
            if !sources
                .iter()
                .any(|source| text(source, "kind") == kind && text(source, "detail") == detail)
            {
                sources.push(entry);
            }
        }
        None => posting["sources"] = json!([entry]),
    }
}

pub fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let Some(end) = rest.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            "middot" => Some('\u{b7}'),
            "bull" => Some('\u{2022}'),
            "ndash" => Some('\u{2013}'),
            "mdash" => Some('\u{2014}'),
            "hellip" => Some('\u{2026}'),
            "rsquo" | "lsquo" => Some('\u{2019}'),
            "ldquo" | "rdquo" => Some('"'),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    name.strip_prefix('#')
                        .and_then(|dec| dec.parse::<u32>().ok())
                })
                .and_then(char::from_u32),
        };
        match decoded {
            Some(character) => {
                out.push(character);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find(name) {
        let start = from + found;
        let before_ok = start == 0
            || lower.as_bytes()[start - 1].is_ascii_whitespace()
            || lower.as_bytes()[start - 1] == b'"'
            || lower.as_bytes()[start - 1] == b'\'';
        let after = &tag[start + name.len()..];
        let trimmed = after.trim_start();
        if before_ok && let Some(value) = trimmed.strip_prefix('=') {
            let value = value.trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &value[1..];
                let end = body.find(quote)?;
                return Some(decode_entities(&body[..end]));
            }
            let end = value
                .find(|character: char| character.is_whitespace() || character == '>')
                .unwrap_or(value.len());
            return Some(decode_entities(&value[..end]));
        }
        from = start + name.len();
    }
    None
}

fn has_class(tag: &str, class: &str) -> bool {
    attribute(tag, "class").is_some_and(|value| value.split_whitespace().any(|part| part == class))
}

pub fn html_text(html: &str, with_links: bool) -> String {
    let mut out = String::new();
    let mut rest = html;
    let mut href = String::new();
    let mut anchor_start = 0;
    let mut skip_depth = 0;
    while let Some(open) = rest.find('<') {
        if skip_depth == 0 {
            out.push_str(&decode_entities(&rest[..open]));
        }
        rest = &rest[open..];
        let Some(close) = rest.find('>') else {
            rest = "";
            break;
        };
        let tag = &rest[1..close];
        rest = &rest[close + 1..];
        let lower = tag.trim().to_ascii_lowercase();
        let name: String = lower
            .trim_start_matches('/')
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric())
            .collect();
        let closing = lower.starts_with('/');
        match name.as_str() {
            "script" | "style" | "noscript" | "template" => {
                if closing {
                    skip_depth = 0;
                } else if !lower.ends_with('/') {
                    skip_depth = 1;
                }
            }
            "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "ul" | "ol"
            | "section" | "article" => {
                if skip_depth == 0 {
                    out.push('\n');
                }
            }
            "a" if skip_depth == 0 => {
                if closing {
                    let shown = out[anchor_start..].trim().to_string();
                    if with_links
                        && href.starts_with("http")
                        && shown != href
                        && !href.contains("//t.me/")
                    {
                        out.push(' ');
                        out.push_str(&href);
                    }
                    href.clear();
                } else {
                    href = attribute(tag, "href").unwrap_or_default();
                    anchor_start = out.len();
                }
            }
            _ => {}
        }
    }
    if skip_depth == 0 {
        out.push_str(&decode_entities(rest));
    }
    out.lines()
        .map(|line| line.split_whitespace().collect::<Vec<&str>>().join(" "))
        .collect::<Vec<String>>()
        .join("\n")
        .split("\n\n\n")
        .collect::<Vec<&str>>()
        .join("\n\n")
        .trim()
        .to_string()
}

pub struct Anchor {
    pub href: String,
    pub text: String,
}

pub fn anchors(html: &str) -> Vec<Anchor> {
    let mut found = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(index) = lower[from..].find("<a ") {
        let start = from + index;
        let Some(tag_end) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start + 1..start + tag_end];
        let body_start = start + tag_end + 1;
        let body_end = lower[body_start..]
            .find("</a>")
            .map_or(html.len(), |end| body_start + end);
        if let Some(href) = attribute(tag, "href") {
            found.push(Anchor {
                href,
                text: html_text(&html[body_start..body_end], false),
            });
        }
        from = body_end.max(start + 3);
        if found.len() >= 2000 {
            break;
        }
    }
    found
}

pub fn join_url(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.starts_with("http://") || href.starts_with("https://") {
        return Some(href.to_string());
    }
    let parts = parse_parts(base)?;
    let origin = format!(
        "{}://{}{}",
        parts.scheme,
        parts.host,
        parts
            .port
            .map(|port| format!(":{port}"))
            .unwrap_or_default()
    );
    if let Some(rest) = href.strip_prefix("//") {
        return Some(format!("{}://{rest}", parts.scheme));
    }
    if href.starts_with('/') {
        return Some(format!("{origin}{href}"));
    }
    if href.is_empty() || href.starts_with('#') || href.contains(':') {
        return None;
    }
    let directory = match parts.path.rfind('/') {
        Some(index) => &parts.path[..=index],
        None => "/",
    };
    Some(format!("{origin}{directory}{href}"))
}

pub fn job_link(raw: &str) -> bool {
    let Some(parts) = parse_parts(raw) else {
        return false;
    };
    if SOCIAL_HOSTS
        .iter()
        .any(|domain| ends_with_host(&parts.host, domain))
    {
        return false;
    }
    let lower_path = parts.path.to_ascii_lowercase();
    let segments: Vec<&str> = lower_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if segments.iter().any(|segment| {
        let stem = segment.split('.').next().unwrap_or("");
        NOT_JOB_PATHS.contains(&stem)
    }) {
        return false;
    }
    if linkedin_job(&parts).is_some()
        || indeed_job(&parts).is_some()
        || greenhouse_job(&parts).is_some()
    {
        return true;
    }
    let job_word = segments.iter().any(|segment| JOB_WORDS.contains(segment));
    if !job_word {
        return false;
    }
    let has_id = segments.iter().any(|segment| {
        let digits = segment.chars().filter(char::is_ascii_digit).count();
        digits >= 4 || (segment.len() >= 32 && segment.matches('-').count() == 4)
    });
    let deep = segments.len() >= 3 && segments.last().is_some_and(|last| last.len() >= 8);
    has_id || deep
}

fn first_nonlabel(lines: &[String]) -> String {
    lines
        .iter()
        .find(|line| {
            !line.to_ascii_lowercase().contains("http") && stripped(line).chars().count() > 1
        })
        .map(|line| stripped(line))
        .unwrap_or_default()
}

fn stripped(line: &str) -> String {
    let trimmed = line.trim_start_matches(|character: char| !character.is_alphanumeric());
    let lower = trimmed.to_ascii_lowercase();
    for prefix in [
        "we're hiring",
        "we are hiring",
        "now hiring",
        "urgently hiring",
        "urgent hiring",
        "job opening",
        "job alert",
        "new job",
        "hiring",
        "vacancy",
    ] {
        if lower.starts_with(prefix) {
            return trimmed[prefix.len()..]
                .trim_start_matches(|character: char| !character.is_alphanumeric())
                .to_string();
        }
    }
    trimmed.to_string()
}

fn labelled(lines: &[String], names: &[&str]) -> String {
    for line in lines {
        let trimmed = line
            .trim_start_matches(|character: char| !character.is_alphanumeric())
            .to_string();
        let lower = trimmed.to_ascii_lowercase();
        for name in names {
            if let Some(rest) = lower.strip_prefix(name) {
                let after = rest.trim_start();
                if let Some(separator) = after.chars().next()
                    && ":-\u{2013}\u{ff1a}".contains(separator)
                {
                    let skip = trimmed.len() - after.len() + separator.len_utf8();
                    let value = clean(&trimmed[skip..], 160);
                    if value.chars().count() >= 2 {
                        return value;
                    }
                }
            }
        }
    }
    String::new()
}

pub struct TelegramPost {
    pub id: u64,
    pub date: Option<String>,
    pub text: String,
    pub links: Vec<String>,
}

pub fn telegram_candidates(channel: &str, post: &TelegramPost) -> Vec<Value> {
    let lines: Vec<String> = post
        .text
        .lines()
        .map(|line| clean(line, 300))
        .filter(|line| {
            !line.is_empty() && !line.split_whitespace().all(|word| word.starts_with('#'))
        })
        .collect();
    let letters = post
        .text
        .chars()
        .collect::<Vec<char>>()
        .windows(3)
        .any(|window| window.iter().all(|character| character.is_alphabetic()));
    if lines.is_empty() || !letters {
        return Vec::new();
    }
    let excerpt = clean(&post.text, 600);
    let vacancy = post
        .links
        .iter()
        .find(|link| job_link(link))
        .and_then(|link| job_url(link));
    let mut company = labelled(
        &lines,
        &[
            "company",
            "employer",
            "organisation",
            "organization",
            "hiring company",
        ],
    );
    let location = {
        let found = labelled(
            &lines,
            &["location", "city", "country", "based in", "place"],
        );
        if found.is_empty() {
            lines
                .iter()
                .find_map(|line| line.strip_prefix('\u{1f4cd}'))
                .map(|value| clean(value, 160))
                .unwrap_or_default()
        } else {
            found
        }
    };
    let mut title = labelled(
        &lines,
        &["job title", "title", "position", "role", "vacancy", "job"],
    );
    if title.is_empty() {
        title = first_nonlabel(&lines);
    }
    if company.is_empty() {
        let lower = title.to_ascii_lowercase();
        if let Some(index) = lower
            .find(" is hiring ")
            .or_else(|| lower.find(" is looking for "))
        {
            let marker = if lower[index..].starts_with(" is hiring ") {
                " is hiring "
            } else {
                " is looking for "
            };
            let name = title[..index].to_string();
            let role = title[index + marker.len()..].to_string();
            let role = role
                .strip_prefix("a ")
                .or_else(|| role.strip_prefix("an "))
                .unwrap_or(&role)
                .to_string();
            if name.chars().count() >= 2 && role.chars().count() >= 2 {
                company = name;
                title = role;
            }
        } else if let Some(index) = lower.find(" at ").or_else(|| lower.find(" @ ")) {
            let role = title[..index].to_string();
            let name = title[index + 3..].trim().to_string();
            if role.chars().count() >= 2 && name.chars().count() >= 2 {
                title = role;
                company = name;
            }
        }
    }
    let title = clean(title.trim_end_matches([' ', ':', '-', '|']), 200);
    if title.is_empty() {
        return Vec::new();
    }
    let url = vacancy.unwrap_or_else(|| format!("https://t.me/{channel}/{}", post.id));
    vec![json!({
        "url": url,
        "title": title,
        "company": clean(&company, 160),
        "location": location,
        "postedAt": post.date,
        "excerpt": excerpt,
        "detail": channel
    })]
}

pub fn telegram_posts(html: &str) -> Vec<TelegramPost> {
    let mut posts = Vec::new();
    let mut marks: Vec<(usize, u64)> = Vec::new();
    let mut from = 0;
    while let Some(index) = html[from..].find("data-post=\"") {
        let start = from + index + 11;
        let Some(end) = html[start..].find('"') else {
            break;
        };
        let value = &html[start..start + end];
        if let Some(id) = value
            .rsplit('/')
            .next()
            .and_then(|id| id.parse::<u64>().ok())
            && id >= 1
        {
            let tag_start = html[..start].rfind('<').unwrap_or(from);
            marks.push((tag_start, id));
        }
        from = start + end;
    }
    for (position, (start, id)) in marks.iter().enumerate() {
        let end = marks.get(position + 1).map_or(html.len(), |next| next.0);
        let segment = &html[*start..end];
        let body = body_of(segment);
        let date = datetime_of(segment);
        let mut links: Vec<String> = Vec::new();
        if let Some(body) = &body {
            for anchor in anchors(&format!("{body}</a>")) {
                if anchor.href.starts_with("http") && !links.contains(&anchor.href) {
                    links.push(anchor.href);
                }
            }
        }
        let text: String = body
            .map(|inner| html_text(&inner, true))
            .unwrap_or_default()
            .chars()
            .take(4096)
            .collect();
        links.truncate(20);
        posts.push(TelegramPost {
            id: *id,
            date,
            text,
            links,
        });
    }
    posts
}

fn body_of(segment: &str) -> Option<String> {
    let mut from = 0;
    while let Some(index) = segment[from..].find("<div") {
        let start = from + index;
        let tag_end = segment[start..].find('>')? + start;
        let tag = &segment[start + 1..tag_end];
        if has_class(tag, "js-message_text") {
            let mut depth = 1;
            let mut cursor = tag_end + 1;
            while depth > 0 {
                let next_open = segment[cursor..].find("<div");
                let next_close = segment[cursor..].find("</div>")?;
                match next_open {
                    Some(open) if open < next_close => {
                        depth += 1;
                        cursor += open + 4;
                    }
                    _ => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(segment[tag_end + 1..cursor + next_close].to_string());
                        }
                        cursor += next_close + 6;
                    }
                }
            }
        }
        from = tag_end;
    }
    None
}

fn datetime_of(segment: &str) -> Option<String> {
    let index = segment.find("<time")?;
    let end = segment[index..].find('>')? + index;
    let value = attribute(&segment[index + 1..end], "datetime")?;
    parse_iso(&value).map(crate::util::iso)
}

pub fn fetch_page(
    url: &str,
    max_bytes: usize,
    accept: &str,
    allow_loopback: bool,
) -> Result<(String, u16, String, String), String> {
    let (target, status, content_type, body) = outbound::get_with_redirects(
        url,
        RequestClass::AppCatalog,
        3,
        max_bytes,
        accept,
        allow_loopback,
        &SystemDnsResolver,
    )
    .map_err(|error| format!("Nod could not read {url}: {error}"))?;
    if body.len() > max_bytes {
        return Err(format!(
            "The page at {url} is larger than {} KB, so Nod did not read it.",
            max_bytes / 1024
        ));
    }
    Ok((
        target.normalized_url,
        status,
        content_type,
        String::from_utf8_lossy(&body).to_string(),
    ))
}

pub fn read_channel(
    base: &str,
    channel: &str,
    before: Option<u64>,
    allow_loopback: bool,
) -> Result<Vec<TelegramPost>, String> {
    let valid = (5..=32).contains(&channel.len())
        && channel.starts_with(|character: char| character.is_ascii_alphabetic())
        && channel
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    if !valid {
        return Err(format!("{channel} isn't a valid public channel name."));
    }
    let url = format!(
        "{base}/s/{channel}{}",
        before.map(|id| format!("?before={id}")).unwrap_or_default()
    );
    let (final_url, status, content_type, html) =
        fetch_page(&url, PAGE_BYTES, "text/html", allow_loopback)?;
    if !final_url.starts_with(base) {
        return Err(format!(
            "t.me has no public web preview for {channel}: the channel is private, turned its preview off or doesn't exist."
        ));
    }
    if status != 200 {
        return Err(format!(
            "t.me answered HTTP {status} for the channel {channel}."
        ));
    }
    if !content_type.starts_with("text/html") {
        return Err(format!(
            "t.me sent {} for the channel {channel}, not a web page.",
            if content_type.is_empty() {
                "no content type"
            } else {
                &content_type
            }
        ));
    }
    let posts = telegram_posts(&html);
    if posts.is_empty() && !html.contains("tgme_channel_info") {
        return Err(format!(
            "The t.me page for {channel} has no posts Nod can read; the page layout may have changed."
        ));
    }
    Ok(posts)
}

fn json_ld_blocks(html: &str) -> Vec<Value> {
    let lower = html.to_ascii_lowercase();
    let mut blocks = Vec::new();
    let mut from = 0;
    while let Some(index) = lower[from..].find("<script") {
        let start = from + index;
        let Some(tag_end) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start + 1..start + tag_end];
        let body_start = start + tag_end + 1;
        let Some(end) = lower[body_start..].find("</script>") else {
            break;
        };
        if attribute(tag, "type")
            .is_some_and(|value| value.eq_ignore_ascii_case("application/ld+json"))
            && let Ok(value) =
                serde_json::from_str::<Value>(html[body_start..body_start + end].trim())
        {
            blocks.push(value);
        }
        from = body_start + end + 9;
        if blocks.len() >= 50 {
            break;
        }
    }
    blocks
}

fn collect_postings(value: &Value, found: &mut Vec<Value>, depth: usize) {
    if depth > 6 || found.len() >= MOST_CANDIDATES {
        return;
    }
    match value {
        Value::Array(items) => {
            for item in items {
                collect_postings(item, found, depth + 1);
            }
        }
        Value::Object(object) => {
            let kind = object.get("@type");
            let is_job = match kind {
                Some(Value::String(name)) => name == "JobPosting",
                Some(Value::Array(names)) => names.iter().any(|name| name == "JobPosting"),
                _ => false,
            };
            if is_job {
                found.push(value.clone());
            }
            for key in ["@graph", "itemListElement", "item", "mainEntity"] {
                if let Some(inner) = object.get(key) {
                    collect_postings(inner, found, depth + 1);
                }
            }
        }
        _ => {}
    }
}

fn place_of(posting: &Value) -> String {
    let location = posting.get("jobLocation");
    let first = match location {
        Some(Value::Array(items)) => items.first(),
        other => other,
    };
    let Some(address) = first.and_then(|place| place.get("address")) else {
        return String::new();
    };
    if let Some(value) = address.as_str() {
        return clean(value, 160);
    }
    let parts: Vec<String> = ["addressLocality", "addressRegion", "addressCountry"]
        .iter()
        .filter_map(|key| {
            address.get(*key).and_then(|value| {
                value.as_str().map(str::to_string).or_else(|| {
                    value
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
            })
        })
        .collect();
    clean(&parts.join(", "), 160)
}

fn page_company(html: &str, hint: &str) -> String {
    if !hint.is_empty() {
        return clean(hint, 160);
    }
    let lower = html.to_ascii_lowercase();
    let mut from = 0;
    while let Some(index) = lower[from..].find("<meta") {
        let start = from + index;
        let Some(end) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start + 1..start + end];
        if attribute(tag, "property").is_some_and(|value| value == "og:site_name")
            && let Some(content) = attribute(tag, "content")
        {
            return clean(&content, 160);
        }
        from = start + end;
    }
    String::new()
}

pub fn careers_candidates(page_url: &str, html: &str, company_hint: &str) -> Vec<Value> {
    let company = page_company(html, company_hint);
    let detail = site_of(page_url);
    let mut rows: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut postings = Vec::new();
    for block in json_ld_blocks(html) {
        collect_postings(&block, &mut postings, 0);
    }
    for posting in postings {
        let title = clean(
            posting.get("title").and_then(Value::as_str).unwrap_or(""),
            200,
        );
        let link = posting
            .get("url")
            .and_then(Value::as_str)
            .and_then(|value| join_url(page_url, value))
            .unwrap_or_else(|| page_url.to_string());
        let organisation = posting
            .pointer("/hiringOrganization/name")
            .and_then(Value::as_str)
            .or_else(|| posting.get("hiringOrganization").and_then(Value::as_str))
            .map(|value| clean(value, 160))
            .unwrap_or_else(|| company.clone());
        let description = posting
            .get("description")
            .and_then(Value::as_str)
            .map(|value| clean(&html_text(value, false), 600))
            .unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        if let Some(key) = job_url_key(&link)
            && seen.insert(format!("{key}\n{title}"))
        {
            rows.push(json!({
                "url": link,
                "title": title,
                "company": organisation,
                "location": place_of(&posting),
                "postedAt": posting.get("datePosted").cloned().unwrap_or(Value::Null),
                "excerpt": description,
                "detail": detail
            }));
        }
        if rows.len() >= MOST_CANDIDATES {
            return rows;
        }
    }
    for anchor in anchors(html) {
        let Some(link) = join_url(page_url, &anchor.href) else {
            continue;
        };
        let title = clean(&anchor.text, 200);
        if title.chars().count() < 3 || !job_link(&link) {
            continue;
        }
        let lower = title.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "apply"
                | "apply now"
                | "view job"
                | "view all jobs"
                | "see all jobs"
                | "learn more"
                | "read more"
                | "details"
        ) {
            continue;
        }
        let Some(key) = job_url_key(&link) else {
            continue;
        };
        if !seen.insert(key) {
            continue;
        }
        rows.push(json!({
            "url": link,
            "title": title,
            "company": company,
            "location": "",
            "excerpt": "",
            "detail": detail
        }));
        if rows.len() >= MOST_CANDIDATES {
            break;
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_drop_tracking_and_share_a_key_per_job() {
        assert_eq!(
            job_url_key("https://www.linkedin.com/jobs/view/senior-dev-123456/?trk=x"),
            job_url_key("https://linkedin.com/comm/jobs/view/123456")
        );
        assert_eq!(
            job_url("https://jobs.example.com/p/9?utm_source=a&b=2&a=1#frag").as_deref(),
            Some("https://jobs.example.com/p/9?a=1&b=2")
        );
        assert!(job_url("javascript:alert(1)").is_none());
        assert!(job_url("https://user:pw@example.com/job").is_none());
    }

    #[test]
    fn telegram_posts_become_one_candidate_with_labels() {
        let html = r#"<div class="tgme_widget_message js-widget_message" data-post="example_jobs/41"><div class="tgme_widget_message_text js-message_text">Hiring: Data Engineer<br/>Company: Acme Ltd<br/>Location: Cairo<br/><a href="https://jobs.acme.com/careers/12345">apply</a></div><time datetime="2026-03-01T10:00:00+00:00">x</time></div>"#;
        let posts = telegram_posts(html);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, 41);
        let rows = telegram_candidates("example_jobs", &posts[0]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["title"], json!("Data Engineer"));
        assert_eq!(rows[0]["company"], json!("Acme Ltd"));
        assert_eq!(rows[0]["location"], json!("Cairo"));
        assert_eq!(rows[0]["url"], json!("https://jobs.acme.com/careers/12345"));
    }

    #[test]
    fn careers_pages_yield_json_ld_and_job_links() {
        let html = r#"<html><head><meta property="og:site_name" content="Acme"/><script type="application/ld+json">{"@type":"JobPosting","title":"Backend Engineer","url":"/jobs/8812","hiringOrganization":{"name":"Acme"},"jobLocation":{"address":{"addressLocality":"Berlin","addressCountry":"DE"}},"datePosted":"2026-02-01"}</script></head><body><a href="/careers/data-analyst-77441">Data Analyst</a><a href="/privacy">Privacy</a></body></html>"#;
        let rows = careers_candidates("https://acme.example/careers", html, "");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["location"], json!("Berlin, DE"));
        assert_eq!(rows[1]["title"], json!("Data Analyst"));
        assert_eq!(
            rows[1]["url"],
            json!("https://acme.example/careers/data-analyst-77441")
        );
    }
}
