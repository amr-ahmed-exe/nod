use super::job_sources::{anchors, clean, html_text, job_link, job_url, job_url_key, site_of};
use crate::util::parse_iso;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::LazyLock;

pub const IMPORT_BYTES: usize = 6 * 1024 * 1024;
pub const MOST_ROWS: usize = 500;
pub const MOST_EMAILS: usize = 200;
const HISTORY_DAYS: i64 = 30;
const CARD_LINES: usize = 8;
const MOST_ROWS_PER_EMAIL: usize = 100;
const HISTORY_COLUMNS: [&str; 9] = [
    "url",
    "first_seen",
    "portal",
    "title",
    "company",
    "status",
    "location",
    "fingerprint",
    "posted_at",
];
const BOILERPLATE: [&str; 26] = [
    "view job",
    "view the job",
    "see job",
    "see the job",
    "see all jobs",
    "see more jobs",
    "view all",
    "view all jobs",
    "view more",
    "view more jobs",
    "apply",
    "apply now",
    "easy apply",
    "quick apply",
    "show more",
    "learn more",
    "read more",
    "details",
    "more details",
    "search other jobs",
    "search more jobs",
    "promoted",
    "actively recruiting",
    "actively hiring",
    "be an early applicant",
    "new",
];
const SEPARATORS: [&str; 6] = [
    " \u{b7} ",
    " \u{2022} ",
    " | ",
    " \u{2013} ",
    " \u{2014} ",
    " - ",
];
const LEGAL_TAILS: [&str; 10] = [
    "inc", "llc", "ltd", "limited", "corp", "co", "gmbh", "plc", "sa", "sae",
];
const WORKPLACE: [&str; 6] = [
    "remote",
    "hybrid",
    "on-site",
    "onsite",
    "anywhere",
    "worldwide",
];
const UNITS: [&str; 10] = [
    "minute", "minutes", "hour", "hours", "day", "days", "week", "weeks", "month", "months",
];

pub struct History {
    pub rows: Vec<Value>,
    pub older: usize,
    pub not_added: usize,
}

static ASKS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    [
        r"(?i)(?-u:\b)[0-9]+\s*(?:\+|(?:-|–|to)\s*[0-9]+)?\s*\+?\s*(?:years?|yrs?)(?-u:\b)",
        r"(?i)(?-u:\b)(?:graduat(?:e|es|ing|ion)|students?|interns?|internship|entry[ -]level|bachelor\S*|degree|military)(?-u:\b)",
        r"(?i)(?-u:\b)(?:remote(?:ly)?|on-?site|relocat\w*|visa|work permit|authori[sz]ed to|citizen\w*|clearance|time ?zones?|fluen\w*|native)(?-u:\b)",
        r"(?i)(?-u:\b)(?:experience|must have|required|proficien\w*)(?-u:\b)",
    ]
    .map(|pattern| Regex::new(pattern).expect("requirement pattern"))
});
static HYBRID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?-u:\b)hybrid(?-u:\b)").expect("hybrid pattern"));
static HYBRID_PRODUCT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^ (?:cloud|infra|env|deploy|arch|on-prem)").expect("hybrid product pattern")
});
static SENTENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[.!?;]\s+").expect("sentence pattern"));

pub fn asked_for(text: &str, max: usize) -> String {
    let mut parts = Vec::new();
    let mut from = 0;
    for found in SENTENCE.find_iter(text) {
        parts.push(&text[from..=found.start()]);
        from = found.end();
    }
    parts.push(&text[from..]);
    let lines: Vec<String> = parts
        .iter()
        .flat_map(|part| part.split('\n'))
        .map(|line| {
            clean(line, 220)
                .trim_start_matches(|character: char| {
                    character.is_whitespace() || "-–•*·".contains(character)
                })
                .to_string()
        })
        .filter(|line| line.chars().count() > 3)
        .collect();
    let working_hybrid = |line: &str| {
        HYBRID
            .find_iter(line)
            .any(|found| !HYBRID_PRODUCT.is_match(&line[found.end()..]))
    };
    let mut kept: Vec<&str> = Vec::new();
    let mut length = 0;
    for (index, wanted) in ASKS.iter().enumerate() {
        for line in &lines {
            let size = line.chars().count() + 3;
            if !kept.contains(&line.as_str())
                && (wanted.is_match(line) || index == 2 && working_hybrid(line))
                && length + size <= max
            {
                kept.push(line);
                length += size;
            }
        }
    }
    if kept.is_empty() {
        kept = lines.iter().map(String::as_str).collect();
    }
    clean(&kept.join(" · "), max)
}

pub fn scan_history(text: &str, now_ms: i64) -> Result<History, String> {
    let since = now_ms - HISTORY_DAYS * 86_400_000;
    let mut history = History {
        rows: Vec::new(),
        older: 0,
        not_added: 0,
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let cells: Vec<String> = line.split('\t').map(neutral).collect();
        if cells[0] == "url" {
            continue;
        }
        if cells.len() < 6 {
            return Err(
                "The scan history can't be read: a row has fewer than six tab-separated columns."
                    .to_string(),
            );
        }
        let cell = |name: &str| {
            HISTORY_COLUMNS
                .iter()
                .position(|column| *column == name)
                .and_then(|index| cells.get(index))
                .map_or("", String::as_str)
        };
        if cell("status") != "added" {
            history.not_added += 1;
            continue;
        }
        let seen = parse_iso(&format!("{}T00:00:00Z", cell("first_seen")))
            .map(|value| value.timestamp_millis());
        if seen.is_some_and(|value| value < since) {
            history.older += 1;
            continue;
        }
        history.rows.push(json!({
            "url": cell("url"),
            "title": cell("title"),
            "company": cell("company"),
            "location": cell("location"),
            "postedAt": cell("posted_at"),
            "detail": cell("portal")
        }));
    }
    Ok(history)
}

fn neutral(cell: &str) -> String {
    let quotes = cell
        .chars()
        .take_while(|character| *character == '\'')
        .count();
    let after = cell[quotes..].chars().next();
    if quotes > 0 && after.is_some_and(|character| "=+-@".contains(character)) {
        cell[1..].to_string()
    } else {
        cell.to_string()
    }
}

pub fn web_rows(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .map(|row| {
            let mut row = row.clone();
            if let Some(object) = row.as_object_mut() {
                let site = site_of(object.get("url").and_then(Value::as_str).unwrap_or(""));
                object.insert("detail".to_string(), json!(site));
            }
            row
        })
        .collect()
}

pub fn email_rows(emails: &[Value]) -> Vec<Value> {
    let mut found = Vec::new();
    for email in emails {
        let posted = email
            .get("date")
            .and_then(Value::as_str)
            .and_then(parse_iso)
            .map(crate::util::iso);
        let html = email.get("html").and_then(Value::as_str).unwrap_or("");
        let mut rows = if html.trim().is_empty() {
            Vec::new()
        } else {
            from_html(html)
        };
        if rows.is_empty() {
            rows = from_text(email.get("text").and_then(Value::as_str).unwrap_or(""));
        }
        for mut row in rows.into_iter().take(MOST_ROWS_PER_EMAIL) {
            row["postedAt"] = json!(posted);
            found.push(row);
        }
    }
    found
}

fn unwrap_link(raw: &str, depth: usize) -> Option<String> {
    let raw = raw.trim().replace("&amp;", "&");
    if !(raw.starts_with("http://") || raw.starts_with("https://")) {
        return None;
    }
    if depth < 3
        && let Some((_, query)) = raw.split_once('?')
    {
        for pair in query.split('&') {
            let Some((_, value)) = pair.split_once('=') else {
                continue;
            };
            let value = crate::util::percent_decode(&value.replace('+', " "));
            if (value.starts_with("http://") || value.starts_with("https://"))
                && let Some(inner) = unwrap_link(&value, depth + 1)
                && job_link(&inner)
            {
                return Some(inner);
            }
        }
    }
    Some(raw)
}

fn boilerplate(line: &str) -> bool {
    let lower = line.trim().to_lowercase();
    BOILERPLATE.contains(&lower.as_str())
        || lower.starts_with("posted ")
        || lower.starts_with("view job")
        || matches!(lower.as_str(), "today" | "yesterday" | "just now")
        || counted(&lower)
}

fn counted(lower: &str) -> bool {
    let words: Vec<&str> = lower.split_whitespace().collect();
    if words.len() < 2 || !words[0].chars().all(|character| character.is_ascii_digit()) {
        return false;
    }
    let rest = &words[1..];
    let people = |word: &str| {
        let word = word.trim_matches(|character: char| !character.is_alphanumeric());
        matches!(
            word,
            "applicant" | "applicants" | "connection" | "connections" | "alumni"
        )
    };
    if people(rest[0]) || rest.get(1).is_some_and(|word| people(word)) {
        return true;
    }
    rest.last() == Some(&"ago")
        && rest.len() >= 2
        && rest.len() <= 3
        && UNITS.contains(&rest[rest.len() - 2])
}

fn has_link(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("http://") || lower.contains("https://")
}

fn split_pair(line: &str) -> Option<(String, String)> {
    SEPARATORS.iter().find_map(|separator| {
        line.split_once(separator)
            .map(|(first, rest)| (first.trim().to_string(), rest.trim().to_string()))
    })
}

fn locationish(line: &str) -> bool {
    let lower = line.to_lowercase();
    let workplace = WORKPLACE.iter().any(|word| {
        lower.strip_prefix(word).is_some_and(|rest| {
            !rest
                .chars()
                .next()
                .is_some_and(|character| character.is_alphanumeric() || character == '_')
        })
    }) || ["(remote)", "(hybrid)", "(on-site)", "(onsite)"]
        .iter()
        .any(|word| lower.contains(word));
    if workplace {
        return true;
    }
    let comma = line.split_once(',').is_some_and(|(_, after)| {
        after
            .trim_start()
            .chars()
            .next()
            .is_some_and(char::is_alphabetic)
    });
    let legal = lower
        .rsplit_once(',')
        .map(|(_, tail)| tail.trim().trim_end_matches('.').replace('.', ""))
        .is_some_and(|tail| LEGAL_TAILS.contains(&tail.as_str()));
    comma && !legal
}

struct Found {
    title: String,
    company: String,
    location: String,
}

fn fields(lines: &[String], title: Option<&str>) -> Found {
    let mut useful: Vec<String> = lines
        .iter()
        .filter(|line| {
            !boilerplate(line)
                && !has_link(line)
                && line.chars().count() <= 200
                && title.is_none_or(|title| line.to_lowercase() != title.to_lowercase())
        })
        .cloned()
        .collect();
    let mut name = match title {
        Some(title) => title.to_string(),
        None if useful.is_empty() => String::new(),
        None => useful.remove(0),
    };
    if title.is_none()
        && useful.is_empty()
        && let Some((first, rest)) = split_pair(&name)
    {
        name = first;
        useful.push(rest);
    }
    let mut company = String::new();
    let mut location = String::new();
    for line in useful {
        if company.is_empty() {
            if let Some((first, rest)) = split_pair(&line)
                && !locationish(&first)
            {
                company = first;
                location = rest;
                break;
            }
            if !locationish(&line) {
                company = line;
                continue;
            }
        }
        if location.is_empty() {
            location = line;
        }
        if !company.is_empty() && !location.is_empty() {
            break;
        }
    }
    if company.is_empty() {
        let lower = name.to_ascii_lowercase();
        if let Some(index) = lower.find(" at ").or_else(|| lower.find(" @ ")) {
            let role = name[..index].trim().to_string();
            let employer = name[index + 3..].trim().to_string();
            if role.chars().count() >= 2 && employer.chars().count() >= 2 {
                return Found {
                    title: role,
                    company: employer,
                    location,
                };
            }
        }
    }
    Found {
        title: name,
        company,
        location,
    }
}

fn row(link: &str, found: &Found) -> Option<Value> {
    let url = job_url(link)?;
    let title = clean(&found.title, 200);
    if title.is_empty() {
        return None;
    }
    Some(json!({
        "url": url,
        "title": title,
        "company": clean(&found.company, 160),
        "location": clean(&found.location, 160),
        "detail": site_of(&url)
    }))
}

fn page_lines(html: &str) -> Vec<String> {
    html_text(html, false)
        .lines()
        .map(|line| clean(line, 300))
        .filter(|line| !line.is_empty())
        .collect()
}

struct Group {
    url: String,
    title: String,
}

fn from_html(html: &str) -> Vec<Value> {
    let mut keys: Vec<String> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    for anchor in anchors(html) {
        let Some(url) = unwrap_link(&anchor.href, 0).filter(|url| job_link(url)) else {
            continue;
        };
        let Some(key) = job_url_key(&url) else {
            continue;
        };
        let title = anchor
            .text
            .lines()
            .map(|line| clean(line, 300))
            .find(|line| line.chars().count() > 1 && !boilerplate(line) && !has_link(line))
            .unwrap_or_default();
        match keys.iter().position(|known| *known == key) {
            Some(index) => {
                if groups[index].title.is_empty() {
                    groups[index].title = title;
                }
            }
            None => {
                keys.push(key);
                groups.push(Group { url, title });
            }
        }
    }
    let lines = page_lines(html);
    let mut starts: Vec<Option<usize>> = Vec::new();
    let mut cursor = 0;
    for group in &groups {
        let lower = group.title.to_lowercase();
        let found = (!lower.is_empty())
            .then(|| {
                lines[cursor..]
                    .iter()
                    .position(|line| line.to_lowercase() == lower)
                    .or_else(|| {
                        lines[cursor..]
                            .iter()
                            .position(|line| line.to_lowercase().contains(&lower))
                    })
                    .map(|index| index + cursor)
            })
            .flatten();
        if let Some(at) = found {
            cursor = at + 1;
        }
        starts.push(found);
    }
    let mut rows = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        if group.title.is_empty() {
            continue;
        }
        let Some(at) = starts[index] else {
            if let Some(value) = row(&group.url, &fields(&[], Some(&group.title))) {
                rows.push(value);
            }
            continue;
        };
        let next = starts[index + 1..]
            .iter()
            .flatten()
            .copied()
            .find(|other| *other > at)
            .unwrap_or(lines.len());
        let end = (at + CARD_LINES).min(next).min(lines.len());
        let card = &lines[(at + 1).min(end)..end];
        if let Some(value) = row(&group.url, &fields(card, Some(&group.title))) {
            rows.push(value);
        }
    }
    rows
}

fn trailing(character: char) -> bool {
    character.is_whitespace() || "(:-\u{2013}\u{2014}|\u{b7}\u{2022}".contains(character)
}

fn meaningful(line: &str) -> bool {
    !line.is_empty() && !boilerplate(line)
}

fn rule_line(line: &str) -> bool {
    line.chars().count() >= 3 && line.chars().all(|character| "-=_*".contains(character))
}

fn header_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    ["from", "to", "subject", "date", "reply-to", "cc"]
        .iter()
        .any(|name| {
            lower
                .strip_prefix(name)
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
        })
}

fn before_text(line: &str, matched: &str) -> String {
    let head = &line[..line.find(matched).unwrap_or(0)];
    let mut text = head.trim_end_matches(trailing).to_string();
    let lower = text.to_lowercase();
    for word in [
        "apply here",
        "apply now",
        "apply",
        "link",
        "here",
        "details",
    ] {
        if lower.ends_with(word) {
            text.truncate(text.len() - word.len());
            break;
        }
    }
    let text = text.trim_end_matches(trailing).to_string();
    let trimmed = text.trim_start_matches(|character: char| !character.is_alphanumeric());
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    let numbered = (1..=2).contains(&digits)
        && trimmed[digits..]
            .chars()
            .next()
            .is_some_and(|character| character == '.' || character == ')');
    let kept = if numbered {
        trimmed[digits + 1..].trim_start()
    } else {
        trimmed
    };
    clean(kept, 300)
}

fn urls_in(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut from = 0;
    while from < line.len() {
        let rest = &line[from..];
        let Some(start) = ["https://", "http://"]
            .iter()
            .filter_map(|prefix| rest.find(prefix))
            .min()
        else {
            break;
        };
        let tail = &rest[start..];
        let end = tail
            .find(|character: char| character.is_whitespace() || "<>\"')]".contains(character))
            .unwrap_or(tail.len());
        found.push(tail[..end].to_string());
        from += start + end.max(1);
    }
    found
}

fn from_text(text: &str) -> Vec<Value> {
    let source = text.replace("&amp;", "&");
    let lines: Vec<&str> = source.lines().collect();
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        for matched in urls_in(line) {
            let cleaned = matched.trim_end_matches([')', ',', '.', ';', '!', '?']);
            let Some(url) = unwrap_link(cleaned, 0).filter(|url| job_link(url)) else {
                continue;
            };
            let Some(key) = job_url_key(&url) else {
                continue;
            };
            if !seen.insert(key) {
                continue;
            }
            let before = before_text(line, &matched);
            let mut above: Vec<String> = Vec::new();
            let mut at = index;
            while at > 0 && above.len() < 4 && !meaningful(&before) {
                at -= 1;
                let value = clean(lines[at], 300);
                if value.is_empty() {
                    if above.is_empty() {
                        continue;
                    }
                    break;
                }
                if has_link(&value) || rule_line(&value) || header_line(&value) {
                    break;
                }
                if boilerplate(&value) {
                    continue;
                }
                above.insert(0, value);
            }
            if meaningful(&before) {
                above.push(before);
            }
            if above.is_empty() {
                continue;
            }
            if let Some(value) = row(&url, &fields(&above, None)) {
                rows.push(value);
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn scan_history_keeps_recent_added_rows_and_counts_the_rest() {
        let recent = "2027-01-01";
        let text = format!(
            "url\tfirst_seen\tportal\ttitle\tcompany\tstatus\tlocation\n\
             https://jobs.acme.com/careers/10001\t{recent}\tgreenhouse\tData Engineer\tAcme\tadded\tCairo\n\
             https://jobs.acme.com/careers/10002\t2020-01-01\tgreenhouse\tOld\tAcme\tadded\tCairo\n\
             https://jobs.acme.com/careers/10003\t{recent}\tgreenhouse\tSkipped\tAcme\tskipped_title\tCairo\n\
             https://jobs.acme.com/careers/10004\t{recent}\tgreenhouse\t'=cmd\tAcme\tadded\tCairo\n"
        );
        let history = scan_history(&text, NOW).expect("history");
        assert_eq!(history.rows.len(), 2);
        assert_eq!(history.older, 1);
        assert_eq!(history.not_added, 1);
        assert_eq!(history.rows[1]["title"], json!("=cmd"));
        assert!(scan_history("a\tb", NOW).is_err());
    }

    #[test]
    fn a_non_ascii_title_without_a_company_does_not_panic() {
        let found = fields(&[], Some("\u{130}\u{130} at \u{65e5}\u{672c}"));
        assert_eq!(found.company, "\u{65e5}\u{672c}");
        let plain = fields(&[], Some("Data Engineer at Acme"));
        assert_eq!(plain.title, "Data Engineer");
    }

    #[test]
    fn what_a_job_asks_for_comes_first_in_its_excerpt() {
        assert_eq!(
            asked_for("Short text.\nNothing else here.", 600),
            "Short text. \u{b7} Nothing else here."
        );
        assert_eq!(
            asked_for(
                "- Hybrid cloud work.\n- Fluent English\n\u{2022} 2\u{2013}4 years in data\nWe care.",
                600
            ),
            "2\u{2013}4 years in data \u{b7} Fluent English"
        );
        assert_eq!(
            asked_for("A hybrid role; two days in the office.", 600),
            "A hybrid role;"
        );
    }

    #[test]
    fn html_alerts_become_one_posting_per_job_card() {
        let html = r#"<html><body>
        <div><a href="https://www.linkedin.com/comm/jobs/view/4000000001?trk=x">Data Engineer</a><br>Acme Ltd &middot; Cairo, Egypt<br>2 days ago</div>
        <div><a href="https://www.linkedin.com/comm/jobs/view/4000000002?trk=y">Backend Developer</a><br>Beta Corp<br>Remote</div>
        <a href="https://www.linkedin.com/psettings/email-unsubscribe">Unsubscribe</a>
        </body></html>"#;
        let rows =
            email_rows(&[json!({ "id": "m1", "date": "2027-02-01T10:00:00Z", "html": html })]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], json!("Data Engineer"));
        assert_eq!(rows[0]["company"], json!("Acme Ltd"));
        assert_eq!(
            rows[0]["url"],
            json!("https://www.linkedin.com/jobs/view/4000000001")
        );
        assert_eq!(rows[1]["company"], json!("Beta Corp"));
        assert_eq!(rows[1]["location"], json!("Remote"));
        assert!(rows[0]["postedAt"].is_string());
    }

    #[test]
    fn text_alerts_read_the_lines_above_each_job_link() {
        let text = "New jobs for you\n\nSenior Rust Developer\nAcme Ltd\nCairo, Egypt\nhttps://jobs.acme.com/careers/20001\n\nApply: https://example.com/unsubscribe\n";
        let rows = email_rows(&[json!({ "text": text })]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["title"], json!("Senior Rust Developer"));
        assert_eq!(rows[0]["company"], json!("Acme Ltd"));
    }

    #[test]
    fn redirect_links_unwrap_to_the_job_page() {
        let wrapped =
            "https://click.example.com/r?u=https%3A%2F%2Fjobs.acme.com%2Fcareers%2F30001&x=1";
        assert_eq!(
            unwrap_link(wrapped, 0).as_deref(),
            Some("https://jobs.acme.com/careers/30001")
        );
    }
}
