use serde::Deserialize;
use std::collections::HashSet;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

const RESOURCE: &str = include_str!("../../assets/locale/secret-words.json");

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
const JOINERS: &[&str] = &[":", "=", "is", "was", "-", "：", "＝"];

#[derive(Deserialize, Default)]
struct Category {
    words: Vec<String>,
    stems: Vec<String>,
}

#[derive(Deserialize)]
struct Resource {
    code: Category,
    sign_in: Category,
    secret: Category,
    joiners: Vec<String>,
    access_phrases: Vec<String>,
}

#[derive(Default)]
struct Set {
    words: HashSet<String>,
    stems: Vec<String>,
}

impl Set {
    fn build(english: &[&str], category: Category) -> Set {
        let mut set = Set::default();
        for word in english
            .iter()
            .map(|word| word.to_string())
            .chain(category.words)
        {
            set.words.insert(fold(&word));
        }
        set.stems = category.stems.iter().map(|stem| fold(stem)).collect();
        set
    }

    fn holds(&self, folded: &str) -> bool {
        !folded.is_empty()
            && (self.words.contains(folded)
                || self.stems.iter().any(|stem| folded.contains(stem.as_str())))
    }
}

struct Lists {
    code: Set,
    sign_in: Set,
    secret: Set,
    joiners: HashSet<String>,
    access_phrases: Vec<String>,
}

static LISTS: LazyLock<Lists> = LazyLock::new(|| {
    let resource: Resource =
        serde_json::from_str(RESOURCE).expect("the secret word resource is valid JSON");
    Lists {
        code: Set::build(CODE_WORDS, resource.code),
        sign_in: Set::build(SIGN_IN_WORDS, resource.sign_in),
        secret: Set::build(SECRET_WORDS, resource.secret),
        joiners: JOINERS
            .iter()
            .map(|word| word.to_string())
            .chain(resource.joiners)
            .map(|word| fold(&word))
            .collect(),
        access_phrases: resource
            .access_phrases
            .iter()
            .map(|phrase| fold(phrase))
            .collect(),
    }
});

fn simple(character: char, out: &mut String) {
    match character {
        '\u{0623}' | '\u{0625}' | '\u{0622}' | '\u{0671}' => out.push('\u{0627}'),
        '\u{0629}' => out.push('\u{0647}'),
        '\u{0649}' => out.push('\u{064A}'),
        '\u{06A9}' => out.push('\u{0643}'),
        '\u{06CC}' => out.push('\u{064A}'),
        '\u{0640}' => {}
        '\u{00DF}' => out.push_str("ss"),
        '\u{0131}' => out.push('i'),
        other => out.push(other),
    }
}

pub(super) fn fold(text: &str) -> String {
    let lowered = text.nfkc().collect::<String>().to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    for character in lowered.nfd() {
        if canonical_combining_class(character) == 0 {
            simple(character, &mut out);
        }
    }
    out
}

fn bare(word: &str) -> String {
    fold(word.trim_matches(|character: char| !character.is_alphanumeric()))
}

pub(super) fn is_code_word(word: &str) -> bool {
    LISTS.code.holds(&bare(word))
}

pub(super) fn is_sign_in_word(word: &str) -> bool {
    LISTS.sign_in.holds(&bare(word))
}

pub(super) fn is_secret_word(word: &str) -> bool {
    LISTS.secret.holds(&bare(word))
}

pub(super) fn is_joiner(word: &str) -> bool {
    LISTS.joiners.contains(&fold(word))
}

pub(super) fn has_access_phrase(text: &str) -> bool {
    let folded = fold(text);
    LISTS
        .access_phrases
        .iter()
        .any(|phrase| folded.contains(phrase.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_match_after_folding_case_accents_and_letter_variants() {
        assert!(is_code_word("Code:"));
        assert!(is_code_word("CÓDIGO"));
        assert!(is_code_word("Bestätigungscode"));
        assert!(is_code_word("رمز"));
        assert!(is_code_word("الرَّمز"));
        assert!(is_code_word("التَّحقُّق"));
        assert!(is_code_word("验证码是"));
        assert!(is_code_word("認証コードは"));
        assert!(is_code_word("인증번호는"));
        assert!(is_code_word("doğrulama"));
        assert!(is_secret_word("Passwort:"));
        assert!(is_secret_word("المرور:"));
        assert!(is_secret_word("密码："));
        assert!(is_sign_in_word("Connexion"));
        assert!(!is_code_word("decode"));
        assert!(!is_code_word("shipping"));
        assert!(!is_secret_word("coffee"));
    }

    #[test]
    fn access_phrases_match_in_other_languages() {
        assert!(has_access_phrase("Su Código de Verificación es 123456"));
        assert!(has_access_phrase("رمز التحقق الخاص بك"));
        assert!(has_access_phrase("您的验证码是 123456"));
        assert!(!has_access_phrase(
            "We would like to invite you to an interview"
        ));
    }
}
