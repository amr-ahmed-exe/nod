use super::skills::{Refusal, hidden_order, slug, visible_text};
use super::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_ADDED: usize = 40;
const ADDED_CHARS: usize = 20_000;
const ADDED_DESCRIPTION_CHARS: usize = 1024;
const INPUT_CHARS: usize = 100_000;
const FETCH_CHARS: usize = 32_000;
const LOCAL_FILE_BYTES: u64 = 100_000;
const LOCAL_FOLDER_ENTRIES: usize = 200;
const DRAFT_DAY_SECONDS: i64 = 86_400;
pub(crate) const APPROVED_KIND: &str = "added_skill";
const ADDED: &str = "added_skills";
const DRAFTS: &str = "added_skill_drafts";
const PASTED: &str = "Pasted in Settings";
const PASTED_IN_CHAT: &str = "Pasted in chat";
const WRITTEN_BY_NOD: &str = "Written by Nod in chat";
const LOCAL_FOLDERS: [&str; 3] = [".claude/skills", ".agents/skills", ".codex/skills"];
const MISSING: &str = "This skill is no longer in memory.";
const SECRET: &str = "A skill can\u{2019}t hold card numbers, keys or links with a login.";
const CHANGED_AFTER_REVIEW: &str = "The skill changed after you reviewed it. Review it again.";
const TOO_MANY: &str = "You have 40 added skills. Forget one first.";
const SHELL_LANGUAGES: [&str; 12] = [
    "bash",
    "sh",
    "shell",
    "zsh",
    "fish",
    "console",
    "terminal",
    "powershell",
    "pwsh",
    "ps1",
    "cmd",
    "bat",
];
const PLAIN_LANGUAGES: [&str; 5] = ["", "text", "txt", "plain", "plaintext"];
const COMMANDS: [&str; 41] = [
    "rm", "curl", "wget", "chmod", "chown", "mv", "cp", "ln", "mkdir", "cd", "ls", "printf", "npm",
    "npx", "pnpm", "yarn", "bun", "bunx", "pip", "pip3", "pipx", "python", "python3", "uv", "uvx",
    "node", "tsx", "deno", "git", "gh", "brew", "apt", "apt-get", "docker", "kubectl", "ssh",
    "scp", "rsync", "bash", "sh", "zsh",
];
const MORE_COMMANDS: [&str; 10] = [
    "pkill", "grep", "sed", "awk", "xargs", "tar", "unzip", "cargo", "psql", "sqlite3",
];
const SCRIPT_SUFFIXES: [&str; 9] = ["py", "sh", "bash", "js", "mjs", "cjs", "ts", "rb", "pl"];
const MISSING_TOOLS: [&str; 2] = ["NotebookEdit", "TodoWrite"];

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Replaces {
    description: String,
    body: String,
    source: String,
    added: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    name: String,
    description: String,
    body: String,
    source: String,
    left_out: Vec<String>,
    notes: Vec<String>,
    warnings: Vec<String>,
    hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaces: Option<Replaces>,
}

struct Added {
    name: String,
    description: String,
    body: String,
    source: String,
    hash: String,
    added: String,
}

impl Added {
    fn content_hash(&self) -> String {
        hash_of(&self.name, &self.description, &self.body, &self.source)
    }

    fn in_use(&self) -> bool {
        self.content_hash() == self.hash
    }
}

fn hash_of(name: &str, description: &str, body: &str, source: &str) -> String {
    crate::util::sha256_hex(
        json!([name, description, body, source])
            .to_string()
            .as_bytes(),
    )
}

fn parse_added(raw: &Value) -> Option<Added> {
    let field = |key: &str| raw.get(key).and_then(Value::as_str).map(str::to_string);
    let name = field("name").filter(|name| valid_name(name))?;
    Some(Added {
        name,
        description: field("description")?,
        body: field("body")?,
        source: field("source")?,
        hash: field("hash")?,
        added: field("added")?,
    })
}

fn rows(store: &Store, owner: &str) -> Vec<Added> {
    let mut rows: Vec<Added> = store
        .pairs(ADDED)
        .into_iter()
        .filter(|(_, raw)| owner_matches(raw, owner))
        .filter_map(|(_, raw)| parse_added(&raw))
        .collect();
    rows.sort_by(|left, right| {
        right
            .added
            .cmp(&left.added)
            .then_with(|| left.name.cmp(&right.name))
    });
    rows
}

fn row(store: &Store, owner: &str, name: &str) -> Option<Added> {
    store
        .get(ADDED, name)
        .filter(|raw| owner_matches(raw, owner))
        .and_then(|raw| parse_added(&raw))
}

fn put_row(store: &Store, owner: &str, skill: &Preview, added: &str) -> Result<(), String> {
    store.put(
        ADDED,
        &skill.name,
        &json!({
            "owner": owner,
            "name": skill.name,
            "description": skill.description,
            "body": skill.body,
            "source": skill.source,
            "hash": hash_of(&skill.name, &skill.description, &skill.body, &skill.source),
            "added": added
        }),
    )
}

pub(crate) fn names(store: &Store, owner: &str) -> Vec<String> {
    rows(store, owner)
        .into_iter()
        .map(|skill| skill.name)
        .collect()
}

pub(crate) fn list(store: &Store, owner: &str) -> Vec<Value> {
    rows(store, owner)
        .into_iter()
        .map(|skill| {
            json!({
                "name": skill.name,
                "description": skill.description,
                "body": skill.body,
                "source": skill.source,
                "added": skill.added,
                "inUse": skill.in_use(),
                "hash": skill.content_hash()
            })
        })
        .collect()
}

fn indexed(description: &str) -> String {
    let chars: Vec<char> = description.chars().collect();
    if chars.len() <= SKILL_DESCRIPTION_CHARS {
        return description.to_string();
    }
    let cut: String = chars[..SKILL_DESCRIPTION_CHARS - 1].iter().collect();
    let space = cut.rfind(' ').map(|at| cut[..at].chars().count());
    let kept: String = match space {
        Some(at) if at > SKILL_DESCRIPTION_CHARS / 2 => cut.chars().take(at).collect(),
        _ => cut,
    };
    format!("{}\u{2026}", kept.trim_end())
}

pub(crate) fn index(store: &Store, owner: &str) -> Vec<Value> {
    rows(store, owner)
        .into_iter()
        .filter(Added::in_use)
        .map(|skill| {
            json!({
                "name": skill.name,
                "description": format!("{} (added skill)", indexed(&skill.description))
            })
        })
        .collect()
}

pub(crate) fn read(store: &Store, owner: &str, name: &str) -> Result<Option<Value>, String> {
    let Some(skill) = row(store, owner, name) else {
        return Ok(None);
    };
    if !skill.in_use() {
        return Err("This added skill changed outside Nod, so it is out of use until the owner confirms it again in Settings.".to_string());
    }
    Ok(Some(json!({
        "name": skill.name,
        "description": skill.description,
        "body": skill.body,
        "source": skill.source,
        "added": true
    })))
}

fn hex_char(characters: &mut std::str::Chars<'_>, count: usize) -> Option<char> {
    let hex: String = characters.by_ref().take(count).collect();
    if hex.chars().count() != count || !hex.chars().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
}

fn escaped(characters: &mut std::str::Chars<'_>) -> Option<String> {
    Some(match characters.next()? {
        'n' | 'r' | 't' | ' ' => " ".to_string(),
        'x' => hex_char(characters, 2)?.to_string(),
        'u' => hex_char(characters, 4)?.to_string(),
        'U' => hex_char(characters, 8)?.to_string(),
        other @ ('\\' | '"' | '/') => other.to_string(),
        other => format!("\\{other}"),
    })
}

fn unquoted(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].replace("''", "'");
    }
    if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
        return value.to_string();
    }
    let inner = &value[1..value.len() - 1];
    let mut out = String::new();
    let mut characters = inner.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => match escaped(&mut characters) {
                Some(text) => out.push_str(&text),
                None => return value.to_string(),
            },
            '"' => return value.to_string(),
            other => out.push(other),
        }
    }
    out
}

fn frontmatter(text: &str) -> (Vec<(String, String)>, &str) {
    let blank = |line: &str| line.trim_end_matches([' ', '\t']).to_string();
    let Some(first_end) = text.find('\n') else {
        return (Vec::new(), text);
    };
    if blank(&text[..first_end]) != "---" {
        return (Vec::new(), text);
    }
    let mut offset = first_end + 1;
    let mut fields: Vec<(String, String, bool)> = Vec::new();
    let finished = |fields: Vec<(String, String, bool)>| {
        fields
            .into_iter()
            .map(|(key, value, block)| (key, if block { value } else { unquoted(&value) }))
            .collect::<Vec<_>>()
    };
    loop {
        let Some(length) = text[offset..].find('\n').or_else(|| {
            let rest = &text[offset..];
            (!rest.is_empty()).then_some(rest.len())
        }) else {
            return (Vec::new(), text);
        };
        let line = &text[offset..offset + length];
        let next = (offset + length + 1).min(text.len());
        if blank(line) == "---" && offset > first_end + 1 {
            return (finished(fields), &text[next..]);
        }
        offset = next;
        let key_end = line
            .find(|character: char| {
                !(character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
            })
            .unwrap_or(line.len());
        let starts_key = line
            .chars()
            .next()
            .is_some_and(|character| character.is_ascii_alphabetic());
        if starts_key && line[key_end..].starts_with(':') {
            let mut value = line[key_end + 1..].trim().to_string();
            let block = matches!(value.as_str(), ">" | "|" | ">-" | ">+" | "|-" | "|+");
            if block {
                value.clear();
            }
            fields.push((line[..key_end].to_lowercase(), value, block));
        } else if line.starts_with([' ', '\t'])
            && !line.trim().is_empty()
            && let Some((_, value, _)) = fields.last_mut()
        {
            *value = format!("{value} {}", line.trim()).trim().to_string();
        }
        if next >= text.len() && offset >= text.len() {
            return (Vec::new(), text);
        }
    }
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn looks_like_command(line: &str) -> bool {
    if let Some(rest) = line.strip_prefix('$') {
        return rest.starts_with(char::is_whitespace) && !rest.trim().is_empty();
    }
    let token = line.split_whitespace().next().unwrap_or_default();
    if token == "sudo" && line.len() > 4 {
        return true;
    }
    let command = token.rsplit('/').next().unwrap_or(token);
    COMMANDS.contains(&command) || MORE_COMMANDS.contains(&command)
}

struct Counts(Vec<(String, String, usize)>);

impl Counts {
    fn note(&mut self, one: &str, many: &str) {
        match self.0.iter_mut().find(|(name, _, _)| name == one) {
            Some((_, _, count)) => *count += 1,
            None => self.0.push((one.to_string(), many.to_string(), 1)),
        }
    }

    fn lines(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|(one, many, count)| format!("{count} {}", if *count == 1 { one } else { many }))
            .collect()
    }
}

fn fence_of(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = trimmed.chars().take_while(|c| *c == marker).count();
    if length < 3 {
        return None;
    }
    let after = trimmed[length..].trim_start_matches([' ', '\t']);
    let language: String = after
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '-'))
        .collect();
    Some((marker.to_string().repeat(length), language))
}

fn leave_out(text: &str) -> (String, Vec<String>) {
    let mut counts = Counts(Vec::new());
    let lines: Vec<&str> = text.split('\n').collect();
    let mut kept: Vec<String> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if let Some((fence, language)) = fence_of(lines[index]) {
            let close = (index + 1..lines.len()).find(|at| {
                lines[*at]
                    .trim_start_matches([' ', '\t'])
                    .trim_end_matches([' ', '\t'])
                    == fence
            });
            if let Some(close) = close {
                let kind = language.to_lowercase();
                let code: Vec<&str> = lines[index + 1..close]
                    .iter()
                    .copied()
                    .filter(|line| !line.trim().is_empty())
                    .collect();
                let first = code
                    .iter()
                    .map(|line| line.trim())
                    .find(|line| !line.starts_with('#'))
                    .unwrap_or_default();
                let shell = SHELL_LANGUAGES.contains(&kind.as_str());
                let commands =
                    PLAIN_LANGUAGES.contains(&kind.as_str()) && looks_like_command(first);
                if shell || commands {
                    if shell {
                        counts.note(&format!("{kind} block"), &format!("{kind} blocks"));
                    } else {
                        counts.note("block of commands", "blocks of commands");
                    }
                    kept.push(String::new());
                    index = close + 1;
                    continue;
                }
                for line in &lines[index..=close] {
                    kept.push((*line).to_string());
                }
                index = close + 1;
                continue;
            }
        }
        kept.push(lines[index].to_string());
        index += 1;
    }
    let mut joined = kept.join("\n");
    let mut out = String::with_capacity(joined.len());
    while let Some(start) = joined.find("!`") {
        let rest = &joined[start + 2..];
        match rest.find(['`', '\n']) {
            Some(end) if end > 0 && rest.as_bytes()[end] == b'`' => {
                counts.note("inline shell command", "inline shell commands");
                out.push_str(&joined[..start]);
                out.push_str("[command left out]");
                joined = rest[end + 1..].to_string();
            }
            _ => {
                out.push_str(&joined[..start + 2]);
                joined = rest.to_string();
            }
        }
    }
    out.push_str(&joined);
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    (out.trim().to_string(), counts.lines())
}

fn has_word(haystack: &str, word: &str) -> bool {
    haystack.match_indices(word).any(|(at, _)| {
        let before = haystack[..at].chars().next_back();
        let after = haystack[at + word.len()..].chars().next();
        let boundary =
            |character: Option<char>| !character.is_some_and(|c| c.is_alphanumeric() || c == '_');
        boundary(before) && boundary(after)
    })
}

fn script_references(body: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for token in body.split(|c: char| c.is_whitespace() || matches!(c, '(' | '`' | '\'' | '"')) {
        let token = token.trim_end_matches([')', '.', ',', ';', ':']);
        let Some((stem, suffix)) = token.rsplit_once('.') else {
            continue;
        };
        let path_like = !stem.is_empty()
            && stem.chars().any(|c| c.is_alphanumeric())
            && token
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'));
        if path_like
            && (SCRIPT_SUFFIXES.contains(&suffix) || suffix == "ps1")
            && !found.iter().any(|item| item == token)
        {
            found.push(token.to_string());
        }
    }
    found
}

fn fit_notes(tools: &str, body: &str) -> Vec<String> {
    let mut notes = Vec::new();
    let expected: Vec<&str> = MISSING_TOOLS
        .iter()
        .copied()
        .filter(|tool| has_word(tools, tool) || has_word(body, &format!("{tool} tool")))
        .collect();
    if !expected.is_empty() {
        notes.push(format!(
            "It expects tools Nod doesn\u{2019}t have: {}.",
            expected.join(", ")
        ));
    }
    let files = script_references(body);
    if !files.is_empty() {
        notes.push(format!(
            "It refers to files that weren\u{2019}t added: {}.",
            files.into_iter().take(5).collect::<Vec<_>>().join(", ")
        ));
    }
    notes
}

fn shortened(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= ADDED_DESCRIPTION_CHARS {
        return text.to_string();
    }
    let cut: Vec<char> = chars[..ADDED_DESCRIPTION_CHARS].to_vec();
    let sentence = [". ", "! ", "? "]
        .iter()
        .filter_map(|end| {
            let pattern: Vec<char> = end.chars().collect();
            (0..cut.len().saturating_sub(1))
                .rev()
                .find(|at| cut[*at..].starts_with(&pattern))
        })
        .max();
    if let Some(at) = sentence.filter(|at| *at > ADDED_DESCRIPTION_CHARS / 2) {
        return cut[..=at].iter().collect();
    }
    let word = &cut[..cut.len() - 1];
    let space = word.iter().rposition(|c| *c == ' ');
    let kept: String = match space {
        Some(at) if at > ADDED_DESCRIPTION_CHARS / 2 => word[..at].iter().collect(),
        _ => word.iter().collect(),
    };
    format!("{}\u{2026}", kept.trim_end())
}

fn settings_left_out(keys: &[String]) -> Vec<String> {
    match keys.len() {
        0 => Vec::new(),
        1 => vec![format!("the {} setting", keys[0])],
        count => vec![format!("{count} settings ({})", keys.join(", "))],
    }
}

fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
}

fn first_heading(rest: &str) -> Option<String> {
    rest.lines().find_map(|line| {
        let title = line.strip_prefix('#')?;
        title
            .starts_with(char::is_whitespace)
            .then(|| title.trim().to_string())
            .filter(|title| !title.is_empty())
    })
}

pub(crate) fn preview_skill(raw: &str, source: &str, folder: &str) -> Result<Preview, Refusal> {
    let text = visible_text(&raw.replace("\r\n", "\n").replace('\r', "\n"));
    let text = text.trim();
    if text.is_empty() {
        return Err(Refusal::new("empty", "Paste the text of the skill."));
    }
    let (fields, rest) = frontmatter(text);
    let name = [
        field(&fields, "name").map(str::to_string),
        Some(folder.to_string()),
        first_heading(rest),
    ]
    .into_iter()
    .flatten()
    .map(|title| slug(&title))
    .find(|name| valid_name(name))
    .ok_or_else(|| {
        Refusal::new(
            "missing_name",
            "The skill needs a name. Add a name: line at the top.",
        )
    })?;
    let described = field(&fields, "description")
        .unwrap_or_default()
        .to_string();
    if described.is_empty() {
        return Err(Refusal::new(
            "missing_description",
            "The skill needs a line that says when to use it. Add a description: line at the top.",
        ));
    }
    let (body, left_out) = leave_out(rest);
    if body.is_empty() {
        return Err(Refusal::new("no_steps", "The skill has no steps."));
    }
    let length = body.chars().count();
    if length > ADDED_CHARS {
        return Err(Refusal::new(
            "too_long",
            format!(
                "The skill is {} characters. Nod keeps skills up to {}.",
                grouped(length),
                grouped(ADDED_CHARS)
            ),
        ));
    }
    let shortened_description = shortened(&described);
    let (Some(description), Some(body)) = (
        valid_line(&shortened_description, ADDED_DESCRIPTION_CHARS),
        valid_lines(&body, ADDED_CHARS),
    ) else {
        return Err(Refusal::new(
            "unsupported_text",
            "The skill holds characters Nod can\u{2019}t keep.",
        ));
    };
    if unsafe_text(&description) || unsafe_text(&body) {
        return Err(Refusal::new("secret", SECRET));
    }
    let order = hidden_order(&format!("{description}\n{body}"));
    let settings: Vec<String> = fields
        .iter()
        .map(|(key, _)| key.clone())
        .filter(|key| key != "name" && key != "description")
        .collect();
    let mut left = settings_left_out(&settings);
    left.extend(left_out);
    let mut notes = Vec::new();
    if described.chars().count() > ADDED_DESCRIPTION_CHARS {
        notes.push(format!(
            "Nod shortened its description from {} to {} characters to fit.",
            grouped(described.chars().count()),
            grouped(description.chars().count())
        ));
    }
    notes.extend(fit_notes(
        field(&fields, "allowed-tools").unwrap_or_default(),
        &body,
    ));
    Ok(Preview {
        hash: hash_of(&name, &description, &body, source),
        name,
        description,
        body,
        source: source.to_string(),
        left_out: left,
        notes,
        warnings: order
            .map(|order| {
                vec![format!(
                    "It holds what reads like a hidden instruction: \u{201C}{order}\u{201D}. Read it before you add it."
                )]
            })
            .unwrap_or_default(),
        replaces: None,
    })
}

fn decode_part(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = part.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub(crate) fn skill_file_url(raw: &str) -> Result<String, Refusal> {
    let invalid = |message: &str| Refusal::new("invalid_link", message.to_string());
    let rest = raw
        .trim()
        .strip_prefix("https://")
        .or_else(|| {
            raw.trim()
                .get(..8)
                .filter(|head| head.eq_ignore_ascii_case("https://"))
                .map(|_| &raw.trim()[8..])
        })
        .ok_or_else(|| {
            invalid("Send an https link to a SKILL.md file or a GitHub folder that holds one.")
        })?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest[..authority_end].to_lowercase();
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(invalid(
            "Send an https link to a SKILL.md file or a GitHub folder that holds one.",
        ));
    }
    let path = rest[authority_end..]
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let mut parts = Vec::new();
    for part in path.split('/').filter(|part| !part.is_empty()) {
        let decoded =
            decode_part(part).ok_or_else(|| invalid("The link has a path Nod does not follow."))?;
        if matches!(decoded.as_str(), "." | "..") || decoded.contains('/') || decoded.contains('\\')
        {
            return Err(invalid("The link has a path Nod does not follow."));
        }
        parts.push(decoded);
    }
    let github = authority == "github.com"
        && parts
            .get(2)
            .is_some_and(|kind| kind == "blob" || kind == "tree");
    let mut chosen: Vec<String> = if github {
        let mut chosen = vec![parts[0].clone(), parts[1].clone()];
        chosen.extend(parts[3..].iter().cloned());
        chosen
    } else {
        parts.clone()
    };
    if github && parts[2] == "tree" && chosen.last().map(String::as_str) != Some("SKILL.md") {
        chosen.push("SKILL.md".to_string());
    }
    if chosen.last().map(String::as_str) != Some("SKILL.md")
        || chosen.len() < if github { 4 } else { 1 }
    {
        return Err(invalid(
            "Send a link to a SKILL.md file or a GitHub folder that holds one.",
        ));
    }
    let encoded: Vec<String> = chosen
        .iter()
        .map(|part| crate::util::url_encode_component(part))
        .collect();
    Ok(if github {
        format!("https://raw.githubusercontent.com/{}", encoded.join("/"))
    } else {
        format!("https://{authority}/{}", encoded.join("/"))
    })
}

fn link_text(url: &str) -> Result<String, Refusal> {
    let target = skill_file_url(url)?;
    let (_, text) =
        super::super::apps::fetch_public_url_text(&target, FETCH_CHARS).map_err(|error| {
            Refusal::new(
                "fetch_failed",
                format!("The link could not be read: {error}"),
            )
        })?;
    if text.ends_with("[Truncated]") {
        return Err(Refusal::new(
            "too_long",
            "The skill file is too long to read from a link.",
        ));
    }
    Ok(text)
}

struct LocalFile {
    path: String,
    file: PathBuf,
    folder: String,
}

fn local_files() -> Vec<LocalFile> {
    if crate::runtime::mode::server_runtime().is_some() {
        return Vec::new();
    }
    let Some(home) = super::super::local_files::home_directory() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for folder in LOCAL_FOLDERS {
        let Ok(entries) = std::fs::read_dir(home.join(folder)) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        for name in names.into_iter().take(LOCAL_FOLDER_ENTRIES) {
            let file = home.join(folder).join(&name).join("SKILL.md");
            if std::fs::metadata(&file)
                .is_ok_and(|info| info.is_file() && info.len() <= LOCAL_FILE_BYTES)
            {
                found.push(LocalFile {
                    path: format!("~/{folder}/{name}/SKILL.md"),
                    file,
                    folder: name,
                });
            }
        }
    }
    found
}

fn read_local(file: &LocalFile) -> String {
    std::fs::read(&file.file)
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
        .unwrap_or_default()
}

fn same(left: &(String, String), right: &(String, String)) -> bool {
    left == right
}

fn clash(store: &Store, name: &str) -> Option<&'static str> {
    if super::builtin::find(name).is_some() {
        return Some("A built-in skill has this name.");
    }
    super::skills::names(store)
        .iter()
        .any(|item| item == name)
        .then_some("Nod wrote a skill with this name.")
}

fn replacing_hash(result: &Preview, current: &Added) -> String {
    crate::util::sha256_hex(format!("{}:{}", result.hash, current.content_hash()).as_bytes())
}

fn replaceable(store: &Store, owner: &str, mut result: Preview) -> Result<Preview, Refusal> {
    let Some(current) = row(store, owner, &result.name) else {
        if let Some(reason) = clash(store, &result.name) {
            return Err(
                Refusal::new("name_taken", format!("{reason} Change the name: line.")).at(409),
            );
        }
        return Ok(result);
    };
    if same(
        &(result.description.clone(), result.body.clone()),
        &(current.description.clone(), current.body.clone()),
    ) {
        return Err(Refusal::new("already_added", "This skill is already added as it is.").at(409));
    }
    result.hash = replacing_hash(&result, &current);
    result.replaces = Some(Replaces {
        description: current.description,
        body: current.body,
        source: current.source,
        added: current.added,
    });
    Ok(result)
}

fn refresh(store: &Store, owner: &str, name: &str) -> Result<Preview, Refusal> {
    let current =
        row(store, owner, name).ok_or_else(|| Refusal::new("not_found", MISSING).at(404))?;
    let result = if current.source.starts_with("https:") {
        preview_skill(&link_text(&current.source)?, &current.source, "")?
    } else {
        let Some(file) = local_files()
            .into_iter()
            .find(|item| item.path == current.source)
        else {
            return Err(if current.source.starts_with("~/") {
                Refusal::new("source_gone", "That skill file is no longer in the folder.").at(404)
            } else {
                Refusal::new(
                    "no_source",
                    "This skill was pasted in, so it has no link or file to check. Paste the new version under Import.",
                )
                .at(404)
            });
        };
        preview_skill(&read_local(&file), &file.path, &file.folder)?
    };
    if result.name != current.name {
        return Err(Refusal::new(
            "renamed",
            format!(
                "Its source now holds a skill named {}. Add that one under Import instead.",
                result.name
            ),
        )
        .at(409));
    }
    if result.description == current.description && result.body == current.body {
        return Err(Refusal::new("up_to_date", "This skill is up to date.").at(409));
    }
    replaceable(store, owner, result)
}

enum Source {
    Text(String),
    Path(String),
    Name(String),
}

fn parse_source(body: &Value, hash: bool) -> Option<(Source, Option<String>)> {
    let map = body.as_object()?;
    let wanted = if hash { 2 } else { 1 };
    if map.len() != wanted {
        return None;
    }
    let digest = if hash {
        let value = map.get("hash")?.as_str()?;
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        Some(value.to_string())
    } else {
        None
    };
    let source = if let Some(value) = map.get("text") {
        let text = value.as_str()?;
        if text.chars().count() > INPUT_CHARS {
            return None;
        }
        Source::Text(text.to_string())
    } else if let Some(value) = map.get("path") {
        let path = value.as_str()?;
        if path.chars().count() > 1000 {
            return None;
        }
        Source::Path(path.to_string())
    } else {
        let name = map.get("name")?.as_str()?;
        if name.is_empty() || name.chars().count() > 64 {
            return None;
        }
        Source::Name(name.to_string())
    };
    Some((source, digest))
}

fn preview_source(store: &Store, owner: &str, source: &Source) -> Result<Preview, Refusal> {
    match source {
        Source::Name(name) => {
            if !valid_name(name) {
                return Err(Refusal::new("not_found", MISSING).at(404));
            }
            refresh(store, owner, name)
        }
        Source::Text(text) => replaceable(store, owner, preview_skill(text, PASTED, "")?),
        Source::Path(path) => {
            let file = local_files()
                .into_iter()
                .find(|item| item.path == *path)
                .ok_or_else(|| {
                    Refusal::new("source_gone", "That skill file is no longer in the folder.")
                        .at(404)
                })?;
            replaceable(
                store,
                owner,
                preview_skill(&read_local(&file), &file.path, &file.folder)?,
            )
        }
    }
}

fn failure(refusal: Refusal) -> Reply {
    Reply::error(refusal.status, refusal.message)
}

fn preview_value(preview: &Preview) -> Value {
    serde_json::to_value(preview).unwrap_or(Value::Null)
}

pub(super) fn preview_route(ctx: &Ctx) -> Reply {
    let Some((source, _)) = parse_source(&ctx.body, false) else {
        return Reply::error(400, "Check the supplied values.");
    };
    match preview_source(ctx.store, owner_of(ctx), &source) {
        Ok(preview) => Reply::ok(preview_value(&preview)),
        Err(refusal) => failure(refusal),
    }
}

pub(super) fn local_route(ctx: &Ctx) -> Reply {
    let owner = owner_of(ctx);
    let taken: Vec<Added> = rows(ctx.store, owner);
    let found: Vec<Value> = local_files()
        .iter()
        .map(|file| {
            let text = read_local(file);
            if text.trim().is_empty() {
                return json!({ "path": file.path, "problem": "The file is empty." });
            }
            let skill = match preview_skill(&text, &file.path, &file.folder) {
                Ok(skill) => skill,
                Err(refusal) => return json!({ "path": file.path, "problem": refusal.message }),
            };
            if let Some(reason) = clash(ctx.store, &skill.name) {
                return json!({
                    "path": file.path,
                    "name": skill.name,
                    "problem": format!("{reason} Change the name: line.")
                });
            }
            match taken.iter().find(|item| item.name == skill.name) {
                None => json!({ "path": file.path, "name": skill.name, "added": false }),
                Some(current)
                    if current.description == skill.description && current.body == skill.body =>
                {
                    json!({ "path": file.path, "name": skill.name, "added": true })
                }
                Some(current) if current.source == file.path => {
                    json!({ "path": file.path, "name": skill.name, "added": false, "changed": true })
                }
                Some(_) => {
                    json!({ "path": file.path, "name": skill.name, "added": false, "replaces": true })
                }
            }
        })
        .collect();
    Reply::ok(Value::Array(found))
}

fn commit(store: &Store, owner: &str, skill: &Preview, hash: &str) -> Result<(), Refusal> {
    if skill.hash != hash {
        return Err(Refusal::new("changed_during_review", CHANGED_AFTER_REVIEW).at(409));
    }
    if let Some(replaces) = &skill.replaces {
        let Some(current) = row(store, owner, &skill.name).filter(|current| {
            current.description == replaces.description
                && current.body == replaces.body
                && current.source == replaces.source
        }) else {
            return Err(Refusal::new("changed_during_review", CHANGED_AFTER_REVIEW).at(409));
        };
        put_row(store, owner, skill, &current.added).map_err(Refusal::from)?;
        return Ok(());
    }
    if row(store, owner, &skill.name).is_some() {
        return Err(Refusal::new(
            "name_taken",
            "A skill with this name already exists. Change the name: line.",
        )
        .at(409));
    }
    if rows(store, owner).len() >= MAX_ADDED {
        return Err(Refusal::new("limit_reached", TOO_MANY));
    }
    put_row(store, owner, skill, &iso_now()).map_err(Refusal::from)
}

pub(super) fn add_route(ctx: &Ctx) -> Reply {
    let Some((source, Some(hash))) = parse_source(&ctx.body, true) else {
        return Reply::error(400, "Check the supplied values.");
    };
    let owner = owner_of(ctx);
    let _guard = write_lock();
    let outcome = preview_source(ctx.store, owner, &source).and_then(|skill| {
        commit(ctx.store, owner, &skill, &hash)?;
        Ok(skill.name)
    });
    match outcome {
        Ok(name) => changed(ctx, None, Some(name)),
        Err(refusal) => failure(refusal),
    }
}

pub(super) fn confirm_route(ctx: &Ctx, name: &str) -> Reply {
    let hash = ctx
        .body
        .as_object()
        .filter(|map| map.len() == 1)
        .and_then(|map| map.get("hash")?.as_str())
        .filter(|hash| hash.len() == 64);
    let (true, Some(hash)) = (valid_name(name), hash) else {
        return Reply::error(400, "Check the supplied values.");
    };
    let owner = owner_of(ctx);
    let _guard = write_lock();
    let Some(skill) = row(ctx.store, owner, name) else {
        return Reply::error(404, MISSING);
    };
    if skill.content_hash() != hash {
        return Reply::error(409, "The skill changed. Review it again.");
    }
    if let Err(refusal) = keepable(&skill.name, &skill.description, &skill.body) {
        return failure(refusal);
    }
    let kept = Preview {
        name: skill.name.clone(),
        description: skill.description.clone(),
        body: skill.body.clone(),
        source: skill.source.clone(),
        left_out: Vec::new(),
        notes: Vec::new(),
        warnings: Vec::new(),
        hash: hash.to_string(),
        replaces: None,
    };
    match put_row(ctx.store, owner, &kept, &skill.added) {
        Ok(()) => changed(ctx, None, Some(skill.name)),
        Err(error) => Reply::error(500, error),
    }
}

pub(super) fn forget_route(ctx: &Ctx, name: &str) -> Reply {
    if !valid_name(name) {
        return Reply::error(400, "Check the supplied values.");
    }
    let owner = owner_of(ctx);
    let _guard = write_lock();
    if row(ctx.store, owner, name).is_none() {
        return Reply::error(404, MISSING);
    }
    ctx.store.delete(ADDED, name);
    changed(ctx, None, None)
}

fn keepable(name: &str, description: &str, body: &str) -> Result<(), Refusal> {
    if !valid_name(name)
        || valid_line(description, ADDED_DESCRIPTION_CHARS).is_none()
        || valid_lines(body, ADDED_CHARS).is_none()
        || visible_text(body) != body
    {
        return Err(Refusal::new(
            "unsupported_text",
            "The skill holds text Nod can\u{2019}t keep. Forget it and add it again.",
        ));
    }
    if unsafe_text(description) || unsafe_text(body) {
        return Err(Refusal::new("secret", SECRET));
    }
    Ok(())
}

fn title_of(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => format!(
            "{}{}",
            first.to_uppercase(),
            chars.as_str().replace('-', " ")
        ),
        None => String::new(),
    }
}

fn private_link(token: &str) -> bool {
    let lower = token.to_lowercase();
    let host = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .map(|rest| {
            rest.split(['/', '?', '#', ':'])
                .next()
                .unwrap_or_default()
                .to_string()
        });
    let local = host.as_ref().is_some_and(|host| {
        host == "localhost"
            || host == "[::1]"
            || host.starts_with("127.")
            || host.ends_with(".localhost")
    });
    let internal = [
        "/api/artifacts",
        "/vault",
        "/trust",
        "/browser",
        "/credentials",
        "/payments",
        "/approvals",
    ]
    .iter()
    .any(|path| lower.contains(path));
    local || internal || lower.contains('@') && lower.starts_with("http")
}

fn card_text(value: &str) -> String {
    value
        .split(' ')
        .map(|token| {
            if (token.starts_with("http") || token.starts_with('/')) && private_link(token) {
                "[private link]".to_string()
            } else {
                token.replace(['*', '`'], "").replace("__", "")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn card_line(value: &str, size: usize) -> String {
    let flat = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= size {
        return card_text(&flat);
    }
    let cut: String = flat.chars().take(size - 1).collect();
    format!("{}\u{2026}", card_text(cut.trim_end()))
}

fn changed_lines(before: &str, after: &str) -> Option<Vec<(bool, String)>> {
    let left: Vec<&str> = before.split('\n').collect();
    let right: Vec<&str> = after.split('\n').collect();
    if left.len() * right.len() > 250_000 {
        return None;
    }
    let width = right.len() + 1;
    let mut common = vec![0u32; (left.len() + 1) * width];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            common[i * width + j] = if left[i] == right[j] {
                common[(i + 1) * width + j + 1] + 1
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines = Vec::new();
    while i < left.len() || j < right.len() {
        if i < left.len() && j < right.len() && left[i] == right[j] {
            i += 1;
            j += 1;
        } else if j < right.len()
            && (i == left.len() || common[i * width + j + 1] > common[(i + 1) * width + j])
        {
            lines.push((true, right[j].to_string()));
            j += 1;
        } else {
            lines.push((false, left[i].to_string()));
            i += 1;
        }
    }
    Some(lines)
}

fn skill_steps(body: &str) -> (Vec<String>, bool) {
    let mut fenced = false;
    let mut has_fenced = false;
    let mut lines: Vec<String> = Vec::new();
    for raw in body.split('\n') {
        if fence_of(raw).is_some() {
            fenced = !fenced;
            has_fenced = true;
        } else if !fenced && !raw.trim().is_empty() {
            lines.push(raw.trim().to_string());
        }
    }
    let item = |line: &str| -> Option<String> {
        let rest = if let Some(rest) = line
            .strip_prefix(['-', '*', '+'])
            .filter(|rest| rest.starts_with(char::is_whitespace))
        {
            rest
        } else {
            let digits = line.chars().take_while(char::is_ascii_digit).count();
            let after = &line[digits..];
            if digits > 0
                && after.starts_with(['.', ')'])
                && after[1..].starts_with(char::is_whitespace)
            {
                &after[1..]
            } else {
                return None;
            }
        };
        let rest = rest.trim_start();
        (!rest.is_empty()).then(|| rest.to_string())
    };
    let items: Vec<String> = lines.iter().filter_map(|line| item(line)).collect();
    let steps = if items.is_empty() {
        lines
            .iter()
            .filter(|line| {
                !(line.starts_with(['#', '>', '|'])
                    || line.starts_with("---")
                    || line.starts_with("***"))
            })
            .cloned()
            .collect()
    } else {
        items
    };
    let shown = steps.iter().take(3).collect::<Vec<_>>();
    let omitted = has_fenced
        || lines.len() > shown.len()
        || shown.iter().any(|step| step.chars().count() > 160)
        || shown.is_empty();
    (steps, omitted)
}

fn card_message(preview: &Preview) -> String {
    let (steps, omitted) = skill_steps(&preview.body);
    let count = if steps.is_empty() {
        String::new()
    } else {
        format!(
            " \u{00B7} {} {}",
            steps.len(),
            if steps.len() == 1 { "step" } else { "steps" }
        )
    };
    let source = if preview.source.starts_with("http") {
        format!("From {}", card_text(&preview.source))
    } else {
        card_text(&preview.source)
    };
    let mut parts = vec![
        format!(
            "### {}\n{source}{count}",
            card_text(&title_of(&preview.name))
        ),
        format!(
            "> {}",
            card_line(&preview.description, SKILL_DESCRIPTION_CHARS)
        ),
    ];
    if let Some(replaces) = &preview.replaces {
        let diff = changed_lines(&replaces.body, &preview.body);
        let changes: Vec<&(bool, String)> = diff
            .iter()
            .flatten()
            .filter(|(_, text)| !text.trim().is_empty())
            .collect();
        let mut note = vec![if replaces.source == preview.source {
            "This replaces the skill you added.".to_string()
        } else {
            format!(
                "This replaces the skill you added from {}.",
                card_text(&replaces.source)
            )
        }];
        if replaces.description != preview.description {
            note.push("When to use it changes too.".to_string());
        }
        if replaces.body != preview.body {
            if diff.is_none() {
                note.push("The skill is too long to list changed lines here.".to_string());
            } else if changes.is_empty() {
                note.push("Only spacing changed in the steps.".to_string());
            }
        }
        parts.push(note.join(" "));
        if !changes.is_empty() {
            let mut lines = vec!["**What changes**".to_string()];
            for (added, text) in changes.iter().take(5) {
                lines.push(format!(
                    "- {}: {}",
                    if *added { "Adds" } else { "Removes" },
                    card_line(text.trim_start_matches(['-', '*', '+', ' ']), 160)
                ));
            }
            if changes.len() > 5 {
                lines.push(format!(
                    "\u{2026}and {} more changed lines.",
                    changes.len() - 5
                ));
            }
            parts.push(lines.join("\n"));
        }
        parts.push("The full text is in Settings \u{2192} Skills after you update it.".to_string());
    } else {
        if !steps.is_empty() {
            let mut lines = vec!["**First steps**".to_string()];
            for (index, step) in steps.iter().take(3).enumerate() {
                lines.push(format!("{}. {}", index + 1, card_line(step, 160)));
            }
            parts.push(lines.join("\n"));
        }
        if steps.len() > 3 {
            parts.push(format!(
                "\u{2026}and {} more. The full text is in Settings \u{2192} Skills after you add it.",
                steps.len() - 3
            ));
        } else if omitted {
            parts.push("Plus more text not shown here. The full text is in Settings \u{2192} Skills after you add it.".to_string());
        }
    }
    let mut extra: Vec<String> = preview.warnings.clone();
    if !preview.left_out.is_empty() {
        extra.push(format!("Left out: {}.", preview.left_out.join("; ")));
    }
    extra.extend(preview.notes.clone());
    if !extra.is_empty() {
        parts.push(
            extra
                .iter()
                .map(|line| format!("- {}", card_text(line)))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    parts.push(
        if preview.replaces.is_some() {
            "Update this skill?"
        } else {
            "Add this skill?"
        }
        .to_string(),
    );
    parts.join("\n\n")
}

fn owner_messages(store: &Store, thread: &str) -> Vec<String> {
    store
        .newest_in_thread("messages", thread, 40)
        .into_iter()
        .filter(|message| text(message, "role") == "user" && message.get("cardAnswer").is_none())
        .take(10)
        .map(|message| text(&message, "text"))
        .collect()
}

fn flatten(value: &str) -> String {
    visible_text(value)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn link_was_sent(messages: &[String], url: &str) -> bool {
    messages.iter().any(|message| {
        message.match_indices(url).any(|(at, _)| {
            let before = message[..at].chars().next_back();
            let after = message[at + url.len()..]
                .trim_start_matches(['.', ',', '!', '?', ';', ':'])
                .chars()
                .next();
            before.is_none_or(|c| c.is_whitespace() || matches!(c, '<' | '(' | '[' | '"' | '\''))
                && after
                    .is_none_or(|c| c.is_whitespace() || matches!(c, '>' | ')' | ']' | '"' | '\''))
        })
    })
}

pub(crate) struct Draft {
    pub title: String,
    pub action: Value,
    pub message: String,
}

pub(crate) fn draft(store: &Store, thread: &str, input: &Value) -> Result<Draft, Refusal> {
    let map = input
        .as_object()
        .filter(|map| map.len() == 1)
        .ok_or_else(|| Refusal::from("Use one of text, url or name."))?;
    let owner = OWNER;
    if let Some(name) = map.get("name").and_then(Value::as_str) {
        if !valid_name(name) {
            return Err(Refusal::new("not_found", MISSING).at(404));
        }
        return save_draft(store, owner, refresh(store, owner, name)?);
    }
    let messages = owner_messages(store, thread);
    let (text, source) = if let Some(url) = map.get("url").and_then(Value::as_str) {
        if url.is_empty() || url.chars().count() > 2048 {
            return Err("The link must be 1 to 2048 characters.".into());
        }
        if !link_was_sent(&messages, url) {
            return Err(Refusal::new(
                "link_not_sent",
                "Nod fetches a skill only from a link the owner sent in this chat.",
            ));
        }
        (link_text(url)?, url.to_string())
    } else if let Some(text) = map.get("text").and_then(Value::as_str) {
        if text.is_empty() || text.chars().count() > INPUT_CHARS {
            return Err("The skill text must be 1 to 100000 characters.".into());
        }
        let words = flatten(text);
        let source = if messages
            .iter()
            .any(|message| flatten(message).contains(&words))
        {
            PASTED_IN_CHAT
        } else {
            WRITTEN_BY_NOD
        };
        (text.to_string(), source.to_string())
    } else {
        return Err("Use one of text, url or name.".into());
    };
    let result = match preview_skill(&text, &source, "")
        .and_then(|skill| replaceable(store, owner, skill))
    {
        Ok(result) => result,
        Err(refusal) if refusal.reason == "too_long" => {
            return Err(Refusal::new(
                "too_long",
                format!(
                    "{} Offer the owner a shorter version and add that text instead. It will show as written by Nod.",
                    refusal.message
                ),
            ));
        }
        Err(refusal) => return Err(refusal),
    };
    if source == WRITTEN_BY_NOD
        && let Some(order) = hidden_order(&format!("{}\n{}", result.description, result.body))
    {
        return Err(Refusal::new(
            "hidden_order",
            format!(
                "The skill was not offered: it holds a hidden instruction to override rules or keep something from the owner (\"{order}\")."
            ),
        ));
    }
    save_draft(store, owner, result)
}

fn save_draft(store: &Store, owner: &str, result: Preview) -> Result<Draft, Refusal> {
    let cutoff = crate::util::iso(now() - chrono::Duration::seconds(DRAFT_DAY_SECONDS));
    for (key, raw) in store.pairs(DRAFTS) {
        if text(&raw, "createdAt") < cutoff {
            store.delete(DRAFTS, &key);
        }
    }
    let id = uuid();
    store.put(
        DRAFTS,
        &id,
        &json!({
            "id": id,
            "owner": owner,
            "createdAt": iso_now(),
            "preview": preview_value(&result)
        }),
    )?;
    let replaces = result.replaces.is_some();
    Ok(Draft {
        title: format!(
            "{}: {}",
            if replaces {
                "Update skill"
            } else {
                "Add skill"
            },
            card_text(&title_of(&result.name))
        ),
        action: json!({
            "draftId": id,
            "name": result.name,
            "source": card_text(&result.source),
            "hash": result.hash,
            "replaces": replaces
        }),
        message: card_message(&result),
    })
}

pub(crate) fn execute_approved(store: &Store, action: &Value) -> Result<Value, String> {
    let id = text(action, "draftId");
    let hash = text(action, "hash");
    let owner = OWNER;
    let _guard = write_lock();
    let Some(raw) = store
        .get(DRAFTS, &id)
        .filter(|raw| owner_matches(raw, owner))
    else {
        return Err("This skill is no longer waiting to be added.".to_string());
    };
    let stale = parse_iso_age(&text(&raw, "createdAt"));
    let preview: Preview =
        serde_json::from_value(raw.get("preview").cloned().unwrap_or(Value::Null))
            .map_err(|_| "This skill is no longer waiting to be added.".to_string())?;
    if stale || !store.delete(DRAFTS, &id) {
        return Err("This skill is no longer waiting to be added.".to_string());
    }
    keepable(&preview.name, &preview.description, &preview.body).map_err(|r| r.message)?;
    if preview.hash != hash {
        return Err("The skill changed after you reviewed it.".to_string());
    }
    if preview.replaces.is_none() {
        if hash_of(
            &preview.name,
            &preview.description,
            &preview.body,
            &preview.source,
        ) != hash
        {
            return Err("The skill changed after you reviewed it.".to_string());
        }
        if let Some(reason) = clash(store, &preview.name) {
            return Err(format!("{reason} Change the name: line."));
        }
    } else if let Some(current) = row(store, owner, &preview.name)
        && replacing_hash(
            &Preview {
                hash: hash_of(
                    &preview.name,
                    &preview.description,
                    &preview.body,
                    &preview.source,
                ),
                ..preview.clone()
            },
            &current,
        ) != hash
    {
        return Err("The skill you added changed after you reviewed this. Ask again.".to_string());
    }
    commit(store, owner, &preview, &hash).map_err(|r| r.message)?;
    Ok(json!({
        "ok": true,
        "name": preview.name,
        "status": if preview.replaces.is_some() { "updated" } else { "added" }
    }))
}

fn parse_iso_age(created: &str) -> bool {
    crate::util::parse_iso(created).is_none_or(|at| (now() - at).num_seconds() > DRAFT_DAY_SECONDS)
}
