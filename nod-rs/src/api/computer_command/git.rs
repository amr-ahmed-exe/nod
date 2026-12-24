use std::path::{Component, Path, PathBuf};

const BASE: &[&str] = &[
    "--no-pager",
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=NUL",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "core.quotePath=false",
    "-c",
    "log.showSignature=false",
    "-c",
    "gpg.program=NUL",
    "-c",
    "gpg.openpgp.program=NUL",
    "-c",
    "gpg.ssh.program=NUL",
    "-c",
    "gpg.x509.program=NUL",
    "-c",
    "format.pretty=medium",
    "-c",
    "diff.submodule=short",
    "-c",
    "status.submoduleSummary=false",
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "protocol.allow=never",
    "-c",
    "color.ui=false",
];

pub const ENVIRONMENT: &[(&str, &str)] = &[
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
];

const STATUS: &[&str] = &[
    "-s",
    "--short",
    "-b",
    "--branch",
    "--porcelain",
    "--long",
    "--ignored",
    "-u",
    "-uno",
    "-unormal",
    "-uall",
    "--untracked-files=no",
    "--untracked-files=normal",
    "--untracked-files=all",
];
const SHAPE: &[&str] = &[
    "--stat",
    "--shortstat",
    "--numstat",
    "--name-only",
    "--name-status",
];
const PATCH: &[&str] = &["-p", "--patch"];
const DIFF: &[&str] = &[
    "--summary",
    "--cached",
    "--staged",
    "--merge-base",
    "--word-diff",
    "-w",
    "--ignore-all-space",
    "--ignore-space-change",
];
const HISTORY: &[&str] = &[
    "--oneline",
    "--graph",
    "--all",
    "--decorate",
    "--no-decorate",
    "--no-merges",
    "--merges",
    "--reverse",
    "--first-parent",
    "--abbrev-commit",
    "--follow",
    "--regexp-ignore-case",
    "-i",
];
const FILTERS: &[&str] = &[
    "--since=",
    "--until=",
    "--after=",
    "--before=",
    "--author=",
    "--grep=",
];
const DATES: &[&str] = &["iso", "short", "relative", "rfc", "local", "default"];
const FORMATS: &[&str] = &["oneline", "short", "medium", "full", "fuller"];
const BRANCH: &[&str] = &[
    "-a",
    "--all",
    "-r",
    "--remotes",
    "-v",
    "-vv",
    "--verbose",
    "--list",
    "--show-current",
    "--no-color",
];

#[derive(Debug, PartialEq)]
pub struct Git {
    command: &'static str,
    options: Vec<String>,
    positions: Vec<String>,
    paths: Vec<String>,
}

pub enum Plan {
    Run(Vec<String>),
    Card,
    Refused,
    Failed(String),
}

#[derive(PartialEq)]
pub enum Place {
    Open,
    Outside,
    Closed,
}

pub struct Repository<'a> {
    pub folder: &'a Path,
    pub query: &'a dyn Fn(&[String]) -> Result<String, String>,
    pub place: &'a dyn Fn(&Path) -> Place,
    pub kept_out: &'a [PathBuf],
    pub secrets: Vec<String>,
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['-', '/', '\\'])
        && !path.contains(':')
        && !path.split(['/', '\\']).any(|part| part == "..")
}

fn allowed(command: &str, option: &str) -> bool {
    let history = matches!(command, "log" | "show");
    let patches = history || command == "diff";
    match command {
        "status" => STATUS.contains(&option),
        "branch" => BRANCH.contains(&option),
        _ => {
            (patches
                && (SHAPE.contains(&option)
                    || PATCH.contains(&option)
                    || option.strip_prefix("--unified=").is_some_and(digits)
                    || option.strip_prefix("-U").is_some_and(digits)))
                || (command == "diff" && DIFF.contains(&option))
                || (history
                    && (HISTORY.contains(&option)
                        || FILTERS.iter().any(|filter| option.starts_with(filter))
                        || option.strip_prefix("--max-count=").is_some_and(digits)
                        || option.strip_prefix('-').is_some_and(digits)
                        || option.strip_prefix("-n").is_some_and(digits)
                        || option
                            .strip_prefix("--date=")
                            .is_some_and(|date| DATES.contains(&date))
                        || option
                            .strip_prefix("--pretty=")
                            .or_else(|| option.strip_prefix("--format="))
                            .is_some_and(|format| FORMATS.contains(&format))))
        }
    }
}

pub fn parse(args: &[String]) -> Option<Git> {
    let (command, rest) = args.split_first()?;
    let command = ["status", "log", "diff", "show", "branch"]
        .into_iter()
        .find(|known| known == command)?;
    let mut git = Git {
        command,
        options: Vec::new(),
        positions: Vec::new(),
        paths: Vec::new(),
    };
    let mut rest = rest.iter();
    let mut only_paths = false;
    while let Some(arg) = rest.next() {
        if only_paths {
            git.paths.push(arg.clone());
        } else if arg == "--" {
            only_paths = true;
        } else if arg == "-n" && matches!(command, "log" | "show") {
            let count = rest.next().filter(|count| digits(count))?;
            git.options.push(format!("-n{count}"));
        } else if arg.starts_with('-') {
            if !allowed(command, arg) {
                return None;
            }
            git.options.push(arg.clone());
        } else if command == "status" {
            git.paths.push(arg.clone());
        } else {
            git.positions.push(arg.clone());
        }
    }
    let lists = command != "branch" || (git.positions.is_empty() && git.paths.is_empty());
    (lists && git.paths.iter().all(|path| relative(path))).then_some(git)
}

fn plain_setting(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let (named, name) = match rest.rsplit_once('.') {
        Some((_, name)) => (true, name),
        None => (false, rest),
    };
    let known: &[&str] = match (section, named) {
        ("core", false) => &[
            "repositoryformatversion",
            "filemode",
            "bare",
            "logallrefupdates",
            "symlinks",
            "ignorecase",
            "autocrlf",
            "eol",
            "safecrlf",
            "longpaths",
            "precomposeunicode",
            "fscache",
            "hidedotfiles",
            "quotepath",
            "whitespace",
            "compression",
        ],
        ("remote", true) => &[
            "url",
            "fetch",
            "pushurl",
            "push",
            "prune",
            "tagopt",
            "gh-resolved",
        ],
        ("branch", true) => &[
            "remote",
            "merge",
            "rebase",
            "description",
            "pushremote",
            "vscode-merge-base",
            "github-pr-owner-number",
        ],
        ("submodule", true) => &["url", "active"],
        ("lfs", _) => &["repositoryformatversion", "access"],
        ("user", false) => &["name", "email", "signingkey"],
        ("extensions", false) => &["worktreeconfig"],
        ("init", false) => &["defaultbranch"],
        ("pull", false) => &["rebase"],
        ("push", false) => &["default", "autosetupremote"],
        ("gc", false) => &["auto"],
        _ => &[],
    };
    known.contains(&name)
}

fn starts_nothing(listing: &str) -> bool {
    let fields: Vec<&str> = listing.split('\0').collect();
    fields
        .as_chunks::<2>()
        .0
        .iter()
        .all(|[scope, key]| !matches!(*scope, "local" | "worktree") || plain_setting(key))
}

fn command_line(rest: &[&str]) -> Vec<String> {
    BASE.iter()
        .chain(rest)
        .map(|arg| (*arg).to_string())
        .collect()
}

fn folder_of(git_directory: &Path) -> PathBuf {
    git_directory
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == ".git"))
        .and_then(Path::parent)
        .unwrap_or(git_directory)
        .to_path_buf()
}

impl Git {
    fn shows_content(&self) -> bool {
        match self.command {
            "diff" | "show" => true,
            "log" => self.options.iter().any(|option| {
                PATCH.contains(&option.as_str())
                    || option.starts_with("-U")
                    || option.starts_with("--unified")
            }),
            _ => false,
        }
    }

    pub fn plan(&self, repository: &Repository<'_>) -> Plan {
        let ask = |rest: &[&str]| (repository.query)(&command_line(rest));
        let found = match ask(&[
            "rev-parse",
            "--show-toplevel",
            "--absolute-git-dir",
            "--git-common-dir",
        ]) {
            Ok(found) => found,
            Err(reason) => return Plan::Failed(reason),
        };
        let lines: Vec<&str> = found.lines().collect();
        let [top, directory, common] = lines[..] else {
            return Plan::Card;
        };
        let common = repository.folder.join(common);
        match ask(&["config", "--list", "--show-scope", "-z", "--name-only"]) {
            Ok(listing) if starts_nothing(&listing) => {}
            Ok(_) => return Plan::Card,
            Err(reason) => return Plan::Failed(reason),
        }
        if common
            .join("objects")
            .join("info")
            .join("alternates")
            .exists()
        {
            return Plan::Card;
        }
        let Ok(top) = Path::new(top).canonicalize() else {
            return Plan::Card;
        };
        let mut places = vec![top.clone()];
        for git_directory in [PathBuf::from(directory), common] {
            let Ok(real) = git_directory.canonicalize() else {
                return Plan::Card;
            };
            places.push(folder_of(&real));
        }
        let places: Vec<Place> = places.iter().map(|path| (repository.place)(path)).collect();
        if places.contains(&Place::Closed) {
            return Plan::Refused;
        }
        if places.contains(&Place::Outside) {
            return Plan::Card;
        }

        let mut revisions = Vec::new();
        let mut paths = self.paths.clone();
        for position in &self.positions {
            let ends = position
                .split_once("...")
                .or_else(|| position.split_once(".."))
                .map_or([position.as_str(), ""], |(from, to)| [from, to]);
            let commits = !position.contains(':')
                && ends.iter().filter(|end| !end.is_empty()).all(|end| {
                    let commit = format!("{end}^{{commit}}");
                    ask(&[
                        "rev-parse",
                        "--verify",
                        "--quiet",
                        "--end-of-options",
                        &commit,
                    ])
                    .is_ok()
                });
            if commits {
                revisions.push(position.clone());
            } else if relative(position) && repository.folder.join(position).exists() {
                paths.push(position.clone());
            } else {
                return Plan::Card;
            }
        }

        let mut args = command_line(&[self.command]);
        if matches!(self.command, "diff" | "log" | "show") {
            args.extend(["--no-ext-diff", "--no-textconv"].map(str::to_string));
        }
        if self.command != "branch" {
            args.push("--ignore-submodules=all".to_string());
        }
        args.extend(self.options.iter().cloned());
        if self.command == "branch" {
            return Plan::Run(args);
        }
        args.extend(revisions);
        args.push("--".to_string());
        args.extend(paths);
        if self.shows_content() {
            args.extend(repository.secrets.iter().cloned());
            for kept in repository.kept_out {
                let Ok(inner) = kept.strip_prefix(&top) else {
                    continue;
                };
                let inner: Vec<String> = inner
                    .components()
                    .filter_map(|part| match part {
                        Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
                        _ => None,
                    })
                    .collect();
                if inner.is_empty() {
                    return Plan::Refused;
                }
                let inner = inner.join("/");
                args.push(format!(":(top,exclude,icase,literal){inner}"));
            }
        }
        Plan::Run(args)
    }
}
