const MIN_ENCODED: usize = 16;
const MIN_DIGITS: usize = 4;
const MIN_MIXED: usize = 6;
const NAMED: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", ' '),
    ("ensp", ' '),
    ("emsp", ' '),
    ("thinsp", ' '),
    ("colon", ':'),
    ("sol", '/'),
    ("period", '.'),
    ("comma", ','),
    ("lpar", '('),
    ("rpar", ')'),
    ("equals", '='),
    ("num", '#'),
    ("commat", '@'),
    ("lowbar", '_'),
    ("hyphen", '-'),
    ("dash", '-'),
    ("plus", '+'),
    ("percnt", '%'),
    ("quest", '?'),
    ("excl", '!'),
    ("semi", ';'),
    ("lbrack", '['),
    ("rbrack", ']'),
    ("lsqb", '['),
    ("rsqb", ']'),
    ("lbrace", '{'),
    ("rbrace", '}'),
    ("tab", ' '),
    ("newline", ' '),
    ("copy", ' '),
    ("reg", ' '),
    ("trade", ' '),
    ("hellip", ' '),
    ("rsquo", '\''),
    ("lsquo", '\''),
    ("rdquo", '"'),
    ("ldquo", '"'),
    ("ndash", '-'),
    ("mdash", '-'),
    ("bull", ' '),
    ("middot", ' '),
    ("laquo", ' '),
    ("raquo", ' '),
    ("euro", ' '),
    ("pound", ' '),
    ("deg", ' '),
    ("times", ' '),
];
const LINK_MARKS: &[&str] = &[
    "://",
    "www.",
    "mailto:",
    "tel:",
    "sms:",
    "data:",
    "javascript:",
    "otpauth:",
    "intent:",
    "href",
    "src=",
    "http",
    "ftp",
    "%2f",
    "%3a",
];
const SECRET_WORDS: &[&str] = &[
    "password",
    "passwords",
    "passcode",
    "passphrase",
    "code",
    "codes",
    "otp",
    "token",
    "tokens",
    "secret",
    "credentials",
];

fn invisible(character: char) -> bool {
    matches!(
        character,
        '\u{00ad}'
            | '\u{034f}'
            | '\u{061c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{feff}'
    )
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let value = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(value);
    }
    let lower = name.to_ascii_lowercase();
    NAMED
        .iter()
        .find(|(known, _)| *known == lower)
        .map(|(_, decoded)| *decoded)
}

fn decoded(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let named = rest[1..]
            .find(';')
            .filter(|end| *end > 0 && *end <= 10)
            .filter(|end| {
                rest[1..1 + *end]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '#')
            });
        match named {
            Some(end) => {
                out.push(entity(&rest[1..1 + end])?);
                rest = &rest[end + 2..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Some(out)
}

fn base64(token: &str) -> Option<String> {
    let mut bits = 0_u32;
    let mut count = 0;
    let mut out = Vec::with_capacity(token.len() * 3 / 4);
    for byte in token.bytes() {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => continue,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(digit);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    let printable = text
        .chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .count();
    (text.chars().count() >= 8 && printable == text.chars().count()).then_some(text)
}

fn view(text: &str, depth: usize) -> Option<String> {
    let cleaned: String = text.chars().filter(|c| !invisible(*c)).collect();
    let mut current = cleaned;
    for _ in 0..2 {
        current = decoded(&current)?;
    }
    let mut out = String::with_capacity(current.len());
    for (index, token) in current.split_whitespace().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        let encoded = token.len() >= MIN_ENCODED
            && token.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'=')
            });
        match encoded.then(|| base64(token)).flatten() {
            Some(inner) if depth < 2 => out.push_str(&view(&inner, depth + 1)?),
            Some(_) => return None,
            None => out.push_str(token),
        }
    }
    Some(out)
}

fn domain_like(token: &str) -> bool {
    if token.contains('@') && !token.contains('/') {
        return false;
    }
    let chars: Vec<char> = token.chars().collect();
    chars.iter().enumerate().any(|(at, character)| {
        matches!(character, '.' | '\u{3002}' | '\u{ff0e}' | '\u{ff61}')
            && at > 0
            && (chars[at - 1].is_alphanumeric() || chars[at - 1] == '-')
            && chars[at + 1..]
                .iter()
                .take_while(|c| c.is_alphabetic())
                .count()
                >= 2
    })
}

fn has_link(lower: &str) -> bool {
    LINK_MARKS.iter().any(|mark| lower.contains(mark))
        || lower.split_whitespace().any(domain_like)
        || quoted_printable(lower)
}

fn quoted_printable(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(3).any(|w| {
        w[0] == '='
            && ((w[1].is_ascii_hexdigit() && w[2].is_ascii_hexdigit())
                || w[1].is_whitespace()
                || w[1] == '\n')
    })
}

fn has_digit_run(text: &str) -> bool {
    let mut digits = 0;
    let mut separated = false;
    for character in text.chars() {
        if character.is_numeric() {
            digits += 1;
            separated = false;
            if digits >= MIN_DIGITS {
                return true;
            }
        } else if digits > 0
            && !separated
            && matches!(
                character,
                ' ' | '-' | '.' | ',' | '_' | '/' | '\u{00a0}' | '\u{00b7}' | '\u{2010}'
                    ..='\u{2015}'
            )
        {
            separated = true;
        } else {
            digits = 0;
            separated = false;
        }
    }
    false
}

fn has_mixed_token(text: &str) -> bool {
    text.split(|c: char| {
        c.is_whitespace() || !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    })
    .any(|word| {
        let kept: Vec<char> = word.chars().filter(|c| c.is_alphanumeric()).collect();
        kept.len() >= MIN_MIXED
            && kept.iter().any(|c| c.is_numeric())
            && kept.iter().any(|c| c.is_alphabetic())
    })
}

fn has_secret_word(lower: &str) -> bool {
    lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| SECRET_WORDS.contains(&word) || word.starts_with("passw"))
}

pub fn readable(text: &str) -> String {
    view(text, 0).unwrap_or_else(|| text.to_string())
}

pub fn may_hold_secret(subject: &str, text: &str) -> bool {
    [subject, text].into_iter().any(|part| {
        let Some(seen) = view(part, 0) else {
            return true;
        };
        let lower = seen.to_lowercase();
        has_link(&lower)
            || has_digit_run(&seen)
            || has_mixed_token(&seen)
            || has_secret_word(&lower)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mail_with_no_link_and_no_code_like_token_skips_the_check() {
        for plain in [
            "",
            "Lunch tomorrow at noon?",
            "Thanks for the update, see you on Friday. Best, Sam",
            "I.e. the plan works. Ph.D students and a.m. meetings are fine.",
            "Send it to sam@example.com when ready",
            "VGhpcyBpcyBhIHBsYWluIGZyaWVuZGx5IG5vdGU",
        ] {
            assert!(!may_hold_secret("", plain), "{plain}");
        }
        for risky in [
            "Open https://bank.example/reset to continue",
            "go to bank.example/reset",
            "visit www.bank.example",
            "<a href=\"x\">click</a>",
            "Your code is 481902",
            "Your code is 481 902",
            "Your code is 4-8-1-9",
            "4\u{200b}8\u{200b}1\u{200b}9\u{200b}0\u{200b}2",
            "Use A1B2C3 to enter",
            "Use abc123def456",
            "The password is hunter",
            "https&#58;//x.example/reset",
            "https&colon;&sol;&sol;x.example",
            "This &weird; entity",
            "bGluazogaHR0cHM6Ly9iYW5rLmV4YW1wbGUvcmVzZXQ",
            "tel:123",
            "mixed=3D3Dquoted",
            "Rm9sbG93IFFhYmNkZWZnaGlqa2w6Ly9iYW5rZXhhbXBsZS5jb20vcmVzZXQ",
            "q8Zr7Xk2MnPw4TvB9sLd",
        ] {
            assert!(may_hold_secret("", risky), "{risky}");
        }
        assert!(may_hold_secret("Your code 123456", "hello"));
        assert!(!may_hold_secret("Lunch", "hello"));
    }
}
