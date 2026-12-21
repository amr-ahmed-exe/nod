use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

const ENGLISH: &str = include_str!("../../assets/locale/en/texts.json");
const ARABIC: &str = include_str!("../../assets/locale/ar/texts.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    English,
    Arabic,
}

enum Entry {
    Plain(String),
    Plural(HashMap<String, String>),
}

type Table = HashMap<String, Entry>;

fn load(source: &str) -> Table {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(source) else {
        return Table::new();
    };
    map.into_iter()
        .filter_map(|(key, value)| {
            let entry = match value {
                Value::String(text) => Entry::Plain(text),
                Value::Object(forms) => Entry::Plural(
                    forms
                        .into_iter()
                        .filter_map(|(form, text)| Some((form, text.as_str()?.to_string())))
                        .collect(),
                ),
                _ => return None,
            };
            Some((key, entry))
        })
        .collect()
}

fn table(lang: Lang) -> &'static Table {
    static ENGLISH_TABLE: OnceLock<Table> = OnceLock::new();
    static ARABIC_TABLE: OnceLock<Table> = OnceLock::new();
    match lang {
        Lang::English => ENGLISH_TABLE.get_or_init(|| load(ENGLISH)),
        Lang::Arabic => ARABIC_TABLE.get_or_init(|| load(ARABIC)),
    }
}

fn category(lang: Lang, count: usize) -> &'static str {
    match lang {
        Lang::English => {
            if count == 1 {
                "one"
            } else {
                "other"
            }
        }
        Lang::Arabic => match (count, count % 100) {
            (0, _) => "zero",
            (1, _) => "one",
            (2, _) => "two",
            (_, 3..=10) => "few",
            (_, 11..=99) => "many",
            _ => "other",
        },
    }
}

fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => match args.iter().find(|(name, _)| *name == &after[..close]) {
                Some((_, value)) => {
                    out.push_str(value);
                    rest = &after[close + 1..];
                }
                None => {
                    out.push('{');
                    rest = after;
                }
            },
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn captures<'a>(template: &str, label: &'a str) -> Option<Vec<(String, &'a str)>> {
    let mut parts: Vec<(&str, Option<&str>)> = Vec::new();
    let mut rest = template;
    loop {
        match rest.find('{') {
            Some(open) => {
                let close = rest[open..].find('}')? + open;
                parts.push((&rest[..open], Some(&rest[open + 1..close])));
                rest = &rest[close + 1..];
            }
            None => {
                parts.push((rest, None));
                break;
            }
        }
    }
    let mut remaining = label.strip_prefix(parts[0].0)?;
    let mut found = Vec::new();
    for (index, (_, variable)) in parts.iter().enumerate().take(parts.len() - 1) {
        let next = parts[index + 1].0;
        let end = if index + 2 == parts.len() {
            remaining.strip_suffix(next)?.len()
        } else {
            if next.is_empty() {
                return None;
            }
            remaining.find(next)?
        };
        found.push(((*variable)?.to_string(), &remaining[..end]));
        remaining = &remaining[end + next.len()..];
    }
    remaining.is_empty().then_some(found)
}

impl Lang {
    pub fn localize(self, label: &str) -> String {
        if self == Lang::English {
            return label.to_string();
        }
        let english = table(Lang::English);
        english
            .iter()
            .filter(|(key, _)| key.starts_with("step.") || key.starts_with("fixed."))
            .find_map(|(key, entry)| {
                let Entry::Plain(template) = entry else {
                    return None;
                };
                let values = captures(template, label)?;
                let args: Vec<(&str, &str)> = values
                    .iter()
                    .map(|(name, value)| (name.as_str(), *value))
                    .collect();
                Some(self.say(key, &args))
            })
            .unwrap_or_else(|| label.to_string())
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::English => "en",
            Lang::Arabic => "ar",
        }
    }

    pub fn say(self, key: &str, args: &[(&str, &str)]) -> String {
        let found =
            [self, Lang::English]
                .into_iter()
                .find_map(|lang| match table(lang).get(key)? {
                    Entry::Plain(text) => Some(text.as_str()),
                    Entry::Plural(forms) => forms
                        .get("other")
                        .or_else(|| forms.values().next())
                        .map(String::as_str),
                });
        fill(found.unwrap_or(key), args)
    }

    pub fn say_n(self, key: &str, count: usize, args: &[(&str, &str)]) -> String {
        let number = count.to_string();
        let mut all: Vec<(&str, &str)> = args.to_vec();
        all.push(("count", &number));
        for lang in [self, Lang::English] {
            match table(lang).get(key) {
                Some(Entry::Plural(forms)) => {
                    if let Some(form) = forms
                        .get(category(lang, count))
                        .or_else(|| forms.get("other"))
                    {
                        return fill(form, &all);
                    }
                }
                Some(Entry::Plain(text)) => return fill(text, &all),
                None => {}
            }
        }
        key.to_string()
    }
}

#[cfg(test)]
pub fn keys(lang: Lang) -> Vec<String> {
    let mut keys: Vec<String> = table(lang).keys().cloned().collect();
    keys.sort();
    keys
}

#[cfg(test)]
fn placeholders_in(template: &str) -> std::collections::BTreeSet<String> {
    let mut found = std::collections::BTreeSet::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            break;
        };
        found.insert(after[..close].to_string());
        rest = &after[close + 1..];
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn forms(lang: Lang, key: &str) -> Vec<(String, String)> {
        match table(lang).get(key) {
            Some(Entry::Plain(text)) => vec![("".to_string(), text.clone())],
            Some(Entry::Plural(forms)) => {
                let mut forms: Vec<_> = forms.clone().into_iter().collect();
                forms.sort();
                forms
            }
            None => Vec::new(),
        }
    }

    fn placeholders(lang: Lang, key: &str) -> BTreeSet<String> {
        forms(lang, key)
            .iter()
            .flat_map(|(_, text)| placeholders_in(text))
            .filter(|name| name != "count")
            .collect()
    }

    fn sources(dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && path.file_name().is_some_and(|name| name != "locale.rs")
            {
                out.push(std::fs::read_to_string(&path).unwrap());
            }
        }
    }

    fn literal_keys(code: &str) -> Vec<String> {
        let mut found = Vec::new();
        for needle in [".say(", ".say_n("] {
            let mut rest = code;
            while let Some(at) = rest.find(needle) {
                rest = &rest[at + needle.len()..];
                let trimmed = rest.trim_start();
                if let Some(body) = trimmed.strip_prefix('"')
                    && let Some(end) = body.find('"')
                {
                    let key = &body[..end];
                    if key.contains('.')
                        && key.chars().all(|c| {
                            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_'
                        })
                    {
                        found.push(key.to_string());
                    }
                }
            }
        }
        found
    }

    #[test]
    fn both_languages_hold_the_same_keys_with_the_same_placeholders() {
        let english = keys(Lang::English);
        let arabic = keys(Lang::Arabic);
        assert!(!english.is_empty());
        assert_eq!(english, arabic);
        for key in &english {
            assert_eq!(
                placeholders(Lang::English, key),
                placeholders(Lang::Arabic, key),
                "{key}"
            );
            for lang in [Lang::English, Lang::Arabic] {
                for (form, text) in forms(lang, key) {
                    assert!(!text.trim().is_empty(), "{key} {form}");
                }
            }
        }
    }

    #[test]
    fn plural_keys_have_every_form_their_language_needs() {
        for key in keys(Lang::English) {
            let english = forms(Lang::English, &key);
            let arabic = forms(Lang::Arabic, &key);
            let plural =
                |forms: &[(String, String)]| forms.iter().any(|(form, _)| !form.is_empty());
            assert_eq!(plural(&english), plural(&arabic), "{key}");
            if !plural(&english) {
                continue;
            }
            let has =
                |forms: &[(String, String)], name: &str| forms.iter().any(|(form, _)| form == name);
            for needed in ["one", "other"] {
                assert!(has(&english, needed), "{key} en {needed}");
            }
            for needed in ["one", "two", "few", "many", "other"] {
                assert!(has(&arabic, needed), "{key} ar {needed}");
            }
            for (form, text) in english.iter().chain(arabic.iter()) {
                if !matches!(form.as_str(), "one" | "two") {
                    assert!(text.contains("{count}"), "{key} {form}");
                }
            }
        }
    }

    #[test]
    fn every_key_used_in_the_code_exists_and_every_key_is_used() {
        let mut code = Vec::new();
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut code,
        );
        let combined = code.join("\n");
        let known: BTreeSet<String> = keys(Lang::English).into_iter().collect();
        for source in &code {
            for key in literal_keys(source) {
                assert!(known.contains(&key), "{key} is used but not defined");
            }
        }
        for key in known
            .iter()
            .filter(|key| !key.starts_with("step.") && !key.starts_with("fixed."))
        {
            assert!(
                combined.contains(&format!("\"{key}\"")),
                "{key} is defined but never used"
            );
        }
    }

    #[test]
    fn fixed_labels_from_lower_layers_are_translated_with_their_values() {
        for key in keys(Lang::English)
            .iter()
            .filter(|key| key.starts_with("step.") || key.starts_with("fixed."))
        {
            let english = match table(Lang::English).get(key) {
                Some(Entry::Plain(text)) => text.clone(),
                _ => continue,
            };
            let names: Vec<String> = placeholders_in(&english).into_iter().collect();
            let values: Vec<(&str, &str)> =
                names.iter().map(|name| (name.as_str(), "X1")).collect();
            let label = fill(&english, &values);
            assert_eq!(
                Lang::Arabic.localize(&label),
                Lang::Arabic.say(key, &values),
                "{key}"
            );
            assert_eq!(Lang::English.localize(&label), label);
        }
        assert_eq!(Lang::Arabic.localize("Something else"), "Something else");
    }

    #[test]
    fn arabic_plural_categories_follow_the_language_rules() {
        let picks: Vec<&str> = [0, 1, 2, 3, 10, 11, 99, 100, 102, 103, 111]
            .into_iter()
            .map(|count| category(Lang::Arabic, count))
            .collect();
        assert_eq!(
            picks,
            [
                "zero", "one", "two", "few", "few", "many", "many", "other", "other", "few", "many"
            ]
        );
    }

    #[test]
    fn placeholders_are_filled_once_and_values_are_never_reread() {
        assert_eq!(
            fill("{a} and {b}", &[("a", "{b}"), ("b", "x")]),
            "{b} and x"
        );
        assert_eq!(fill("keep {unknown} and {", &[]), "keep {unknown} and {");
    }
}
