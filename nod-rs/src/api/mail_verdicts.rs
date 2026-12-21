use super::mail_screen::{Email, Verdict};
use crate::db::Store;
use crate::util::{iso, iso_now, parse_iso, sha256_hex};
use serde_json::json;

const COLLECTION: &str = "mail_verdicts";
const KEPT_DAYS: i64 = 30;
const MOST_ROWS: i64 = 5_000;

fn key(email: &Email) -> String {
    let joined = [
        super::OWNER,
        email.from.as_str(),
        email.subject.as_str(),
        email.text.as_str(),
    ]
    .join("\u{1f}");
    sha256_hex(joined.as_bytes())
}

pub fn recall(store: &Store, email: &Email) -> Option<Verdict> {
    let record = match store.try_get(COLLECTION, &key(email)) {
        Ok(record) => record?,
        Err(error) => {
            eprintln!("Could not read a mail check result: {error}");
            return None;
        }
    };
    if record.get("owner").and_then(|owner| owner.as_str()) != Some(super::OWNER) {
        return None;
    }
    let made = record
        .get("createdAt")
        .and_then(|at| at.as_str())
        .and_then(parse_iso)?;
    if chrono::Utc::now() - made > chrono::Duration::days(KEPT_DAYS) {
        return None;
    }
    match record.get("verdict").and_then(|verdict| verdict.as_str()) {
        Some("secret") => Some(Verdict::Secret),
        Some("plain") => Some(Verdict::Plain),
        _ => None,
    }
}

pub fn remember(store: &Store, email: &Email, verdict: &Verdict) {
    let word = match verdict {
        Verdict::Secret => "secret",
        Verdict::Plain => "plain",
        Verdict::Unchecked(_) => return,
    };
    let record = json!({
        "owner": super::OWNER,
        "verdict": word,
        "createdAt": iso_now()
    });
    if let Err(error) = store.put(COLLECTION, &key(email), &record) {
        eprintln!("Could not save a mail check result: {error}");
    }
}

pub fn prune(store: &Store) {
    let before = iso(chrono::Utc::now() - chrono::Duration::days(KEPT_DAYS));
    if let Err(error) = store.trim_collection(COLLECTION, super::OWNER, &before, MOST_ROWS) {
        eprintln!("Could not prune old mail check results: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn email(text: &str) -> Email {
        Email {
            from: "A <a@example.com>".to_string(),
            subject: "Hi".to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn a_verdict_is_kept_by_hash_for_thirty_days_and_old_or_extra_rows_are_pruned() {
        let store = Store::open_in_memory().unwrap();
        let first = email("one https://example.com/x");
        assert_eq!(recall(&store, &first), None);
        remember(&store, &first, &Verdict::Secret);
        remember(&store, &email("two"), &Verdict::Unchecked("no".to_string()));
        assert_eq!(recall(&store, &first), Some(Verdict::Secret));
        assert_eq!(recall(&store, &email("two")), None);
        let stored = store.all(COLLECTION);
        assert_eq!(stored.len(), 1);
        assert!(!stored[0].to_string().contains("example.com"));
        assert_eq!(stored[0].as_object().unwrap().len(), 3);

        let old = email("old");
        store
            .put(
                COLLECTION,
                &key(&old),
                &json!({
                    "owner": super::super::OWNER,
                    "verdict": "plain",
                    "createdAt": iso(chrono::Utc::now() - chrono::Duration::days(31))
                }),
            )
            .unwrap();
        assert_eq!(recall(&store, &old), None);
        let foreign = email("foreign");
        store
            .put(
                COLLECTION,
                &key(&foreign),
                &json!({ "owner": "other", "verdict": "plain", "createdAt": iso_now() }),
            )
            .unwrap();
        assert_eq!(recall(&store, &foreign), None);
        prune(&store);
        assert!(!store.exists(COLLECTION, &key(&old)));
        assert!(store.exists(COLLECTION, &key(&first)));
    }

    #[test]
    fn the_key_changes_when_any_part_of_a_long_text_changes() {
        let long = |middle: &str| format!("{}{middle}{}", "a ".repeat(20_000), "b ".repeat(20_000));
        assert_ne!(key(&email(&long("one"))), key(&email(&long("two"))));
    }
}
