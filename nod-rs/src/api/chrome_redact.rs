use crate::runtime::errors::redact_url_queries;

const REMOVED: &str = "[removed]";
const CODE_WORDS: &[&str] = &[
    "code",
    "codes",
    "otp",
    "passcode",
    "verification",
    "verify",
    "one-time",
    "onetime",
    "2fa",
    "mfa",
    "pin",
    "cvv",
    "cvc",
    "security",
];
const SIGN_IN_WORDS: &[&str] = &[
    "sign",
    "signin",
    "login",
    "authenticate",
    "authentication",
    "auth",
];
const SECRET_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "token",
    "secret",
    "apikey",
];
const JOINERS: &[&str] = &[":", "=", "is", "was", "-"];
const CODE_REACH: usize = 8;
const SHORTEST_CODE: usize = 4;
const LONGEST_CODE: usize = 10;
const LONGEST_DIGIT_CODE: usize = 8;
const SEPARATORS_IN_NUMBER: usize = 3;
const DIGIT_ZEROS: &[u32] = &[
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6,
    0x0D66, 0x0DE6, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80,
    0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0,
    0xFF10, 0x104A0, 0x10D30, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0,
    0x11650, 0x116C0, 0x11730, 0x118E0, 0x11950, 0x11C50, 0x11D50, 0x11DA0, 0x16A60, 0x16AC0,
    0x16B50, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E950, 0x1FBF0,
];

fn digit(character: char) -> Option<u8> {
    let code = character as u32;
    DIGIT_ZEROS
        .iter()
        .find(|zero| (**zero..**zero + 10).contains(&code))
        .and_then(|zero| u8::try_from(code - zero).ok())
}

fn number_separator(character: char) -> bool {
    matches!(
        character,
        ' ' | '-' | '.' | '/' | '_' | '\u{a0}' | '\u{2009}' | '\u{2010}'..='\u{2015}' | '\u{2212}'
    )
}

fn core(word: &str) -> &str {
    word.trim_matches(|character: char| !character.is_alphanumeric())
}

fn lower_core(word: &str) -> String {
    core(word).to_lowercase()
}

fn luhn(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    for (index, value) in digits.iter().rev().enumerate() {
        let mut value = u32::from(*value);
        if index % 2 == 1 {
            value *= 2;
            if value > 9 {
                value -= 9;
            }
        }
        sum += value;
    }
    sum.is_multiple_of(10)
}

fn digit_after_separators(characters: &[char], from: usize) -> Option<usize> {
    let mut at = from;
    while at < characters.len() && number_separator(characters[at]) {
        at += 1;
        if at - from > SEPARATORS_IN_NUMBER {
            return None;
        }
    }
    (at > from && at < characters.len() && digit(characters[at]).is_some()).then_some(at)
}

fn remove_card_numbers(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        if digit(characters[index]).is_none() {
            out.push(characters[index]);
            index += 1;
            continue;
        }
        let mut end = index;
        let mut digits = Vec::new();
        let mut last_digit_end = index;
        while end < characters.len() {
            if let Some(value) = digit(characters[end]) {
                digits.push(value);
                end += 1;
                last_digit_end = end;
            } else if let Some(next) = digit_after_separators(&characters, end) {
                end = next;
            } else {
                break;
            }
        }
        if (13..=19).contains(&digits.len()) && luhn(&digits) {
            out.push_str(REMOVED);
        } else {
            out.extend(&characters[index..last_digit_end]);
        }
        index = last_digit_end;
    }
    out
}

fn match_key(word: &str) -> String {
    core(word)
        .chars()
        .filter(|character| !matches!(character, '-' | '.' | '/' | '_'))
        .map(|character| digit(character).map_or(character, |value| char::from(b'0' + value)))
        .collect()
}

fn code_like(word: &str) -> bool {
    let key = match_key(word);
    let length = key.chars().count();
    if !(SHORTEST_CODE..=LONGEST_CODE).contains(&length) {
        return false;
    }
    if key.chars().all(|character| character.is_ascii_digit()) {
        return length <= LONGEST_DIGIT_CODE;
    }
    let digits = key.chars().filter(char::is_ascii_digit).count();
    let upper = !key.chars().any(|character| character.is_ascii_lowercase());
    length >= 6
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
        && (digits >= 3 || (digits >= 1 && upper))
}

fn digit_group(word: &str) -> Option<usize> {
    let key = match_key(word);
    (!key.is_empty() && key.len() <= 4 && key.chars().all(|character| character.is_ascii_digit()))
        .then_some(key.len())
}

fn replace_core(word: &str) -> String {
    let inner = core(word);
    if inner.is_empty() {
        return word.to_string();
    }
    word.replacen(inner, REMOVED, 1)
}

struct Words {
    lead: String,
    words: Vec<String>,
    gaps: Vec<String>,
}

fn split_words(text: &str) -> Words {
    let mut split = Words {
        lead: String::new(),
        words: Vec::new(),
        gaps: Vec::new(),
    };
    let mut in_word = false;
    for character in text.chars() {
        if character.is_whitespace() {
            if in_word {
                split.gaps.push(String::new());
                in_word = false;
            }
            match split.gaps.last_mut() {
                Some(gap) => gap.push(character),
                None => split.lead.push(character),
            }
        } else {
            if !in_word {
                split.words.push(String::new());
                in_word = true;
            }
            if let Some(word) = split.words.last_mut() {
                word.push(character);
            }
        }
    }
    if in_word {
        split.gaps.push(String::new());
    }
    split
}

fn hide_spaced_digit_codes(words: &[String], near_code: &[bool], hide: &mut [bool]) {
    let mut at = 0;
    while at < words.len() {
        let mut end = at;
        let mut total = 0;
        while let Some(size) = words.get(end).and_then(|word| digit_group(word)) {
            total += size;
            end += 1;
        }
        if end - at >= 2
            && (SHORTEST_CODE..=LONGEST_DIGIT_CODE).contains(&total)
            && near_code[at..end].contains(&true)
        {
            hide[at..end].fill(true);
        }
        at = end.max(at + 1);
    }
}

fn remove_tokens_and_codes(text: &str, as_code: bool) -> String {
    let Words {
        lead,
        mut words,
        gaps,
    } = split_words(text);
    let lowered: Vec<String> = words.iter().map(|word| lower_core(word)).collect();
    let near_code: Vec<bool> = (0..words.len())
        .map(|at| {
            as_code || {
                let from = at.saturating_sub(CODE_REACH);
                let to = (at + CODE_REACH + 1).min(words.len());
                (from..to).any(|other| {
                    other != at
                        && (CODE_WORDS.contains(&lowered[other].as_str())
                            || SIGN_IN_WORDS.contains(&lowered[other].as_str()))
                })
            }
        })
        .collect();
    let mut hide = vec![false; words.len()];
    for at in 0..words.len() {
        if super::memory::personal_secret(core(&words[at]))
            || (near_code[at] && code_like(&words[at]))
        {
            hide[at] = true;
        }
        if !SECRET_WORDS.contains(&lowered[at].as_str()) {
            continue;
        }
        let joined = words[at].ends_with([':', '='])
            || words
                .get(at + 1)
                .is_some_and(|next| JOINERS.contains(&next.to_lowercase().as_str()));
        if !joined {
            continue;
        }
        let value = (at + 1..words.len().min(at + 4))
            .find(|other| !JOINERS.contains(&words[*other].to_lowercase().as_str()));
        if let Some(value) = value {
            hide[value] = true;
        }
    }
    hide_spaced_digit_codes(&words, &near_code, &mut hide);
    for (word, hidden) in words.iter_mut().zip(hide) {
        if hidden {
            *word = replace_core(word);
        }
    }
    let mut out = lead;
    for (word, gap) in words.iter().zip(&gaps) {
        out.push_str(word);
        out.push_str(gap);
    }
    out
}

fn cleaned(text: &str, as_code: bool) -> String {
    let visible: String = text
        .chars()
        .filter(|character| !super::schedules::hidden_character(*character))
        .collect();
    let without_queries = redact_url_queries(&visible);
    let without_cards = without_queries
        .lines()
        .map(remove_card_numbers)
        .collect::<Vec<_>>()
        .join("\n");
    remove_tokens_and_codes(&without_cards, as_code)
}

pub fn screen(text: &str) -> String {
    cleaned(text, false)
}

pub fn mentions_code(text: &str) -> bool {
    text.split_whitespace()
        .any(|word| CODE_WORDS.contains(&lower_core(word).as_str()))
}

pub fn screen_control(text: &str, page_mentions_code: bool) -> String {
    cleaned(text, page_mentions_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_numbers_codes_passwords_and_tokens_are_removed_and_plain_text_stays() {
        let page = "Order 4111 1111 1111 1111 paid. Your verification code is 482913 today. \
            Password: hunter22 saved. Use sk-abcdefghijklmnopqrstuv for the API. \
            Visit https://shop.test/cart?session=abc123#top now. Total 1234 items, ref 4111 1111 1111 1112.";
        let clean = screen(page);
        assert!(!clean.contains("4111 1111 1111 1111"), "{clean}");
        assert!(!clean.contains("482913"), "{clean}");
        assert!(!clean.contains("hunter22"), "{clean}");
        assert!(!clean.contains("sk-abcdefghijklmnopqrstuv"), "{clean}");
        assert!(!clean.contains("session=abc123"), "{clean}");
        assert!(clean.contains("https://shop.test/cart"), "{clean}");
        assert!(clean.contains("Total 1234 items"), "{clean}");
        assert!(clean.contains("4111 1111 1111 1112"), "{clean}");
        assert!(clean.contains("Order"), "{clean}");
    }

    #[test]
    fn a_code_before_its_word_and_hidden_characters_are_handled() {
        let clean = screen("123456 is your one-time passcode\u{200b} for Nod");
        assert!(!clean.contains("123456"), "{clean}");
        assert!(!clean.contains('\u{200b}'), "{clean}");
        assert!(clean.contains("for Nod"), "{clean}");
    }

    #[test]
    fn numbers_far_from_a_code_word_are_kept() {
        let clean = screen(
            "Phone 5551234 and a very long list of words that goes on and on and on, then the code page",
        );
        assert!(clean.contains("5551234"), "{clean}");
    }

    #[test]
    fn codes_and_cards_written_with_other_digits_separators_or_lines_are_removed() {
        let mut leaks = Vec::new();
        for (page, secret) in [
            ("G-482913 is your Google verification code", "482913"),
            (
                "Your verification code is \u{664}\u{668}\u{662}\u{669}\u{661}\u{663}",
                "\u{664}\u{668}\u{662}\u{669}\u{661}\u{663}",
            ),
            (
                "Your verification code is \u{ff14}\u{ff18}\u{ff12}\u{ff19}\u{ff11}\u{ff13}",
                "\u{ff14}\u{ff18}\u{ff12}\u{ff19}\u{ff11}\u{ff13}",
            ),
            ("Your verification code is 4 8 2 9 1 3", "4 8 2 9 1 3"),
            ("Your verification code is 482 913", "482 913"),
            ("Card 4111.1111.1111.1111 on file", "4111.1111.1111.1111"),
            ("Card 4111/1111/1111/1111 on file", "4111/1111/1111/1111"),
            ("Card 4111 - 1111 - 1111 - 1111 on file", "4111 - 1111"),
            (
                "Card \u{664}\u{661}\u{661}\u{661} 1111 1111 1111 on file",
                "\u{664}\u{661}\u{661}\u{661}",
            ),
            ("Your code: 482-913", "482-913"),
            ("Your code: 482.913", "482.913"),
            ("Use 482913 to sign in", "482913"),
            ("Verification code\n482913", "482913"),
            ("Verification code\n\n  G-482913\nthanks", "482913"),
            ("Code: ab-482913", "482913"),
        ] {
            let clean = screen(page);
            if clean.contains(secret) {
                leaks.push(format!("{page:?} -> {clean:?}"));
            }
        }
        assert!(leaks.is_empty(), "leaked:\n{}", leaks.join("\n"));
    }

    #[test]
    fn ordinary_numbers_dates_prices_and_counts_stay_readable() {
        let page = "Total $1,299.00 for 3 items on 2024-05-12.\nCall 555-1234 or visit page 2 of 14.\nOrder 20240512 shipped, 1.5 kg.";
        assert_eq!(screen(page), page);
    }

    #[test]
    fn line_breaks_and_spacing_of_the_page_are_kept() {
        let clean = screen("First line\n\n  Second   line\n");
        assert_eq!(clean, "First line\n\n  Second   line");
    }

    #[test]
    fn a_control_value_is_removed_when_the_page_talks_about_a_code() {
        let page = "Enter the verification code we sent you";
        assert!(mentions_code(page));
        assert!(!mentions_code("Search the catalog"));
        assert_eq!(screen_control("482913", true), "[removed]");
        assert_eq!(screen_control("G-482913", true), "[removed]");
        assert_eq!(screen_control("482913", false), "482913");
        assert_eq!(screen_control("Search", true), "Search");
    }
}
