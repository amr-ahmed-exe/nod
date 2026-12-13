use super::jobs::{iso_ms, millis, owned_docs, person_time, profile_state, time_zone};
use super::text;
use crate::db::Store;
use chrono::Utc;
use serde_json::{Value, json};
use std::collections::HashMap;

const DAY_MS: i64 = 86_400_000;
const MOST_REPLIES: i64 = 500;
const MOST_LISTED: usize = 100;
const MOST_COMPANIES: usize = 30;
const MOST_APPLICATIONS: usize = 50;
const STAGES: [(&str, i64); 6] = [
    ("invited", 0),
    ("accepted", 1),
    ("asked", 2),
    ("replied", 3),
    ("declined", 3),
    ("referred", 4),
];
pub const REPORT_FILE: &str = "shared/job-search/weekly.html";

fn stage(status: &str) -> i64 {
    STAGES
        .iter()
        .find(|(name, _)| *name == status)
        .map_or(0, |(_, stage)| *stage)
}

fn rate(part: i64, whole: i64) -> Value {
    if whole == 0 {
        Value::Null
    } else {
        json!((part as f64 / whole as f64 * 100.0).round() / 100.0)
    }
}

fn funnel(statuses: &[String]) -> Value {
    let reached = |from: i64| {
        statuses
            .iter()
            .filter(|status| stage(status) >= from)
            .count() as i64
    };
    let invited = statuses.len() as i64;
    let (accepted, asked, replied) = (reached(1), reached(2), reached(3));
    let referred = statuses
        .iter()
        .filter(|status| *status == "referred")
        .count() as i64;
    json!({
        "invited": invited,
        "accepted": accepted,
        "asked": asked,
        "replied": replied,
        "referred": referred,
        "rates": {
            "accepted": rate(accepted, invited),
            "asked": rate(asked, accepted),
            "replied": rate(replied, asked),
            "referred": rate(referred, replied)
        }
    })
}

struct Row {
    status: String,
    company: String,
    language: String,
    revision: Option<i64>,
}

fn grouped(rows: &[&Row], key: impl Fn(&Row) -> String) -> Vec<(usize, Value)> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, (usize, Vec<String>)> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        let name = key(row);
        if !groups.contains_key(&name) {
            order.push(name.clone());
        }
        let group = groups.entry(name).or_insert((index, Vec::new()));
        group.1.push(row.status.clone());
    }
    let mut found: Vec<(usize, Value)> = order
        .iter()
        .map(|name| {
            let (first, statuses) = &groups[name];
            (*first, funnel(statuses))
        })
        .collect();
    found.sort_by_key(|(_, value)| std::cmp::Reverse(value["invited"].as_i64().unwrap_or(0)));
    found
}

fn with(mut value: Value, extra: Value) -> Value {
    if let (Some(target), Some(source)) = (value.as_object_mut(), extra.as_object()) {
        for (key, entry) in source {
            target.insert(key.clone(), entry.clone());
        }
    }
    value
}

fn company_names(store: &Store, owner: &str) -> HashMap<String, String> {
    owned_docs(store, "job_companies", owner)
        .iter()
        .map(|company| (text(company, "id"), text(company, "name")))
        .collect()
}

pub fn report(store: &Store, owner: &str, since_ms: i64, now_ms: i64) -> Value {
    let since = iso_ms(since_ms);
    let names = company_names(store, owner);
    let zone = time_zone(store);
    let days = profile_state(store)
        .pointer("/profile/followUpDays")
        .and_then(Value::as_i64)
        .unwrap_or(3);
    let people = owned_docs(store, "job_people", owner);
    let within =
        |person: &Value, status: &str| person_time(person, status).is_some_and(|at| at >= since_ms);
    let count = |statuses: &[&str]| {
        people
            .iter()
            .filter(|person| statuses.iter().any(|status| within(person, status)))
            .count() as i64
    };
    let replies = store
        .job_events_since(owner, "mail_reply", &since, MOST_REPLIES)
        .unwrap_or_default();
    let reply_count = |label: Option<&str>| {
        replies
            .iter()
            .filter(|event| label.is_none_or(|label| text(event, "detail") == label))
            .count() as i64
    };
    let mut applied: Vec<Value> = owned_docs(store, "job_postings", owner)
        .into_iter()
        .filter(|posting| text(posting, "status") == "applied")
        .filter(|posting| {
            let applied = millis(Some(&text(posting, "appliedAt")))
                .or_else(|| millis(Some(&text(posting, "updatedAt"))));
            applied.is_some_and(|at| at >= since_ms)
                || millis(Some(&text(posting, "outcomeAt"))).is_some_and(|at| at >= since_ms)
        })
        .collect();
    let applied_at = |posting: &Value| {
        millis(Some(&text(posting, "appliedAt")))
            .or_else(|| millis(Some(&text(posting, "updatedAt"))))
            .unwrap_or(0)
    };
    applied.sort_by_key(|posting| std::cmp::Reverse(applied_at(posting)));
    applied.truncate(MOST_APPLICATIONS);
    let recent = applied
        .iter()
        .filter(|posting| applied_at(posting) >= since_ms)
        .count() as i64;
    let company_of = |id: &str, fallback: &str| {
        names
            .get(id)
            .cloned()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| fallback.to_string())
    };
    let rows: Vec<Row> = people
        .iter()
        .filter_map(|person| {
            let company = names.get(&text(person, "companyId"))?.clone();
            let language = if text(person, "draftLanguage").is_empty() {
                text(person, "language")
            } else {
                text(person, "draftLanguage")
            };
            Some(Row {
                status: text(person, "status"),
                company,
                language,
                revision: person.get("draftTemplateRevision").and_then(Value::as_i64),
            })
        })
        .collect();
    let all: Vec<&Row> = rows.iter().collect();
    let with_revision: Vec<&Row> = rows.iter().filter(|row| row.revision.is_some()).collect();
    let by_company: Vec<Value> = grouped(&all, |row| row.company.clone())
        .into_iter()
        .take(MOST_COMPANIES)
        .map(|(first, value)| with(value, json!({ "company": all[first].company })))
        .collect();
    let by_language: Vec<Value> = grouped(&all, |row| row.language.clone())
        .into_iter()
        .map(|(first, value)| with(value, json!({ "language": all[first].language })))
        .collect();
    let by_template: Vec<Value> = grouped(&with_revision, |row| {
        format!("{}:{}", row.language, row.revision.unwrap_or(0))
    })
    .into_iter()
    .map(|(first, value)| {
        with(
            value,
            json!({
                "language": with_revision[first].language,
                "revision": with_revision[first].revision
            }),
        )
    })
    .collect();
    let mut events: Vec<(i64, Value)> = replies
        .iter()
        .filter_map(|event| {
            let company = names.get(&text(event, "companyId"))?.clone();
            let at = text(event, "createdAt");
            let title = store
                .get("job_postings", &text(event, "postingId"))
                .map(|posting| text(&posting, "title"));
            Some((
                millis(Some(&at)).unwrap_or(0),
                json!({
                    "kind": "employer",
                    "company": company,
                    "name": Value::Null,
                    "label": text(event, "detail"),
                    "title": title,
                    "at": at
                }),
            ))
        })
        .collect();
    for person in &people {
        let Some(replied) = person_time(person, "replied").filter(|at| *at >= since_ms) else {
            continue;
        };
        events.push((
            replied,
            json!({
                "kind": "person",
                "company": company_of(&text(person, "companyId"), ""),
                "name": text(person, "name"),
                "label": Value::Null,
                "title": Value::Null,
                "at": iso_ms(replied)
            }),
        ));
    }
    events.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    events.truncate(MOST_LISTED);
    let interviews: Vec<Value> = events
        .iter()
        .filter(|(_, event)| event["kind"] == "employer" && event["label"] == "interview")
        .map(|(_, event)| {
            json!({ "company": event["company"], "title": event["title"], "at": event["at"] })
        })
        .collect();
    let mut due: Vec<(i64, Value)> = people
        .iter()
        .filter(|person| text(person, "status") == "asked" && text(person, "followUp").is_empty())
        .filter_map(|person| {
            let asked = person_time(person, "asked")?;
            let at = asked + days * DAY_MS;
            (at <= now_ms).then(|| {
                let name = if text(person, "name").is_empty() {
                    text(person, "profileKey")
                } else {
                    text(person, "name")
                };
                (
                    asked,
                    json!({
                        "personId": text(person, "id"),
                        "name": name,
                        "company": company_of(&text(person, "companyId"), ""),
                        "askedAt": iso_ms(asked),
                        "dueAt": iso_ms(at)
                    }),
                )
            })
        })
        .collect();
    due.sort_by_key(|(asked, _)| *asked);
    due.truncate(MOST_LISTED);
    json!({
        "since": since,
        "until": iso_ms(now_ms),
        "timeZone": zone.name(),
        "period": {
            "invited": count(&["invited"]),
            "accepted": count(&["accepted"]),
            "asked": count(&["asked"]),
            "replied": count(&["replied", "declined"]),
            "referred": count(&["referred"]),
            "applications": recent,
            "employerReplies": reply_count(None),
            "interviews": reply_count(Some("interview")),
            "rejections": reply_count(Some("rejection"))
        },
        "funnel": {
            "all": funnel(&rows.iter().map(|row| row.status.clone()).collect::<Vec<String>>()),
            "byCompany": by_company,
            "byLanguage": by_language,
            "byTemplate": by_template
        },
        "applications": applied.iter().map(|posting| json!({
            "company": company_of(&text(posting, "companyId"), &text(posting, "company")),
            "title": text(posting, "title"),
            "appliedAt": posting.get("appliedAt").cloned().filter(|value| value.is_string()).unwrap_or(Value::Null),
            "outcome": posting.get("outcome").cloned().filter(|value| value.is_string()).unwrap_or(Value::Null),
            "outcomeAt": posting.get("outcomeAt").cloned().filter(|value| value.is_string()).unwrap_or(Value::Null)
        })).collect::<Vec<Value>>(),
        "interviews": interviews,
        "replies": events.into_iter().map(|(_, event)| json!({
            "kind": event["kind"],
            "company": event["company"],
            "name": event["name"],
            "label": event["label"],
            "at": event["at"]
        })).collect::<Vec<Value>>(),
        "followUpsDue": due.into_iter().map(|(_, entry)| entry).collect::<Vec<Value>>()
    })
}

pub fn week_start(now_ms: i64) -> i64 {
    now_ms - 7 * DAY_MS
}

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn percent(value: &Value) -> String {
    value.as_f64().map_or_else(
        || "\u{2013}".to_string(),
        |rate| format!("{}%", (rate * 100.0).round()),
    )
}

fn table(head: &[&str], rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return "<p class=\"muted\">Nothing yet.</p>".to_string();
    }
    let header: String = head
        .iter()
        .map(|cell| format!("<th>{}</th>", escape(cell)))
        .collect();
    let body: String = rows
        .iter()
        .map(|row| {
            let cells: String = row.iter().map(|cell| format!("<td>{cell}</td>")).collect();
            format!("<tr>{cells}</tr>")
        })
        .collect();
    format!(
        "<div class=\"wrap\"><table><thead><tr>{header}</tr></thead><tbody>{body}</tbody></table></div>"
    )
}

fn funnel_rows(entries: &[(String, &Value)]) -> String {
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|(label, value)| {
            let step = |name: &str| {
                format!(
                    "{} <span class=\"muted\">{}</span>",
                    value[name],
                    percent(&value["rates"][name])
                )
            };
            vec![
                escape(label),
                value["invited"].to_string(),
                step("accepted"),
                step("asked"),
                step("replied"),
                step("referred"),
                percent(&value["rates"]["replied"]),
            ]
        })
        .collect();
    table(
        &[
            "",
            "Invited",
            "Accepted",
            "Asked",
            "Replied",
            "Referred",
            "Reply rate",
        ],
        &rows,
    )
}

pub fn page(report: &Value) -> String {
    let zone = crate::util::zone(report["timeZone"].as_str().unwrap_or(""));
    let when = |value: &Value| {
        value.as_str().and_then(crate::util::parse_iso).map_or_else(
            || "\u{2013}".to_string(),
            |at| {
                escape(
                    &at.with_timezone(&zone)
                        .format("%-d %b %Y, %H:%M")
                        .to_string(),
                )
            },
        )
    };
    let plain = |value: &Value, empty: &str| {
        value
            .as_str()
            .filter(|text| !text.is_empty())
            .map_or_else(|| empty.to_string(), escape)
    };
    let list = |name: &str| report[name].as_array().cloned().unwrap_or_default();
    let period = &report["period"];
    let tiles: String = [
        ("Invited", "invited"),
        ("Accepted", "accepted"),
        ("Asked", "asked"),
        ("Replied", "replied"),
        ("Referred", "referred"),
        ("Applications", "applications"),
        ("Employer replies", "employerReplies"),
        ("Interviews", "interviews"),
    ]
    .iter()
    .map(|(label, key)| {
        format!(
            "<div class=\"tile\"><b>{}</b><span>{label}</span></div>",
            period[key]
        )
    })
    .collect();
    let interviews = table(
        &["Company", "Job", "When"],
        &list("interviews")
            .iter()
            .map(|entry| {
                vec![
                    plain(&entry["company"], "\u{2013}"),
                    plain(&entry["title"], "\u{2013}"),
                    when(&entry["at"]),
                ]
            })
            .collect::<Vec<_>>(),
    );
    let applications = table(
        &["Company", "Job", "Applied", "Outcome", "When"],
        &list("applications")
            .iter()
            .map(|entry| {
                vec![
                    plain(&entry["company"], "\u{2013}"),
                    plain(&entry["title"], "\u{2013}"),
                    when(&entry["appliedAt"]),
                    plain(&entry["outcome"], "No reply yet"),
                    when(&entry["outcomeAt"]),
                ]
            })
            .collect::<Vec<_>>(),
    );
    let due = table(
        &["Person", "Company", "Asked", "Due"],
        &list("followUpsDue")
            .iter()
            .map(|entry| {
                vec![
                    plain(&entry["name"], "\u{2013}"),
                    plain(&entry["company"], "\u{2013}"),
                    when(&entry["askedAt"]),
                    when(&entry["dueAt"]),
                ]
            })
            .collect::<Vec<_>>(),
    );
    let everyone = funnel_rows(&[("Everyone".to_string(), &report["funnel"]["all"])]);
    let template_entries = report["funnel"]["byTemplate"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let templates = funnel_rows(
        &template_entries
            .iter()
            .map(|entry| {
                let language = entry["language"]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .unwrap_or("unknown");
                let revision = entry["revision"]
                    .as_i64()
                    .map_or_else(|| "\u{2013}".to_string(), |value| value.to_string());
                (format!("{language} \u{b7} version {revision}"), entry)
            })
            .collect::<Vec<_>>(),
    );
    let language_entries = report["funnel"]["byLanguage"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let languages = funnel_rows(
        &language_entries
            .iter()
            .map(|entry| {
                let language = entry["language"]
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .unwrap_or("unknown");
                (language.to_string(), entry)
            })
            .collect::<Vec<_>>(),
    );
    let company_entries = report["funnel"]["byCompany"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let companies = funnel_rows(
        &company_entries
            .iter()
            .map(|entry| (entry["company"].as_str().unwrap_or("").to_string(), entry))
            .collect::<Vec<_>>(),
    );
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"color-scheme\" content=\"light dark\">\n<title>Job search weekly</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n<main>\n<h1>Job search weekly</h1>\n<p class=\"muted\">From {since} to {until}. Nod made this page from your job search records.</p>\n<h2>This week</h2>\n<div class=\"tiles\">{tiles}</div>\n<h2>Interviews</h2>\n{interviews}\n<h2>Applications</h2>\n{applications}\n<h2>Follow-ups due</h2>\n{due}\n<h2>What leads to replies</h2>\n<p class=\"muted\">Everyone you invited so far, by how far they got. Each rate is out of the step before it.</p>\n{everyone}\n<h2>By template</h2>\n{templates}\n<h2>By language</h2>\n{languages}\n<h2>By company</h2>\n{companies}\n</main>\n</body>\n</html>\n",
        since = when(&report["since"]),
        until = when(&report["until"]),
    )
}

const STYLE: &str = ":root{--bg:#fff;--fg:#1c1c1e;--muted:#5f5f68;--line:#e3e3e8;--tile:#f4f4f7}\n@media (prefers-color-scheme: dark){:root{--bg:#161618;--fg:#ececf0;--muted:#a8a8b2;--line:#33333a;--tile:#222226}}\nhtml,body{background:var(--bg)}\nbody{margin:0;padding:16px;color:var(--fg);font:15px/1.45 system-ui,sans-serif}\nmain{max-width:880px;margin:0 auto}\nh1{font-size:1.4rem;margin:0 0 4px}h2{font-size:1.1rem;margin:28px 0 8px}\n.muted{color:var(--muted)}.tiles{display:grid;grid-template-columns:repeat(auto-fill,minmax(120px,1fr));gap:8px}\n.tile{background:var(--tile);border-radius:8px;padding:10px}.tile b{display:block;font-size:1.3rem}.tile span{color:var(--muted);font-size:.85rem}\n.wrap{overflow-x:auto}table{border-collapse:collapse;width:100%;font-size:.9rem}\nth,td{text-align:left;padding:6px 8px;border-bottom:1px solid var(--line);white-space:nowrap}th{font-weight:600}\n";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn person(id: &str, company: &str, status: &str, times: Value) -> Value {
        json!({
            "id": id, "owner": "owner", "companyId": company, "status": status,
            "name": format!("Name {id}"), "times": times, "language": "en",
            "draftTemplateRevision": 2
        })
    }

    #[test]
    fn the_report_counts_the_period_funnel_and_follow_ups_for_one_owner() {
        let store = Store::open_in_memory().expect("store");
        let now = 1_800_000_000_000_i64;
        let day = |days: i64| iso_ms(now - days * DAY_MS);
        store
            .put(
                "job_companies",
                "c1",
                &json!({ "id": "c1", "owner": "owner", "name": "Acme" }),
            )
            .unwrap();
        store
            .put(
                "job_companies",
                "c2",
                &json!({ "id": "c2", "owner": "other", "name": "Hidden" }),
            )
            .unwrap();
        for (id, company, status, times) in [
            (
                "p1",
                "c1",
                "asked",
                json!({ "invited": day(10), "accepted": day(9), "asked": day(5) }),
            ),
            (
                "p2",
                "c1",
                "referred",
                json!({ "invited": day(2), "referred": day(1) }),
            ),
            ("p3", "c2", "invited", json!({ "invited": day(1) })),
        ] {
            let owner = if company == "c2" { "other" } else { "owner" };
            let mut doc = person(id, company, status, times);
            doc["owner"] = json!(owner);
            store.put("job_people", id, &doc).unwrap();
        }
        store
            .put(
                "job_events",
                "e1",
                &json!({ "id": "e1", "owner": "owner", "kind": "mail_reply", "source": "gmail", "sourceRef": "m1", "detail": "interview", "companyId": "c1", "createdAt": day(1) }),
            )
            .unwrap();
        store
            .put(
                "job_events",
                "e2",
                &json!({ "id": "e2", "owner": "other", "kind": "mail_reply", "source": "gmail", "sourceRef": "m2", "detail": "rejection", "companyId": "c2", "createdAt": day(1) }),
            )
            .unwrap();
        let made = report(&store, "owner", now - 7 * DAY_MS, now);
        assert_eq!(made["period"]["invited"], json!(1));
        assert_eq!(made["period"]["referred"], json!(1));
        assert_eq!(made["period"]["interviews"], json!(1));
        assert_eq!(made["period"]["rejections"], json!(0));
        assert_eq!(made["funnel"]["all"]["invited"], json!(2));
        assert_eq!(made["funnel"]["all"]["asked"], json!(2));
        assert_eq!(made["funnel"]["all"]["rates"]["accepted"], json!(1.0));
        assert_eq!(made["funnel"]["byCompany"].as_array().unwrap().len(), 1);
        assert_eq!(made["followUpsDue"][0]["personId"], json!("p1"));
        let html = page(&made);
        assert!(html.contains("Acme"));
        assert!(!html.contains("Hidden"));
    }

    #[test]
    fn the_page_escapes_names_from_untrusted_records() {
        let report = json!({
            "since": "2027-01-01T00:00:00.000Z", "until": "2027-01-08T00:00:00.000Z", "timeZone": "UTC",
            "period": {}, "funnel": { "all": funnel(&[]), "byCompany": [], "byLanguage": [], "byTemplate": [] },
            "applications": [{ "company": "<script>x</script>", "title": "a & b", "appliedAt": null, "outcome": null, "outcomeAt": null }],
            "interviews": [], "replies": [], "followUpsDue": []
        });
        let html = page(&report);
        assert!(!html.contains("<script>x"));
        assert!(html.contains("&lt;script&gt;x"));
        assert!(html.contains("a &amp; b"));
    }
}
