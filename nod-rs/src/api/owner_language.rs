use super::locale::Lang;
use crate::db::Store;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const RECENT_MESSAGES: usize = 6;
const THREAD_LOOKBACK: i64 = 40;
const ANY_CHAT_LOOKBACK: i64 = 80;
const DECISIVE_WORDS: usize = 3;
const WEIGHTS: [usize; RECENT_MESSAGES] = [6, 4, 3, 2, 2, 1];
const CODE_SYMBOLS: &str = "{}();=<>[]$|&";
const TECHNICAL_MARKS: &str = "/\\@_#:.<>{}()[]=*|~^";
const CACHE_LIMIT: usize = 256;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Words {
    arabic: usize,
    latin: usize,
}

impl Words {
    fn total(self) -> usize {
        self.arabic + self.latin
    }
}

struct Cached {
    thread_newest: String,
    any_chat_newest: Option<String>,
    lang: Lang,
}

fn cache() -> &'static Mutex<HashMap<String, Cached>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn arabic_letter(character: char) -> bool {
    matches!(
        character as u32,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF
    ) && character.is_alphabetic()
}

fn latin_letter(character: char) -> bool {
    character.is_ascii_alphabetic() || matches!(character as u32, 0x00C0..=0x024F)
}

fn without_code(text: &str) -> String {
    let mut kept = String::new();
    for (index, block) in text.split("```").enumerate() {
        if index % 2 == 1 {
            continue;
        }
        for (part_index, part) in block.split('`').enumerate() {
            if part_index % 2 == 0 {
                kept.push_str(part);
            }
        }
        kept.push('\n');
    }
    kept
}

fn code_line(line: &str) -> bool {
    if line.starts_with('\t') || line.starts_with("    ") {
        return true;
    }
    let visible = line.chars().filter(|c| !c.is_whitespace()).count();
    let symbols = line.chars().filter(|c| CODE_SYMBOLS.contains(*c)).count();
    visible > 0 && symbols >= 3 && symbols * 10 >= visible
}

fn command_free(text: &str) -> &str {
    let trimmed = text.trim_start();
    let Some(rest) = trimmed.strip_prefix('/') else {
        return trimmed;
    };
    let name_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let name = &rest[..name_end];
    let is_command = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if is_command {
        &rest[name_end..]
    } else {
        trimmed
    }
}

fn count_words(text: &str) -> Words {
    let mut words = Words::default();
    let plain = without_code(command_free(text));
    for line in plain.lines().filter(|line| !code_line(line)) {
        for token in line.split_whitespace() {
            let word = token.trim_matches(|c: char| !c.is_alphanumeric());
            if word.is_empty()
                || word
                    .chars()
                    .any(|c| c.is_ascii_digit() || TECHNICAL_MARKS.contains(c))
            {
                continue;
            }
            if word.chars().any(arabic_letter) {
                words.arabic += 1;
            } else if word.chars().any(latin_letter) {
                words.latin += 1;
            }
        }
    }
    words
}

pub fn clear_language(text: &str) -> Option<&'static str> {
    let words = count_words(text);
    if words.total() < DECISIVE_WORDS || words.arabic == words.latin {
        return None;
    }
    Some(if words.arabic > words.latin {
        "Arabic"
    } else {
        "English"
    })
}

fn real_words(message: &Value) -> Option<Words> {
    let flag = |name: &str| message.get(name).and_then(Value::as_bool) == Some(true);
    if message.get("role").and_then(Value::as_str) != Some("user")
        || flag("cardAnswer")
        || flag("cardChoice")
        || flag("fromAgent")
        || flag("forwarded")
    {
        return None;
    }
    let words = count_words(message.get("text").and_then(Value::as_str)?);
    (words.total() > 0).then_some(words)
}

fn decide(recent: &[Words]) -> Option<Lang> {
    if recent.is_empty() {
        return None;
    }
    let pick = |arabic: usize, latin: usize| {
        if arabic > latin {
            Lang::Arabic
        } else {
            Lang::English
        }
    };
    if let Some(clear) = recent
        .iter()
        .find(|words| words.total() >= DECISIVE_WORDS && words.arabic != words.latin)
    {
        return Some(pick(clear.arabic, clear.latin));
    }
    let (arabic, latin) =
        recent
            .iter()
            .zip(WEIGHTS)
            .fold((0, 0), |(arabic, latin), (words, weight)| {
                (arabic + words.arabic * weight, latin + words.latin * weight)
            });
    Some(pick(arabic, latin))
}

fn newest_id(store: &Store, thread: Option<&str>) -> String {
    let newest = match thread {
        Some(thread) => store.newest_thread_messages("user", thread, 1),
        None => store.newest_messages("user", 1),
    };
    newest
        .ok()
        .and_then(|rows| rows.into_iter().next())
        .and_then(|row| row.get("id").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

fn recent_words(store: &Store, thread: Option<&str>) -> Vec<Words> {
    let rows = match thread {
        Some(thread) => store.newest_thread_messages("user", thread, THREAD_LOOKBACK),
        None => store.newest_messages("user", ANY_CHAT_LOOKBACK),
    };
    rows.unwrap_or_default()
        .iter()
        .filter_map(real_words)
        .take(RECENT_MESSAGES)
        .collect()
}

pub fn of_thread(store: &Store, thread: &str) -> Lang {
    let key = format!("{}\u{0}{thread}", store.cache_scope());
    let thread_scope = (!thread.is_empty()).then_some(thread);
    let thread_newest = thread_scope
        .map(|thread| newest_id(store, Some(thread)))
        .unwrap_or_default();
    if let Ok(entries) = cache().lock()
        && let Some(found) = entries.get(&key)
        && found.thread_newest == thread_newest
        && found
            .any_chat_newest
            .as_ref()
            .is_none_or(|newest| *newest == newest_id(store, None))
    {
        return found.lang;
    }
    let in_chat = thread_scope.and_then(|thread| decide(&recent_words(store, Some(thread))));
    let (lang, any_chat_newest) = match in_chat {
        Some(lang) => (lang, None),
        None => (
            decide(&recent_words(store, None)).unwrap_or(Lang::English),
            Some(newest_id(store, None)),
        ),
    };
    if let Ok(mut entries) = cache().lock() {
        if entries.len() >= CACHE_LIMIT {
            entries.clear();
        }
        entries.insert(
            key,
            Cached {
                thread_newest,
                any_chat_newest,
                lang,
            },
        );
    }
    lang
}

pub fn of_owner(store: &Store) -> Lang {
    of_thread(store, "")
}

pub fn of_task(store: &Store, task: &Value) -> Lang {
    let thread = ["mainThreadId", "threadId"]
        .iter()
        .filter_map(|key| task.get(*key).and_then(Value::as_str))
        .find(|thread| !thread.is_empty())
        .unwrap_or_default();
    of_thread(store, thread)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of_text(text: &str) -> Option<Lang> {
        let words = count_words(text);
        (words.total() > 0).then(|| decide(&[words])).flatten()
    }

    fn say(store: &Store, id: &str, thread: &str, text: &str, extra: Value) {
        let mut message = json!({
            "id": id, "threadId": thread, "role": "user", "text": text,
            "createdAt": crate::util::iso_now(), "attachments": []
        });
        if let (Some(target), Some(more)) = (message.as_object_mut(), extra.as_object()) {
            target.extend(more.clone());
        }
        store.put("messages", id, &message).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
    }

    fn plain(store: &Store, id: &str, thread: &str, text: &str) {
        say(store, id, thread, text, json!({}));
    }

    #[test]
    fn a_message_is_read_by_script_and_word_counts() {
        assert_eq!(of_text("ابعتلي ملخص الاجتماع النهاردة"), Some(Lang::Arabic));
        assert_eq!(
            of_text("Send me the meeting summary today"),
            Some(Lang::English)
        );
        assert_eq!(
            of_text("ابعتلي ملخص الـ report بتاع الـ sales"),
            Some(Lang::Arabic)
        );
        assert_eq!(
            of_text("Please send the تقرير to Omar now"),
            Some(Lang::English)
        );
        assert_eq!(of_text("12345 https://example.com/a_b"), None);
        assert_eq!(of_text(""), None);
    }

    #[test]
    fn pasted_code_commands_and_technical_words_do_not_count() {
        let code = "ابعتلي الملف ده بسرعة\n```js\nfunction add(a, b) {\n  return a + b;\n}\nconsole.log(add(1, 2));\n```";
        assert_eq!(of_text(code), Some(Lang::Arabic));
        let unfenced = "شوف الكود ده\nfunction add(a, b) { return a + b; }\nconst total = add(1, 2);\nconsole.log(total);";
        assert_eq!(of_text(unfenced), Some(Lang::Arabic));
        assert_eq!(of_text("/clear"), None);
        assert_eq!(of_text("/brief تقرير الأسبوع الماضي"), Some(Lang::Arabic));
        assert_eq!(
            of_text("اقرأ `src/main.rs` وC:\\Users\\me\\a.txt واشرح لي"),
            Some(Lang::Arabic)
        );
    }

    #[test]
    fn a_chat_follows_the_owner_latest_real_messages() {
        let store = Store::open_in_memory().unwrap();
        plain(&store, "a1", "chat", "ابعتلي ملخص الاجتماع النهاردة لو سمحت");
        plain(&store, "a2", "chat", "ok");
        assert_eq!(of_thread(&store, "chat"), Lang::Arabic);
        plain(
            &store,
            "a3",
            "chat",
            "Now please write the weekly report in English",
        );
        assert_eq!(of_thread(&store, "chat"), Lang::English);
        plain(&store, "a4", "chat", "تمام");
        assert_eq!(of_thread(&store, "chat"), Lang::English);
        plain(
            &store,
            "a5",
            "chat",
            "اكتبلي التقرير الأسبوعي بالعربي من فضلك",
        );
        assert_eq!(of_thread(&store, "chat"), Lang::Arabic);
    }

    #[test]
    fn commands_card_answers_agent_briefs_and_attachments_never_decide() {
        let store = Store::open_in_memory().unwrap();
        plain(
            &store,
            "m1",
            "chat",
            "Please summarize the meeting notes for me",
        );
        plain(&store, "m2", "chat", "/clear");
        say(
            &store,
            "m3",
            "chat",
            "تمام ماشي موافق على كده",
            json!({ "cardAnswer": true }),
        );
        say(
            &store,
            "m4",
            "chat",
            "ابعتلي الملف ده بسرعة من فضلك",
            json!({ "cardChoice": true, "cardAnswer": true }),
        );
        say(
            &store,
            "m5",
            "chat",
            "اكتب الملخص بالعربي دلوقتي حالا",
            json!({ "fromAgent": true }),
        );
        say(
            &store,
            "m6",
            "chat",
            "",
            json!({ "attachments": [{ "id": "x" }] }),
        );
        assert_eq!(of_thread(&store, "chat"), Lang::English);
    }

    #[test]
    fn a_forwarded_message_never_decides_the_owners_language() {
        let store = Store::open_in_memory().unwrap();
        plain(
            &store,
            "m1",
            "chat",
            "Please summarize the meeting notes for me",
        );
        for (index, text) in [
            "ابعتلي الملف ده بسرعة من فضلك",
            "اكتب الملخص بالعربي دلوقتي حالا",
            "تمام ماشي موافق على كده",
        ]
        .iter()
        .enumerate()
        {
            say(
                &store,
                &format!("f{index}"),
                "chat",
                text,
                json!({ "forwarded": true }),
            );
        }
        assert_eq!(of_thread(&store, "chat"), Lang::English);
        assert_eq!(of_owner(&store), Lang::English);
    }

    #[test]
    fn a_new_chat_follows_any_chat_and_an_empty_account_is_english() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(of_thread(&store, "fresh"), Lang::English);
        assert_eq!(of_owner(&store), Lang::English);
        plain(
            &store,
            "o1",
            "other",
            "ابعتلي ملخص الاجتماع النهاردة لو سمحت",
        );
        assert_eq!(of_thread(&store, "fresh"), Lang::Arabic);
        assert_eq!(of_owner(&store), Lang::Arabic);
        plain(
            &store,
            "f1",
            "fresh",
            "Write the weekly report for the team please",
        );
        assert_eq!(of_thread(&store, "fresh"), Lang::English);
        assert_eq!(of_thread(&store, "other"), Lang::Arabic);
    }

    #[test]
    fn a_chat_with_only_a_clear_command_uses_the_other_chats() {
        let store = Store::open_in_memory().unwrap();
        plain(
            &store,
            "o1",
            "other",
            "ابعتلي ملخص الاجتماع النهاردة لو سمحت",
        );
        plain(&store, "c1", "chat", "/clear");
        assert_eq!(of_thread(&store, "chat"), Lang::Arabic);
    }
}
