use super::schedules::hidden_character;

pub(super) fn spelled(value: &str, open: char, close: char) -> String {
    let mut shown = String::with_capacity(value.len());
    for character in value.chars() {
        if hidden_character(character) {
            shown.push(open);
            shown.push_str(&format!("U+{:04X}", character as u32));
            shown.push(close);
        } else {
            shown.push(character);
        }
    }
    shown
}

pub(super) fn visible(value: &str) -> String {
    spelled(value, '<', '>')
}

pub(super) fn refuse_hidden(name: &str) -> Result<(), String> {
    match name.chars().find(|character| hidden_character(*character)) {
        Some(character) => Err(format!(
            "That name has a hidden or direction-changing character (U+{:04X}), so Nod will not use it. Use a plain name.",
            character as u32
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_or_direction_changing_character_is_spelled_out_and_plain_text_is_kept() {
        assert_eq!(visible("report\u{202e}fdp.txt"), "report<U+202E>fdp.txt");
        assert_eq!(visible("a\u{2066}b\u{200b}c"), "a<U+2066>b<U+200B>c");
        assert_eq!(spelled("x\u{200e}y", '[', ']'), "x[U+200E]y");
        for plain in ["تقرير شهري.pdf", "דוח חודשי.txt", "line one\nline two\ttab"]
        {
            assert_eq!(visible(plain), plain);
        }
        assert_eq!(visible("می\u{200c}خواهم.txt"), "می<U+200C>خواهم.txt");
    }

    #[test]
    fn a_name_nod_creates_is_refused_with_the_character_it_found() {
        for name in [
            "a\u{202a}b",
            "a\u{202e}b",
            "a\u{2069}b",
            "a\u{200f}b",
            "a\u{200b}b",
            "a\u{0007}b",
        ] {
            let error = refuse_hidden(name).unwrap_err();
            assert!(
                error.contains("hidden or direction-changing character (U+"),
                "{error}"
            );
        }
        assert!(refuse_hidden("تقرير شهري.pdf").is_ok());
    }
}
