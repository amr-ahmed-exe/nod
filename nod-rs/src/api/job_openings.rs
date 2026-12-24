use super::job_sources::{clean, fold};
use super::{job_postings, jobs, text};
use crate::db::Store;
use crate::util::iso_now;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

const QUICK_MOST: f64 = 3.5;
const OPTIONS_SHOWN: usize = 40;
pub(super) const WRONG_POSTING: &str =
    "That posting isn't one of this person's company's postings.";
pub(super) const CLOSED_POSTING: &str =
    "That job is closed: it's no longer in the company's hiring system. Choose another one.";

pub(super) type Failure = (u16, String);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum By {
    Owner,
    Guess,
}

impl By {
    fn name(self) -> &'static str {
        match self {
            By::Owner => "owner",
            By::Guess => "guess",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct StoredOpening {
    pub by: By,
    pub posting_id: Option<String>,
    pub title: String,
    pub programme: String,
    pub track: String,
}

impl StoredOpening {
    pub(super) fn value(&self) -> Value {
        let mut value = json!({
            "by": self.by.name(),
            "title": self.title,
            "programme": self.programme,
            "track": self.track
        });
        if let Some(id) = &self.posting_id {
            value["postingId"] = json!(id);
        }
        value
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum OpeningChoice {
    Posting(String),
    Programme {
        programme: String,
        track: Option<String>,
    },
    Position(String),
}

impl OpeningChoice {
    pub(super) fn typed_names(self, clean_name: impl Fn(&str) -> String) -> Result<Self, String> {
        let needed = |value: String| {
            let kept = clean_name(&value);
            if kept.is_empty() {
                Err("The position needs a name.".to_string())
            } else {
                Ok(kept)
            }
        };
        Ok(match self {
            Self::Posting(id) => Self::Posting(id),
            Self::Programme { programme, track } => Self::Programme {
                programme: needed(programme)?,
                track: track.map(needed).transpose()?,
            },
            Self::Position(position) => Self::Position(needed(position)?),
        })
    }
}

#[derive(Default)]
pub(super) struct OpeningInputs {
    pub posting_id: String,
    pub programme: String,
    pub track: String,
    pub role: String,
}

impl OpeningInputs {
    pub(super) fn from_map(map: &Map<String, Value>) -> Self {
        let field = |key: &str| {
            map.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        Self {
            posting_id: field("postingId"),
            programme: field("programme"),
            track: field("track"),
            role: field("role"),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        [&self.posting_id, &self.programme, &self.track, &self.role]
            .iter()
            .all(|value| value.is_empty())
    }
}

fn word(value: &str) -> String {
    clean(value, 160).replace(['{', '}'], "").trim().to_string()
}

fn choice_name(map: &Map<String, Value>, key: &str) -> Result<String, String> {
    let value = map
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| value.chars().count() <= 1000)
        .map(word)
        .unwrap_or_default();
    if value.is_empty() {
        Err(format!("The position's {key} needs a name."))
    } else {
        Ok(value)
    }
}

pub(super) fn opening_choice(value: &Value) -> Result<OpeningChoice, String> {
    const SHAPE: &str =
        "The position needs a postingId, a programme with an optional track, or a position.";
    let map = value.as_object().ok_or_else(|| SHAPE.to_string())?;
    let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
    keys.sort_unstable();
    match keys.as_slice() {
        ["postingId"] => map["postingId"]
            .as_str()
            .filter(|id| is_uuid(id))
            .map(|id| OpeningChoice::Posting(id.to_ascii_lowercase()))
            .ok_or_else(|| "The position's postingId must be a posting id.".to_string()),
        ["programme"] => Ok(OpeningChoice::Programme {
            programme: choice_name(map, "programme")?,
            track: None,
        }),
        ["programme", "track"] => Ok(OpeningChoice::Programme {
            programme: choice_name(map, "programme")?,
            track: Some(choice_name(map, "track")?),
        }),
        ["position"] => Ok(OpeningChoice::Position(choice_name(map, "position")?)),
        _ => Err(SHAPE.to_string()),
    }
}

fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(super) fn saved_opening(value: &Value) -> Option<StoredOpening> {
    let field = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    let by = match value.get("by").and_then(Value::as_str)? {
        "owner" => By::Owner,
        "guess" => By::Guess,
        _ => return None,
    };
    let posting_id = match value.get("postingId") {
        None => None,
        Some(id) => Some(id.as_str().filter(|id| is_uuid(id))?.to_string()),
    };
    Some(StoredOpening {
        by,
        posting_id,
        title: field("title")?,
        programme: field("programme")?,
        track: field("track")?,
    })
}

pub(super) fn opening_name(opening: &StoredOpening) -> String {
    if !opening.title.is_empty() {
        return opening.title.clone();
    }
    [&opening.programme, &opening.track]
        .into_iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<String>>()
        .join(", ")
}

pub(super) fn opening_words(opening: &StoredOpening) -> Vec<String> {
    let track = if opening.title.is_empty() {
        opening.track.as_str()
    } else {
        ""
    };
    [opening.title.as_str(), opening.programme.as_str(), track]
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

pub(super) fn names_opening(text: &str, opening: Option<&StoredOpening>) -> bool {
    let Some(opening) = opening else {
        return true;
    };
    let names: Vec<&String> = [&opening.title, &opening.programme]
        .into_iter()
        .filter(|name| !name.is_empty())
        .collect();
    let folded = fold(text);
    names.is_empty() || names.iter().any(|name| folded.contains(&fold(name)))
}

pub(super) fn drops(text: &str, base: &str, words: &[String]) -> bool {
    let (text, base) = (fold(text), fold(base));
    words.iter().any(|entry| {
        let entry = fold(entry);
        base.contains(&entry) && !text.contains(&entry)
    })
}

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?-u:\b)[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)*\.(?:com|net|org|io|me|co|ly|app|dev|xyz|info|link|site|online|top|ru|cn)(?-u:\b)(?:/\S*)?")
        .expect("address pattern")
});
static PRODUCT_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:asp|vb|ado|ml|socket)\.(?:net|io)(?-u:\b)").expect("product pattern")
});
static CONTACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\[([^\]\n]*)\]\([^)\n]*\)|(?-u:\b)[a-z][a-z0-9+.-]*://\S+|(?-u:\b)www\.\S+|(?-u:\b)(?:tg|mailto|tel|sms|javascript|data):\S+|[A-Za-z0-9_.+-]+@[A-Za-z0-9_-]+\.[A-Za-z0-9_.-]+|(?P<before>^|[^A-Za-z0-9_@])@[A-Za-z0-9_]+|\+?[0-9](?:[\s().-]?[0-9]){8,}")
        .expect("contact pattern")
});
static EMPTY_PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[(\[][\s,;]*[)\]]|[<>`]").expect("pair pattern"));

fn without_addresses(value: &str) -> String {
    let Some(found) = ADDRESS.find(value) else {
        return value.to_string();
    };
    let head = &value[..found.start()];
    match PRODUCT_NAME.find(found.as_str()) {
        Some(product) => {
            let end = found.start() + product.end();
            format!("{}{}", &value[..end], without_addresses(&value[end..]))
        }
        None => format!("{head} {}", without_addresses(&value[found.end()..])),
    }
}

pub(super) fn from_posting(value: &str) -> String {
    let contacts = CONTACT.replace_all(value, "${before} ${1} ");
    let addresses = without_addresses(&contacts);
    let kept = word(&EMPTY_PAIR.replace_all(&addresses, " "));
    if kept == value {
        kept
    } else {
        from_posting(&kept)
    }
}

struct Programme {
    name: String,
    company: String,
    tracks: Vec<String>,
}

struct Offered {
    all: Vec<usize>,
    here: Vec<usize>,
    fitting: Vec<usize>,
    role: String,
    programmes: Vec<Programme>,
}

impl Offered {
    fn here(&self) -> impl Iterator<Item = &Programme> {
        self.here.iter().map(|index| &self.programmes[*index])
    }

    fn all(&self) -> impl Iterator<Item = &Programme> {
        self.all.iter().map(|index| &self.programmes[*index])
    }

    fn fitting(&self) -> impl Iterator<Item = &Programme> {
        self.fitting.iter().map(|index| &self.programmes[*index])
    }
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn programmes(store: &Store, owner: &str, company_id: &str) -> Offered {
    let state = jobs::profile_state(store);
    let profile = &state["profile"];
    let programmes: Vec<Programme> = profile
        .get("programmes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|entry| Programme {
                    name: text(entry, "name"),
                    company: text(entry, "company"),
                    tracks: strings(entry, "tracks"),
                })
                .collect()
        })
        .unwrap_or_default();
    let here: Vec<usize> = (0..programmes.len())
        .filter(|index| {
            let company = &programmes[*index].company;
            !company.is_empty()
                && jobs::company_named(store, owner, company).as_deref() == Some(company_id)
        })
        .collect();
    let fitting = if here.is_empty() {
        (0..programmes.len())
            .filter(|index| programmes[*index].company.is_empty())
            .collect()
    } else {
        here.clone()
    };
    let roles = strings(profile, "targetRoles");
    let role = match roles.as_slice() {
        [role] => word(role),
        _ => String::new(),
    };
    Offered {
        all: (0..programmes.len()).collect(),
        here,
        fitting,
        role,
        programmes,
    }
}

#[derive(Clone)]
struct Posting {
    id: String,
    title: String,
    programme: String,
    track: String,
    status: String,
    closed: bool,
    score: Option<f64>,
    score_kind: String,
    first_seen_at: String,
}

fn posting_of(doc: &Value) -> Posting {
    Posting {
        id: text(doc, "id"),
        title: text(doc, "title"),
        programme: text(doc, "programme"),
        track: text(doc, "track"),
        status: text(doc, "status"),
        closed: job_postings::closed(doc),
        score: doc.get("score").and_then(Value::as_f64),
        score_kind: text(doc, "scoreKind"),
        first_seen_at: text(doc, "firstSeenAt"),
    }
}

fn worth_asking(posting: &Posting) -> bool {
    matches!(posting.status.as_str(), "new" | "shortlisted")
        && posting.score.is_none_or(|score| score >= 3.0)
}

fn of_posting(posting: &Posting, by: By) -> StoredOpening {
    StoredOpening {
        by,
        posting_id: Some(posting.id.clone()),
        title: from_posting(&posting.title),
        programme: from_posting(&posting.programme),
        track: from_posting(&posting.track),
    }
}

fn of_programme(name: &str, tracks: &[String], by: By, track: &str) -> StoredOpening {
    let track = match tracks {
        _ if !track.is_empty() => track.to_string(),
        [only] => word(only),
        _ => String::new(),
    };
    StoredOpening {
        by,
        posting_id: None,
        title: String::new(),
        programme: word(name),
        track,
    }
}

fn choice_of(opening: &StoredOpening) -> Value {
    if let Some(id) = &opening.posting_id {
        json!({ "postingId": id })
    } else if !opening.title.is_empty() {
        json!({ "position": opening.title })
    } else if opening.track.is_empty() {
        json!({ "programme": opening.programme })
    } else {
        json!({ "programme": opening.programme, "track": opening.track })
    }
}

fn track_of(offered: &Offered, title: &str, programme: &str, track: &str) -> String {
    if !track.is_empty() {
        return track.to_string();
    }
    let programme = fold(programme);
    let listed: Vec<&String> = if programme.is_empty() {
        offered.all().flat_map(|entry| &entry.tracks).collect()
    } else {
        offered
            .here()
            .chain(offered.all())
            .find(|entry| fold(&entry.name) == programme)
            .map(|entry| entry.tracks.iter().collect())
            .unwrap_or_default()
    };
    let mut tracks: Vec<String> = Vec::new();
    for entry in listed {
        let entry = word(entry);
        if !tracks.contains(&entry) {
            tracks.push(entry);
        }
    }
    if let [only] = tracks.as_slice() {
        return only.clone();
    }
    if !programme.is_empty() {
        return String::new();
    }
    let title = format!(" {} ", fold(title));
    let in_title: Vec<String> = tracks
        .into_iter()
        .filter(|track| title.contains(&format!(" {} ", fold(track))))
        .collect();
    match in_title.as_slice() {
        [only] => only.clone(),
        _ => String::new(),
    }
}

fn uses(store: &Store) -> BTreeSet<String> {
    jobs::saved_templates(store)
        .iter()
        .flat_map(|template| jobs::used_placeholders(&text(template, "body")))
        .collect()
}

fn both(uses: &BTreeSet<String>) -> bool {
    uses.contains("role") && uses.contains("programme")
}

fn higher_first(left: Option<f64>, right: Option<f64>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => right.partial_cmp(&left).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn postings(store: &Store, owner: &str, company_id: &str, uses: &BTreeSet<String>) -> Vec<Posting> {
    let need_both = both(uses);
    let need_track = need_both && uses.contains("track");
    let complete = |posting: &Posting| {
        (!need_both || !posting.programme.is_empty()) && (!need_track || !posting.track.is_empty())
    };
    let capped = |posting: &Posting| {
        posting.score.map(|score| {
            if posting.score_kind != "full" && score > QUICK_MOST {
                QUICK_MOST
            } else {
                score
            }
        })
    };
    let mut rows: Vec<Posting> = jobs::owned_docs(store, "job_postings", owner)
        .iter()
        .filter(|doc| {
            text(doc, "companyId") == company_id
                && text(doc, "status") != "skipped"
                && !job_postings::closed(doc)
        })
        .map(posting_of)
        .collect();
    rows.sort_by(|left, right| {
        (left.status == "applied")
            .cmp(&(right.status == "applied"))
            .then_with(|| complete(right).cmp(&complete(left)))
            .then_with(|| higher_first(capped(left), capped(right)))
            .then_with(|| higher_first(left.score, right.score))
            .then_with(|| right.first_seen_at.cmp(&left.first_seen_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    rows
}

fn known(store: &Store, owner: &str, company_id: &str, id: &str) -> Option<Posting> {
    jobs::owned_get(store, "job_postings", owner, id)
        .filter(|doc| text(doc, "companyId") == company_id)
        .map(|doc| posting_of(&doc))
}

fn named(store: &Store, owner: &str, company_id: &str, id: &str) -> Result<StoredOpening, Failure> {
    let Some(mut doc) = jobs::owned_get(store, "job_postings", owner, id)
        .filter(|doc| text(doc, "companyId") == company_id)
    else {
        return Err((404, WRONG_POSTING.to_string()));
    };
    let posting = posting_of(&doc);
    if posting.closed {
        return Err((409, CLOSED_POSTING.to_string()));
    }
    if posting.status == "skipped" {
        doc["status"] = json!("shortlisted");
        doc["revision"] = json!(doc.get("revision").and_then(Value::as_i64).unwrap_or(0) + 1);
        doc["updatedAt"] = json!(iso_now());
        store
            .put("job_postings", id, &doc)
            .map_err(|error| (500, error))?;
    }
    Ok(of_posting(&posting, By::Owner))
}

fn guess(store: &Store, owner: &str, company_id: &str) -> Option<StoredOpening> {
    let offered = programmes(store, owner, company_id);
    let only = |entry: &Programme| of_programme(&entry.name, &entry.tracks, By::Guess, "");
    if !offered.here.is_empty() {
        return match offered.here().collect::<Vec<&Programme>>().as_slice() {
            [entry] => Some(only(entry)),
            _ => None,
        };
    }
    if let Some(best) = postings(store, owner, company_id, &uses(store))
        .iter()
        .find(|posting| worth_asking(posting))
    {
        return Some(of_posting(best, By::Guess));
    }
    if let [entry] = offered.fitting().collect::<Vec<&Programme>>().as_slice() {
        return Some(only(entry));
    }
    (!offered.role.is_empty()).then(|| StoredOpening {
        by: By::Guess,
        posting_id: None,
        title: offered.role.clone(),
        programme: String::new(),
        track: String::new(),
    })
}

fn usable(store: &Store, owner: &str, company_id: &str, value: &Value) -> Option<StoredOpening> {
    let opening = saved_opening(value)?;
    let Some(id) = &opening.posting_id else {
        if opening.by == By::Owner {
            return Some(opening);
        }
        let offered = programmes(store, owner, company_id);
        if !opening.title.is_empty() {
            return (opening.title != offered.role).then_some(opening);
        }
        let entry = offered
            .here()
            .find(|entry| fold(&entry.name) == fold(&opening.programme))?;
        let track = entry
            .tracks
            .iter()
            .find(|known| fold(known) == fold(&opening.track))
            .map(String::as_str)
            .unwrap_or(if entry.tracks.len() == 1 {
                ""
            } else {
                opening.track.as_str()
            });
        return Some(of_programme(
            &entry.name,
            &entry.tracks,
            By::Guess,
            &word(track),
        ));
    };
    let posting = known(store, owner, company_id, id)?;
    if posting.closed {
        return None;
    }
    let fits = match opening.by {
        By::Owner => posting.status != "skipped",
        By::Guess => worth_asking(&posting),
    };
    fits.then_some(opening)
}

pub(super) fn for_company(store: &Store, owner: &str, company_id: &str) -> Option<StoredOpening> {
    let company = jobs::owned_get(store, "job_companies", owner, company_id)?;
    usable(store, owner, company_id, &company["opening"])
        .or_else(|| guess(store, owner, company_id))
}

pub(super) fn for_person(
    store: &Store,
    owner: &str,
    company_id: &str,
    opening: &Value,
) -> Option<StoredOpening> {
    if let Some(own) = usable(store, owner, company_id, opening) {
        return Some(own);
    }
    let mut next = for_company(store, owner, company_id)?;
    if saved_opening(opening).is_some_and(|saved| saved.by == By::Guess) {
        next.by = By::Guess;
    }
    Some(next)
}

pub(super) fn chosen(
    store: &Store,
    owner: &str,
    company_id: &str,
    choice: &OpeningChoice,
) -> Result<StoredOpening, Failure> {
    Ok(match choice {
        OpeningChoice::Posting(id) => named(store, owner, company_id, id)?,
        OpeningChoice::Position(position) => StoredOpening {
            by: By::Owner,
            posting_id: None,
            title: position.clone(),
            programme: String::new(),
            track: String::new(),
        },
        OpeningChoice::Programme { programme, track } => {
            let offered = programmes(store, owner, company_id);
            let tracks = offered
                .all()
                .find(|entry| fold(&entry.name) == fold(programme))
                .map(|entry| entry.tracks.clone())
                .unwrap_or_default();
            of_programme(
                programme,
                &tracks,
                By::Owner,
                track.as_deref().unwrap_or(""),
            )
        }
    })
}

pub(super) fn typed(
    store: &Store,
    owner: &str,
    company_id: &str,
    opening: &Value,
    inputs: &OpeningInputs,
) -> Result<StoredOpening, Failure> {
    let role = word(&inputs.role);
    let programme = word(&inputs.programme);
    let nothing_named = role.is_empty() && programme.is_empty();
    let saved = if both(&uses(store)) || nothing_named {
        for_person(store, owner, company_id, opening)
    } else {
        None
    };
    let kept = saved.filter(|saved| saved.by == By::Owner || nothing_named);
    let before = if inputs.posting_id.is_empty() {
        kept
    } else {
        Some(named(store, owner, company_id, &inputs.posting_id)?)
    };
    let moved = !programme.is_empty()
        && before.as_ref().is_some_and(|before| {
            !before.programme.is_empty() && fold(&before.programme) != fold(&programme)
        });
    let track = word(&inputs.track);
    let corrected = !track.is_empty()
        && before
            .as_ref()
            .is_some_and(|before| !before.track.is_empty() && fold(&before.track) != fold(&track));
    let by = if !nothing_named || !inputs.posting_id.is_empty() || corrected {
        By::Owner
    } else {
        before.as_ref().map_or(By::Owner, |before| before.by)
    };
    let posting_id = before
        .as_ref()
        .and_then(|before| before.posting_id.clone())
        .filter(|_| !inputs.posting_id.is_empty() || role.is_empty());
    let field = |typed: String, kept: fn(&StoredOpening) -> &String| {
        if typed.is_empty() {
            before.as_ref().map(kept).cloned().unwrap_or_default()
        } else {
            typed
        }
    };
    Ok(StoredOpening {
        by,
        posting_id,
        title: field(role, |before| &before.title),
        track: if moved && track.is_empty() {
            String::new()
        } else {
            field(track, |before| &before.track)
        },
        programme: field(programme, |before| &before.programme),
    })
}

pub(super) struct Values {
    pub role: String,
    pub programme: String,
    pub track: String,
}

pub(super) fn values(
    store: &Store,
    owner: &str,
    company_id: &str,
    opening: Option<&StoredOpening>,
    uses: &BTreeSet<String>,
) -> Values {
    let offered = programmes(store, owner, company_id);
    let title = opening.map_or("", |opening| opening.title.as_str());
    let own = opening.map_or("", |opening| opening.programme.as_str());
    let track = opening.map_or("", |opening| opening.track.as_str());
    let only = match offered.fitting().collect::<Vec<&Programme>>().as_slice() {
        [entry] => word(&entry.name),
        _ => String::new(),
    };
    let programme = if !own.is_empty() {
        own.to_string()
    } else if both(uses) {
        only
    } else {
        String::new()
    };
    let role = if !title.is_empty() {
        title.to_string()
    } else if both(uses) {
        offered.role.clone()
    } else if uses.contains("programme") {
        String::new()
    } else {
        own.to_string()
    };
    let track = track_of(&offered, title, &programme, track);
    let programme = if !programme.is_empty() || both(uses) {
        programme
    } else {
        title.to_string()
    };
    Values {
        role,
        programme,
        track,
    }
}

pub(super) struct Viewer(HashMap<String, Value>);

impl Viewer {
    pub(super) fn opening(&self, value: &Value) -> Value {
        match saved_opening(value) {
            Some(opening) => self.view(&opening),
            None => Value::Null,
        }
    }

    pub(super) fn view(&self, opening: &StoredOpening) -> Value {
        let name = opening_name(opening);
        if name.is_empty() {
            return Value::Null;
        }
        let posting = opening.posting_id.as_ref().and_then(|id| self.0.get(id));
        let closed = opening.posting_id.is_some()
            && posting.is_none_or(|posting| {
                job_postings::closed(posting) || text(posting, "status") == "skipped"
            });
        json!({
            "by": opening.by.name(),
            "name": name,
            "choice": choice_of(opening),
            "url": posting.and_then(|posting| super::job_sources::job_url(&text(posting, "url"))),
            "closed": closed,
            "score": posting.and_then(|posting| posting.get("score").cloned()),
            "quick": posting.is_some_and(|posting| text(posting, "scoreKind") == "short")
        })
    }
}

pub(super) fn viewer(store: &Store, owner: &str) -> Viewer {
    Viewer(
        jobs::owned_docs(store, "job_postings", owner)
            .into_iter()
            .map(|posting| (text(&posting, "id"), posting))
            .collect(),
    )
}

pub(super) fn tool_opening(view: &Value) -> Value {
    let Some(view) = view.as_object() else {
        return Value::Null;
    };
    let mut opening = json!({ "by": view["by"], "name": view["name"] });
    if let Some(choice) = view["choice"].as_object() {
        for (key, value) in choice {
            opening[key.as_str()] = value.clone();
        }
    }
    opening
}

pub(super) fn choices(store: &Store, owner: &str, company_id: &str) -> Vec<Value> {
    let offered = programmes(store, owner, company_id);
    let option = |opening: StoredOpening, posting: Option<&Posting>| {
        json!({
            "choice": choice_of(&opening),
            "name": opening_name(&opening),
            "score": posting.and_then(|posting| posting.score),
            "quick": posting.is_some_and(|posting| posting.score_kind == "short")
        })
    };
    let mut options = Vec::new();
    for entry in offered.fitting() {
        let tracks: Vec<String> = if entry.tracks.is_empty() {
            vec![String::new()]
        } else {
            entry.tracks.clone()
        };
        for track in tracks {
            let opening = of_programme(&entry.name, &entry.tracks, By::Owner, &word(&track));
            options.push(option(opening, None));
        }
    }
    options.extend(
        postings(store, owner, company_id, &BTreeSet::new())
            .iter()
            .take(OPTIONS_SHOWN)
            .map(|posting| option(of_posting(posting, By::Owner), Some(posting))),
    );
    options
}

fn save_opening(store: &Store, person: &mut Value, opening: &StoredOpening) {
    person["opening"] = opening.value();
    if let Err(error) = store.put("job_people", &text(person, "id"), person) {
        eprintln!("Could not save the job a person is asked about: {error}");
    }
}

pub fn adopt(store: &Store, owner: &str) {
    for mut person in jobs::owned_docs(store, "job_people", owner) {
        if !person["opening"].is_null()
            || !matches!(text(&person, "status").as_str(), "invited" | "accepted")
        {
            continue;
        }
        let company_id = text(&person, "companyId");
        let mut inputs = person["draftInputs"]
            .as_object()
            .map(OpeningInputs::from_map)
            .unwrap_or_default();
        let open = !inputs.posting_id.is_empty()
            && known(store, owner, &company_id, &inputs.posting_id)
                .is_some_and(|posting| !posting.closed && posting.status != "skipped");
        if !open {
            inputs.posting_id = String::new();
        }
        if !inputs.is_empty() {
            match typed(store, owner, &company_id, &Value::Null, &inputs) {
                Ok(opening) => save_opening(store, &mut person, &opening),
                Err((_, error)) => {
                    eprintln!("Could not keep the job an earlier message asked about: {error}");
                }
            }
            continue;
        }
        let draft = text(&person, "draft");
        let best = for_company(store, owner, &company_id);
        let mut others = Vec::new();
        if !draft.is_empty() {
            let offered = programmes(store, owner, &company_id);
            others.extend(
                offered
                    .fitting()
                    .map(|entry| of_programme(&entry.name, &entry.tracks, By::Guess, "")),
            );
            others.extend(
                postings(store, owner, &company_id, &BTreeSet::new())
                    .iter()
                    .map(|posting| of_posting(posting, By::Guess)),
            );
            others.sort_by_key(|opening| std::cmp::Reverse(opening_name(opening).chars().count()));
        }
        if let Some(opening) = best
            .into_iter()
            .chain(others)
            .find(|opening| draft.is_empty() || names_opening(&draft, Some(opening)))
        {
            save_opening(store, &mut person, &opening);
        }
    }
}
