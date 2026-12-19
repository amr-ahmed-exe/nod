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

fn core(word: &str) -> &str {
    word.trim_matches(|character: char| !character.is_alphanumeric())
}

fn lower_core(word: &str) -> String {
    core(word).to_lowercase()
}

fn luhn(digits: &str) -> bool {
    let mut sum = 0u32;
    for (index, byte) in digits.bytes().rev().enumerate() {
        let mut digit = u32::from(byte - b'0');
        if index % 2 == 1 {
            digit *= 2;
            if digit > 9 {
                digit -= 9;
            }
        }
        sum += digit;
    }
    sum.is_multiple_of(10)
}

fn remove_card_numbers(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        if !characters[index].is_ascii_digit() {
            out.push(characters[index]);
            index += 1;
            continue;
        }
        let mut end = index;
        let mut digits = String::new();
        let mut last_digit_end = index;
        while end < characters.len() {
            let character = characters[end];
            if character.is_ascii_digit() {
                digits.push(character);
                end += 1;
                last_digit_end = end;
            } else if matches!(character, ' ' | '-')
                && end + 1 < characters.len()
                && characters[end + 1].is_ascii_digit()
            {
                end += 1;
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

fn code_like(word: &str) -> bool {
    let word = core(word);
    let length = word.chars().count();
    if !(SHORTEST_CODE..=LONGEST_CODE).contains(&length) {
        return false;
    }
    if word.chars().all(|character| character.is_ascii_digit()) {
        return length <= 8;
    }
    length >= 6
        && word.chars().any(|character| character.is_ascii_digit())
        && word
            .chars()
            .all(|character| character.is_ascii_uppercase() || character.is_ascii_digit())
}

fn replace_core(word: &str) -> String {
    let inner = core(word);
    if inner.is_empty() {
        return word.to_string();
    }
    word.replacen(inner, REMOVED, 1)
}

fn remove_tokens_and_codes(line: &str) -> String {
    let mut words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let lowered: Vec<String> = words.iter().map(|word| lower_core(word)).collect();
    let near_code: Vec<bool> = (0..words.len())
        .map(|at| {
            let from = at.saturating_sub(CODE_REACH);
            let to = (at + CODE_REACH + 1).min(words.len());
            (from..to).any(|other| other != at && CODE_WORDS.contains(&lowered[other].as_str()))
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
    for (word, hidden) in words.iter_mut().zip(hide) {
        if hidden {
            *word = replace_core(word);
        }
    }
    words.join(" ")
}

pub fn screen(text: &str) -> String {
    let visible: String = text
        .chars()
        .filter(|character| !super::schedules::hidden_character(*character))
        .collect();
    let without_queries = redact_url_queries(&visible);
    without_queries
        .lines()
        .map(|line| remove_tokens_and_codes(&remove_card_numbers(line)))
        .collect::<Vec<_>>()
        .join("\n")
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
}
