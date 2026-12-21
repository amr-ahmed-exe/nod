const MIN_ENCODED: usize = 16;
const MIN_DIGITS: usize = 6;
const MIN_MIXED: usize = 6;
const MOST_GROUP: usize = 4;
const FILE_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "png", "jpg", "jpeg", "gif", "svg", "txt",
    "csv", "zip", "mp3", "mp4", "mov", "ics", "heic", "md",
];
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
const SCHEME_MARKS: &[&str] = &[
    "mailto:",
    "tel:",
    "sms:",
    "data:",
    "javascript:",
    "otpauth:",
    "intent:",
];
const LINK_MARKS: &[&str] = &["://", "www.", "href", "src=", "http", "ftp", "%2f", "%3a"];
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
    "pin",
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

fn file_name(token: &str, label: &str) -> bool {
    !token.contains('/') && FILE_EXTENSIONS.contains(&label)
}

fn domain_like(token: &str) -> bool {
    if token.contains('@') && !token.contains('/') {
        return false;
    }
    let chars: Vec<char> = token.chars().collect();
    chars.iter().enumerate().any(|(at, character)| {
        if !(matches!(character, '.' | '\u{3002}' | '\u{ff0e}' | '\u{ff61}')
            && at > 0
            && (chars[at - 1].is_alphanumeric() || chars[at - 1] == '-'))
        {
            return false;
        }
        let label: String = chars[at + 1..]
            .iter()
            .take_while(|c| c.is_alphabetic())
            .collect();
        label.chars().count() >= 2 && !file_name(token, &label)
    })
}

fn scheme_mark(lower: &str) -> bool {
    SCHEME_MARKS.iter().any(|mark| {
        lower.match_indices(mark).any(|(at, _)| {
            let before = lower[..at].chars().next_back();
            let after = lower[at + mark.len()..].chars().next();
            before.is_none_or(|c| !c.is_alphanumeric()) && after.is_some_and(|c| !c.is_whitespace())
        })
    })
}

fn has_link(lower: &str) -> bool {
    LINK_MARKS.iter().any(|mark| lower.contains(mark))
        || scheme_mark(lower)
        || lower.split_whitespace().any(domain_like)
        || quoted_printable(lower)
}

fn quoted_printable(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.iter().enumerate().any(|(at, character)| {
        if *character != '=' {
            return false;
        }
        let next = chars.get(at + 1);
        let after = chars.get(at + 2);
        let encoded =
            next.is_some_and(char::is_ascii_hexdigit) && after.is_some_and(char::is_ascii_hexdigit);
        let soft_break = at > 0
            && (chars[at - 1].is_alphanumeric() || matches!(chars[at - 1], '.' | '-' | '_'))
            && next.is_some_and(|c| c.is_whitespace())
            && after.is_some_and(|c| c.is_alphanumeric());
        encoded || soft_break
    })
}

fn date_groups(groups: &[usize]) -> bool {
    matches!(groups, [4, 1..=2, 1..=2] | [1..=2, 1..=2, 4])
}

fn code_chain(groups: &[usize], dotted: bool) -> bool {
    let total: usize = groups.iter().sum();
    if groups.len() == 1 {
        return total >= MIN_DIGITS;
    }
    if total < MIN_DIGITS || date_groups(groups) {
        return false;
    }
    groups.iter().all(|group| {
        if dotted {
            *group == 3
        } else {
            *group <= MOST_GROUP
        }
    })
}

fn has_digit_run(text: &str) -> bool {
    let mut groups: Vec<usize> = Vec::new();
    let mut dotted = false;
    let mut pending: Option<char> = None;
    for character in text.chars().chain(std::iter::once('\n')) {
        if character.is_numeric() {
            match (groups.last_mut(), pending.take()) {
                (Some(last), None) => *last += 1,
                (Some(_), Some(separator)) => {
                    dotted |= matches!(separator, '.' | '_' | '/');
                    groups.push(1);
                }
                (None, _) => groups.push(1),
            }
            continue;
        }
        let separator = matches!(
            character,
            ' ' | '-' | '.' | '_' | '/' | '\u{00a0}' | '\u{00b7}' | '\u{2010}'..='\u{2015}'
        );
        if separator && !groups.is_empty() && pending.is_none() {
            pending = Some(character);
            continue;
        }
        if code_chain(&groups, dotted) {
            return true;
        }
        groups.clear();
        dotted = false;
        pending = None;
    }
    false
}

fn transitions(kept: &[char]) -> usize {
    kept.windows(2)
        .filter(|pair| pair[0].is_numeric() != pair[1].is_numeric())
        .count()
}

fn dated(word: &str) -> bool {
    let head: Vec<char> = word.chars().take(10).collect();
    head.len() == 10
        && head.iter().enumerate().all(|(at, c)| match at {
            4 | 7 => *c == '-',
            _ => c.is_ascii_digit(),
        })
}

fn has_mixed_token(text: &str) -> bool {
    text.split(|c: char| {
        c.is_whitespace() || !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    })
    .any(|word| {
        let kept: Vec<char> = word.chars().filter(|c| c.is_alphanumeric()).collect();
        if kept.len() < MIN_MIXED
            || !kept.iter().any(|c| c.is_numeric())
            || !kept.iter().any(|c| c.is_alphabetic())
            || dated(word)
        {
            return false;
        }
        let switches = transitions(&kept);
        let cased = kept.iter().any(|c| c.is_lowercase()) && kept.iter().any(|c| c.is_uppercase());
        switches >= 3 || (switches >= 2 && !cased)
    })
}

fn has_secret_word(lower: &str) -> bool {
    lower.split(|c: char| !c.is_alphanumeric()).any(|word| {
        SECRET_WORDS.contains(&word)
            || word.starts_with("passw")
            || super::secret_words::is_secret_word(word)
            || super::secret_words::is_code_word(word)
    })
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

    #[test]
    fn dates_years_prices_and_short_numbers_alone_do_not_force_the_check_but_code_shapes_do() {
        for plain in [
            "Due 2024-03-15",
            "In 2025 we grew",
            "Total $1,299.00 or 1234.56 EUR",
            "Room 204, ext 4455, 12 items",
            "Sent at 08:45 on 12/05/2024",
            "Quarter 3 report: Q3-report.xlsx and IMG_2041.jpg",
            "Hotel: Marriott, Tel: later",
            "2 + 2 = 4 and x = 5",
        ] {
            assert!(!may_hold_secret("", plain), "{plain}");
        }
        for risky in [
            "481902",
            "Code 481 902",
            "481.902",
            "481-902",
            "Your PIN is 4821",
            "AB12CD",
            "a1b2-c3d4",
            "Call tel:+15550100",
            "ht= tps://bank.example",
        ] {
            assert!(may_hold_secret("", risky), "{risky}");
        }
    }

    const ORDINARY: [(&str, &str); 24] = [
        (
            "Lunch tomorrow",
            "Are you free for lunch tomorrow at noon? I can book a table for 4.",
        ),
        (
            "Meeting moved",
            "The meeting moved to 3:30 PM on Thursday, March 14, 2024 in room 204. The agenda is in agenda.pdf.",
        ),
        (
            "Invoice",
            "Thanks for the update. The invoice total is $1,299.00 and it is due 2024-03-15. Best, Sam",
        ),
        (
            "Your order has shipped",
            "Order #48213 has shipped: 2 x USB cable and 1 x charger. Expected delivery is Friday, 17 May.",
        ),
        (
            "Party",
            "Birthday party on 12/05/2024 at 7 PM. Bring 2 friends and a cake.",
        ),
        (
            "Quarterly report",
            "The report is attached as Q3-report.xlsx. Revenue grew 12.5% to 4,350,000 USD this quarter.",
        ),
        (
            "Flight",
            "Flight AA 1234 leaves at 08:45 from gate 12, and boarding starts at 08:05.",
        ),
        (
            "Appointment",
            "Your appointment is on 03/04/2025 at 10:15 with Dr. Lee. Please arrive 10 minutes early.",
        ),
        (
            "Planning",
            "See you at the 2025 planning offsite. The agenda covers budget, hiring and the roadmap.",
        ),
        (
            "Pull request",
            "Can you review the pull request? It changes 14 files and adds 320 lines.",
        ),
        (
            "Receipt",
            "Receipt: coffee $4.50, sandwich $8.25, total $12.75, paid 2024-05-02 at 13:20.",
        ),
        (
            "Photos",
            "The photos from the trip are attached: IMG_2041.jpg and IMG_2042.jpg. Enjoy!",
        ),
        (
            "Stock",
            "The iPhone15Pro order is delayed and the MacBook15 stock arrives on Monday.",
        ),
        (
            "Score",
            "We won 3 to 2 on Sunday. The next game is on 21 June at 6 PM.",
        ),
        (
            "Rent",
            "Rent for June is 1,250 EUR and is due on the 1st. Thanks!",
        ),
        (
            "Class schedule",
            "Class meets Tuesdays at 18:00 in building 4, room 12. Week 3 covers chapters 5 to 7.",
        ),
        (
            "Recipe",
            "Use 200 g of flour, 3 eggs and 250 ml of milk. Bake for 25 minutes at 180 degrees.",
        ),
        (
            "Trip",
            "Hotel Marriott, 2 nights from 12 to 14 July, 3 guests, breakfast included.",
        ),
        (
            "Standup",
            "Standup notes: shipped 5 fixes, 2 open bugs, next release 1.4.2 on Friday.",
        ),
        (
            "Thanks",
            "Thank you for your help last week. It saved us about 6 hours.",
        ),
        (
            "Weekend",
            "Are we still on for Saturday? The hike is about 12 km and takes 4 hours.",
        ),
        (
            "Reminder",
            "Reminder: the dentist is on 9 September at 14:30. Call 24 hours ahead to cancel.",
        ),
        (
            "Book club",
            "This month we read chapters 1 to 9. We meet on the 2nd at 19:00.",
        ),
        (
            "Update",
            "Quick update: the server moved to the new rack on 2024-11-03 and uptime was 99.9%.",
        ),
    ];

    const RISKY: [(&str, &str); 10] = [
        (
            "Your verification code",
            "Your verification code is 481902. It expires in 10 minutes.",
        ),
        ("Your code", "Your code is 481 902"),
        (
            "Reset your password",
            "Reset it here: https://bank.example/reset?t=abc123",
        ),
        (
            "Sign in",
            "Use this magic link to sign in: bank.example/magic/xyz",
        ),
        (
            "Backup codes",
            "Your backup codes are a1b2-c3d4 and e5f6-g7h8.",
        ),
        ("Login", "Use A1B2C3 to enter the site."),
        ("Weekly digest", "Read more at https://news.example/post/42"),
        ("Sale", "Visit www.shop.example for the sale."),
        ("Token", "Your API token is q8Zr7Xk2MnPw4TvB9sLd."),
        ("Pin", "Your PIN is 4821."),
    ];

    #[test]
    fn a_realistic_inbox_skips_the_model_for_ordinary_mail_and_keeps_every_risky_one() {
        let skipped = ORDINARY
            .iter()
            .filter(|(subject, text)| !may_hold_secret(subject, text))
            .count();
        let caught = RISKY
            .iter()
            .filter(|(subject, text)| may_hold_secret(subject, text))
            .count();
        assert_eq!(caught, RISKY.len());
        assert_eq!(skipped, ORDINARY.len());
    }
}
