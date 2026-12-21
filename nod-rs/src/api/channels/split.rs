const SENTENCE_ENDS: [char; 6] = ['.', '!', '?', '\u{061f}', '\u{3002}', '\u{06d4}'];

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn window(text: &str, limit: usize) -> usize {
    let mut used = 0;
    for (index, character) in text.char_indices() {
        used += character.len_utf16();
        if used > limit {
            return index;
        }
    }
    text.len()
}

fn break_at(text: &str, end: usize) -> usize {
    let head = &text[..end];
    let floor = end / 3;
    let blank = head.rfind("\n\n").filter(|at| *at >= floor);
    if let Some(at) = blank {
        return at;
    }
    let line = head.rfind('\n').filter(|at| *at >= floor);
    if let Some(at) = line {
        return at;
    }
    let sentence = head
        .char_indices()
        .filter(|(at, character)| {
            *at >= floor
                && SENTENCE_ENDS.contains(character)
                && head[at + character.len_utf8()..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
        })
        .map(|(at, character)| at + character.len_utf8())
        .next_back();
    if let Some(at) = sentence {
        return at;
    }
    let space = head
        .char_indices()
        .filter(|(at, character)| *at >= floor && character.is_whitespace())
        .map(|(at, _)| at)
        .next_back();
    space.unwrap_or(end)
}

pub(super) fn split_reply(text: &str, limit: usize) -> Vec<String> {
    let mut rest = text.trim();
    let mut parts = Vec::new();
    while !rest.is_empty() {
        if units(rest) <= limit {
            parts.push(rest.to_string());
            break;
        }
        let end = window(rest, limit).max(rest.chars().next().map_or(0, char::len_utf8));
        let cut = break_at(rest, end).max(rest.chars().next().map_or(0, char::len_utf8));
        parts.push(rest[..cut].trim_end().to_string());
        rest = rest[cut..].trim_start();
    }
    parts.retain(|part| !part.is_empty());
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_reply_stays_whole_and_a_long_one_breaks_at_paragraphs_first() {
        assert_eq!(split_reply("  Short.  ", 100), ["Short."]);
        assert!(split_reply("   ", 100).is_empty());
        let first = "a".repeat(60);
        let second = "b".repeat(60);
        let parts = split_reply(&format!("{first}\n\n{second}"), 100);
        assert_eq!(parts, [first, second]);
    }

    #[test]
    fn a_break_falls_back_to_lines_sentences_and_words_and_never_loses_a_character() {
        let sentence = format!("{}. {}", "x".repeat(60), "y".repeat(60));
        let parts = split_reply(&sentence, 100);
        assert_eq!(parts[0], format!("{}.", "x".repeat(60)));
        let words = "word ".repeat(60);
        let parts = split_reply(&words, 100);
        assert!(parts.iter().all(|part| units(part) <= 100));
        assert_eq!(parts.join(" ").split_whitespace().count(), 60);
        let lines = format!("{}\n{}", "l".repeat(60), "m".repeat(60));
        assert_eq!(split_reply(&lines, 100).len(), 2);
    }

    #[test]
    fn a_reply_without_any_break_is_cut_on_a_character_boundary_within_the_limit() {
        let emoji = "\u{1f600}".repeat(120);
        let parts = split_reply(&emoji, 100);
        assert!(parts.iter().all(|part| units(part) <= 100));
        assert_eq!(parts.concat(), emoji);
        let arabic = "\u{0645}".repeat(250);
        let parts = split_reply(&arabic, 100);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.concat(), arabic);
        assert_eq!(split_reply(&"\u{1f600}".repeat(3), 1), ["\u{1f600}"; 3]);
    }

    #[test]
    fn arabic_sentences_break_after_the_question_mark() {
        let text = format!(
            "{}\u{061f} {}",
            "\u{0627}".repeat(60),
            "\u{0628}".repeat(60)
        );
        let parts = split_reply(&text, 100);
        assert_eq!(parts[0], format!("{}\u{061f}", "\u{0627}".repeat(60)));
    }
}
