use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDate, Offset, SecondsFormat, TimeZone,
    Timelike, Utc,
};
use chrono_tz::Tz;
use sha2::{Digest, Sha256};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RandomError;

impl fmt::Display for RandomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("system entropy source unavailable")
    }
}

impl std::error::Error for RandomError {}

#[cfg(test)]
thread_local! {
    static FORCE_ENTROPY_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub struct EntropyFailureGuard {
    previous: bool,
}

#[cfg(test)]
impl Drop for EntropyFailureGuard {
    fn drop(&mut self) {
        FORCE_ENTROPY_FAILURE.with(|flag| flag.set(self.previous));
    }
}

#[cfg(test)]
pub fn fail_entropy_for_test() -> EntropyFailureGuard {
    let previous = FORCE_ENTROPY_FAILURE.with(|flag| {
        let prev = flag.get();
        flag.set(true);
        prev
    });
    EntropyFailureGuard { previous }
}

fn fill_random_bytes(buf: &mut [u8]) -> Result<(), RandomError> {
    #[cfg(test)]
    if FORCE_ENTROPY_FAILURE.with(|flag| flag.get()) {
        return Err(RandomError);
    }
    getrandom::fill(buf).map_err(|_| RandomError)
}

pub fn secure_random_bytes<const N: usize>() -> Result<[u8; N], RandomError> {
    let mut buf = [0u8; N];
    fill_random_bytes(&mut buf)?;
    Ok(buf)
}

pub fn secure_random_vec(len: usize) -> Result<Vec<u8>, RandomError> {
    let mut buf = vec![0u8; len];
    fill_random_bytes(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
pub fn hex_encode(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for &byte in data {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
pub fn try_random_hex(num_bytes: usize) -> Result<String, RandomError> {
    let buf = secure_random_vec(num_bytes)?;
    Ok(hex_encode(&buf))
}

pub fn try_random_base64url(num_bytes: usize) -> Result<String, RandomError> {
    let buf = secure_random_vec(num_bytes)?;
    Ok(base64url_encode(&buf))
}

pub fn sha256_hex(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn base64url_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let combined = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((combined >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((combined >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((combined >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(combined & 0x3f) as usize] as char);
        }
    }
    out
}

pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut output = Vec::with_capacity(bytes.len() / 4 * 3);
    let chunks = bytes.len() / 4;
    for (index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && index + 1 != chunks) {
            return None;
        }
        let first = base64_value(chunk[0])?;
        let second = base64_value(chunk[1])?;
        output.push((first << 2) | (second >> 4));
        if padding < 2 {
            let third = base64_value(chunk[2])?;
            output.push((second << 4) | (third >> 2));
            if padding < 1 {
                let fourth = base64_value(chunk[3])?;
                output.push((third << 6) | fourth);
            }
        }
    }
    Some(output)
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let combined = (first << 16) | (second << 8) | third;
        output.push(TABLE[((combined >> 18) & 0x3f) as usize] as char);
        output.push(TABLE[((combined >> 12) & 0x3f) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((combined >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(combined & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}

pub fn base64url_decode(value: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(value.len() * 3 / 4);
    let mut accumulator: u32 = 0;
    let mut bits = 0;
    for character in value.chars() {
        let digit = match character {
            'A'..='Z' => character as u32 - 'A' as u32,
            'a'..='z' => character as u32 - 'a' as u32 + 26,
            '0'..='9' => character as u32 - '0' as u32 + 52,
            '-' => 62,
            '_' => 63,
            '=' => continue,
            _ => return None,
        };
        accumulator = (accumulator << 6) | digit;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push(((accumulator >> bits) & 0xff) as u8);
        }
    }
    Some(output)
}

pub fn url_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for &byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push(
                    char::from_digit(u32::from(byte >> 4), 16)
                        .unwrap_or('0')
                        .to_ascii_uppercase(),
                );
                out.push(
                    char::from_digit(u32::from(byte & 0xf), 16)
                        .unwrap_or('0')
                        .to_ascii_uppercase(),
                );
            }
        }
    }
    out
}

pub fn try_uuid() -> Result<String, RandomError> {
    let mut bytes = secure_random_bytes::<16>()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    ))
}

pub fn uuid() -> String {
    try_uuid().unwrap_or_else(|err| panic!("CSPRNG unavailable: {err}"))
}

pub fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.char_indices().all(|(index, character)| match index {
            8 | 13 | 18 | 23 => character == '-',
            _ => character.is_ascii_hexdigit(),
        })
}

pub fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let digit = |index: usize| {
        bytes
            .get(index)
            .and_then(|byte| char::from(*byte).to_digit(16))
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (digit(index + 1), digit(index + 2))
        {
            out.push((high * 16 + low) as u8);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn derived_uuid(namespace: &str, source: &str) -> String {
    let hex = sha256_hex(format!("{namespace}:{source}").as_bytes());
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub fn now() -> DateTime<Utc> {
    Utc::now()
}

pub fn iso(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn iso_now() -> String {
    iso(now())
}

pub fn parse_iso(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|parsed| parsed.with_timezone(&Utc))
}

pub fn zone(name: &str) -> Tz {
    name.parse::<Tz>().unwrap_or(chrono_tz::UTC)
}

pub fn today() -> String {
    local_zone()
        .from_utc_datetime(&now().naive_utc())
        .format("%Y-%m-%d")
        .to_string()
}

pub fn parse_date(value: &str) -> Option<NaiveDate> {
    value.parse::<NaiveDate>().ok()
}

pub fn local_zone() -> Tz {
    iana_time_zone()
        .and_then(|name| name.parse::<Tz>().ok())
        .unwrap_or(chrono_tz::UTC)
}

fn iana_time_zone() -> Option<String> {
    if let Ok(value) = std::env::var("TZ")
        && value.parse::<Tz>().is_ok()
    {
        return Some(value);
    }
    iana_time_zone::get_timezone()
        .ok()
        .filter(|name| name.parse::<Tz>().is_ok())
}

#[derive(Clone, Debug)]
pub struct Cron {
    minutes: Vec<u32>,
    hours: Vec<u32>,
    days: Vec<u32>,
    months: Vec<u32>,
    weekdays: Vec<u32>,
    days_any: bool,
    weekdays_any: bool,
}

impl Cron {
    pub fn parse(expression: &str) -> Option<Self> {
        let fields: Vec<&str> = expression.split_whitespace().collect();
        if fields.len() != 5 {
            return None;
        }
        let minutes = parse_field(fields[0], 0, 59)?;
        let hours = parse_field(fields[1], 0, 23)?;
        let days = parse_field(fields[2], 1, 31)?;
        let months = parse_field(fields[3], 1, 12)?;
        let weekdays = parse_field(fields[4], 0, 7)?
            .into_iter()
            .map(|value| value % 7)
            .collect();
        Some(Self {
            days_any: fields[2].trim() == "*",
            weekdays_any: fields[4].trim() == "*",
            minutes,
            hours,
            days,
            months,
            weekdays,
        })
    }

    fn matches_day(&self, date: NaiveDate) -> bool {
        if !self.months.contains(&date.month()) {
            return false;
        }
        let day = self.days.contains(&date.day());
        let weekday = self
            .weekdays
            .contains(&date.weekday().num_days_from_sunday());
        if self.days_any && self.weekdays_any {
            return true;
        }
        if self.days_any {
            return weekday;
        }
        if self.weekdays_any {
            return day;
        }
        day || weekday
    }

    pub fn next_after(&self, after: DateTime<Tz>) -> Option<DateTime<Tz>> {
        let mut date = after.date_naive();
        let start = after;
        for _ in 0..(366 * 6) {
            if self.matches_day(date) {
                for hour in &self.hours {
                    for minute in &self.minutes {
                        let naive = date.and_hms_opt(*hour, *minute, 0)?;
                        let candidate = match zone_local(&start.timezone(), naive) {
                            LocalResult::Single(value) => value,
                            LocalResult::Ambiguous(first, _) => first,
                            LocalResult::None => match after_clock_gap(&start.timezone(), naive) {
                                Some(value) => value,
                                None => continue,
                            },
                        };
                        if candidate > start {
                            return Some(candidate);
                        }
                    }
                }
            }
            date = date.succ_opt()?;
        }
        None
    }

    pub fn next_runs(&self, from: DateTime<Utc>, tz: Tz, count: usize) -> Vec<DateTime<Utc>> {
        let mut results = Vec::with_capacity(count);
        let mut cursor = from.with_timezone(&tz);
        for _ in 0..count {
            let Some(next) = self.next_after(cursor) else {
                break;
            };
            results.push(next.with_timezone(&Utc));
            cursor = next;
        }
        results
    }
}

fn zone_local(tz: &Tz, naive: chrono::NaiveDateTime) -> LocalResult<DateTime<Tz>> {
    tz.from_local_datetime(&naive)
}

fn after_clock_gap(tz: &Tz, naive: chrono::NaiveDateTime) -> Option<DateTime<Tz>> {
    let before = zone_local(tz, naive - chrono::Duration::days(1)).earliest()?;
    Some(tz.from_utc_datetime(&(naive - before.offset().fix())))
}

fn parse_field(field: &str, minimum: u32, maximum: u32) -> Option<Vec<u32>> {
    let mut values = Vec::new();
    for part in field.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<u32>().ok()?),
            None => (part, 1),
        };
        if step == 0 {
            return None;
        }
        let (low, high) = if range == "*" {
            (minimum, maximum)
        } else if let Some((start, end)) = range.split_once('-') {
            (start.parse::<u32>().ok()?, end.parse::<u32>().ok()?)
        } else {
            let value = range.parse::<u32>().ok()?;
            (value, value)
        };
        if low < minimum || high > maximum || low > high {
            return None;
        }
        values.extend((low..=high).step_by(usize::try_from(step).ok()?));
    }
    values.sort_unstable();
    values.dedup();
    if values.is_empty() {
        None
    } else {
        Some(values)
    }
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let first = NaiveDate::from_ymd_opt(next_year, next_month, 1).unwrap_or_default();
    let this = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_default();
    (first - this).num_days() as u32
}

#[allow(dead_code)]
pub fn start_of_day(value: DateTime<Utc>) -> DateTime<Utc> {
    let date = value.date_naive();
    date.and_hms_opt(0, 0, 0)
        .map(|naive| Utc.from_utc_datetime(&naive))
        .unwrap_or(value)
}

pub fn start_of_month(value: DateTime<Utc>) -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(value.year(), value.month(), 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(|naive| Utc.from_utc_datetime(&naive))
        .unwrap_or(value)
}

#[allow(dead_code)]
pub fn minutes_between(later: DateTime<Utc>, earlier: DateTime<Utc>) -> i64 {
    (later - earlier).num_minutes()
}

#[allow(dead_code)]
pub fn add_minutes(value: DateTime<Utc>, minutes: i64) -> DateTime<Utc> {
    value + Duration::minutes(minutes)
}

#[allow(dead_code)]
pub fn hour_of(value: DateTime<Utc>) -> u32 {
    value.hour()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_random_bytes_and_uuid_succeed() {
        let bytes = secure_random_bytes::<32>().unwrap();
        assert_eq!(bytes.len(), 32);
        let id = try_uuid().unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }

    #[test]
    fn entropy_failure_fails_closed_without_fallback() {
        let _guard = fail_entropy_for_test();
        let bytes_err = secure_random_bytes::<16>().unwrap_err();
        assert_eq!(bytes_err, RandomError);
        assert_eq!(bytes_err.to_string(), "system entropy source unavailable");
        assert_eq!(try_random_base64url(32).unwrap_err(), RandomError);
        assert_eq!(try_random_hex(32).unwrap_err(), RandomError);
        assert_eq!(try_uuid().unwrap_err(), RandomError);
    }

    #[test]
    fn a_time_the_clock_skips_runs_shifted_by_the_gap_that_day() {
        let berlin = chrono_tz::Europe::Berlin;
        let before = berlin.with_ymd_and_hms(2027, 3, 27, 12, 0, 0).unwrap();
        let next = Cron::parse("30 2 * * *")
            .unwrap()
            .next_after(before)
            .unwrap();
        assert_eq!(
            next,
            berlin.with_ymd_and_hms(2027, 3, 28, 3, 30, 0).unwrap()
        );
        let hourly = Cron::parse("30 * * * *").unwrap();
        let runs = hourly.next_runs(
            berlin
                .with_ymd_and_hms(2027, 3, 28, 1, 0, 0)
                .unwrap()
                .with_timezone(&Utc),
            berlin,
            3,
        );
        assert_eq!(runs[1] - runs[0], Duration::hours(1));
        assert_eq!(runs[2] - runs[1], Duration::hours(1));
    }

    #[test]
    fn a_cron_step_larger_than_the_range_ends_the_range() {
        let cron = Cron::parse("59/4294967295 0 * * *").unwrap();
        assert_eq!(cron.minutes, vec![59]);
    }

    #[test]
    fn percent_decoding_survives_text_that_is_not_hex() {
        assert_eq!(percent_decode("%D8%A7"), "\u{627}");
        for value in ["%a\u{e9}", "%\u{4e2d}", "%", "%4", "%zz"] {
            assert_eq!(percent_decode(value), value);
        }
    }
}
