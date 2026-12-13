use super::presentation::{Check, public_https};
use crate::util::is_uuid;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub(super) enum Kind {
    Text(usize),
    Block(usize),
    Link,
    Uuid,
    Id,
    Int(i64, i64),
    Num(f64, f64),
    Flag,
    Choice(&'static [&'static str]),
    Object(&'static [Field]),
    List(usize, usize, &'static Kind),
    Image,
    Column,
}

pub(super) struct Field {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

const fn req(name: &'static str, kind: Kind) -> Field {
    Field {
        name,
        kind,
        required: true,
    }
}

const fn opt(name: &'static str, kind: Kind) -> Field {
    Field {
        name,
        kind,
        required: false,
    }
}

const PHOTO: &[Field] = &[req("artifactId", Kind::Uuid), req("alt", Kind::Text(500))];
const PLACE: &[Field] = &[
    req("place", Kind::Text(80)),
    opt("time", Kind::Text(40)),
    opt("note", Kind::Text(80)),
];
const ROUTE_STOP: &[Field] = &[
    req("label", Kind::Text(40)),
    req("place", Kind::Text(80)),
    opt("detail", Kind::Text(160)),
];
const ROUTE: &[Field] = &[
    req("from", Kind::Object(PLACE)),
    req("to", Kind::Object(PLACE)),
    opt("middle", Kind::List(1, 3, &Kind::Text(80))),
    opt("duration", Kind::Text(40)),
    opt("stops", Kind::List(1, 4, &Kind::Object(ROUTE_STOP))),
];
const LOCATION: &[Field] = &[
    req("latitude", Kind::Num(-90.0, 90.0)),
    req("longitude", Kind::Num(-180.0, 180.0)),
];
const FACT: &[Field] = &[req("label", Kind::Text(80)), req("value", Kind::Text(400))];
const LEG: &[Field] = &[
    req("from", Kind::Object(PLACE)),
    req("to", Kind::Object(PLACE)),
    req("name", Kind::Text(80)),
    opt("detail", Kind::Text(160)),
    opt("after", Kind::Text(160)),
];
const JOURNEY: &[Field] = &[
    req("label", Kind::Text(80)),
    opt("summary", Kind::Text(120)),
    req("legs", Kind::List(1, 8, &Kind::Object(LEG))),
];

pub(super) const ITEM_EXTRA: &[Field] = &[
    opt("route", Kind::Object(ROUTE)),
    opt("location", Kind::Object(LOCATION)),
    opt("facts", Kind::List(1, 12, &Kind::Object(FACT))),
    opt("journeys", Kind::List(1, 6, &Kind::Object(JOURNEY))),
    opt("image", Kind::Image),
];

const COMPARE_ROW: &[Field] = &[
    req("label", Kind::Text(60)),
    req("values", Kind::List(2, 4, &Kind::Text(80))),
    opt("best", Kind::Int(0, 3)),
    opt("amounts", Kind::List(2, 4, &Kind::Num(0.0, 1e12))),
];
const COMPARE: &[Field] = &[
    req("columns", Kind::List(2, 4, &Kind::Column)),
    opt("winner", Kind::Int(0, 3)),
    req("rows", Kind::List(1, 12, &Kind::Object(COMPARE_ROW))),
    opt("verdict", Kind::Text(240)),
    opt("note", Kind::Text(220)),
];

const DRAFT: &[Field] = &[
    req("status", Kind::Choice(&["draft", "sent", "scheduled"])),
    opt("via", Kind::Text(40)),
    opt("from", Kind::Text(320)),
    req("to", Kind::List(1, 20, &Kind::Text(320))),
    opt("cc", Kind::List(1, 20, &Kind::Text(320))),
    opt("subject", Kind::Text(300)),
    req("body", Kind::Block(8000)),
    opt("attachments", Kind::List(1, 10, &Kind::Text(160))),
    opt("when", Kind::Text(80)),
    opt("open", Kind::Link),
];

const DIAGRAM_NODE: &[Field] = &[
    req("id", Kind::Id),
    req("label", Kind::Text(120)),
    opt("detail", Kind::Text(300)),
];
const DIAGRAM_EDGE: &[Field] = &[
    req("from", Kind::Id),
    req("to", Kind::Id),
    opt("label", Kind::Text(120)),
];
const DIAGRAM: &[Field] = &[
    req("nodes", Kind::List(1, 20, &Kind::Object(DIAGRAM_NODE))),
    req("edges", Kind::List(0, 32, &Kind::Object(DIAGRAM_EDGE))),
];

const MAP_PLACE: &[Field] = &[
    req("id", Kind::Id),
    req("name", Kind::Text(120)),
    req("latitude", Kind::Num(-90.0, 90.0)),
    req("longitude", Kind::Num(-180.0, 180.0)),
    opt("description", Kind::Text(400)),
    opt("url", Kind::Link),
];
const MAP: &[Field] = &[req("places", Kind::List(1, 12, &Kind::Object(MAP_PLACE)))];

const RATING: &[Field] = &[
    req("value", Kind::Num(0.0, 100.0)),
    req("scale", Kind::Num(f64::MIN_POSITIVE, 100.0)),
    opt("count", Kind::Int(1, 1_000_000_000)),
    req("sourceLabel", Kind::Text(100)),
    req("url", Kind::Link),
    opt("summary", Kind::Text(600)),
];
const BOOKING_BASE: &[Field] = &[
    req("name", Kind::Text(160)),
    req(
        "status",
        Kind::Choice(&["option", "pending", "confirmed", "cancelled"]),
    ),
    req("facts", Kind::List(1, 16, &Kind::Object(FACT))),
    opt("url", Kind::Link),
    opt("photos", Kind::List(1, 4, &Kind::Object(PHOTO))),
    opt("notes", Kind::List(1, 6, &Kind::Text(300))),
    opt("rating", Kind::Object(RATING)),
];
const BOOKING_ALTERNATIVE: &Kind = &Kind::Object(BOOKING_BASE);
const BOOKING: &[Field] = &[
    req("name", Kind::Text(160)),
    req(
        "status",
        Kind::Choice(&["option", "pending", "confirmed", "cancelled"]),
    ),
    req("facts", Kind::List(1, 16, &Kind::Object(FACT))),
    opt("url", Kind::Link),
    opt("photos", Kind::List(1, 4, &Kind::Object(PHOTO))),
    opt("notes", Kind::List(1, 6, &Kind::Text(300))),
    opt("rating", Kind::Object(RATING)),
    opt("alternatives", Kind::List(1, 3, BOOKING_ALTERNATIVE)),
];

const CHART_POINT: &[Field] = &[
    req("label", Kind::Text(80)),
    req("value", Kind::Num(-1e12, 1e12)),
];
const CHART_SERIES: &[Field] = &[
    req("id", Kind::Id),
    req("label", Kind::Text(120)),
    req("points", Kind::List(1, 24, &Kind::Object(CHART_POINT))),
];
const CHART: &[Field] = &[
    req("chart", Kind::Choice(&["bar", "line", "pie", "donut"])),
    opt("xLabel", Kind::Text(80)),
    opt("yLabel", Kind::Text(80)),
    opt("unit", Kind::Text(32)),
    req("series", Kind::List(1, 3, &Kind::Object(CHART_SERIES))),
];

const AIRPORT: &[Field] = &[
    req("airport", Kind::Text(80)),
    opt("date", Kind::Text(40)),
    req("time", Kind::Text(80)),
    opt("timeZone", Kind::Text(80)),
    opt("terminal", Kind::Text(40)),
];
const TECHNICAL_STOP: &[Field] = &[
    req("airport", Kind::Text(80)),
    opt("duration", Kind::Text(80)),
    opt("details", Kind::Text(300)),
];
const CONNECTION: &[Field] = &[
    opt("duration", Kind::Text(80)),
    req("airportChange", Kind::Choice(&["yes", "no", "unknown"])),
    req("selfTransfer", Kind::Choice(&["yes", "no", "unknown"])),
    opt("details", Kind::Text(400)),
];
const SEGMENT: &[Field] = &[
    req("airline", Kind::Text(80)),
    opt("flightNumber", Kind::Text(40)),
    opt("operatedBy", Kind::Text(80)),
    opt("aircraft", Kind::Text(120)),
    opt("cabin", Kind::Text(80)),
    opt("duration", Kind::Text(80)),
    req("departure", Kind::Object(AIRPORT)),
    req("arrival", Kind::Object(AIRPORT)),
    opt(
        "technicalStops",
        Kind::List(0, 4, &Kind::Object(TECHNICAL_STOP)),
    ),
    opt("connectionAfter", Kind::Object(CONNECTION)),
];
const FLIGHT_JOURNEY: &[Field] = &[
    req("id", Kind::Id),
    req("label", Kind::Text(80)),
    opt("duration", Kind::Text(80)),
    req("segments", Kind::List(1, 8, &Kind::Object(SEGMENT))),
];
const FLIGHT_OPTION: &[Field] = &[
    req("id", Kind::Id),
    opt("label", Kind::Text(120)),
    opt("status", Kind::Choice(&["booked", "option", "unknown"])),
    opt("bookingReference", Kind::Text(80)),
    opt("price", Kind::Text(80)),
    opt("baggage", Kind::Text(200)),
    opt("url", Kind::Link),
    opt("recommended", Kind::Flag),
    req("journeys", Kind::List(1, 6, &Kind::Object(FLIGHT_JOURNEY))),
];
const FLIGHTS: &[Field] = &[req(
    "options",
    Kind::List(1, 8, &Kind::Object(FLIGHT_OPTION)),
)];

pub(super) const CARD_TYPES: [&str; 9] = [
    "facts", "items", "compare", "draft", "diagram", "map", "booking", "chart", "flights",
];

pub(super) fn fields_of(card_type: &str) -> Option<&'static [Field]> {
    Some(match card_type {
        "compare" => COMPARE,
        "draft" => DRAFT,
        "diagram" => DIAGRAM,
        "map" => MAP,
        "booking" => BOOKING,
        "chart" => CHART,
        "flights" => FLIGHTS,
        _ => return None,
    })
}

pub(super) const COMMON_KEYS: [&str; 6] =
    ["type", "version", "title", "caption", "sources", "asOf"];

impl Check<'_> {
    pub(super) fn fields(
        &mut self,
        path: &str,
        object: &Map<String, Value>,
        fields: &[Field],
        out: &mut Map<String, Value>,
    ) {
        for field in fields {
            let full = format!("{path}.{}", field.name);
            match object.get(field.name) {
                None | Some(Value::Null) => {
                    if field.required {
                        self.problem(&full, "is required");
                    }
                }
                Some(value) => {
                    if let Some(checked) = self.value(&full, &field.kind, value) {
                        out.insert(field.name.to_string(), checked);
                    }
                }
            }
        }
    }

    fn text(&mut self, path: &str, value: &Value, max: usize, block: bool) -> Option<Value> {
        let Some(raw) = value.as_str() else {
            self.problem(path, "must be text");
            return None;
        };
        let text = raw.trim();
        if text.is_empty() {
            self.problem(path, "must not be empty");
            return None;
        }
        if text.chars().count() > max {
            self.problem(path, &format!("must be at most {max} characters"));
            return None;
        }
        let bad = |c: char| c.is_control() && !(block && matches!(c, '\n' | '\r' | '\t'));
        if text.chars().any(bad) {
            self.problem(path, "must not contain control characters");
            return None;
        }
        Some(json!(text))
    }

    fn whole(&mut self, path: &str, value: &Value, min: i64, max: i64) -> Option<Value> {
        let number = value.as_i64().or_else(|| {
            value
                .as_f64()
                .filter(|n| n.fract() == 0.0)
                .map(|n| n as i64)
        });
        match number {
            Some(number) if (min..=max).contains(&number) => Some(json!(number)),
            Some(_) => {
                self.problem(path, &format!("must be a whole number from {min} to {max}"));
                None
            }
            None => {
                self.problem(path, "must be a whole number");
                None
            }
        }
    }

    fn number(&mut self, path: &str, value: &Value, min: f64, max: f64) -> Option<Value> {
        match value.as_f64().filter(|n| n.is_finite()) {
            Some(number) if number >= min && number <= max => Some(json!(number)),
            Some(_) => {
                self.problem(path, &format!("must be a number from {min} to {max}"));
                None
            }
            None => {
                self.problem(path, "must be a number");
                None
            }
        }
    }

    pub(super) fn value(&mut self, path: &str, kind: &Kind, value: &Value) -> Option<Value> {
        match kind {
            Kind::Text(max) => self.text(path, value, *max, false),
            Kind::Block(max) => self.text(path, value, *max, true),
            Kind::Link => {
                let text = self.text(path, value, 2048, false)?;
                if public_https(text.as_str().unwrap_or_default()) {
                    Some(text)
                } else {
                    self.problem(
                        path,
                        "must be a public HTTPS link without credentials or private paths",
                    );
                    None
                }
            }
            Kind::Uuid => {
                let text = self.text(path, value, 36, false)?;
                if is_uuid(text.as_str().unwrap_or_default()) {
                    Some(text)
                } else {
                    self.problem(path, "must be a UUID");
                    None
                }
            }
            Kind::Id => {
                let text = self.text(path, value, 40, false)?;
                let valid = text
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
                if valid {
                    Some(text)
                } else {
                    self.problem(path, "may only contain letters, digits, - and _");
                    None
                }
            }
            Kind::Int(min, max) => self.whole(path, value, *min, *max),
            Kind::Num(min, max) => self.number(path, value, *min, *max),
            Kind::Flag => {
                if value.is_boolean() {
                    Some(value.clone())
                } else {
                    self.problem(path, "must be true or false");
                    None
                }
            }
            Kind::Choice(options) => match value.as_str() {
                Some(choice) if options.contains(&choice) => Some(json!(choice)),
                _ => {
                    self.problem(path, &format!("must be one of {}", options.join(", ")));
                    None
                }
            },
            Kind::Object(fields) => {
                let object = self.object(path, value)?;
                let names: Vec<&str> = fields.iter().map(|field| field.name).collect();
                self.keys(path, object, &names);
                let mut out = Map::new();
                self.fields(path, object, fields, &mut out);
                Some(Value::Object(out))
            }
            Kind::List(min, max, item) => {
                let Some(list) = value.as_array() else {
                    self.problem(path, "must be a list");
                    return None;
                };
                if list.len() < *min || list.len() > *max {
                    self.problem(path, &format!("needs {min} to {max} entries"));
                    return None;
                }
                let checked: Vec<Value> = list
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| {
                        self.value(&format!("{path}[{index}]"), item, entry)
                    })
                    .collect();
                Some(Value::Array(checked))
            }
            Kind::Image => {
                if value.is_object() {
                    self.value(path, &Kind::Object(PHOTO), value)
                } else {
                    self.value(path, &Kind::Link, value)
                }
            }
            Kind::Column => {
                if value.is_string() {
                    self.text(path, value, 60, false)
                } else {
                    self.value(path, &Kind::Object(COLUMN), value)
                }
            }
        }
    }
}

const COLUMN: &[Field] = &[
    req("label", Kind::Text(60)),
    opt("sub", Kind::Text(60)),
    opt("image", Kind::Image),
    opt("url", Kind::Link),
];

fn unique<'a>(values: impl IntoIterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    values.into_iter().all(|value| seen.insert(value))
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn list_of<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(super) fn relations(check: &mut Check, card_type: &str, card: &Map<String, Value>) {
    let card = Value::Object(card.clone());
    match card_type {
        "compare" => compare(check, &card),
        "diagram" => {
            let nodes: Vec<&str> = list_of(&card, "nodes")
                .iter()
                .map(|node| text_of(node, "id"))
                .collect();
            if !unique(nodes.iter().copied()) {
                check.problem("card.nodes", "node ids must be unique");
            }
            for edge in list_of(&card, "edges") {
                if !nodes.contains(&text_of(edge, "from")) || !nodes.contains(&text_of(edge, "to"))
                {
                    check.problem("card.edges", "every edge must join two existing node ids");
                }
            }
        }
        "map" => {
            if !unique(
                list_of(&card, "places")
                    .iter()
                    .map(|place| text_of(place, "id")),
            ) {
                check.problem("card.places", "place ids must be unique");
            }
        }
        "booking" => {
            let mut venues = vec![&card];
            venues.extend(list_of(&card, "alternatives"));
            for venue in venues {
                if let Some(rating) = venue.get("rating") {
                    let value = rating.get("value").and_then(Value::as_f64).unwrap_or(0.0);
                    let scale = rating.get("scale").and_then(Value::as_f64).unwrap_or(0.0);
                    if value > scale {
                        check.problem("card.rating", "a rating cannot exceed its source scale");
                    }
                }
            }
        }
        "chart" => chart(check, &card),
        "flights" => flights(check, &card),
        _ => {}
    }
}

fn compare(check: &mut Check, card: &Value) {
    let columns = list_of(card, "columns").len();
    if let Some(winner) = card.get("winner").and_then(Value::as_u64)
        && winner as usize >= columns
    {
        check.problem("card.winner", "must point to a column");
    }
    for (index, row) in list_of(card, "rows").iter().enumerate() {
        let path = format!("card.rows[{index}]");
        if list_of(row, "values").len() != columns {
            check.problem(&path, "needs one value per column");
        }
        if row.get("amounts").is_some() && list_of(row, "amounts").len() != columns {
            check.problem(&path, "needs one amount per column");
        }
        if let Some(best) = row.get("best").and_then(Value::as_u64)
            && best as usize >= columns
        {
            check.problem(&path, "best must point to a column");
        }
    }
}

fn chart(check: &mut Check, card: &Value) {
    let series = list_of(card, "series");
    if !unique(series.iter().map(|entry| text_of(entry, "id"))) {
        check.problem("card.series", "series ids must be unique");
    }
    let labels = |entry: &Value| -> Vec<String> {
        list_of(entry, "points")
            .iter()
            .map(|point| text_of(point, "label").to_string())
            .collect()
    };
    if series
        .iter()
        .any(|entry| !unique(labels(entry).iter().map(String::as_str)))
    {
        check.problem(
            "card.series",
            "point labels must be unique within each series",
        );
    }
    let kind = text_of(card, "chart");
    let Some(first) = series.first() else {
        return;
    };
    if kind == "line" && series.iter().any(|entry| labels(entry) != labels(first)) {
        check.problem(
            "card.series",
            "line series must use the same point labels in the same order",
        );
    }
    if kind == "pie" || kind == "donut" {
        if series.len() != 1 {
            check.problem(
                "card.series",
                "a pie or donut chart needs exactly one series",
            );
        }
        let values: Vec<f64> = list_of(first, "points")
            .iter()
            .map(|point| point.get("value").and_then(Value::as_f64).unwrap_or(0.0))
            .collect();
        if values.len() > 12 {
            check.problem(
                "card.series",
                "a pie or donut chart can have at most 12 slices",
            );
        }
        if values.iter().any(|value| *value < 0.0) {
            check.problem("card.series", "pie and donut values cannot be negative");
        }
        if !values.iter().any(|value| *value > 0.0) {
            check.problem("card.series", "a pie or donut chart needs a positive value");
        }
    }
}

fn flights(check: &mut Check, card: &Value) {
    let options = list_of(card, "options");
    if !unique(options.iter().map(|option| text_of(option, "id"))) {
        check.problem("card.options", "flight ids must be unique");
    }
    for option in options {
        let journeys = list_of(option, "journeys");
        if !unique(journeys.iter().map(|journey| text_of(journey, "id"))) {
            check.problem(
                "card.options",
                "journey ids must be unique within each option",
            );
        }
        for journey in journeys {
            let segments = list_of(journey, "segments");
            for (index, segment) in segments.iter().enumerate() {
                let last = index + 1 == segments.len();
                let connection = segment.get("connectionAfter").is_some();
                if !last && !connection {
                    check.problem(
                        "card.options",
                        "every connecting segment must describe the following connection",
                    );
                }
                if last && connection {
                    check.problem(
                        "card.options",
                        "the final segment cannot have a following connection",
                    );
                }
            }
        }
    }
}
