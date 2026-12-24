use super::job_sources::html_text;
use crate::runtime::outbound::{self, DnsResolver, RequestClass, SystemDnsResolver};
use crate::util::{percent_decode, url_encode_component};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MOST_BYTES: usize = 8 * 1024 * 1024;
const MOST_TEXT: usize = 100_000;
const AT_ONCE: usize = 4;
const MOST_SEGMENT: usize = 151;

static ESCAPED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<(?:p|div|ul|li|h[0-9]|br|strong)(?-u:\b)").expect("tag pattern")
});
static SEGMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}][\p{L}\p{N} ._-]*$").expect("segment pattern"));
static GREENHOUSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:job-)?boards(\.eu)?\.greenhouse\.io$").expect("greenhouse pattern")
});
static LEVER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^jobs(\.eu)?\.lever\.co$").expect("lever pattern"));
static RECRUITEE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9-]+\.recruitee\.com$").expect("recruitee pattern"));
static SMARTRECRUITERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:jobs|careers)\.smartrecruiters\.com$").expect("smartrecruiters pattern")
});

#[derive(Default)]
pub struct JobTextRead {
    pub texts: HashMap<String, String>,
    pub gone: HashSet<String>,
    pub problems: Vec<String>,
}

pub struct Signal<'a> {
    pub deadline: Instant,
    pub stopped: &'a (dyn Fn() -> bool + Sync),
}

impl Signal<'_> {
    fn left(&self) -> Option<Duration> {
        if (self.stopped)() {
            return None;
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
    }
}

pub trait JobTexts: Send + Sync {
    fn reads(&self, url: &str) -> bool;
    fn read(&self, urls: &[String], signal: &Signal) -> JobTextRead;
}

#[derive(Debug)]
enum Board {
    Ashby(String),
    Greenhouse,
    Lever,
    Recruitee,
    Workable,
    SmartRecruiters,
}

#[derive(Debug)]
struct Source {
    address: String,
    board: Board,
}

impl Source {
    fn text(&self, body: &Value) -> Option<Vec<Value>> {
        let field = |value: &Value, key: &str| value.get(key).cloned().unwrap_or(Value::Null);
        Some(match &self.board {
            Board::Ashby(id) => match body.get("jobs").and_then(Value::as_array) {
                Some(jobs) => {
                    let job = jobs.iter().find(|job| job["id"].as_str() == Some(id))?;
                    vec![field(job, "descriptionPlain")]
                }
                None => Vec::new(),
            },
            Board::Greenhouse => vec![field(body, "content")],
            Board::Lever => body
                .get("lists")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|list| field(list, "content"))
                .chain([
                    field(body, "descriptionPlain"),
                    field(body, "additionalPlain"),
                ])
                .collect(),
            Board::Recruitee => {
                let offer = field(body, "offer");
                vec![field(&offer, "requirements"), field(&offer, "description")]
            }
            Board::Workable => {
                if body["state"]
                    .as_str()
                    .is_some_and(|state| !state.is_empty() && state != "published")
                {
                    return None;
                }
                vec![field(body, "requirements"), field(body, "description")]
            }
            Board::SmartRecruiters => ["qualifications", "jobDescription", "additionalInformation"]
                .iter()
                .map(|section| {
                    body.pointer(&format!("/jobAd/sections/{section}/text"))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        })
    }
}

fn plain(html: &str, escaped: bool) -> String {
    let cut: String = html.chars().take(MOST_TEXT).collect();
    let text = html_text(&cut, false);
    if escaped && ESCAPED.is_match(&text) {
        plain(&text, false)
    } else {
        text
    }
}

fn job_source(raw: &str) -> Option<Source> {
    let url = url::Url::parse(raw).ok()?;
    let path: Vec<String> = url
        .path_segments()?
        .filter(|part| !part.is_empty())
        .map(percent_decode)
        .collect();
    if path
        .iter()
        .any(|part| part.chars().count() > MOST_SEGMENT || !SEGMENT.is_match(part))
    {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let part = |index: usize| path.get(index).map_or("", String::as_str);
    let (first, second, third) = (part(0), part(1), part(2));
    let org = url_encode_component(first);
    let id = url_encode_component(second);
    let code = url_encode_component(third);
    let digits = |value: &str| {
        value
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
    };
    let (address, board) = if host == "jobs.ashbyhq.com" && !second.is_empty() {
        (
            format!("https://api.ashbyhq.com/posting-api/job-board/{org}"),
            Board::Ashby(second.to_string()),
        )
    } else if let Some(found) = GREENHOUSE.captures(&host)
        && second == "jobs"
        && !third.is_empty()
        && digits(third) == third
    {
        let region = found.get(1).map_or("", |value| value.as_str());
        (
            format!("https://boards-api{region}.greenhouse.io/v1/boards/{org}/jobs/{code}"),
            Board::Greenhouse,
        )
    } else if let Some(found) = LEVER.captures(&host)
        && !second.is_empty()
    {
        let region = found.get(1).map_or("", |value| value.as_str());
        (
            format!("https://api{region}.lever.co/v0/postings/{org}/{id}"),
            Board::Lever,
        )
    } else if RECRUITEE.is_match(&host) && first == "o" && !second.is_empty() {
        (format!("https://{host}/api/offers/{id}"), Board::Recruitee)
    } else if host == "apply.workable.com" && second == "j" && !third.is_empty() {
        (
            format!("https://apply.workable.com/api/v2/accounts/{org}/jobs/{code}"),
            Board::Workable,
        )
    } else if SMARTRECRUITERS.is_match(&host) && !digits(second).is_empty() {
        (
            format!(
                "https://api.smartrecruiters.com/v1/companies/{org}/postings/{}",
                digits(second)
            ),
            Board::SmartRecruiters,
        )
    } else {
        return None;
    };
    Some(Source { address, board })
}

pub type Request = dyn Fn(&str, Duration) -> Result<(u16, Vec<u8>), String> + Send + Sync;

pub fn public_request(
    resolver: &dyn DnsResolver,
    address: &str,
    within: Duration,
) -> Result<(u16, Vec<u8>), String> {
    outbound::get_with_redirects_within(
        address,
        RequestClass::AppCatalog,
        3,
        MOST_BYTES,
        "application/json",
        false,
        resolver,
        within,
    )
    .map(|(_, status, _, body)| (status, body))
    .map_err(|error| format!("Nod could not read a job's text: {error}"))
}

struct BoardTexts {
    request: Box<Request>,
}

pub fn create_job_texts(request: Option<Box<Request>>) -> impl JobTexts {
    BoardTexts {
        request: request.unwrap_or_else(|| {
            Box::new(|address: &str, within| public_request(&SystemDnsResolver, address, within))
        }),
    }
}

type Fetched = Arc<OnceLock<Result<Option<Value>, String>>>;

impl BoardTexts {
    fn board(&self, address: &str, within: Duration) -> Result<Option<Value>, String> {
        let (status, body) = (self.request)(address, within)?;
        let host = url::Url::parse(address)
            .ok()
            .and_then(|url| url.host_str().map(str::to_string))
            .unwrap_or_default();
        if status == 404 || status == 410 {
            return Ok(None);
        }
        if status != 200 {
            return Err(format!("{host} answered HTTP {status} for a job's text."));
        }
        if body.len() > MOST_BYTES {
            return Err(format!(
                "{host} sent more than {} MB for a job.",
                MOST_BYTES / 1024 / 1024
            ));
        }
        serde_json::from_slice(&body).map(Some).map_err(|error| {
            format!(
                "{host} sent a job record that isn't JSON (line {}, column {}).",
                error.line(),
                error.column()
            )
        })
    }
}

impl JobTexts for BoardTexts {
    fn reads(&self, url: &str) -> bool {
        job_source(url).is_some()
    }

    fn read(&self, urls: &[String], signal: &Signal) -> JobTextRead {
        let boards: Mutex<HashMap<String, Fetched>> = Mutex::new(HashMap::new());
        let mut seen = HashSet::new();
        let waiting: Mutex<VecDeque<&String>> =
            Mutex::new(urls.iter().filter(|url| seen.insert(*url)).collect());
        let found: Mutex<JobTextRead> = Mutex::new(JobTextRead::default());
        std::thread::scope(|scope| {
            for _ in 0..AT_ONCE {
                scope.spawn(|| {
                    loop {
                        let Some(left) = signal.left() else { return };
                        let Some(url) = waiting
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .pop_front()
                        else {
                            return;
                        };
                        let Some(source) = job_source(url) else {
                            continue;
                        };
                        let board = boards
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .entry(source.address.clone())
                            .or_default()
                            .clone();
                        let body = board.get_or_init(|| self.board(&source.address, left));
                        let mut found = found
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        match body {
                            Err(problem) => found.problems.push(problem.clone()),
                            Ok(body) => match body.as_ref().and_then(|body| source.text(body)) {
                                Some(parts) => {
                                    let text = parts
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .map(|part| plain(part, true))
                                        .collect::<Vec<String>>()
                                        .join("\n")
                                        .trim()
                                        .to_string();
                                    if !text.is_empty() {
                                        found.texts.insert(url.clone(), text);
                                    }
                                }
                                None => {
                                    found.gone.insert(url.clone());
                                }
                            },
                        }
                    }
                });
            }
        });
        found
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::job_import::asked_for;
    use serde_json::json;
    use std::net::IpAddr;

    fn read(texts: &dyn JobTexts, urls: &[&str]) -> JobTextRead {
        let urls: Vec<String> = urls.iter().map(|url| url.to_string()).collect();
        texts.read(
            &urls,
            &Signal {
                deadline: Instant::now() + Duration::from_secs(5),
                stopped: &|| false,
            },
        )
    }

    #[test]
    fn a_jobs_own_text_comes_only_from_its_hiring_system_and_gives_what_the_job_asks_for() {
        let ashby = "00000000-0000-4000-8000-0000000000a1";
        let answers = json!({
            "https://api.ashbyhq.com/posting-api/job-board/example": { "jobs": [
                { "id": "other", "descriptionPlain": "Another job. 9 years needed." },
                { "id": ashby, "descriptionPlain": "We build things.\nYou bring 4+ years of hands-on experience in DevOps.\nLunch is free." }
            ] },
            "https://boards-api.greenhouse.io/v1/boards/example/jobs/42": {
                "content": format!("&lt;p&gt;About us&lt;/p&gt;&lt;ul&gt;&lt;li&gt;Final-year students welcome&lt;/li&gt;&lt;/ul&gt;{}", "<div>".repeat(5000))
            },
            "https://api.lever.co/v0/postings/example/abc-1": {
                "descriptionPlain": "Join us.",
                "lists": [{ "text": "You", "content": "<li>Minimum 2 years of experience</li>" }]
            },
            "https://example.recruitee.com/api/offers/data-analyst": {
                "offer": { "requirements": "<p>1-3 years with SQL</p>", "description": "<p>Hello</p>" }
            },
            "https://apply.workable.com/api/v2/accounts/example/jobs/AB12": {
                "requirements": "<p>5 years of Python</p>"
            },
            "https://apply.workable.com/api/v2/accounts/example/jobs/CD34": {
                "state": "archived", "requirements": "<p>5 years of Go</p>"
            },
            "https://api.smartrecruiters.com/v1/companies/Example/postings/777": {
                "jobAd": { "sections": { "qualifications": { "text": "<p>No experience needed</p>" } } }
            }
        });
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = asked.clone();
        let reader = create_job_texts(Some(Box::new(move |address: &str, _| {
            seen.lock().unwrap().push(address.to_string());
            if address.ends_with("broken") {
                return Ok((500, Vec::new()));
            }
            if address.ends_with("unreachable") {
                return Err("Nod could not read a job's text: no connection.".to_string());
            }
            if address.ends_with("page") {
                return Ok((200, b"<html>Sign in</html>".to_vec()));
            }
            Ok(answers.get(address).map_or((404, Vec::new()), |answer| {
                (200, answer.to_string().into_bytes())
            }))
        })));
        let first = format!("https://jobs.ashbyhq.com/example/{ashby}");
        let applying = format!("{first}/application");
        let jobs = [
            (first.as_str(), "You bring 4+ years of hands-on experience"),
            (applying.as_str(), "You bring 4+ years"),
            (
                "https://job-boards.greenhouse.io/example/jobs/42?gh_src=x",
                "Final-year students welcome",
            ),
            (
                "https://jobs.lever.co/example/abc-1",
                "Minimum 2 years of experience",
            ),
            (
                "https://example.recruitee.com/o/data-analyst",
                "1-3 years with SQL",
            ),
            (
                "https://apply.workable.com/example/j/AB12/",
                "5 years of Python",
            ),
            (
                "https://jobs.smartrecruiters.com/Example/777-analyst",
                "No experience needed",
            ),
        ];
        let missing = [
            "https://jobs.lever.co/example/gone",
            "https://jobs.ashbyhq.com/example/00000000-0000-4000-8000-0000000000b2",
            "https://apply.workable.com/example/j/CD34",
        ];
        let failing = [
            "https://jobs.lever.co/example/broken",
            "https://jobs.lever.co/example/unreachable",
            "https://jobs.lever.co/example/page",
        ];
        let urls: Vec<&str> = jobs
            .iter()
            .map(|(url, _)| *url)
            .chain(missing)
            .chain(failing)
            .collect();
        let found = read(&reader, &urls);
        for (url, expected) in jobs {
            let text = found.texts.get(url).map_or("", String::as_str);
            assert!(asked_for(text, 600).starts_with(expected), "{url}: {text}");
        }
        let mut gone: Vec<&str> = found.gone.iter().map(String::as_str).collect();
        gone.sort_unstable();
        let mut expected = missing.to_vec();
        expected.sort_unstable();
        assert_eq!(gone, expected);
        let mut problems = found.problems.clone();
        problems.sort_unstable();
        assert_eq!(
            problems,
            [
                "Nod could not read a job's text: no connection.",
                "api.lever.co answered HTTP 500 for a job's text.",
                "api.lever.co sent a job record that isn't JSON (line 1, column 1).",
            ]
        );
        assert_eq!(
            asked
                .lock()
                .unwrap()
                .iter()
                .filter(|url| url.contains("ashbyhq"))
                .count(),
            1
        );
        for url in [
            "https://www.linkedin.com/jobs/view/1",
            "https://example.com/jobs/1",
            "https://jobs.ashbyhq.com.evil.example/example/1",
            "https://jobs.lever.co/..%2F..%2Fadmin/1",
            "https://jobs.lever.co/example",
            "not a link",
        ] {
            assert!(!reader.reads(url), "{url}");
        }
    }

    #[test]
    fn a_hiring_system_on_a_private_address_is_never_read_or_called_closed() {
        struct Private;
        impl DnsResolver for Private {
            fn resolve(&self, _: &str, _: u16) -> Result<Vec<IpAddr>, String> {
                Ok(vec![IpAddr::from([127, 0, 0, 1])])
            }
        }
        let reader = create_job_texts(Some(Box::new(|address: &str, within| {
            public_request(&Private, address, within)
        })));
        let url = "https://example.recruitee.com/o/data-analyst";
        let found = read(&reader, &[url]);
        assert!(found.texts.is_empty() && found.gone.is_empty());
        assert!(
            found.problems[0].contains("private_ip_rejected"),
            "{:?}",
            found.problems
        );
    }

    #[test]
    fn a_stopped_read_asks_for_nothing_more() {
        let reader = create_job_texts(Some(Box::new(|_: &str, _| panic!("asked after a stop"))));
        let found = reader.read(
            &["https://jobs.lever.co/example/abc-1".to_string()],
            &Signal {
                deadline: Instant::now() + Duration::from_secs(5),
                stopped: &|| true,
            },
        );
        assert!(found.texts.is_empty() && found.gone.is_empty() && found.problems.is_empty());
    }
}
