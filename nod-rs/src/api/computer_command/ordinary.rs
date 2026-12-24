use super::git::{self, Git};

#[derive(Debug, PartialEq)]
pub enum Ordinary {
    List {
        path: Option<String>,
        names_only: bool,
    },
    Read {
        path: String,
        first: Option<usize>,
        last: Option<usize>,
    },
    Git(Git),
    Version {
        program: &'static str,
        flag: String,
    },
    System(&'static str),
    Disks,
    Folder(String),
}

const VERSIONS: &[(&str, &[&str])] = &[
    ("git", &["--version", "-v"]),
    ("node", &["--version", "-v"]),
    ("npm", &["--version", "-v"]),
    ("cargo", &["--version", "-V"]),
    ("rustc", &["--version", "-V"]),
    ("python", &["--version", "-V"]),
    ("py", &["--version", "-V"]),
    ("pip", &["--version", "-V"]),
    ("go", &["version"]),
    ("java", &["--version", "-version"]),
    ("dotnet", &["--version"]),
];

const LIST_FLAGS: &[&str] = &["-force", "-a", "-l", "-la", "-al", "-1", "/a"];

fn words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for character in line.chars() {
        if character.is_control() || matches!(character, '$' | '`' | '%') {
            return None;
        }
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => word.get_or_insert_default().push(character),
            None => match character {
                '"' | '\'' => {
                    quote = Some(character);
                    word.get_or_insert_default();
                }
                ' ' => words.extend(word.take()),
                '|' | '&' | ';' | '<' | '>' | '(' | ')' | '{' | '}' | ',' | '*' | '?' | '['
                | ']' => return None,
                '@' | '#' | '~' if word.is_none() => return None,
                other => word.get_or_insert_default().push(other),
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    words.extend(word);
    Some(words)
}

pub fn parse(line: &str) -> Option<Ordinary> {
    let words = words(line)?;
    let (verb, args) = words.split_first()?;
    let verb = verb.to_ascii_lowercase();
    if let Some((program, flags)) = VERSIONS.iter().find(|(program, _)| *program == verb)
        && let [flag] = args
        && flags.contains(&flag.as_str())
    {
        return Some(Ordinary::Version {
            program,
            flag: flag.clone(),
        });
    }
    match verb.as_str() {
        "dir" | "ls" | "get-childitem" => list(args),
        "cat" | "type" | "get-content" => read(args),
        "git" => git::parse(args).map(Ordinary::Git),
        "mkdir" | "md" => match args {
            [path] if plain_path(path) => Some(Ordinary::Folder(path.clone())),
            _ => None,
        },
        "new-item" => new_folder(args),
        "hostname" if args.is_empty() => Some(Ordinary::System("hostname.exe")),
        "systeminfo" if args.is_empty() => Some(Ordinary::System("systeminfo.exe")),
        "get-psdrive" => match args {
            [] => Some(Ordinary::Disks),
            [flag, value]
                if flag.eq_ignore_ascii_case("-psprovider")
                    && value.eq_ignore_ascii_case("filesystem") =>
            {
                Some(Ordinary::Disks)
            }
            _ => None,
        },
        _ => None,
    }
}

fn plain_path(path: &str) -> bool {
    !path.is_empty() && !path.starts_with('-') && !path.contains(['*', '?'])
}

fn list(args: &[String]) -> Option<Ordinary> {
    let mut path = None;
    let mut names_only = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let lower = arg.to_ascii_lowercase();
        let value = match lower.as_str() {
            "-name" => {
                names_only = true;
                continue;
            }
            flag if LIST_FLAGS.contains(&flag) => continue,
            "-path" | "-literalpath" => args.next()?,
            _ if arg.starts_with('/') => return None,
            _ => arg,
        };
        if !plain_path(value) || path.replace(value.clone()).is_some() {
            return None;
        }
    }
    Some(Ordinary::List { path, names_only })
}

fn read(args: &[String]) -> Option<Ordinary> {
    let mut path = None;
    let mut first = None;
    let mut last = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = match arg.to_ascii_lowercase().as_str() {
            "-raw" => continue,
            "-encoding" => {
                if !args.next()?.eq_ignore_ascii_case("utf8") {
                    return None;
                }
                continue;
            }
            "-totalcount" | "-head" | "-first" => {
                first = Some(args.next()?.parse().ok()?);
                continue;
            }
            "-tail" => {
                last = Some(args.next()?.parse().ok()?);
                continue;
            }
            "-path" | "-literalpath" => args.next()?,
            _ => arg,
        };
        if !plain_path(value) || path.replace(value.clone()).is_some() {
            return None;
        }
    }
    Some(Ordinary::Read {
        path: path?,
        first,
        last,
    })
}

fn new_folder(args: &[String]) -> Option<Ordinary> {
    let mut path = None;
    let mut folder = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = match arg.to_ascii_lowercase().as_str() {
            "-itemtype" | "-type" => {
                if !args.next()?.eq_ignore_ascii_case("directory") {
                    return None;
                }
                folder = true;
                continue;
            }
            "-path" => args.next()?,
            _ => arg,
        };
        if !plain_path(value) || path.replace(value.clone()).is_some() {
            return None;
        }
    }
    path.filter(|_| folder).map(Ordinary::Folder)
}
