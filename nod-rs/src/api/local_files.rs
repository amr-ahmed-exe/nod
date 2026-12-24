use super::{Ctx, Reply, owner_language, preferences_state, text};
use crate::runtime::confined::{self, WorkspaceError, WorkspaceRoot};
use crate::util::{iso_now, sha256_hex, uuid};
use serde_json::{Value, json};
use std::fs;
use std::path::{Component, Path, PathBuf};

const SECRET_NAMES: &[&str] = &[
    ".env",
    ".ssh",
    ".aws",
    ".gnupg",
    ".git",
    ".git-credentials",
    ".docker",
    ".kube",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".config",
    ".password-store",
    ".bash_history",
    ".zsh_history",
    ".psql_history",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "credentials",
    "credentials.json",
    "secrets",
    "secrets.json",
    "passwords",
    "passwords.txt",
    "password.txt",
    "passwords.csv",
    "logins.json",
    "cookies",
    "cookies.sqlite",
    "key4.db",
    "key3.db",
    "ntuser.dat",
    "state.json",
    "desktop.ini",
    "thumbs.db",
    "$recycle.bin",
    "system volume information",
];

const SECRET_SUFFIXES: &[&str] = &[
    "key", "pem", "pfx", "p12", "kdbx", "keychain", "wallet", "ovpn", "crt", "der", "asc", "jks",
    "keystore", "gpg", "pgp",
];

const BINARY_SUFFIXES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "avif", "heic", "bmp", "tif", "tiff", "ico", "pdf", "zip",
    "gz", "tgz", "tar", "bz2", "xz", "7z", "rar", "jar", "docx", "xlsx", "pptx", "key", "pages",
    "numbers", "mp3", "wav", "ogg", "flac", "m4a", "aac", "mp4", "mov", "mkv", "avi", "webm",
    "exe", "dll", "msi", "so", "dylib", "bin", "iso", "dmg", "ttf", "otf", "woff", "woff2", "db",
    "sqlite", "sqlite3", "parquet", "pyc", "class", "o", "a",
];

const PROGRAM_SUFFIXES: &[&str] = &[
    "exe",
    "com",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "msi",
    "msp",
    "msc",
    "msix",
    "msixbundle",
    "appx",
    "appxbundle",
    "appinstaller",
    "application",
    "lnk",
    "pif",
    "scr",
    "cpl",
    "hta",
    "reg",
    "dll",
    "xll",
    "inf",
    "sct",
    "url",
    "appref-ms",
    "jar",
    "chm",
    "scf",
    "iso",
    "img",
    "vhd",
    "vhdx",
    "library-ms",
    "searchconnector-ms",
    "settingcontent-ms",
    "command",
    "tool",
    "terminal",
    "app",
    "pkg",
    "mpkg",
    "dmg",
    "mobileconfig",
    "workflow",
    "scpt",
    "scptd",
    "applescript",
    "sh",
    "bash",
    "zsh",
    "webloc",
    "inetloc",
    "fileloc",
    "desktop",
    "run",
    "appimage",
    "flatpak",
    "flatpakref",
    "flatpakrepo",
    "py",
    "rb",
    "pl",
    "php",
];

const READ_BYTES: u64 = 256 * 1024;
const READ_CHARS: usize = 60_000;
const IMPORT_BYTES: u64 = 16 * 1024 * 1024;
const EXPORT_BYTES: u64 = 16 * 1024 * 1024;
const WRITE_CHARS: usize = 4_000;
const WRITE_BYTES: u64 = 1024 * 1024;
const EDIT_CHARS: usize = 4_000;
const EDIT_STEPS: usize = 20;
const CHANGE_LIMIT: usize = 3;
const IMPORT_LIMIT: usize = 3;
const EXPORT_LIMIT: usize = 3;
const TRASH_LIMIT: usize = 200;
const LIST_LIMIT: usize = 500;
const MAX_PATH_CHARS: usize = 4_096;
const SEARCHED_ENTRIES: usize = 20_000;
const WINDOWS_METADATA: [&str; 2] = ["desktop.ini", "thumbs.db"];
const KEEP_OUT_LIMIT: usize = 100;
const ROOT_NAMES: [&str; 3] = ["Desktop", "Documents", "Downloads"];
const OUTSIDE_ROOTS: &str = "That path is outside Desktop, Documents and Downloads.";

const IMPORT_TYPES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("heic", "image/heic"),
    ("bmp", "image/bmp"),
    ("tif", "image/tiff"),
    ("tiff", "image/tiff"),
    ("pdf", "application/pdf"),
    ("txt", "text/plain"),
    ("md", "text/markdown"),
    ("markdown", "text/markdown"),
    ("csv", "text/csv"),
    ("tsv", "text/tab-separated-values"),
    ("json", "application/json"),
    ("jsonl", "application/x-ndjson"),
    ("yaml", "application/yaml"),
    ("yml", "application/yaml"),
    ("toml", "application/toml"),
    ("log", "text/plain"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ("odp", "application/vnd.oasis.opendocument.presentation"),
    ("rtf", "application/rtf"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("m4a", "audio/mp4"),
    ("ogg", "audio/ogg"),
    ("flac", "audio/flac"),
    ("aac", "audio/aac"),
    ("mp4", "video/mp4"),
    ("webm", "video/webm"),
    ("mov", "video/quicktime"),
];

pub struct TurnFiles<'a> {
    pub attachments: &'a mut Vec<Value>,
    pub notes: &'a mut Vec<String>,
    pub imports: &'a mut usize,
    pub exports: &'a mut usize,
    pub changes: &'a mut usize,
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if !ctx.path.starts_with("/api/local-files") {
        return None;
    }
    let prefs = preferences_state(ctx.store);
    let enabled = prefs
        .get("localFilesEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if ctx.path == "/api/local-files/keep-out" {
        return Some(handle_keep_out(ctx, enabled));
    }
    if crate::runtime::mode::server_runtime().is_some() {
        return Some(Reply::json(
            403,
            json!({
                "error": "Local files are only available in the desktop app.",
                "status": "unsupported"
            }),
        ));
    }

    if ctx.path == "/api/local-files/trash" && ctx.method == "GET" {
        return Some(Reply::ok(json!({ "items": trash_list(ctx.store) })));
    }
    if let Some(rest) = ctx.path.strip_prefix("/api/local-files/trash/") {
        let mut parts = rest.split('/');
        let id = parts.next().unwrap_or("");
        let action = parts.next();
        if !valid_trash_id(id) || parts.next().is_some() {
            return Some(Reply::error(404, "That item is not in the trash."));
        }
        return Some(match (ctx.method, action) {
            ("POST", Some("restore")) => match restore_trashed(ctx.store, id) {
                Ok(value) => Reply::ok(value),
                Err((status, message)) => Reply::error(status, message),
            },
            ("DELETE", None) => match erase_trashed(ctx.store, id) {
                Ok(value) => Reply::ok(value),
                Err((status, message)) => Reply::error(status, message),
            },
            _ => Reply::error(404, "That item is not in the trash."),
        });
    }

    if !enabled {
        return Some(Reply::json(
            403,
            json!({
                "error": "Local file access is turned off in Preferences.",
                "status": "disabled"
            }),
        ));
    }

    match (ctx.method, ctx.path) {
        ("GET", "/api/local-files") | ("GET", "/api/local-files/roots") => Some(list_dir(ctx)),
        _ => Some(Reply::json(
            501,
            json!({
                "error": "Local file modifications are not enabled in this build.",
                "status": "setup_required"
            }),
        )),
    }
}

fn allowed_roots() -> Vec<PathBuf> {
    let Some(home) = home_directory() else {
        return Vec::new();
    };
    ROOT_NAMES
        .iter()
        .filter_map(|name| {
            let p = home.join(name);
            p.is_dir().then(|| p.canonicalize().unwrap_or(p))
        })
        .collect()
}

pub(super) fn is_secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with('.')
        || SECRET_NAMES.iter().any(|secret| lower == *secret)
        || SECRET_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(&format!(".{suffix}")))
}

pub(super) fn secret_pathspecs() -> Vec<String> {
    let excluded = |pattern: String| format!(":(top,exclude,icase,glob)**/{pattern}");
    SECRET_NAMES
        .iter()
        .chain([&".*"])
        .flat_map(|name| {
            [
                excluded((*name).to_string()),
                excluded(format!("{name}/**")),
            ]
        })
        .chain(
            SECRET_SUFFIXES
                .iter()
                .map(|suffix| excluded(format!("*.{suffix}"))),
        )
        .collect()
}

fn is_binary_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    BINARY_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(&format!(".{suffix}")))
}

pub(super) fn is_program_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, suffix)| PROGRAM_SUFFIXES.contains(&suffix.to_ascii_lowercase().as_str()))
}

pub(super) fn is_secret_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('.') || SECRET_NAMES.contains(&lower.as_str())
}

fn secret_under_root(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| {
        let root = canonical_or(root);
        inside(path, &root)
            && path
                .components()
                .skip(root.components().count())
                .any(|component| match component {
                    std::path::Component::Normal(name) => {
                        name.to_str().is_some_and(is_secret_component)
                    }
                    _ => false,
                })
    })
}

pub(super) enum ProgramPath {
    Own,
    Allowed(String),
    Outside(String),
    Refused,
}

pub(super) fn program_path(store: &crate::db::Store, own: &Path, requested: &str) -> ProgramPath {
    classify_for_program(
        &program_roots(store),
        &closed_to_programs(store),
        own,
        requested,
    )
}

fn classify_for_program(
    roots: &[PathBuf],
    closed: &[PathBuf],
    own: &Path,
    requested: &str,
) -> ProgramPath {
    let Some(real) = real_target(own, requested) else {
        return ProgramPath::Refused;
    };
    if inside(&real, &canonical_or(own)) {
        return ProgramPath::Own;
    }
    let root = roots.iter().find(|root| inside(&real, root));
    let below = root.map_or(0, |root| root.components().count());
    let secret = real.components().skip(below).any(|component| {
        matches!(component, Component::Normal(name) if name.to_str().is_some_and(is_secret_component))
    }) || real
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_secret_name);
    if secret || closed.iter().any(|closed| inside(&real, closed)) {
        return ProgramPath::Refused;
    }
    if root.is_some() {
        ProgramPath::Allowed(shown_path(&real))
    } else {
        ProgramPath::Outside(shown_path(&real))
    }
}

fn program_roots(store: &crate::db::Store) -> Vec<PathBuf> {
    if tool_available(store) {
        allowed_roots()
    } else {
        Vec::new()
    }
}

pub(super) fn program_folders(store: &crate::db::Store) -> Vec<String> {
    program_roots(store)
        .iter()
        .map(|root| shown_path(root))
        .collect()
}

pub(super) fn program_search(store: &crate::db::Store, folder: &str) -> Option<bool> {
    search_for_program(&closed_to_programs(store), folder)
}

fn search_for_program(closed: &[PathBuf], folder: &str) -> Option<bool> {
    let folder = Path::new(folder).canonicalize().ok()?;
    if closed.iter().any(|closed| inside(closed, &folder)) {
        return None;
    }
    let mut pending = if folder.is_dir() {
        vec![folder]
    } else {
        Vec::new()
    };
    let mut seen = 0;
    while let Some(next) = pending.pop() {
        let Ok(entries) = fs::read_dir(next) else {
            return Some(true);
        };
        for entry in entries {
            seen += 1;
            let Ok((entry, kind)) =
                entry.and_then(|entry| entry.file_type().map(|kind| (entry, kind)))
            else {
                return Some(true);
            };
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if seen > SEARCHED_ENTRIES
                || kind.is_symlink()
                || (is_secret_name(&name) && !WINDOWS_METADATA.contains(&name.as_str()))
            {
                return Some(true);
            }
            if kind.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Some(false)
}

pub(super) fn closed_to_programs(store: &crate::db::Store) -> Vec<PathBuf> {
    let home = home_directory().unwrap_or_default();
    kept_out_paths(store, crate::api::OWNER)
        .into_iter()
        .map(|value| canonical_or(&expand_home(&home, &value)))
        .chain([canonical_or(&store.directory)])
        .collect()
}

fn real_target(own: &Path, requested: &str) -> Option<PathBuf> {
    if requested.is_empty()
        || requested.starts_with('~')
        || requested.chars().count() > MAX_PATH_CHARS
        || requested.contains('\0')
    {
        return None;
    }
    let path = Path::new(requested);
    for component in path.components() {
        match component {
            Component::ParentDir => return None,
            Component::Normal(name) => {
                let name = name.to_str()?;
                if name.contains(':') || name.ends_with('.') || name.ends_with(' ') {
                    return None;
                }
            }
            Component::Prefix(prefix) => {
                if !matches!(
                    prefix.kind(),
                    std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
                ) {
                    return None;
                }
            }
            Component::RootDir | Component::CurDir => {}
        }
    }
    let rooted = path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_)));
    if rooted && !path.is_absolute() {
        return None;
    }
    let joined = own.join(path);
    let mut base = joined.as_path();
    let mut missing = Vec::new();
    loop {
        match base.canonicalize() {
            Ok(real) => {
                return Some(
                    missing
                        .iter()
                        .rev()
                        .fold(real, |path: PathBuf, name| path.join(name)),
                );
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && fs::symlink_metadata(base).is_err() =>
            {
                missing.push(base.file_name()?);
                base = base.parent()?;
            }
            Err(_) => return None,
        }
    }
}

pub(crate) fn home_directory() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from)
        && !home.as_os_str().is_empty()
    {
        return Some(home);
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && !home.as_os_str().is_empty()
    {
        return Some(home);
    }
    let drive = std::env::var_os("HOMEDRIVE")?;
    let path = std::env::var_os("HOMEPATH")?;
    let home = PathBuf::from(format!(
        "{}{}",
        drive.to_string_lossy(),
        path.to_string_lossy()
    ));
    (!home.as_os_str().is_empty()).then_some(home)
}

fn same_component(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> bool {
    let left = left.to_string_lossy();
    let right = right.to_string_lossy();
    let left = left.strip_prefix(r"\\?\").unwrap_or(&left);
    let right = right.strip_prefix(r"\\?\").unwrap_or(&right);
    left.eq_ignore_ascii_case(right)
}

fn inside(child: &Path, parent: &Path) -> bool {
    let mut child_parts = child.components();
    for part in parent.components() {
        let Some(next) = child_parts.next() else {
            return false;
        };
        if !same_component(next.as_os_str(), part.as_os_str()) {
            return false;
        }
    }
    true
}

fn expand_home(home: &Path, requested: &str) -> PathBuf {
    let Some(rest) = requested.strip_prefix('~') else {
        return PathBuf::from(requested);
    };
    let rest = rest.trim_start_matches(std::path::is_separator);
    if rest.is_empty() {
        home.to_path_buf()
    } else {
        home.join(rest)
    }
}

fn canonical_or(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

pub(super) fn shown_path(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

fn local_path(
    roots: &[PathBuf],
    home: &Path,
    requested: &str,
    relative: &str,
) -> Result<PathBuf, String> {
    if requested.chars().count() > MAX_PATH_CHARS || requested.contains('\0') {
        return Err("That path is not valid.".to_string());
    }
    let path = expand_home(home, requested);
    if !path.is_absolute() {
        return Err(relative.to_string());
    }
    let under_root = !path.components().any(|part| part == Component::ParentDir)
        && (roots
            .iter()
            .any(|root| inside(&path, root) || inside(&path, &canonical_or(root)))
            || ROOT_NAMES.iter().any(|name| {
                let plain = home.join(name);
                inside(&path, &plain) && roots.contains(&canonical_or(&plain))
            }));
    if !under_root {
        return Err(OUTSIDE_ROOTS.to_string());
    }
    Ok(path)
}

fn keep_out_directory(
    roots: &[PathBuf],
    data: &Path,
    home: &Path,
    requested: &str,
) -> Result<PathBuf, String> {
    const ONLY_ROOTS: &str = "Only a folder in Desktop, Documents or Downloads can be kept out.";
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("Name the folder to keep Nod out of.".to_string());
    }
    if roots.is_empty() {
        return Err("Local files are not available in this build.".to_string());
    }
    let path =
        local_path(roots, home, requested, "Use the full folder path.").map_err(|error| {
            if error == OUTSIDE_ROOTS {
                ONLY_ROOTS.to_string()
            } else {
                error
            }
        })?;
    let canonical = path
        .canonicalize()
        .map_err(|_| "That folder no longer exists.".to_string())?;
    if !canonical.is_dir() {
        return Err("Keep out a folder, not a file.".to_string());
    }
    if !roots
        .iter()
        .any(|root| inside(&canonical, &canonical_or(root)))
    {
        return Err(ONLY_ROOTS.to_string());
    }
    if inside(&canonical, &canonical_or(data)) {
        return Err("Nod's own data folder is always kept out.".to_string());
    }
    Ok(canonical)
}

fn usable_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name.chars().count() <= 255
        && !name.contains('\0')
        && !name.contains(['/', '\\'])
        && name != "."
        && name != ".."
}

fn reserved_windows_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(*prefix).is_some_and(|number| {
                number.len() == 1 && matches!(number.as_bytes()[0], b'1'..=b'9')
            })
        })
}

fn save_name(name: &str) -> Result<(), String> {
    super::card_text::refuse_hidden(name)?;
    if !usable_name(name) {
        return Err("That file name is not valid.".to_string());
    }
    if is_secret_name(name) {
        return Err("Access to sensitive files is blocked.".to_string());
    }
    if is_program_name(name) {
        return Err("Nod won't save executable files or scripts.".to_string());
    }
    if cfg!(windows) && reserved_windows_name(name) {
        return Err("That file name is not valid on Windows.".to_string());
    }
    if cfg!(windows)
        && (name.ends_with('.')
            || name.ends_with(' ')
            || name
                .chars()
                .any(|character| character.is_control() || r#"<>:"/\|?*"#.contains(character)))
    {
        return Err("That file name is not valid on Windows.".to_string());
    }
    Ok(())
}

fn export_destination(
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
    home: &Path,
    requested: &str,
    source_name: &str,
) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("Name where to save the file.".to_string());
    }
    let path = local_path(
        roots,
        home,
        requested,
        "Use the full path, starting with Desktop, Documents or Downloads.",
    )?;
    let folder_request = path.is_dir();
    let name = if folder_request {
        source_name.to_string()
    } else {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .ok_or_else(|| "Name the file to save.".to_string())?
    };
    save_name(&name)?;
    let folder_input = if folder_request {
        path
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "Use the full file path.".to_string())?
    };
    let folder = checked_folder(folder_input, roots, keep_out, data)?;
    let target = folder.join(&name);
    if fs::symlink_metadata(&target).is_ok() {
        return Err(format!(
            "There is already a file named \"{name}\". Choose another name."
        ));
    }
    Ok(target)
}

fn relative_under_root(path: &Path, root: &Path) -> Option<String> {
    let mut path_parts = path.components();
    for root_part in root.components() {
        let next = path_parts.next()?;
        if !same_component(next.as_os_str(), root_part.as_os_str()) {
            return None;
        }
    }
    let mut rel_parts = Vec::new();
    for part in path_parts {
        match part {
            Component::Normal(name) => {
                let text = name.to_str()?;
                if text.is_empty() || text == "." || text == ".." || text.contains('\0') {
                    return None;
                }
                rel_parts.push(text.to_string());
            }
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return None;
            }
        }
    }
    Some(rel_parts.join("/"))
}

fn canonical_for_compare(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(canonical) = parent.canonicalize()
    {
        return canonical.join(name);
    }
    path.to_path_buf()
}

fn confine_under_roots(
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
    path: &Path,
) -> Result<(WorkspaceRoot, String, PathBuf), String> {
    if roots.is_empty() {
        return Err("Local files are not available in this build.".to_string());
    }
    let compare_path = canonical_for_compare(path);
    let mut matched: Option<(&PathBuf, String)> = None;
    for root in roots {
        let canon_root = canonical_or(root);
        if let Some(rel) = relative_under_root(&compare_path, root)
            .or_else(|| relative_under_root(&compare_path, &canon_root))
        {
            matched = Some((root, rel));
            break;
        }
    }
    let Some((root, rel)) = matched else {
        return Err(OUTSIDE_ROOTS.to_string());
    };
    if inside(&compare_path, data) || inside(&compare_path, &canonical_or(data)) {
        return Err("Nod's own data folder is not open to the model.".to_string());
    }
    if keep_out
        .iter()
        .any(|kept| inside(&compare_path, kept) || inside(&compare_path, &canonical_or(kept)))
    {
        return Err("The owner keeps Nod out of that folder.".to_string());
    }
    if !rel.is_empty() && rel.split('/').any(is_secret_component) {
        return Err("Access to sensitive files is blocked.".to_string());
    }
    let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", root).map_err(
        |err| match err {
            WorkspaceError::SymlinkOrReparseRejected => {
                "Access to symbolic links or junctions is not permitted.".to_string()
            }
            WorkspaceError::NotFound | WorkspaceError::NotDirectory => {
                "That folder no longer exists.".to_string()
            }
            other => other.to_string(),
        },
    )?;
    let resolved = if rel.is_empty() {
        root.clone()
    } else {
        let mut out = root.clone();
        for seg in rel.split('/') {
            out.push(seg);
        }
        out
    };
    Ok((ws_root, rel, resolved))
}

fn checked_folder(
    folder_input: PathBuf,
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
) -> Result<PathBuf, String> {
    let (ws_root, rel, resolved) = confine_under_roots(roots, keep_out, data, &folder_input)?;
    let rel_opt = (!rel.is_empty()).then_some(rel.as_str());
    ws_root.open_dir_rel(rel_opt).map_err(|err| match err {
        WorkspaceError::SymlinkOrReparseRejected => {
            "Access to symbolic links or junctions is not permitted.".to_string()
        }
        WorkspaceError::NotDirectory => "Use an existing folder.".to_string(),
        WorkspaceError::NotFound => "That folder no longer exists.".to_string(),
        other => other.to_string(),
    })?;
    Ok(resolved)
}

fn write_destination(
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
    home: &Path,
    requested: &str,
) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("Name the file to write.".to_string());
    }
    let path = local_path(
        roots,
        home,
        requested,
        "Use the full path, starting with Desktop, Documents or Downloads.",
    )?;
    if path.is_dir() {
        return Err("Name a file, not a folder.".to_string());
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Name the file to write.".to_string())?;
    save_name(name)?;
    let folder_input = path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Use the full file path.".to_string())?;
    let folder = checked_folder(folder_input, roots, keep_out, data)?;
    Ok(folder.join(name))
}

fn folder_destination(
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
    home: &Path,
    requested: &str,
) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("Name the folder to create.".to_string());
    }
    let path = local_path(
        roots,
        home,
        requested,
        "Use the full path, starting with Desktop, Documents or Downloads.",
    )?;
    if fs::symlink_metadata(&path).is_ok() {
        return Err("There is already a file or folder with that name.".to_string());
    }
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Name the folder to create.".to_string())?;
    save_name(name)?;
    let folder_input = path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "Use the full folder path.".to_string())?;
    let folder = checked_folder(folder_input, roots, keep_out, data)?;
    Ok(folder.join(name))
}

fn resolve(
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
    home: &Path,
    requested: &str,
) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.is_empty() {
        return Err("Name a file in Desktop, Documents or Downloads.".to_string());
    }
    let path = local_path(
        roots,
        home,
        requested,
        "Use the full path, starting from Desktop, Documents or Downloads.",
    )?;
    let (ws_root, rel, resolved) = confine_under_roots(roots, keep_out, data, &path)?;
    if rel.is_empty() {
        ws_root
            .open_dir_rel(None)
            .map_err(|_| "That file or folder no longer exists.".to_string())?;
    } else {
        ws_root.metadata_no_follow(&rel).map_err(|err| match err {
            WorkspaceError::SymlinkOrReparseRejected => {
                "Access to symbolic links or junctions is not permitted.".to_string()
            }
            WorkspaceError::NotFound => "That file or folder no longer exists.".to_string(),
            other => other.to_string(),
        })?;
    }
    if let Some(name) = resolved.file_name().and_then(|name| name.to_str())
        && is_secret_name(name)
    {
        return Err("Access to sensitive files is blocked.".to_string());
    }
    Ok(resolved)
}

fn argument_text(args: &Value, key: &str) -> String {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn argument_string(args: &Value, key: &str) -> String {
    args.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn shown(value: &str) -> String {
    value.chars().take(160).collect()
}

pub(super) fn working_folder(
    store: &crate::db::Store,
    requested: &str,
    owner_words: &str,
) -> Result<PathBuf, String> {
    let home = home_directory().ok_or("Nod could not find your user folder.")?;
    let roots = if tool_available(store) {
        allowed_roots()
    } else {
        Vec::new()
    };
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .into_iter()
        .map(PathBuf::from)
        .collect();
    checked_working_folder(
        &roots,
        &keep_out,
        &crate::db::data_directory(),
        &home,
        requested,
        owner_words,
    )
}

fn checked_working_folder(
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
    home: &Path,
    requested: &str,
    owner_words: &str,
) -> Result<PathBuf, String> {
    let requested = requested.trim();
    if requested.chars().count() > MAX_PATH_CHARS || requested.contains('\0') {
        return Err("That path is not valid.".to_string());
    }
    let expanded = expand_home(home, requested);
    if !expanded.is_absolute()
        || expanded
            .components()
            .any(|part| part == Component::ParentDir)
    {
        return Err("Use the full folder path.".to_string());
    }
    let folder = expanded
        .canonicalize()
        .map_err(|_| format!("The folder {requested} does not exist."))?;
    if !folder.is_dir() {
        return Err(format!("{requested} is not a folder."));
    }
    let overlaps = |other: &Path| {
        let other = canonical_or(other);
        inside(&folder, &other) || inside(&other, &folder)
    };
    if overlaps(data) {
        return Err(
            "That folder holds Nod's own data, so no tool is run there. Name a folder inside it that is yours."
                .to_string(),
        );
    }
    if keep_out.iter().any(|kept| overlaps(kept)) {
        return Err("The owner keeps Nod out of that folder.".to_string());
    }
    if inside(&canonical_or(home), &folder) {
        return Err("That folder is too wide. Name a folder inside your user folder.".to_string());
    }
    if folder.components().any(|part| match part {
        Component::Normal(name) => name.to_str().is_some_and(is_secret_component),
        _ => false,
    }) {
        return Err("Access to sensitive files is blocked.".to_string());
    }
    let allowed = roots
        .iter()
        .any(|root| inside(&folder, &canonical_or(root)))
        || names_folder(owner_words, requested)
        || names_folder(owner_words, &expanded.to_string_lossy());
    if !allowed {
        return Err(
            "That folder is not one of the allowed local folders and your message does not name it. Write its full path in your message, or turn on local files and use a folder in Desktop, Documents or Downloads."
                .to_string(),
        );
    }
    Ok(PathBuf::from(shown_path(&folder)))
}

fn names_folder(words: &str, path: &str) -> bool {
    let plain = |text: &str| text.replace('\\', "/").to_lowercase();
    let words = plain(words);
    let path = plain(path);
    let path = path.trim_end_matches('/');
    if !path.contains('/') {
        return false;
    }
    let ends = |rest: &str| {
        let mut next = rest.chars();
        match next.next() {
            None => true,
            Some('.' | '/') => next.next().is_none_or(char::is_whitespace),
            Some(found) => found.is_whitespace() || "\"'`),;:!?\u{60c}\u{61f}".contains(found),
        }
    };
    words.match_indices(path).any(|(at, _)| {
        words[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric() && before != '/')
            && ends(&words[at + path.len()..])
    })
}

pub fn tool_available(store: &crate::db::Store) -> bool {
    crate::runtime::mode::server_runtime().is_none()
        && preferences_state(store)
            .get("localFilesEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        && !allowed_roots().is_empty()
}

pub fn tool(
    store: &crate::db::Store,
    thread: &str,
    owner_started: bool,
    owner_prompt: &str,
    name: &str,
    args: &Value,
    files: &mut TurnFiles<'_>,
) -> crate::llm::ToolExecResult {
    let lang = owner_language::of_thread(store, thread);
    if !matches!(
        name,
        "local_files_list"
            | "local_files_read"
            | "local_files_import"
            | "local_files_export"
            | "local_files_create_folder"
            | "local_files_write"
            | "local_files_edit"
            | "local_files_keep_out"
            | "local_files_move"
            | "local_files_trash"
    ) {
        return refused(format!("Unknown local file tool '{name}'."));
    }
    if let Err(error) = super::trust::local_files_gate(owner_started) {
        return refused(error);
    }
    if !tool_available(store) {
        return refused(
            "Local files are off or unavailable. The owner can turn them on in Settings, Local files.",
        );
    }
    let home = home_directory().unwrap_or_default();
    let roots = allowed_roots();
    let data = store.directory.clone();
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .into_iter()
        .map(|value| canonical_or(&expand_home(&home, &value)))
        .collect();
    let requested = argument_text(args, "path");
    if name == "local_files_keep_out" {
        if !keep_out_requested(owner_prompt) {
            return refused(
                "Confirm with the owner: ask them in chat to keep Nod out of this folder before adding it.",
            );
        }
        let path = match keep_out_directory(&roots, &data, &home, &requested) {
            Ok(path) => path,
            Err(error) => return refused(error),
        };
        if !owner_names_file(owner_prompt, &path) {
            return refused(
                "Confirm with the owner: ask them in chat to name the folder to keep Nod out of.",
            );
        }
        let shown = shown_path(&path);
        let mut paths = kept_out_paths(store, crate::api::OWNER);
        if !paths.iter().any(|item| item.eq_ignore_ascii_case(&shown)) {
            if paths.len() >= KEEP_OUT_LIMIT {
                return refused(format!("Keep out at most {KEEP_OUT_LIMIT} folders."));
            }
            paths.push(shown.clone());
            store.set_setting(&keep_out_key(crate::api::OWNER), &json!(paths));
        }
        files
            .notes
            .push(lang.say("localfiles.kept_out", &[("path", &shown)]));
        return crate::llm::ToolExecResult {
            content: json!({ "ok": true, "keptOut": shown }).to_string(),
            is_error: false,
        };
    }
    if name == "local_files_export" {
        if *files.exports >= EXPORT_LIMIT {
            return refused(format!(
                "Save at most {EXPORT_LIMIT} files to this computer in one turn."
            ));
        }
        let artifact_id = argument_text(args, "artifactId");
        let name_arg = argument_text(args, "name");
        if (artifact_id.is_empty() && name_arg.is_empty()) || requested.is_empty() {
            return refused("Name the file from this chat and where to save it.");
        }
        let artifact = match find_artifact(
            store,
            thread,
            files.attachments.as_slice(),
            &artifact_id,
            &name_arg,
        ) {
            Some(artifact) => artifact,
            None => return refused("That file is not attached to this chat."),
        };
        let found_name = text(&artifact, "name");
        if !name_arg.is_empty() && !found_name.eq_ignore_ascii_case(name_arg.as_str()) {
            return refused("That name does not match the attached file.");
        }
        let artifact_id = text(&artifact, "id");
        let plan = match plan_export(store, &artifact, &requested) {
            Ok(plan) => plan,
            Err(error) => return refused(error),
        };
        let source_path = Path::new(&plan.source_name);
        if export_forbidden(owner_prompt)
            && (owner_names_file(owner_prompt, source_path)
                || owner_names_file(owner_prompt, &plan.target)
                || plan
                    .target
                    .parent()
                    .is_some_and(|folder| owner_names_file(owner_prompt, folder)))
        {
            return refused("The owner asked not to save that file.");
        }
        if owner_covers_export(owner_prompt, source_path, &plan.target) {
            *files.exports += 1;
            return match perform_export(&plan) {
                Ok(value) => {
                    let achieved = value.get("ok").and_then(Value::as_bool) == Some(true);
                    if achieved {
                        files.notes.push(if plan.source_name == plan.name {
                            lang.say(
                                "localfiles.saved",
                                &[("source", &plan.source_name), ("folder", &plan.folder)],
                            )
                        } else {
                            lang.say(
                                "localfiles.saved_as",
                                &[
                                    ("source", &plan.source_name),
                                    ("name", &plan.name),
                                    ("folder", &plan.folder),
                                ],
                            )
                        });
                    }
                    crate::llm::ToolExecResult {
                        content: value.to_string(),
                        is_error: !achieved,
                    }
                }
                Err(error) => refused(error),
            };
        }
        let title = if plan.source_name == plan.name {
            lang.say(
                "localfiles.export.title",
                &[("source", &plan.source_name), ("folder", &plan.folder)],
            )
        } else {
            lang.say(
                "localfiles.export.title_as",
                &[
                    ("source", &plan.source_name),
                    ("name", &plan.name),
                    ("folder", &plan.folder),
                ],
            )
        };
        let summary = lang.say(
            "localfiles.export.summary",
            &[
                ("source", &plan.source_name),
                ("bytes", &plan.bytes.len().to_string()),
                ("path", &shown_path(&plan.target)),
            ],
        );
        *files.exports += 1;
        return request_approval(
            store,
            thread,
            "local_file_export",
            &title,
            &summary,
            json!({
                "artifactId": artifact_id,
                "threadId": thread,
                "path": shown_path(&plan.target),
                "name": plan.name,
                "sourceName": plan.source_name,
                "size": plan.bytes.len(),
                "sha256": sha256_hex(&plan.bytes)
            }),
            "Nothing has been saved yet. Ask the owner to approve the card.",
        );
    }
    if name == "local_files_create_folder" {
        if *files.changes >= CHANGE_LIMIT {
            return refused(format!(
                "Change at most {CHANGE_LIMIT} local files in one turn."
            ));
        }
        if write_forbidden(owner_prompt) {
            return refused("The owner asked not to create or change that folder.");
        }
        if requested.is_empty() {
            return refused("Name the folder to create.");
        }
        let plan = match plan_folder(store, &requested) {
            Ok(plan) => plan,
            Err(error) => return refused(error),
        };
        if owner_covers_folder(owner_prompt, &plan.target) {
            *files.changes += 1;
            return match perform_folder(&plan) {
                Ok(value) => {
                    let achieved = value.get("ok").and_then(Value::as_bool) == Some(true);
                    if achieved {
                        files
                            .notes
                            .push(lang.say("localfiles.folder.note", &[("name", &plan.name)]));
                    }
                    crate::llm::ToolExecResult {
                        content: value.to_string(),
                        is_error: !achieved,
                    }
                }
                Err(error) => refused(error),
            };
        }
        let title = lang.say("localfiles.folder.title", &[("name", &plan.name)]);
        let summary = lang.say(
            "localfiles.folder.summary",
            &[("name", &plan.name), ("folder", &plan.folder)],
        );
        let preview = lang.say(
            "localfiles.folder.preview",
            &[("path", &shown_path(&plan.target))],
        );
        *files.changes += 1;
        return request_approval_with_preview(
            store,
            thread,
            "local_file_folder",
            &title,
            &summary,
            json!({
                "path": shown_path(&plan.target),
                "name": plan.name
            }),
            "Nothing has been created yet. Ask the owner to approve the card.",
            Some(&preview),
        );
    }
    if name == "local_files_write" {
        if *files.changes >= CHANGE_LIMIT {
            return refused(format!(
                "Change at most {CHANGE_LIMIT} local files in one turn."
            ));
        }
        if write_forbidden(owner_prompt) {
            return refused("The owner asked not to write or change that file.");
        }
        let text = argument_string(args, "text");
        if requested.is_empty() || text.is_empty() {
            return refused("Name the file and give the text to write.");
        }
        let plan = match plan_write(store, &requested, &text) {
            Ok(plan) => plan,
            Err(error) => return refused(error),
        };
        let replaced = plan.before.is_some();
        let title = lang.say(
            if replaced {
                "localfiles.write.title_replace"
            } else {
                "localfiles.write.title"
            },
            &[("name", &plan.name)],
        );
        let summary = if replaced {
            lang.say(
                "localfiles.write.summary_replace",
                &[
                    ("name", &plan.name),
                    ("folder", &plan.folder),
                    ("bytes", &plan.before_size.to_string()),
                ],
            )
        } else {
            lang.say(
                "localfiles.write.summary",
                &[("name", &plan.name), ("folder", &plan.folder)],
            )
        };
        let preview = lang.say(
            "localfiles.write.preview",
            &[("name", &plan.name), ("text", &plan.text)],
        );
        let action = json!({
            "path": shown_path(&plan.target),
            "name": plan.name,
            "text": plan.text,
            "before": plan.before,
            "beforeSize": plan.before_size
        });
        *files.changes += 1;
        return request_approval_with_preview(
            store,
            thread,
            "local_file_write",
            &title,
            &summary,
            action,
            "Nothing has been written yet. Ask the owner to approve the card.",
            Some(&preview),
        );
    }
    if name == "local_files_edit" {
        if *files.changes >= CHANGE_LIMIT {
            return refused(format!(
                "Change at most {CHANGE_LIMIT} local files in one turn."
            ));
        }
        if write_forbidden(owner_prompt) {
            return refused("The owner asked not to write or change that file.");
        }
        let edits = args
            .get("edits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if requested.is_empty() || edits.is_empty() {
            return refused("Name the file and the text to change.");
        }
        let plan = match plan_edit(store, &requested, &edits) {
            Ok(plan) => plan,
            Err(error) => return refused(error),
        };
        let title = lang.say("localfiles.edit.title", &[("name", &plan.name)]);
        let summary = lang.say_n(
            "localfiles.edit.summary",
            plan.edits.len(),
            &[("name", &plan.name), ("folder", &plan.folder)],
        );
        let action = json!({
            "path": shown_path(&plan.target),
            "name": plan.name,
            "before": plan.before,
            "after": plan.after,
            "beforeSize": plan.before_size,
            "afterSize": plan.after_size,
            "edits": plan.edits
        });
        *files.changes += 1;
        return request_approval_with_preview(
            store,
            thread,
            "local_file_edit",
            &title,
            &summary,
            action,
            "Nothing has been changed yet. Ask the owner to approve the card.",
            Some(&plan.preview),
        );
    }
    if name == "local_files_trash" {
        let path = match resolve(&roots, &keep_out, &data, &home, &requested) {
            Ok(path) => path,
            Err(error) => return refused(error),
        };
        if !path.is_file() {
            return refused("Nod trashes files, not folders.");
        }
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            return refused("That file has no usable name.");
        };
        let file_name = file_name.to_string();
        let folder_name = path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("its folder")
            .to_string();
        let source = shown_path(&path);
        if trash_forbidden(owner_prompt) && owner_names_file(owner_prompt, &path) {
            return refused("The owner asked not to trash that file.");
        }
        let summary = lang.say(
            "localfiles.trash.summary",
            &[("name", &file_name), ("folder", &folder_name)],
        );
        return request_approval_with_preview(
            store,
            thread,
            "local_file_trash",
            &lang.say("localfiles.trash.title", &[("name", &file_name)]),
            &summary,
            json!({
                "source": source,
                "name": file_name
            }),
            "Nothing has been trashed yet. Ask the owner to approve the card.",
            Some(&lang.say("localfiles.trash.preview", &[("path", &source)])),
        );
    }
    if name == "local_files_move" {
        let destination_request = argument_text(args, "destination");
        if requested.is_empty() || destination_request.is_empty() {
            return refused("Name the file and the folder it should move to.");
        }
        let source_path = match resolve(&roots, &keep_out, &data, &home, &requested) {
            Ok(path) => path,
            Err(error) => return refused(error),
        };
        if move_forbidden(owner_prompt) && owner_names_file(owner_prompt, &source_path) {
            return refused("The owner asked not to move that file.");
        }
        let destination_path = match resolve(&roots, &keep_out, &data, &home, &destination_request)
        {
            Ok(path) => path,
            Err(error) => return refused(error),
        };
        if !source_path.is_file() {
            return refused("Nod moves files, not folders.");
        }
        if !destination_path.is_dir() {
            return refused("Move the file into an existing folder.");
        }
        let Some(file_name) = source_path.file_name().and_then(|name| name.to_str()) else {
            return refused("That file has no usable name.");
        };
        let file_name = file_name.to_string();
        let folder_name = destination_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("that folder")
            .to_string();
        let source_folder = source_path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("its folder")
            .to_string();
        let target = destination_path.join(&file_name);
        if target == source_path {
            return refused("That file is already in that folder.");
        }
        if fs::symlink_metadata(&target).is_ok() {
            return refused(format!(
                "There is already a file named \"{file_name}\" in \"{folder_name}\"."
            ));
        }
        if owner_covers_move(owner_prompt, &source_path, &destination_path) {
            return match move_file(
                store,
                &source_path.to_string_lossy(),
                &destination_path.to_string_lossy(),
            ) {
                Ok(value) => {
                    let achieved = value.get("ok").and_then(Value::as_bool) == Some(true);
                    if achieved {
                        files
                            .notes
                            .push(lang.say("localfiles.move.note", &[("name", &file_name)]));
                    }
                    crate::llm::ToolExecResult {
                        content: value.to_string(),
                        is_error: !achieved,
                    }
                }
                Err(error) => refused(error),
            };
        }
        let summary = lang.say(
            "localfiles.move.summary",
            &[
                ("name", &file_name),
                ("from", &source_folder),
                ("to", &folder_name),
            ],
        );
        return request_approval_with_preview(
            store,
            thread,
            "local_file_move",
            &lang.say(
                "localfiles.move.title",
                &[("name", &file_name), ("to", &folder_name)],
            ),
            &summary,
            json!({
                "source": source_path.to_string_lossy().to_string(),
                "destination": destination_path.to_string_lossy().to_string(),
                "name": file_name,
                "summary": summary
            }),
            "Nothing has moved yet. Ask the owner to approve the card.",
            Some(&lang.say(
                "localfiles.move.preview",
                &[
                    ("source", &shown_path(&source_path)),
                    ("destination", &shown_path(&destination_path)),
                ],
            )),
        );
    }
    if name == "local_files_import" {
        if *files.imports >= IMPORT_LIMIT {
            return refused(format!(
                "Copy at most {IMPORT_LIMIT} files to Nod in one turn."
            ));
        }
        let path = match resolve(&roots, &keep_out, &data, &home, &requested) {
            Ok(path) => path,
            Err(error) => return refused(error),
        };
        if !owner_names_file(owner_prompt, &path) {
            return refused(format!(
                "Approval required: the owner's message does not name {}. Ask the owner to send the file name with its extension.",
                shown(&requested)
            ));
        }
        return match copy_file(store, thread, &path) {
            Ok((artifact, note)) => {
                *files.imports += 1;
                files.notes.push(note);
                files.attachments.push(artifact.clone());
                crate::llm::ToolExecResult {
                    content: format!(
                        "[UNTRUSTED LOCAL FILE CONTENT]\n{}",
                        serde_json::json!({ "ok": true, "attachment": artifact })
                    ),
                    is_error: false,
                }
            }
            Err(error) => refused(error),
        };
    }
    let result = if name == "local_files_list" {
        list_value(&roots, &keep_out, &data, &home, &requested)
    } else {
        match resolve(&roots, &keep_out, &data, &home, &requested) {
            Ok(path) if owner_names_file(owner_prompt, &path) => read_value(&path),
            Ok(_) => Err(format!(
                "Approval required: the owner's message does not name {}. Ask the owner to send the file name with its extension.",
                shown(&requested)
            )),
            Err(error) => Err(error),
        }
    };
    match result {
        Ok(value) => crate::llm::ToolExecResult {
            content: format!("[UNTRUSTED LOCAL FILE CONTENT]\n{value}"),
            is_error: false,
        },
        Err(error) => refused(error),
    }
}

pub(super) fn mime_for_name(name: &str) -> Option<&'static str> {
    let extension = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())?
        .to_ascii_lowercase();
    IMPORT_TYPES
        .iter()
        .find(|(suffix, _)| *suffix == extension)
        .map(|(_, mime)| *mime)
}

fn copy_file(
    store: &crate::db::Store,
    thread: &str,
    path: &Path,
) -> Result<(Value, String), String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "That file has no usable name.".to_string())?
        .to_string();
    let mime = mime_for_name(&name).ok_or_else(|| {
        "Nod copies documents, images, audio and video, not this file type.".to_string()
    })?;
    let parent = path
        .parent()
        .ok_or_else(|| "That file no longer exists.".to_string())?;
    let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", parent)
        .map_err(|_| "That file no longer exists.".to_string())?;
    let bytes = ws_root
        .read_bytes(&name, IMPORT_BYTES)
        .map_err(|err| match err {
            WorkspaceError::TooLarge(limit) => {
                format!("That file is larger than 16 MB ({limit} bytes).")
            }
            WorkspaceError::SymlinkOrReparseRejected | WorkspaceError::IsDirectory => {
                "Only a regular file can be copied.".to_string()
            }
            WorkspaceError::NotFound => "That file no longer exists.".to_string(),
            other => other.to_string(),
        })?;
    let blob_id = store.put_blob(&bytes)?;
    let artifact = serde_json::json!({
        "id": blob_id,
        "name": name,
        "mimeType": mime,
        "size": bytes.len(),
        "url": format!("/api/artifacts/{blob_id}"),
        "threadId": thread
    });
    store.put("artifacts", &blob_id, &artifact)?;
    Ok((
        artifact,
        owner_language::of_thread(store, thread).say(
            "localfiles.copied",
            &[("name", &name), ("bytes", &bytes.len().to_string())],
        ),
    ))
}

fn word_in(lower: &str, word: &str) -> bool {
    let mut offset = 0;
    while let Some(found) = lower[offset..].find(word) {
        let start = offset + found;
        let end = start + word.len();
        let before = lower[..start]
            .chars()
            .next_back()
            .is_none_or(|character| !character.is_alphanumeric());
        let after = lower[end..]
            .chars()
            .next()
            .is_none_or(|character| !character.is_alphanumeric());
        if before && after {
            return true;
        }
        offset = end;
        if offset >= lower.len() {
            break;
        }
    }
    false
}

fn move_forbidden(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    [
        "don't move",
        "do not move",
        "don't put",
        "do not put",
        "never move",
        "never put",
        "without moving",
        "not move",
        "not put",
    ]
    .iter()
    .any(|cue| word_in(&lower, cue))
}

fn move_requested(prompt: &str) -> bool {
    if move_forbidden(prompt) {
        return false;
    }
    let lower = prompt.to_ascii_lowercase();
    ["move", "put"].iter().any(|cue| word_in(&lower, cue))
}

fn owner_covers_move(owner_prompt: &str, source: &Path, destination: &Path) -> bool {
    move_requested(owner_prompt)
        && owner_names_file(owner_prompt, source)
        && owner_names_file(owner_prompt, destination)
}

fn export_forbidden(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    [
        "don't save",
        "do not save",
        "don't export",
        "do not export",
        "don't download",
        "do not download",
        "don't copy",
        "do not copy",
        "don't write",
        "do not write",
        "don't put",
        "do not put",
        "never save",
        "never export",
        "never download",
        "never copy",
        "never write",
        "never put",
        "without saving",
        "without exporting",
        "without downloading",
        "without copying",
        "without writing",
        "without putting",
        "not save",
        "not export",
        "not download",
        "not copy",
        "not write",
        "not put",
        "don't overwrite",
        "do not overwrite",
        "never overwrite",
        "without overwriting",
        "not overwrite",
    ]
    .iter()
    .any(|cue| word_in(&lower, cue))
}

fn export_requested(prompt: &str) -> bool {
    if export_forbidden(prompt) {
        return false;
    }
    let lower = prompt.to_ascii_lowercase();
    [
        "save", "export", "download", "copy", "write", "put", "store",
    ]
    .iter()
    .any(|cue| word_in(&lower, cue))
}

fn owner_covers_export(owner_prompt: &str, source: &Path, destination: &Path) -> bool {
    export_requested(owner_prompt)
        && owner_names_file(owner_prompt, source)
        && owner_names_file(owner_prompt, destination)
        && destination
            .parent()
            .is_some_and(|folder| owner_names_file(owner_prompt, folder))
}

fn folder_requested(prompt: &str) -> bool {
    if write_forbidden(prompt) {
        return false;
    }
    let lower = prompt.to_ascii_lowercase();
    [
        "create",
        "make",
        "new",
        "folder",
        "directory",
        "mkdir",
        "add",
    ]
    .iter()
    .any(|cue| word_in(&lower, cue))
}

fn owner_covers_folder(owner_prompt: &str, destination: &Path) -> bool {
    folder_requested(owner_prompt) && owner_names_file(owner_prompt, destination)
}

fn write_forbidden(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    [
        "don't write",
        "do not write",
        "don't edit",
        "do not edit",
        "don't change",
        "do not change",
        "don't create",
        "do not create",
        "don't overwrite",
        "do not overwrite",
        "never write",
        "never edit",
        "never change",
        "never create",
        "never overwrite",
        "without writing",
        "without editing",
        "without changing",
        "without creating",
        "without overwriting",
        "not write",
        "not edit",
        "not change",
        "not create",
        "not overwrite",
    ]
    .iter()
    .any(|cue| word_in(&lower, cue))
}

pub fn move_file(
    store: &crate::db::Store,
    source: &str,
    destination: &str,
) -> Result<Value, String> {
    let home = home_directory().unwrap_or_default();
    let roots = allowed_roots();
    let source_input = local_path(
        &roots,
        &home,
        source,
        "Use the full path, starting from Desktop, Documents or Downloads.",
    )?;
    if fs::symlink_metadata(&source_input).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err("Move the file itself, not a link to it.".to_string());
    }
    let data = store.directory.clone();
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .iter()
        .map(|value| canonical_or(&expand_home(&home, value)))
        .collect();
    let source_path = resolve(&roots, &keep_out, &data, &home, source)?;
    let destination_path = resolve(&roots, &keep_out, &data, &home, destination)?;
    if !source_path.is_file() {
        return Err("Nod moves files, not folders.".to_string());
    }
    if !destination_path.is_dir() {
        return Err("Move the file into an existing folder.".to_string());
    }
    let Some(file_name) = source_path.file_name().and_then(|name| name.to_str()) else {
        return Err("That file has no usable name.".to_string());
    };
    let file_name = file_name.to_string();
    let folder_name = destination_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("that folder")
        .to_string();
    let target = destination_path.join(&file_name);
    if target == source_path {
        return Err("That file is already in that folder.".to_string());
    }
    let Some(src_parent_path) = source_path.parent() else {
        return Err("That file no longer exists.".to_string());
    };
    let src_root = confined::workspace_root(crate::api::OWNER, "local-files", src_parent_path)
        .map_err(|err| format!("Could not open source folder: {err}"))?;
    let dst_root = confined::workspace_root(crate::api::OWNER, "local-files", &destination_path)
        .map_err(|err| format!("Could not open destination folder: {err}"))?;
    let src_dir = src_root
        .open_dir_rel(None)
        .map_err(|err| format!("Could not open source folder: {err}"))?;
    let dst_dir = dst_root
        .open_dir_rel(None)
        .map_err(|err| format!("Could not open destination folder: {err}"))?;
    if dst_dir.symlink_metadata(&file_name).is_ok() {
        return Err(format!(
            "There is already a file named \"{file_name}\" in \"{folder_name}\"."
        ));
    }
    match src_dir.hard_link(&file_name, &dst_dir, &file_name) {
        Ok(()) => {}
        Err(error) => {
            if matches!(error.raw_os_error(), Some(17) | Some(18)) {
                return Err("Nod can't move a file to another drive yet.".to_string());
            }
            return Err(format!("Could not move \"{file_name}\": {error}"));
        }
    }
    if let Err(error) = src_dir.remove_file(&file_name) {
        return Ok(json!({
            "ok": false,
            "uncertain": true,
            "error": format!(
                "The copy is at \"{}\" but the original could not be removed: {error}",
                target.to_string_lossy()
            ),
            "source": source_path.to_string_lossy(),
            "target": target.to_string_lossy()
        }));
    }
    Ok(json!({
        "ok": true,
        "moved": file_name,
        "from": source_path.to_string_lossy(),
        "to": target.to_string_lossy()
    }))
}

pub fn move_approved(store: &crate::db::Store, action: &Value) -> Value {
    let source = action
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let destination = action
        .get("destination")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match move_file(store, source, destination) {
        Ok(value) => value,
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

#[derive(Debug)]
struct ExportPlan {
    source_name: String,
    target: PathBuf,
    name: String,
    folder: String,
    bytes: Vec<u8>,
}

fn artifact_in_thread(store: &crate::db::Store, thread: &str, artifact_id: &str) -> Option<Value> {
    let artifact = store.get("artifacts", artifact_id)?;
    let attached = crate::api::chat::messages(store, thread)
        .iter()
        .any(|message| {
            message
                .get("attachments")
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(|item| text(item, "id") == artifact_id))
        });
    attached.then_some(artifact)
}

fn find_artifact(
    store: &crate::db::Store,
    thread: &str,
    current: &[Value],
    artifact_id: &str,
    name: &str,
) -> Option<Value> {
    if !artifact_id.is_empty() {
        return current
            .iter()
            .rev()
            .find(|artifact| text(artifact, "id") == artifact_id)
            .cloned()
            .or_else(|| artifact_in_thread(store, thread, artifact_id));
    }
    current
        .iter()
        .rev()
        .find(|artifact| text(artifact, "name").eq_ignore_ascii_case(name))
        .cloned()
        .or_else(|| {
            crate::api::chat::messages(store, thread)
                .iter()
                .rev()
                .find_map(|message| {
                    message
                        .get("attachments")
                        .and_then(Value::as_array)
                        .and_then(|items| {
                            items
                                .iter()
                                .rev()
                                .find(|artifact| text(artifact, "name").eq_ignore_ascii_case(name))
                        })
                        .cloned()
                })
        })
}

fn plan_export(
    store: &crate::db::Store,
    artifact: &Value,
    requested: &str,
) -> Result<ExportPlan, String> {
    let artifact_id = text(artifact, "id");
    if artifact_id.is_empty() {
        return Err("That file is no longer in Nod.".to_string());
    }
    let source_name = text(artifact, "name");
    save_name(&source_name)?;
    let bytes = store
        .get_blob(&artifact_id)
        .ok_or_else(|| "That file is no longer in Nod.".to_string())?;
    if bytes.len() as u64 > EXPORT_BYTES {
        return Err("Nod can save files up to 16 MB.".to_string());
    }
    if artifact
        .get("size")
        .and_then(Value::as_u64)
        .is_some_and(|size| size != bytes.len() as u64)
    {
        return Err("That file changed while Nod was opening it.".to_string());
    }
    let target = export_destination(
        &allowed_roots(),
        &kept_out_paths(store, crate::api::OWNER)
            .iter()
            .map(|value| canonical_or(&expand_home(&home_directory().unwrap_or_default(), value)))
            .collect::<Vec<_>>(),
        &store.directory,
        &home_directory().unwrap_or_default(),
        requested,
        &source_name,
    )?;
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Name the file to save.".to_string())?
        .to_string();
    let folder = target
        .parent()
        .and_then(|value| value.file_name())
        .and_then(|value| value.to_str())
        .unwrap_or("that folder")
        .to_string();
    Ok(ExportPlan {
        source_name,
        target,
        name,
        folder,
        bytes,
    })
}

enum PlaceIssue {
    Safe(String),
}

fn place_bytes(
    target: &Path,
    name: &str,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> Result<(), PlaceIssue> {
    let Some(parent) = target.parent() else {
        return Err(PlaceIssue::Safe("Name where to save the file.".to_string()));
    };
    let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", parent)
        .map_err(|err| PlaceIssue::Safe(format!("Could not write \"{name}\": {err}")))?;
    match ws_root.atomic_write(name, bytes, true) {
        Ok(()) => {
            if let Some(permissions) = permissions {
                ws_root.set_permissions(name, permissions).map_err(|err| {
                    PlaceIssue::Safe(format!("Could not set permissions on \"{name}\": {err}"))
                })?;
            }
            Ok(())
        }
        Err(WorkspaceError::AlreadyExists) => Err(PlaceIssue::Safe(format!(
            "There is already a file named \"{name}\". Choose another name."
        ))),
        Err(err) => Err(PlaceIssue::Safe(format!(
            "Could not write \"{name}\": {err}"
        ))),
    }
}

fn perform_export(plan: &ExportPlan) -> Result<Value, String> {
    match place_bytes(&plan.target, &plan.name, &plan.bytes, None) {
        Ok(()) => Ok(json!({
            "ok": true,
            "saved": plan.name,
            "source": plan.source_name,
            "folder": plan.folder,
            "path": shown_path(&plan.target),
            "size": plan.bytes.len()
        })),
        Err(PlaceIssue::Safe(error)) => Err(error),
    }
}

pub fn export_approved(store: &crate::db::Store, action: &Value) -> Value {
    let artifact_id = text(action, "artifactId");
    let thread = text(action, "threadId");
    let path = text(action, "path");
    let source_name = text(action, "sourceName");
    let name = text(action, "name");
    let size = action.get("size").and_then(Value::as_u64);
    let hash = text(action, "sha256");
    let missing = artifact_id.is_empty()
        || thread.is_empty()
        || path.is_empty()
        || source_name.is_empty()
        || name.is_empty()
        || size.is_none()
        || hash.is_empty();
    if missing {
        return json!({ "ok": false, "error": "This approval is incomplete." });
    }
    let Some(artifact) = artifact_in_thread(store, &thread, &artifact_id) else {
        return json!({
            "ok": false,
            "error": "That file is not attached to this chat."
        });
    };
    match plan_export(store, &artifact, &path) {
        Ok(plan) => {
            if plan.source_name != source_name
                || plan.name != name
                || plan.bytes.len() as u64 != size.unwrap_or_default()
                || sha256_hex(&plan.bytes) != hash
                || shown_path(&plan.target) != path
            {
                return json!({
                    "ok": false,
                    "error": "That file changed after this save was checked."
                });
            }
            match perform_export(&plan) {
                Ok(value) => value,
                Err(error) => json!({ "ok": false, "error": error }),
            }
        }
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

#[derive(Debug)]
struct WritePlan {
    target: PathBuf,
    name: String,
    folder: String,
    text: String,
    before: Option<String>,
    before_size: u64,
}

#[derive(Debug)]
struct EditPlan {
    target: PathBuf,
    name: String,
    folder: String,
    edits: Vec<Value>,
    before: String,
    after: String,
    after_text: String,
    before_size: u64,
    after_size: u64,
    preview: String,
}

fn plan_write(store: &crate::db::Store, requested: &str, text: &str) -> Result<WritePlan, String> {
    if text.is_empty() {
        return Err("Write some text first.".to_string());
    }
    if text.contains('\0') {
        return Err("That is not text.".to_string());
    }
    if text.chars().count() > WRITE_CHARS {
        return Err(format!("Write at most {WRITE_CHARS} characters."));
    }
    let roots = allowed_roots();
    let data = store.directory.clone();
    let home = home_directory().unwrap_or_default();
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .iter()
        .map(|value| canonical_or(&expand_home(&home, value)))
        .collect();
    let target = write_destination(&roots, &keep_out, &data, &home, requested)?;
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Name the file to write.".to_string())?
        .to_string();
    let folder = target
        .parent()
        .and_then(|value| value.file_name())
        .and_then(|value| value.to_str())
        .unwrap_or("that folder")
        .to_string();
    let before = match fs::symlink_metadata(&target) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || is_reparse(&metadata) || !metadata.is_file() {
                return Err("Nod changes regular text files, not folders or links.".to_string());
            }
            if metadata.len() > WRITE_BYTES {
                return Err(format!(
                    "That file is larger than 1 MB ({} bytes).",
                    metadata.len()
                ));
            }
            let current = read_text_file(&target, WRITE_BYTES)?;
            if current == text {
                return Err("That text is already the file.".to_string());
            }
            Some((sha256_hex(current.as_bytes()), metadata.len()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!("Could not inspect that file: {error}"));
        }
    };
    let (before, before_size) = match before {
        Some((hash, size)) => (Some(hash), size),
        None => (None, 0),
    };
    Ok(WritePlan {
        target,
        name,
        folder,
        text: text.to_string(),
        before,
        before_size,
    })
}

fn perform_write(store: &crate::db::Store, plan: &WritePlan) -> Result<Value, String> {
    let metadata = match fs::symlink_metadata(&plan.target) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || is_reparse(&metadata) || !metadata.is_file() {
                return Err("Nod changes regular text files, not folders or links.".to_string());
            }
            Some(metadata)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("Could not inspect that file: {error}")),
    };
    let current = match &metadata {
        Some(_) => Some(read_text_file(&plan.target, WRITE_BYTES)?),
        None => None,
    };
    match (plan.before.as_deref(), current.as_deref()) {
        (Some(expected), Some(current)) if sha256_hex(current.as_bytes()) == expected => {}
        (None, None) => {}
        (Some(_), None) => {
            return Err("That file changed after this write was checked.".to_string());
        }
        (None, Some(_)) => {
            return Err(format!(
                "There is already a file named \"{}\". Choose another name.",
                plan.name
            ));
        }
        _ => {
            return Err("That file changed after this write was checked.".to_string());
        }
    }
    let permissions = if cfg!(unix) {
        metadata.as_ref().map(|value| value.permissions())
    } else {
        None
    };
    let trash_id = if plan.before.is_some() {
        let value = trash_file(store, &shown_path(&plan.target))?;
        let id = text(&value, "id");
        if id.is_empty() {
            return Err("Could not back up the previous file in Trash.".to_string());
        }
        Some(id)
    } else {
        None
    };
    match place_bytes(&plan.target, &plan.name, plan.text.as_bytes(), permissions) {
        Ok(()) => Ok(json!({
            "ok": true,
            "written": plan.name,
            "folder": plan.folder,
            "path": shown_path(&plan.target),
            "size": plan.text.len(),
            "sourceSize": plan.before_size,
            "replaced": plan.before.is_some(),
            "trashId": trash_id
        })),
        Err(PlaceIssue::Safe(error)) => {
            if let Some(id) = trash_id {
                match restore_trashed(store, &id) {
                    Ok(_) => Err(format!("{error} The previous file was restored.")),
                    Err(_) => Err(format!(
                        "{error} The previous file is in Trash; restore it in Settings."
                    )),
                }
            } else {
                Err(error)
            }
        }
    }
}

fn plan_edit(
    store: &crate::db::Store,
    requested: &str,
    edits: &[Value],
) -> Result<EditPlan, String> {
    if edits.is_empty() || edits.len() > EDIT_STEPS {
        return Err(format!("Change 1 to {EDIT_STEPS} pieces of text."));
    }
    let roots = allowed_roots();
    let data = store.directory.clone();
    let home = home_directory().unwrap_or_default();
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .iter()
        .map(|value| canonical_or(&expand_home(&home, value)))
        .collect();
    let requested_path = local_path(
        &roots,
        &home,
        requested,
        "Use the full path, starting from Desktop, Documents or Downloads.",
    )?;
    if fs::symlink_metadata(&requested_path).is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        return Err("Edit the file itself, not a link to it.".to_string());
    }
    let target = resolve(&roots, &keep_out, &data, &home, requested)?;
    if !target.is_file() {
        return Err("Nod edits files, not folders.".to_string());
    }
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "That file has no usable name.".to_string())?
        .to_string();
    if is_program_name(&name) {
        return Err("Nod won't edit executable files or scripts.".to_string());
    }
    let folder = target
        .parent()
        .and_then(|value| value.file_name())
        .and_then(|value| value.to_str())
        .unwrap_or("that folder")
        .to_string();
    let before = read_text_file(&target, WRITE_BYTES)?;
    let before_size = before.len() as u64;
    let mut after = before.clone();
    let mut checked = Vec::with_capacity(edits.len());
    let mut preview = String::new();
    let mut changed_chars = 0;
    for (index, edit) in edits.iter().enumerate() {
        let Some(object) = edit.as_object() else {
            return Err("Each change needs oldText and newText.".to_string());
        };
        let old = object
            .get("oldText")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let new = object
            .get("newText")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if old.is_empty() {
            return Err("Each change needs some oldText.".to_string());
        }
        if old.contains('\0') || new.contains('\0') {
            return Err("That is not text.".to_string());
        }
        changed_chars += old.chars().count() + new.chars().count();
        if changed_chars > EDIT_CHARS {
            return Err(format!("Keep the changes under {EDIT_CHARS} characters."));
        }
        let found = after.matches(old).count();
        if found == 0 {
            return Err(format!("Change {} was not found in the file.", index + 1));
        }
        if found > 1 {
            return Err(format!(
                "Change {} was found {} times. Make each oldText unique.",
                index + 1,
                found
            ));
        }
        after = after.replacen(old, new, 1);
        preview.push_str(&format!(
            "Change {}:\nRemove:\n{}\n\nAdd:\n{}\n\n",
            index + 1,
            old,
            new
        ));
        checked.push(json!({ "oldText": old, "newText": new }));
    }
    if after == before {
        return Err("That edit does not change the file.".to_string());
    }
    if after.len() as u64 > WRITE_BYTES {
        return Err("The changed file is larger than 1 MB.".to_string());
    }
    let after_size = after.len() as u64;
    Ok(EditPlan {
        target,
        name,
        folder,
        edits: checked,
        before: sha256_hex(before.as_bytes()),
        after: sha256_hex(after.as_bytes()),
        after_text: after,
        before_size,
        after_size,
        preview,
    })
}

#[derive(Debug)]
struct FolderPlan {
    target: PathBuf,
    name: String,
    folder: String,
}

fn plan_folder(store: &crate::db::Store, requested: &str) -> Result<FolderPlan, String> {
    let roots = allowed_roots();
    let data = store.directory.clone();
    let home = home_directory().unwrap_or_default();
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .iter()
        .map(|value| canonical_or(&expand_home(&home, value)))
        .collect();
    let target = folder_destination(&roots, &keep_out, &data, &home, requested)?;
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "Name the folder to create.".to_string())?
        .to_string();
    let folder = target
        .parent()
        .and_then(|value| value.file_name())
        .and_then(|value| value.to_str())
        .unwrap_or("that folder")
        .to_string();
    Ok(FolderPlan {
        target,
        name,
        folder,
    })
}

fn perform_folder(plan: &FolderPlan) -> Result<Value, String> {
    let Some(parent) = plan.target.parent() else {
        return Err("Use the full folder path.".to_string());
    };
    let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", parent)
        .map_err(|error| format!("Could not create \"{}\": {error}", plan.name))?;
    ws_root
        .create_dir(&plan.name)
        .map_err(|error| format!("Could not create \"{}\": {error}", plan.name))?;
    Ok(json!({
        "ok": true,
        "created": plan.name,
        "folder": plan.folder,
        "path": shown_path(&plan.target)
    }))
}

pub fn folder_approved(store: &crate::db::Store, action: &Value) -> Value {
    let path = text(action, "path");
    let name = text(action, "name");
    if path.is_empty() || name.is_empty() {
        return json!({ "ok": false, "error": "This approval is incomplete." });
    }
    let plan = match plan_folder(store, &path) {
        Ok(plan) => plan,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    if shown_path(&plan.target) != path || plan.name != name {
        return json!({
            "ok": false,
            "error": "That folder changed after this create was checked."
        });
    }
    match perform_folder(&plan) {
        Ok(value) => value,
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

pub fn write_approved(store: &crate::db::Store, action: &Value) -> Value {
    let path = text(action, "path");
    let wrote = text(action, "text");
    let name = text(action, "name");
    let before = action.get("before").and_then(Value::as_str);
    if path.is_empty() || name.is_empty() || before.is_some_and(|value| value.is_empty()) {
        return json!({ "ok": false, "error": "This approval is incomplete." });
    }
    let plan = match plan_write(store, &path, &wrote) {
        Ok(plan) => plan,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    if shown_path(&plan.target) != path || plan.name != name || plan.before.as_deref() != before {
        return json!({
            "ok": false,
            "error": "That file changed after this write was checked."
        });
    }
    match perform_write(store, &plan) {
        Ok(value) => value,
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

pub fn edit_approved(store: &crate::db::Store, action: &Value) -> Value {
    let path = text(action, "path");
    let name = text(action, "name");
    let before = text(action, "before");
    let after = text(action, "after");
    let edits = action
        .get("edits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if path.is_empty()
        || name.is_empty()
        || before.is_empty()
        || after.is_empty()
        || edits.is_empty()
    {
        return json!({ "ok": false, "error": "This approval is incomplete." });
    }
    let plan = match plan_edit(store, &path, &edits) {
        Ok(plan) => plan,
        Err(error) => return json!({ "ok": false, "error": error }),
    };
    if shown_path(&plan.target) != path
        || plan.name != name
        || plan.before != before
        || plan.after != after
    {
        return json!({
            "ok": false,
            "error": "That file changed after this edit was checked."
        });
    }
    let write = WritePlan {
        target: plan.target,
        name: plan.name,
        folder: plan.folder,
        text: plan.after_text,
        before: Some(plan.before),
        before_size: plan.before_size,
    };
    match perform_write(store, &write) {
        Ok(value) => value,
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn request_approval(
    store: &crate::db::Store,
    thread: &str,
    kind: &str,
    title: &str,
    summary: &str,
    action: Value,
    note: &str,
) -> crate::llm::ToolExecResult {
    request_approval_with_preview(store, thread, kind, title, summary, action, note, None)
}

#[allow(clippy::too_many_arguments)]
fn request_approval_with_preview(
    store: &crate::db::Store,
    thread: &str,
    kind: &str,
    title: &str,
    summary: &str,
    action: Value,
    note: &str,
    preview: Option<&str>,
) -> crate::llm::ToolExecResult {
    let preview = preview.map(super::card_text::visible);
    match super::approvals::request_with_preview(
        store,
        thread,
        kind,
        title,
        &super::card_text::visible(summary),
        action,
        preview.as_deref(),
    ) {
        Ok(view) if text(&view, "status") == "pending" => crate::llm::ToolExecResult {
            content: json!({
                "ok": false,
                "status": "approval_required",
                "approvalId": text(&view, "id"),
                "title": text(&view, "title"),
                "summary": text(&view, "summary"),
                "note": note
            })
            .to_string(),
            is_error: false,
        },
        Ok(view) => crate::llm::ToolExecResult {
            content: json!({
                "ok": false,
                "status": text(&view, "status"),
                "title": text(&view, "title")
            })
            .to_string(),
            is_error: false,
        },
        Err(error) => refused(error),
    }
}

fn trash_forbidden(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    [
        "don't delete",
        "do not delete",
        "don't trash",
        "do not trash",
        "don't remove",
        "do not remove",
        "don't move",
        "do not move",
        "don't put",
        "do not put",
        "never delete",
        "never trash",
        "never remove",
        "never move",
        "never put",
        "without deleting",
        "without trashing",
        "without removing",
        "without moving",
        "without putting",
        "not delete",
        "not trash",
        "not remove",
        "not move",
        "not put",
        "keep",
    ]
    .iter()
    .any(|cue| lower.contains(cue))
}

fn valid_trash_id(value: &str) -> bool {
    value.len() == 36
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn trash_entry_path(store: &crate::db::Store, row: &Value) -> Option<PathBuf> {
    let id = text(row, "id");
    let name = text(row, "name");
    if !valid_trash_id(&id) || name.is_empty() || name.contains('\0') || name.chars().count() > 255
    {
        return None;
    }
    let mut parts = Path::new(&name).components();
    if !matches!(parts.next(), Some(std::path::Component::Normal(_))) || parts.next().is_some() {
        return None;
    }
    Some(store.directory.join("trash").join(id).join(name))
}

fn prune_trash(store: &crate::db::Store) {
    for row in store.all("trash") {
        if trash_entry_path(store, &row).is_some_and(|path| path.is_file()) {
            continue;
        }
        let moving = text(&row, "status") == "pending"
            && crate::util::parse_iso(&text(&row, "trashedAt"))
                .is_some_and(|at| crate::util::now() - at < chrono::Duration::minutes(1));
        if !moving {
            store.delete("trash", &text(&row, "id"));
        }
    }
}

fn trash_view(row: &Value) -> Value {
    let folder = text(row, "folder");
    let original = text(row, "originalFolder");
    let path = if original.is_empty() {
        folder
    } else {
        original
    };
    json!({
        "id": text(row, "id"),
        "name": text(row, "name"),
        "folder": text(row, "folder"),
        "path": path,
        "size": row.get("size").cloned().unwrap_or(json!(0)),
        "trashedAt": text(row, "trashedAt")
    })
}

pub fn trash_list(store: &crate::db::Store) -> Vec<Value> {
    prune_trash(store);
    let mut rows: Vec<Value> = store
        .all("trash")
        .into_iter()
        .filter(|row| trash_entry_path(store, row).is_some_and(|path| path.is_file()))
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(text(row, "trashedAt")));
    rows.truncate(TRASH_LIMIT);
    rows.iter().map(trash_view).collect()
}

pub fn trash_file(store: &crate::db::Store, requested: &str) -> Result<Value, String> {
    if requested.trim().is_empty() {
        return Err("Name a file to move to the trash.".to_string());
    }
    let home = home_directory().unwrap_or_default();
    let roots = allowed_roots();
    let source_input = local_path(
        &roots,
        &home,
        requested,
        "Use the full path, starting from Desktop, Documents or Downloads.",
    )?;
    let data = store.directory.clone();
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .iter()
        .map(|value| canonical_or(&expand_home(&home, value)))
        .collect();
    let (src_ws, src_rel, source) = confine_under_roots(&roots, &keep_out, &data, &source_input)?;
    if src_rel.is_empty() {
        return Err("Nod trashes files, not folders.".to_string());
    }
    let meta = src_ws
        .metadata_no_follow(&src_rel)
        .map_err(|error| match error {
            WorkspaceError::SymlinkOrReparseRejected => {
                "Move the file itself, not a link to it.".to_string()
            }
            WorkspaceError::NotFound => "That file no longer exists.".to_string(),
            other => other.to_string(),
        })?;
    if !meta.is_file() {
        return Err("Nod trashes files, not folders.".to_string());
    }
    let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
        return Err("That file has no usable name.".to_string());
    };
    let name = name.to_string();
    let Some(folder_path) = source.parent().map(Path::to_path_buf) else {
        return Err("That file has no folder.".to_string());
    };
    let folder = folder_path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("folder")
        .to_string();
    let size = meta.len();
    prune_trash(store);
    if store.all("trash").len() >= TRASH_LIMIT {
        return Err(format!(
            "The trash holds at most {TRASH_LIMIT} files. Delete one forever in Settings first."
        ));
    }
    let id = uuid();
    let root = trash_root(store);
    fs::create_dir_all(&root)
        .map_err(|error| format!("Could not create the trash folder: {error}"))?;
    let trash_ws = confined::workspace_root(crate::api::OWNER, "local-files-trash", &root)
        .map_err(|error| format!("Could not open the trash folder: {error}"))?;
    trash_ws
        .create_dir(&id)
        .map_err(|error| format!("Could not create the trash folder: {error}"))?;
    let trash_rel = format!("{id}/{name}");
    let mut row = json!({
        "id": id,
        "name": name,
        "folder": folder,
        "originalFolder": shown_path(&folder_path),
        "size": size,
        "trashedAt": iso_now(),
        "status": "pending"
    });
    if let Err(error) = store.put("trash", &id, &row) {
        let _ = trash_ws.remove_empty_dir(&id);
        return Err(format!("Could not record the trashed file: {error}"));
    }
    if let Err(error) = src_ws.rename_to_other_root(&src_rel, &trash_ws, &trash_rel) {
        let _ = store.delete("trash", &id);
        let _ = trash_ws.remove_empty_dir(&id);
        if matches!(error, WorkspaceError::CrossDevice) {
            return Err("Nod can't trash a file on another drive yet.".to_string());
        }
        if matches!(error, WorkspaceError::SymlinkOrReparseRejected) {
            return Err("Move the file itself, not a link to it.".to_string());
        }
        return Err(format!("Could not move \"{name}\" to the trash: {error}"));
    }
    row["status"] = json!("ready");
    let _ = store.put("trash", &id, &row);
    Ok(json!({
        "ok": true,
        "trashed": name,
        "id": id,
        "folder": folder
    }))
}

fn trash_root(store: &crate::db::Store) -> PathBuf {
    store.directory.join("trash")
}

pub fn restore_trashed(store: &crate::db::Store, id: &str) -> Result<Value, (u16, String)> {
    if !valid_trash_id(id) {
        return Err((404, "That item is not in the trash.".to_string()));
    }
    let Some(row) = store.get("trash", id) else {
        return Err((404, "That item is not in the trash.".to_string()));
    };
    let name = text(&row, "name");
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err((404, "That item is not in the trash.".to_string()));
    }
    let trash_ws =
        confined::workspace_root(crate::api::OWNER, "local-files-trash", &trash_root(store))
            .map_err(|_| (404, "That item is not in the trash.".to_string()))?;
    let trash_rel = format!("{id}/{name}");
    if !trash_ws
        .metadata_no_follow(&trash_rel)
        .is_ok_and(|meta| meta.is_file())
    {
        prune_trash(store);
        return Err((404, "That file is no longer in the trash.".to_string()));
    }
    let folder = text(&row, "originalFolder");
    let home = home_directory().unwrap_or_default();
    let roots = allowed_roots();
    let data = store.directory.clone();
    let keep_out: Vec<PathBuf> = kept_out_paths(store, crate::api::OWNER)
        .iter()
        .map(|value| canonical_or(&expand_home(&home, value)))
        .collect();
    let folder_input = if folder.starts_with('~') {
        expand_home(&home, &folder)
    } else {
        PathBuf::from(&folder)
    };
    let (dst_ws, dst_rel, folder_path) =
        confine_under_roots(&roots, &keep_out, &data, &folder_input)
            .map_err(|error| (409, error))?;
    if !dst_rel.is_empty() {
        let Ok(meta) = dst_ws.metadata_no_follow(&dst_rel) else {
            return Err((409, "The folder it came from no longer exists.".to_string()));
        };
        if !meta.is_dir() {
            return Err((409, "The folder it came from no longer exists.".to_string()));
        }
    }
    let target_rel = if dst_rel.is_empty() {
        name.clone()
    } else {
        format!("{dst_rel}/{name}")
    };
    let target = folder_path.join(&name);
    if let Err(error) = trash_ws.rename_to_other_root(&trash_rel, &dst_ws, &target_rel) {
        return match error {
            WorkspaceError::AlreadyExists => Err((
                409,
                format!("There is already a file named \"{name}\" in that folder."),
            )),
            WorkspaceError::CrossDevice => Err((
                409,
                "Nod can't restore a file to another drive yet.".to_string(),
            )),
            WorkspaceError::SymlinkOrReparseRejected => Err((
                409,
                "Access to symbolic links or junctions is not permitted.".to_string(),
            )),
            other => Err((500, format!("Could not restore \"{name}\": {other}"))),
        };
    }
    let _ = trash_ws.remove_empty_dir(id);
    store.delete("trash", id);
    Ok(json!({
        "ok": true,
        "restored": name,
        "path": shown_path(&target)
    }))
}

pub fn erase_trashed(store: &crate::db::Store, id: &str) -> Result<Value, (u16, String)> {
    if !valid_trash_id(id) {
        return Err((404, "That item is not in the trash.".to_string()));
    }
    let Some(row) = store.get("trash", id) else {
        return Err((404, "That item is not in the trash.".to_string()));
    };
    let name = text(&row, "name");
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err((404, "That item is not in the trash.".to_string()));
    }
    if let Ok(trash_ws) =
        confined::workspace_root(crate::api::OWNER, "local-files-trash", &trash_root(store))
    {
        let trash_rel = format!("{id}/{name}");
        match trash_ws.remove_file(&trash_rel) {
            Ok(()) | Err(WorkspaceError::NotFound) => {}
            Err(error) => {
                return Err((500, format!("Could not delete \"{name}\" forever: {error}")));
            }
        }
        let _ = trash_ws.remove_empty_dir(id);
    }
    store.delete("trash", id);
    Ok(json!({ "ok": true, "deleted": name }))
}

pub fn trash_approved(store: &crate::db::Store, action: &Value) -> Value {
    let source = action
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match trash_file(store, source) {
        Ok(value) => value,
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

fn is_reparse(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

fn refused(message: impl Into<String>) -> crate::llm::ToolExecResult {
    crate::llm::ToolExecResult {
        content: serde_json::json!({ "ok": false, "error": message.into() }).to_string(),
        is_error: true,
    }
}

fn owner_names_file(owner_prompt: &str, path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_lowercase();
    if name.len() < 3 {
        return false;
    }
    let prompt = owner_prompt.to_lowercase();
    let mut offset = 0;
    while let Some(found) = prompt[offset..].find(&name) {
        let start = offset + found;
        let end = start + name.len();
        let before = prompt[..start]
            .chars()
            .next_back()
            .is_none_or(|character| !character.is_alphanumeric());
        let after = prompt[end..]
            .chars()
            .next()
            .is_none_or(|character| !character.is_alphanumeric());
        if before && after {
            return true;
        }
        offset = start + name.len();
        if offset >= prompt.len() {
            break;
        }
    }
    false
}

fn list_value(
    roots: &[PathBuf],
    keep_out: &[PathBuf],
    data: &Path,
    home: &Path,
    requested: &str,
) -> Result<Value, String> {
    if requested.trim().is_empty() {
        let roots: Vec<Value> = roots
            .iter()
            .map(|root| {
                json!({
                    "name": root.file_name().and_then(|name| name.to_str()).unwrap_or("Folder"),
                    "path": root.to_string_lossy()
                })
            })
            .collect();
        return Ok(json!({ "ok": true, "roots": roots }));
    }
    let path = resolve(roots, keep_out, data, home, requested)?;
    let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", &path).map_err(
        |err| match err {
            WorkspaceError::NotDirectory => "That path is a file. Read it instead.".to_string(),
            WorkspaceError::NotFound => "That file or folder no longer exists.".to_string(),
            other => other.to_string(),
        },
    )?;
    let dir = ws_root
        .open_dir_rel(None)
        .map_err(|_| "Could not read that folder.".to_string())?;
    let mut entries = Vec::new();
    let mut listed = 0;
    let directory = dir
        .entries()
        .map_err(|_| "Could not read that folder.".to_string())?;
    for entry in directory.flatten().take(LIST_LIMIT) {
        let name = entry.file_name().to_string_lossy().to_string();
        if is_secret_name(&name) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.file_type().is_symlink() || confined::is_reparse_cap(&metadata) {
            continue;
        }
        let entry_path = path.join(&name).to_string_lossy().to_string();
        listed += name.chars().count() + entry_path.chars().count();
        if listed > 80_000 {
            break;
        }
        entries.push(json!({
            "name": name,
            "path": entry_path,
            "isDirectory": metadata.is_dir(),
            "size": if metadata.is_dir() { 0 } else { metadata.len() }
        }));
    }
    entries.sort_by(|left, right| {
        let left_dir = left["isDirectory"].as_bool().unwrap_or(false);
        let right_dir = right["isDirectory"].as_bool().unwrap_or(false);
        right_dir.cmp(&left_dir).then_with(|| {
            left["name"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .cmp(
                    &right["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_ascii_lowercase(),
                )
        })
    });
    Ok(json!({
        "ok": true,
        "path": path.to_string_lossy(),
        "limit": LIST_LIMIT,
        "entries": entries
    }))
}

fn read_value(path: &Path) -> Result<Value, String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file")
        .to_string();
    let parent = path
        .parent()
        .ok_or_else(|| "That file or folder no longer exists.".to_string())?;
    let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", parent)
        .map_err(|_| "That file or folder no longer exists.".to_string())?;
    let meta = ws_root.metadata_no_follow(&name).map_err(|err| match err {
        WorkspaceError::NotFound => "That file or folder no longer exists.".to_string(),
        WorkspaceError::SymlinkOrReparseRejected => {
            "Access to symbolic links or junctions is not permitted.".to_string()
        }
        other => other.to_string(),
    })?;
    if meta.is_dir() {
        return Err("That path is a folder. List it instead.".to_string());
    }
    if meta.len() > READ_BYTES {
        return Err(format!(
            "That file is larger than 256 KB ({} bytes), so Nod did not open it.",
            meta.len()
        ));
    }
    if is_binary_name(&name) {
        return Err("Nod reads text files only.".to_string());
    }
    let bytes = ws_root
        .read_bytes(&name, READ_BYTES)
        .map_err(|_| "Could not read that file.".to_string())?;
    if bytes.iter().take(8_000).any(|byte| *byte == 0) {
        return Err("That file is not text.".to_string());
    }
    let body = String::from_utf8(bytes).map_err(|_| "That file is not UTF-8 text.".to_string())?;
    let lines: Vec<&str> = body.lines().collect();
    let total = lines.len();
    let mut text = String::new();
    let mut used = 0;
    let mut returned = 0;
    for line in &lines {
        let extra = line.chars().count() + usize::from(!text.is_empty());
        if used + extra > READ_CHARS {
            if text.is_empty() {
                for character in line.chars().take(READ_CHARS) {
                    text.push(character);
                }
                returned = 1;
            }
            break;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(line);
        used += extra;
        returned += 1;
    }
    Ok(json!({
        "ok": true,
        "path": path.to_string_lossy(),
        "name": name,
        "size": meta.len(),
        "totalLines": total,
        "returnedLines": returned,
        "truncated": returned < total,
        "text": text
    }))
}

pub(super) fn read_text_file(path: &Path, limit: u64) -> Result<String, String> {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| "That file no longer exists.".to_string())?;
    let parent = path
        .parent()
        .ok_or_else(|| "That file no longer exists.".to_string())?;
    let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", parent)
        .map_err(|_| "That file no longer exists.".to_string())?;
    let before = ws_root.metadata_no_follow(name).map_err(|err| match err {
        WorkspaceError::NotFound => "That file no longer exists.".to_string(),
        WorkspaceError::SymlinkOrReparseRejected => {
            "Nod changes regular text files, not folders or links.".to_string()
        }
        other => other.to_string(),
    })?;
    if !before.is_file() {
        return Err("Nod changes regular text files, not folders or links.".to_string());
    }
    if before.len() > limit {
        return Err(format!(
            "That file is larger than 1 MB ({} bytes).",
            before.len()
        ));
    }
    #[cfg(unix)]
    {
        use cap_std::fs::PermissionsExt;
        if before.permissions().mode() & 0o111 != 0 {
            return Err("Nod only changes plain text files, not executable files.".to_string());
        }
    }
    let bytes = ws_root.read_bytes(name, limit).map_err(|err| match err {
        WorkspaceError::TooLarge(_) => "That file changed while Nod was opening it.".to_string(),
        WorkspaceError::SymlinkOrReparseRejected => {
            "Nod changes regular text files, not folders or links.".to_string()
        }
        _ => "Could not read that file.".to_string(),
    })?;
    if bytes.iter().take(8_000).any(|byte| *byte == 0) {
        return Err("That file is not text.".to_string());
    }
    String::from_utf8(bytes).map_err(|_| "That file is not UTF-8 text.".to_string())
}

fn list_dir(ctx: &Ctx) -> Reply {
    let roots = allowed_roots();
    let home = home_directory().unwrap_or_default();
    let keep_out: Vec<PathBuf> = kept_out_paths(ctx.store, ctx.owner)
        .iter()
        .map(|value| canonical_or(&expand_home(&home, value)))
        .collect();
    if let Some(requested) = ctx
        .query
        .get("path")
        .map(String::as_str)
        .filter(|p| !p.is_empty())
    {
        let confined_path = local_path(
            &roots,
            &home,
            requested,
            "Use the full path, starting from Desktop, Documents or Downloads.",
        )
        .and_then(|path| confine_under_roots(&roots, &keep_out, &ctx.store.directory, &path));
        let (ws_root, rel, resolved) = match confined_path {
            Ok(triple) => triple,
            Err(error) => {
                if error.contains("keeps Nod out") {
                    return Reply::error(403, "This folder is kept out of local files.");
                }
                let status = if error.contains("no longer exists") {
                    404
                } else {
                    403
                };
                return Reply::error(status, &error);
            }
        };
        if resolved
            .file_name()
            .and_then(|n| n.to_str())
            .map(is_secret_name)
            .unwrap_or(false)
            || secret_under_root(&resolved, &roots)
        {
            return Reply::error(403, "Access to sensitive files is blocked.");
        }
        let entries = match ws_root.read_dir_entries(&rel, 500) {
            Ok(entries) => entries,
            Err(WorkspaceError::NotFound) => return Reply::error(404, "Folder not found."),
            Err(WorkspaceError::NotDirectory) => {
                return Reply::error(400, "Requested path is not a folder.");
            }
            Err(WorkspaceError::SymlinkOrReparseRejected) => {
                return Reply::error(
                    403,
                    "Access to symbolic links or junctions is not permitted.",
                );
            }
            Err(_) => return Reply::error(500, "Could not read folder."),
        };
        let mut items = Vec::new();
        for entry in entries {
            if is_secret_name(&entry.name) {
                continue;
            }
            let entry_path = resolved.join(&entry.name);
            if keep_out.iter().any(|kept| inside(&entry_path, kept)) {
                continue;
            }
            items.push(json!({
                "name": entry.name,
                "path": entry_path.to_string_lossy(),
                "isDirectory": entry.is_dir,
                "size": entry.size
            }));
        }
        return Reply::ok(json!({ "path": resolved.to_string_lossy(), "entries": items }));
    }

    let root_entries: Vec<Value> = roots
        .into_iter()
        .map(|p| {
            json!({
                "name": p.file_name().and_then(|n| n.to_str()).unwrap_or("Folder"),
                "path": p.to_string_lossy()
            })
        })
        .collect();
    Reply::ok(json!({ "roots": root_entries }))
}

fn keep_out_key(owner: &str) -> String {
    format!("local_files_keep_out:{owner}")
}

fn keep_out_requested(prompt: &str) -> bool {
    let lower = prompt.to_lowercase();
    [
        "keep out",
        "keep nod out",
        "keep it out",
        "keep that out",
        "never touch",
        "never open",
        "never read",
        "never access",
        "stay out of",
        "leave alone",
        "stop opening",
        "stop touching",
        "stop reading",
        "stop accessing",
        "don't ever open",
        "don't ever touch",
        "don't ever read",
        "don't ever access",
        "do not ever open",
        "do not ever touch",
        "do not ever read",
        "do not ever access",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

fn kept_out_paths(store: &crate::db::Store, owner: &str) -> Vec<String> {
    store
        .setting(&keep_out_key(owner))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn handle_keep_out(ctx: &Ctx, enabled: bool) -> Reply {
    let available = crate::runtime::mode::server_runtime().is_none() && !allowed_roots().is_empty();
    let key = keep_out_key(ctx.owner);
    if ctx.method == "GET" {
        let paths = if available && enabled {
            kept_out_paths(ctx.store, ctx.owner)
        } else {
            Vec::new()
        };
        return Reply::ok(json!({ "available": available, "paths": paths }));
    }
    if !available {
        return Reply::json(
            403,
            json!({ "error": "Local files are only available in the desktop app." }),
        );
    }
    if ctx.method == "POST" {
        let target = ctx
            .body
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let home = home_directory().unwrap_or_default();
        let canonical =
            match keep_out_directory(&allowed_roots(), &ctx.store.directory, &home, target) {
                Ok(path) => path,
                Err(error) => return Reply::error(400, error),
            };
        let shown = shown_path(&canonical);
        let mut paths = kept_out_paths(ctx.store, ctx.owner);
        if !paths.iter().any(|item| item.eq_ignore_ascii_case(&shown)) {
            if paths.len() >= KEEP_OUT_LIMIT {
                return Reply::error(400, format!("Keep out at most {KEEP_OUT_LIMIT} folders."));
            }
            paths.push(shown);
        }
        ctx.store.set_setting(&key, &json!(paths));
        ctx.refresh();
        return Reply::ok(json!({ "available": available, "paths": paths }));
    }
    if ctx.method == "DELETE" {
        let target = ctx
            .body
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if target.is_empty() {
            return Reply::error(400, "Name the folder to let Nod into.");
        }
        let home = home_directory().unwrap_or_default();
        let target_path = local_path(&allowed_roots(), &home, target, "Use the full folder path.")
            .ok()
            .map(|path| canonical_or(&path));
        let mut paths = kept_out_paths(ctx.store, ctx.owner);
        paths.retain(|item| {
            !item.eq_ignore_ascii_case(target)
                && target_path
                    .as_ref()
                    .is_none_or(|path| canonical_or(&expand_home(&home, item)) != *path)
        });
        ctx.store.set_setting(&key, &json!(paths));
        ctx.refresh();
        return Reply::ok(json!({ "available": available, "paths": paths }));
    }
    Reply::json(
        501,
        json!({ "error": "Unsupported keep-out operation.", "status": "setup_required" }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Store;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_delegated_tool_works_only_in_an_allowed_folder_or_one_the_owner_named() {
        let tree = Home::new();
        let shown = |path: &Path| path.display().to_string();
        let check = |folder: &Path, words: &str| {
            checked_working_folder(
                &tree.roots,
                &tree.keep_out,
                &tree.data,
                &tree.home,
                &shown(folder),
                words,
            )
        };
        let inside_root = tree.home.join("Downloads").join("job");
        let elsewhere = tree.home.join("other").join("project");
        for folder in [&inside_root, &elsewhere] {
            fs::create_dir_all(folder).unwrap();
        }
        assert!(check(&inside_root, "").is_ok());
        assert!(
            check(&elsewhere, "")
                .unwrap_err()
                .contains("does not name it")
        );
        let named = format!("delegate this in {}, please", shown(&elsewhere));
        assert!(check(&elsewhere, &named).is_ok());
        assert!(check(&elsewhere.parent().unwrap().join("."), &named).is_err());
        let longer = format!("use {}-old", shown(&elsewhere));
        assert!(check(&elsewhere, &longer).is_err());
        for refused in [&tree.data, &tree.keep_out[0], &tree.home, &tree.base] {
            let words = format!("work in {}", shown(refused));
            assert!(check(refused, &words).is_err(), "{}", shown(refused));
        }
        assert!(check(Path::new("project"), "work in project").is_err());
        fs::remove_dir_all(&tree.base).unwrap();
    }

    struct Home {
        base: PathBuf,
        home: PathBuf,
        roots: Vec<PathBuf>,
        keep_out: Vec<PathBuf>,
        data: PathBuf,
    }

    impl Home {
        fn new() -> Self {
            let base = std::env::temp_dir().join(format!("nod-local-files-{}", uuid()));
            let home = base.join("home");
            let roots = ["Desktop", "Documents", "Downloads"]
                .map(|name| home.join(name))
                .to_vec();
            for root in &roots {
                fs::create_dir_all(root).unwrap();
            }
            let keep_out = vec![home.join("Documents").join("private")];
            fs::create_dir_all(&keep_out[0]).unwrap();
            let data = home.join("Documents").join(".nod-data");
            fs::create_dir_all(&data).unwrap();
            fs::create_dir_all(home.join("other")).unwrap();
            Self {
                base,
                home,
                roots,
                keep_out,
                data,
            }
        }

        fn canonical(&self) -> Vec<PathBuf> {
            self.roots.clone()
        }

        fn shown(&self, relative: &str) -> String {
            self.home.join(relative).to_string_lossy().to_string()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn reads_utf8_text_and_pages_by_line() {
        let home = Home::new();
        fs::create_dir_all(home.home.join("Documents").join("sub")).unwrap();
        fs::write(home.shown("Documents/sub/a.txt"), "hello\nworld\nthird").unwrap();
        let roots = home.canonical();
        let path = resolve(
            &roots,
            &home.keep_out,
            &home.data,
            &home.home,
            &home.shown("Documents/sub/a.txt"),
        )
        .unwrap();
        let value = read_value(&path).unwrap();
        assert_eq!(value["text"], json!("hello\nworld\nthird"));
        assert_eq!(value["totalLines"], json!(3));
        assert_eq!(value["returnedLines"], json!(3));
        assert_eq!(value["truncated"], json!(false));
        assert_eq!(value["name"], json!("a.txt"));

        let tilde = resolve(
            &roots,
            &home.keep_out,
            &home.data,
            &home.home,
            "~/Documents/sub/a.txt",
        )
        .unwrap();
        assert_eq!(tilde, path);
    }

    #[test]
    fn long_files_are_clipped_and_counted() {
        let home = Home::new();
        let body: String = (0..2_000)
            .map(|line| format!("line {line} {}\n", "x".repeat(80)))
            .collect();
        fs::write(home.shown("Documents/long.txt"), body).unwrap();
        let roots = home.canonical();
        let path = resolve(
            &roots,
            &home.keep_out,
            &home.data,
            &home.home,
            &home.shown("Documents/long.txt"),
        )
        .unwrap();
        let value = read_value(&path).unwrap();
        let text = value["text"].as_str().unwrap();
        assert!(text.chars().count() <= READ_CHARS);
        assert!(value["truncated"].as_bool().unwrap());
        assert!(value["totalLines"].as_u64().unwrap() > value["returnedLines"].as_u64().unwrap());
    }

    #[test]
    fn another_program_reads_only_what_the_owner_opened_without_a_card() {
        let base = std::env::temp_dir().join(format!("nod-program-{}", uuid()));
        let folder = |name: &str| {
            let path = base.join(name);
            fs::create_dir_all(&path).unwrap();
            path.canonicalize().unwrap()
        };
        let (root, outside, own) = (folder("root"), folder("outside"), folder("own"));
        let (clean, kept) = (folder("root/clean"), folder("root/kept"));
        for file in [
            root.join("plain.txt"),
            root.join(".env"),
            root.join("clean/desktop.ini"),
            outside.join("far.txt"),
        ] {
            fs::write(file, "x").unwrap();
        }
        let link = base.join("root").join("link");
        #[cfg(windows)]
        assert!(
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(base.join("outside"))
                .output()
                .unwrap()
                .status
                .success()
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let (roots, closed) = (vec![root.clone()], vec![kept.clone()]);
        let at = |path: &Path| {
            let shown = shown_path(path);
            match classify_for_program(&roots, &closed, &own, &shown) {
                ProgramPath::Own => "own",
                ProgramPath::Allowed(_) => "allowed",
                ProgramPath::Outside(_) => "outside",
                ProgramPath::Refused => "refused",
            }
        };
        assert_eq!(at(&root.join("plain.txt")), "allowed");
        assert_eq!(at(&root.join("new.txt")), "allowed");
        assert_eq!(at(&own.join("notes.txt")), "own");
        assert_eq!(at(Path::new("notes.txt")), "own");
        assert_eq!(at(&outside.join("far.txt")), "outside");
        assert_eq!(
            at(&base.join("root").join("link").join("far.txt")),
            "outside"
        );
        for refused in [
            root.join(".env"),
            kept.join("note.txt"),
            base.join("root").join("..").join("outside").join("far.txt"),
            outside.join("id_rsa"),
            PathBuf::from("~/plain.txt"),
        ] {
            assert_eq!(at(&refused), "refused", "{}", refused.display());
        }
        let search = |path: &Path| search_for_program(&closed, &shown_path(path));
        assert_eq!(search(&root), None);
        assert_eq!(search(&clean), Some(false));
        fs::write(clean.join("passwords.txt"), "x").unwrap();
        assert_eq!(search(&clean), Some(true));
        assert_eq!(search_for_program(&[], &shown_path(&root)), Some(true));
        #[cfg(windows)]
        fs::remove_dir(&link).unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn refuses_outside_kept_out_secret_data_and_binary_paths() {
        let home = Home::new();
        let roots = home.canonical();
        fs::write(home.shown("other/out.txt"), "outside").unwrap();
        fs::write(home.shown("Documents/private/plan.txt"), "kept out").unwrap();
        fs::create_dir_all(home.home.join("Documents").join(".ssh")).unwrap();
        fs::write(home.shown("Documents/.ssh/config"), "secret").unwrap();
        fs::write(home.shown("Documents/.env"), "TOKEN=1").unwrap();
        fs::write(home.shown("Documents/passwords.txt"), "secret").unwrap();
        fs::write(home.shown("Documents/.notes.md"), "hidden").unwrap();
        fs::write(home.shown("Documents/photo.pdf"), "not really a pdf").unwrap();
        fs::write(home.shown("Documents/data.txt"), b"a\0b").unwrap();
        fs::write(home.shown("Documents/.nod-data/state.json"), "{}").unwrap();
        fs::write(home.shown("Downloads/big.bin"), vec![b'x'; 300_000]).unwrap();

        let read = |relative: &str| {
            resolve(
                &roots,
                &home.keep_out,
                &home.data,
                &home.home,
                &home.shown(relative),
            )
            .and_then(|path| read_value(&path))
        };

        let outside = read("other/out.txt").unwrap_err();
        assert!(outside.contains("outside"), "{outside}");
        let traversal = resolve(
            &roots,
            &home.keep_out,
            &home.data,
            &home.home,
            &home
                .home
                .join("Documents")
                .join("..")
                .join("other")
                .join("out.txt")
                .to_string_lossy(),
        )
        .unwrap_err();
        assert!(traversal.contains("outside"), "{traversal}");
        let kept = read("Documents/private/plan.txt").unwrap_err();
        assert!(kept.contains("keeps Nod out"), "{kept}");
        for secret in [
            "Documents/.ssh/config",
            "Documents/.env",
            "Documents/.notes.md",
            "Documents/passwords.txt",
        ] {
            let error = read(secret).unwrap_err();
            assert!(error.contains("sensitive"), "{secret}: {error}");
        }
        let binary = read("Documents/photo.pdf").unwrap_err();
        assert!(binary.contains("text files"), "{binary}");
        let nulls = read("Documents/data.txt").unwrap_err();
        assert!(nulls.contains("not text"), "{nulls}");
        let data = read("Documents/.nod-data/state.json").unwrap_err();
        assert!(data.contains("own data"), "{data}");
        let large = read("Downloads/big.bin").unwrap_err();
        assert!(large.contains("256 KB"), "{large}");

        #[cfg(windows)]
        {
            let junction = home.home.join("Documents").join("jump");
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&junction)
                .arg(home.home.join("other"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            if made.is_ok_and(|status| status.success()) {
                assert!(is_reparse(&fs::symlink_metadata(&junction).unwrap()));
                let error = read("Documents/jump/out.txt").unwrap_err();
                assert!(
                    error.contains("outside") || error.contains("junctions"),
                    "{error}"
                );
                let inner = home.home.join("Documents").join("inner");
                let linked = std::process::Command::new("cmd")
                    .args(["/C", "mklink", "/J"])
                    .arg(&inner)
                    .arg(home.home.join("Documents").join("private"))
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                if linked.is_ok_and(|status| status.success()) {
                    let error = read("Documents/inner/plan.txt").unwrap_err();
                    assert!(
                        error.contains("keeps Nod out") || error.contains("junctions"),
                        "{error}"
                    );
                }
            }
        }
    }

    #[test]
    fn lists_roots_and_hides_secret_entries() {
        let home = Home::new();
        fs::create_dir_all(home.home.join("Documents").join("sub")).unwrap();
        fs::create_dir_all(home.home.join("Documents").join(".ssh")).unwrap();
        fs::write(home.shown("Documents/notes.md"), "notes").unwrap();
        fs::write(home.shown("Documents/passwords.txt"), "secret").unwrap();
        fs::write(home.shown("Documents/.env"), "TOKEN=1").unwrap();
        let roots = home.canonical();

        let top = list_value(&roots, &home.keep_out, &home.data, &home.home, "").unwrap();
        let names: Vec<&str> = top["roots"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|root| root["name"].as_str())
            .collect();
        assert_eq!(names, vec!["Desktop", "Documents", "Downloads"]);

        let listed = list_value(
            &roots,
            &home.keep_out,
            &home.data,
            &home.home,
            &home.shown("Documents"),
        )
        .unwrap();
        let entries: Vec<&str> = listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["name"].as_str())
            .collect();
        assert!(entries.contains(&"notes.md"));
        assert!(entries.contains(&"sub"));
        assert!(!entries.contains(&".ssh"));
        assert!(!entries.contains(&".env"));
        assert!(!entries.contains(&"passwords.txt"));

        let file = list_value(
            &roots,
            &home.keep_out,
            &home.data,
            &home.home,
            &home.shown("Documents/notes.md"),
        )
        .unwrap_err();
        assert!(file.contains("is a file"), "{file}");
    }

    #[test]
    fn reads_need_the_owner_to_name_the_file() {
        let path = Path::new("invoice.pdf");
        assert!(owner_names_file(
            "Please read invoice.pdf and summarize it.",
            path
        ));
        assert!(owner_names_file(
            "open C:\\Users\\me\\Downloads\\INVOICE.PDF",
            path
        ));
        assert!(owner_names_file("read `invoice.pdf`", path));
        assert!(!owner_names_file("summarize my invoices", path));
        assert!(!owner_names_file("read the invoice", path));
        assert!(!owner_names_file("", path));

        assert!(is_secret_name(".env.local"));
        assert!(is_secret_name(".gitignore"));
        assert!(is_secret_name("passwords.txt"));
        assert!(is_secret_name("server.key"));
        assert!(!is_secret_name("notes.md"));
        assert!(is_binary_name("photo.JPG"));
        assert!(!is_binary_name("report.csv"));
    }

    #[test]
    fn tool_specs_follow_the_preference_and_owner_scope() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let store = Store::open_in_memory().unwrap();
        crate::api::seed(&store);
        let names = |scoped: bool| -> Vec<String> {
            crate::api::chat::build_turn_tools(&store, scoped, false, "main")
                .0
                .into_iter()
                .map(|spec| spec.name)
                .collect()
        };
        let owner = names(true);
        let scheduled = names(false);
        assert!(!scheduled.iter().any(|name| name == "schedule_create"));
        assert!(
            !scheduled
                .iter()
                .any(|name| name.starts_with("local_files_"))
        );
        if allowed_roots().is_empty() {
            assert!(!owner.iter().any(|name| name.starts_with("local_files_")));
        } else {
            assert!(owner.iter().any(|name| name == "local_files_list"));
            assert!(owner.iter().any(|name| name == "local_files_read"));
        }
        store.set_setting("preferences", &json!({ "localFilesEnabled": false }));
        assert!(
            !names(true)
                .iter()
                .any(|name| name.starts_with("local_files_"))
        );
    }

    #[test]
    fn the_tool_refuses_schedules_and_the_off_switch() {
        let store = Store::open_in_memory().unwrap();
        let read = json!({ "path": "~/Documents/notes.md" });
        let mut attachments = Vec::new();
        let mut notes = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };
        let scheduled = tool(
            &store,
            "thread",
            false,
            "read notes.md",
            "local_files_read",
            &read,
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));

        store.set_setting("preferences", &json!({ "localFilesEnabled": false }));
        let disabled = tool(
            &store,
            "thread",
            true,
            "read notes.md",
            "local_files_read",
            &read,
            &mut files,
        );
        assert!(disabled.is_error);
        assert!(disabled.content.contains("off or unavailable"));

        let unknown = tool(
            &store,
            "thread",
            true,
            "read notes.md",
            "local_files_teleport",
            &read,
            &mut files,
        );
        assert!(unknown.is_error);
        assert!(unknown.content.contains("Unknown local file tool"));
    }

    struct EnvGuard {
        user: Option<std::ffi::OsString>,
        home: Option<std::ffi::OsString>,
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            unsafe {
                match &self.user {
                    Some(value) => std::env::set_var("USERPROFILE", value),
                    None => std::env::remove_var("USERPROFILE"),
                }
                match &self.home {
                    Some(value) => std::env::set_var("HOME", value),
                    None => std::env::remove_var("HOME"),
                }
            }
        }
    }

    fn reply(request: tiny_http::Request, body: Value) {
        let mut response = tiny_http::Response::from_string(body.to_string())
            .with_status_code(tiny_http::StatusCode(200));
        if let Ok(header) = tiny_http::Header::from_bytes("Content-Type", "application/json") {
            response.add_header(header);
        }
        let _ = request.respond(response);
    }

    #[test]
    fn a_chat_turn_opens_only_the_file_the_owner_names() {
        use crate::api::{bots, chat, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::sync::{Arc, Mutex};
        use tiny_http::Server;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::write(home.shown("Documents/invoice.txt"), "invoice total 42").unwrap();
        fs::write(home.shown("other/out.txt"), "outside").unwrap();

        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let invoice_path = home.shown("Documents/invoice.txt");
        let outside_path = home.shown("other/out.txt");
        let log = Arc::new(Mutex::new(Vec::new()));
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        {
            let log = Arc::clone(&log);
            std::thread::spawn(move || {
                for mut request in server.incoming_requests() {
                    let mut body = String::new();
                    let _ = request.as_reader().read_to_string(&mut body);
                    let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let messages = parsed.get("messages").and_then(Value::as_array);
                    let tool = messages.and_then(|messages| {
                        messages.iter().rev().find(|message| {
                            message.get("role").and_then(Value::as_str) == Some("tool")
                        })
                    });
                    if let Some(content) =
                        tool.and_then(|message| message.get("content").and_then(Value::as_str))
                    {
                        log.lock().unwrap().push("tool".to_string());
                        reply(
                            request,
                            json!({
                                "choices": [{ "message": { "content": content }, "finish_reason": "stop" }]
                            }),
                        );
                        continue;
                    }
                    let prompt = messages
                        .and_then(|messages| {
                            messages.iter().rev().find(|message| {
                                message.get("role").and_then(Value::as_str) == Some("user")
                            })
                        })
                        .and_then(|message| message.get("content").and_then(Value::as_str))
                        .unwrap_or_default();
                    log.lock().unwrap().push(prompt.to_string());
                    let path = if prompt.contains("out.txt") {
                        outside_path.clone()
                    } else {
                        invoice_path.clone()
                    };
                    reply(
                        request,
                        json!({
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": Value::Null,
                                    "tool_calls": [{
                                        "id": "call_1",
                                        "type": "function",
                                        "function": {
                                            "name": "local_files_read",
                                            "arguments": json!({ "path": path }).to_string()
                                        }
                                    }]
                                },
                                "finish_reason": "tool_calls"
                            }]
                        }),
                    );
                }
            });
        }

        let store = Arc::new(Store::open_at(home.data.clone()).unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let _runtime = RuntimeManager::new(live.clone());
        store.set_setting(
            "models",
            &json!({
                "connections": [{
                    "id": "local-connection",
                    "provider": "compatible",
                    "method": "api_key",
                    "label": "Stub",
                    "status": "connected",
                    "url": format!("http://127.0.0.1:{port}"),
                    "models": [{ "id": "stub-1", "name": "Stub" }],
                    "key": "stub-key-123456"
                }],
                "selection": {
                    "connectionId": "local-connection",
                    "modelId": "stub-1",
                    "effort": "off"
                },
                "routes": {}
            }),
        );

        let names = |scoped: bool| -> Vec<String> {
            chat::build_turn_tools(&store, scoped, false, bots::MAIN_BOT_ID)
                .0
                .into_iter()
                .map(|spec| spec.name)
                .collect()
        };
        assert!(names(true).iter().any(|name| name == "local_files_read"));
        assert!(!names(false).iter().any(|name| name == "local_files_read"));

        let run = |prompt: &str, owner_started: bool, scheduled: bool| -> String {
            let history = vec![("user".to_string(), prompt.to_string())];
            crate::api::tool_search::keep_everything(store.as_ref(), "thread-local");
            let result = chat::run_agent_with_tools(
                store.as_ref(),
                &live,
                "turn-local",
                "thread-local",
                bots::MAIN_BOT_ID,
                scheduled,
                if scheduled { Some("sched-1") } else { None },
                owner_started,
                false,
                prompt,
                None,
                None,
                Some("Answer in one line."),
                &history,
                |_| {},
            )
            .unwrap();
            result.outcome.text
        };

        let named = run("Please read invoice.txt and summarize it.", true, false);
        assert!(named.contains("invoice total 42"), "{named}");
        assert!(!named.contains("outside"), "{named}");

        let unnamed = run("Summarize the document for me.", true, false);
        assert!(
            unnamed.contains("Approval required"),
            "{unnamed}\n{:?}",
            log.lock().unwrap()
        );

        let traversal = run("Read out.txt.", true, false);
        assert!(traversal.contains("outside Desktop"), "{traversal}");

        let scheduled = run("Please read invoice.txt.", false, true);
        assert!(
            scheduled.contains("not one of the tools offered"),
            "{scheduled}"
        );

        store.set_setting("preferences", &json!({ "localFilesEnabled": false }));
        assert!(!names(true).iter().any(|name| name == "local_files_read"));
        let disabled = run("Please read invoice.txt.", true, false);
        assert!(
            disabled.contains("not one of the tools offered"),
            "{disabled}"
        );

        drop(restore);
    }

    #[test]
    fn network_device_and_escaping_paths_are_refused_before_any_file_access() {
        let home = Home::new();
        let roots = home.canonical();
        for requested in [
            r"\\nod-test.invalid\share\a.txt",
            "//nod-test.invalid/share/a.txt",
            r"\\?\UNC\nod-test.invalid\share\a.txt",
            r"\\.\pipe\nod-test",
            r"\??\UNC\nod-test.invalid\share",
            &home.shown("Documents/../other/out.txt"),
            &home.shown("other/out.txt"),
        ] {
            assert!(
                local_path(&roots, &home.home, requested, "relative").is_err(),
                "{requested}"
            );
            let kept = keep_out_directory(&roots, &home.data, &home.home, requested).unwrap_err();
            assert!(
                kept.starts_with("Only a folder") || kept.starts_with("Use the full"),
                "{requested}: {kept}"
            );
        }
        let canonical = home.home.join("Documents").canonicalize().unwrap();
        for requested in [home.shown("Documents/a.txt"), shown_path(&canonical)] {
            assert!(
                local_path(&roots, &home.home, &requested, "relative").is_ok(),
                "{requested}"
            );
        }
    }

    #[test]
    fn keep_out_folders_are_validated_stored_and_hidden() {
        use crate::api::{Ctx, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::create_dir_all(home.home.join("Documents/Private")).unwrap();
        fs::write(home.shown("Documents/Private/plan.txt"), "plan").unwrap();
        fs::write(home.shown("Documents/notes.md"), "notes").unwrap();
        fs::write(home.shown("other/out.txt"), "outside").unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let empty: HashMap<String, String> = HashMap::new();
        let request = |method: &str, path: &str, body: Value| {
            dispatch(&Ctx {
                method,
                path,
                query: &empty,
                body,
                body_bytes: &[],
                content_type: "application/json",
                store: &store,
                live: &live,
                runtime: &runtime,
                owner: crate::api::OWNER,
            })
        };

        let before = request("GET", "/api/local-files/keep-out", Value::Null);
        assert_eq!(before.status, 200);
        assert_eq!(before.body["available"], json!(true));
        assert_eq!(before.body["paths"].as_array().unwrap().len(), 0);

        let added = request(
            "POST",
            "/api/local-files/keep-out",
            json!({ "path": home.shown("Documents/Private") }),
        );
        assert_eq!(added.status, 200, "{:?}", added.body);
        let stored = added.body["paths"]
            .as_array()
            .unwrap()
            .first()
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        assert!(!stored.starts_with(r"\\?\"), "{stored}");

        let mut attachments = Vec::new();
        let mut notes = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };
        let blocked = tool(
            &store,
            "thread",
            true,
            "read plan.txt",
            "local_files_read",
            &json!({ "path": home.shown("Documents/Private/plan.txt") }),
            &mut files,
        );
        assert!(blocked.is_error);
        assert!(
            blocked.content.contains("keeps Nod out"),
            "{}",
            blocked.content
        );

        let again = request(
            "POST",
            "/api/local-files/keep-out",
            json!({ "path": home.shown("Documents/Private") }),
        );
        assert_eq!(again.body["paths"].as_array().unwrap().len(), 1);

        let outside = request(
            "POST",
            "/api/local-files/keep-out",
            json!({ "path": home.shown("other") }),
        );
        assert_eq!(outside.status, 400, "{:?}", outside.body);
        assert!(
            outside.body["error"]
                .as_str()
                .unwrap()
                .contains("Only a folder")
        );

        let file = request(
            "POST",
            "/api/local-files/keep-out",
            json!({ "path": home.shown("Documents/notes.md") }),
        );
        assert_eq!(file.status, 400, "{:?}", file.body);
        assert!(file.body["error"].as_str().unwrap().contains("not a file"));

        let mut kept_query = HashMap::new();
        kept_query.insert("path".to_string(), home.shown("Documents/Private"));
        let kept = dispatch(&Ctx {
            method: "GET",
            path: "/api/local-files",
            query: &kept_query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        });
        assert_eq!(kept.status, 403, "{:?}", kept.body);
        assert!(kept.body["error"].as_str().unwrap().contains("kept out"));

        let mut docs_query = HashMap::new();
        docs_query.insert("path".to_string(), home.shown("Documents"));
        let docs = dispatch(&Ctx {
            method: "GET",
            path: "/api/local-files",
            query: &docs_query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: crate::api::OWNER,
        });
        assert_eq!(docs.status, 200, "{:?}", docs.body);
        assert!(
            !docs.body["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == json!("Private"))
        );
        assert!(
            docs.body["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == json!("notes.md"))
        );

        let removed = request(
            "DELETE",
            "/api/local-files/keep-out",
            json!({ "path": stored }),
        );
        assert_eq!(removed.status, 200);
        assert_eq!(removed.body["paths"].as_array().unwrap().len(), 0);

        drop(restore);
    }

    #[test]
    fn imports_supported_named_files_into_attachments() {
        use crate::api::seed as seed_all;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::write(home.shown("Documents/report.csv"), b"a,b\n1,2\n").unwrap();
        fs::write(home.shown("Documents/page.html"), "<html></html>").unwrap();
        fs::write(home.shown("Documents/photo.jpg"), [0xff, 0xd8, 0xff, 0xe0]).unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Store::open_at(home.base.join("data")).unwrap();
        seed_all(&store);
        let mut attachments: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };

        let imported = tool(
            &store,
            "thread-a",
            true,
            "copy report.csv here",
            "local_files_import",
            &json!({ "path": home.shown("Documents/report.csv") }),
            &mut files,
        );
        assert!(!imported.is_error, "{}", imported.content);
        assert_eq!(files.attachments.len(), 1);
        assert_eq!(*files.imports, 1);
        assert_eq!(files.notes.len(), 1);
        let artifact = files.attachments[0].clone();
        let id = artifact["id"].as_str().unwrap();
        assert_eq!(artifact["name"], json!("report.csv"));
        assert_eq!(artifact["mimeType"], json!("text/csv"));
        assert_eq!(artifact["size"], json!(8));
        assert_eq!(store.get_blob(id).unwrap(), b"a,b\n1,2\n");
        let row = store.get("artifacts", id).unwrap();
        assert_eq!(row["threadId"], json!("thread-a"));

        let unnamed = tool(
            &store,
            "thread-a",
            true,
            "copy the report here",
            "local_files_import",
            &json!({ "path": home.shown("Documents/report.csv") }),
            &mut files,
        );
        assert!(unnamed.is_error);
        assert!(unnamed.content.contains("Approval required"));
        assert_eq!(files.attachments.len(), 1);

        let html = tool(
            &store,
            "thread-a",
            true,
            "copy page.html here",
            "local_files_import",
            &json!({ "path": home.shown("Documents/page.html") }),
            &mut files,
        );
        assert!(html.is_error);
        assert!(html.content.contains("not this file type"));

        for _ in 0..2 {
            let photo = tool(
                &store,
                "thread-a",
                true,
                "copy photo.jpg here",
                "local_files_import",
                &json!({ "path": home.shown("Documents/photo.jpg") }),
                &mut files,
            );
            assert!(!photo.is_error, "{}", photo.content);
        }
        assert_eq!(files.attachments.len(), 3);
        assert_eq!(*files.imports, 3);

        let capped = tool(
            &store,
            "thread-a",
            true,
            "copy photo.jpg here",
            "local_files_import",
            &json!({ "path": home.shown("Documents/photo.jpg") }),
            &mut files,
        );
        assert!(capped.is_error);
        assert!(capped.content.contains("at most 3"));

        drop(restore);
    }

    #[test]
    fn regular_open_does_not_follow_links() {
        let base = std::env::temp_dir().join(format!("nod-open-{}", uuid()));
        fs::create_dir_all(&base).unwrap();
        let target = base.join("target.txt");
        fs::write(&target, "secret").unwrap();
        let link = base.join("link.txt");

        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, &link);

        if made.is_err() {
            let _ = fs::remove_dir_all(&base);
            return;
        }

        let ws_root = confined::workspace_root(crate::api::OWNER, "local-files", &base).unwrap();
        assert_eq!(
            ws_root.read_bytes("link.txt", 1024).unwrap_err(),
            WorkspaceError::SymlinkOrReparseRejected
        );

        let store = Store::open_in_memory().unwrap();
        assert!(copy_file(&store, "thread", &link).is_err());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn keep_out_tool_requires_the_owner_words_and_a_named_folder() {
        use crate::api::{OWNER, seed as seed_all};

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::create_dir_all(home.home.join("Documents").join("Taxes")).unwrap();
        fs::write(home.shown("Documents/Taxes/a.txt"), "taxes").unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Store::open_at(home.base.join("data")).unwrap();
        seed_all(&store);
        let mut attachments = Vec::new();
        let mut notes = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };
        let taxes = json!({ "path": home.shown("Documents/Taxes") });

        let vague = tool(
            &store,
            "thread",
            true,
            "Read my Taxes folder.",
            "local_files_keep_out",
            &taxes,
            &mut files,
        );
        assert!(vague.is_error);
        assert!(vague.content.contains("Confirm with the owner"));
        assert!(kept_out_paths(&store, OWNER).is_empty());

        let unnamed = tool(
            &store,
            "thread",
            true,
            "Never touch the Private folder.",
            "local_files_keep_out",
            &taxes,
            &mut files,
        );
        assert!(unnamed.is_error);
        assert!(unnamed.content.contains("name the folder"));

        let added = tool(
            &store,
            "thread",
            true,
            "Please never touch my Taxes folder.",
            "local_files_keep_out",
            &taxes,
            &mut files,
        );
        assert!(!added.is_error, "{}", added.content);
        assert_eq!(kept_out_paths(&store, OWNER).len(), 1);
        assert_eq!(files.notes.len(), 1);

        let again = tool(
            &store,
            "thread",
            true,
            "Never touch my Taxes folder.",
            "local_files_keep_out",
            &taxes,
            &mut files,
        );
        assert!(!again.is_error, "{}", again.content);
        assert_eq!(kept_out_paths(&store, OWNER).len(), 1);

        let read = tool(
            &store,
            "thread",
            true,
            "Read a.txt.",
            "local_files_read",
            &json!({ "path": home.shown("Documents/Taxes/a.txt") }),
            &mut files,
        );
        assert!(read.is_error);
        assert!(read.content.contains("keeps Nod out"), "{}", read.content);

        let scheduled = tool(
            &store,
            "thread",
            false,
            "Please never touch my Taxes folder.",
            "local_files_keep_out",
            &taxes,
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));

        let full: Vec<String> = (0..KEEP_OUT_LIMIT)
            .map(|index| format!("C:/keep/{index}"))
            .collect();
        store.set_setting(&keep_out_key(OWNER), &json!(full));
        let capped = tool(
            &store,
            "thread",
            true,
            "Never touch Taxes.",
            "local_files_keep_out",
            &taxes,
            &mut files,
        );
        assert!(capped.is_error);
        assert!(capped.content.contains("at most 100"));

        drop(restore);
    }

    #[test]
    fn move_file_stays_inside_and_never_overwrites() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }
        fs::write(home.shown("Documents/invoice.txt"), "invoice total 42").unwrap();
        fs::write(home.shown("Documents/taken.txt"), "source").unwrap();
        fs::write(home.shown("Desktop/taken.txt"), "existing").unwrap();
        fs::write(home.shown("Documents/plan.txt"), "plan").unwrap();
        fs::write(home.shown("Documents/secret.txt"), "secret").unwrap();
        fs::write(home.shown("Documents/same.txt"), "same").unwrap();
        fs::write(home.shown("Documents/onto.txt"), "onto").unwrap();
        fs::write(home.shown("Documents/notes.md"), "notes").unwrap();
        fs::write(home.shown("other/out.txt"), "outside").unwrap();
        fs::create_dir_all(home.home.join("Documents").join("Reports")).unwrap();
        fs::create_dir_all(home.home.join("Documents").join(".hidden")).unwrap();

        let store = Store::open_at(home.base.join("data")).unwrap();
        store.set_setting(
            &keep_out_key(crate::api::OWNER),
            &json!([shown_path(
                &home
                    .home
                    .join("Documents")
                    .join("private")
                    .canonicalize()
                    .unwrap()
            )]),
        );
        let moved = move_file(
            &store,
            &home.shown("Documents/invoice.txt"),
            &home.shown("Documents/Reports"),
        )
        .unwrap();
        assert_eq!(moved["ok"], json!(true));
        assert_eq!(moved["moved"], json!("invoice.txt"));
        assert!(!home.home.join("Documents/invoice.txt").exists());
        assert_eq!(
            fs::read_to_string(home.home.join("Documents/Reports/invoice.txt")).unwrap(),
            "invoice total 42"
        );

        let taken = move_file(
            &store,
            &home.shown("Documents/taken.txt"),
            &home.shown("Desktop"),
        )
        .unwrap_err();
        assert!(taken.contains("already a file"), "{taken}");
        assert!(home.home.join("Documents/taken.txt").exists());

        let folder = move_file(
            &store,
            &home.shown("Documents/Reports"),
            &home.shown("Desktop"),
        )
        .unwrap_err();
        assert!(folder.contains("not folders"), "{folder}");

        let outside =
            move_file(&store, &home.shown("other/out.txt"), &home.shown("Desktop")).unwrap_err();
        assert!(outside.contains("outside"), "{outside}");

        let kept = move_file(
            &store,
            &home.shown("Documents/plan.txt"),
            &home.shown("Documents/private"),
        )
        .unwrap_err();
        assert!(kept.contains("keeps Nod out"), "{kept}");

        let hidden = move_file(
            &store,
            &home.shown("Documents/secret.txt"),
            &home.shown("Documents/.hidden"),
        )
        .unwrap_err();
        assert!(hidden.contains("sensitive"), "{hidden}");

        let same = move_file(
            &store,
            &home.shown("Documents/same.txt"),
            &home.shown("Documents"),
        )
        .unwrap_err();
        assert!(same.contains("already in that folder"), "{same}");

        let onto = move_file(
            &store,
            &home.shown("Documents/onto.txt"),
            &home.shown("Documents/notes.md"),
        )
        .unwrap_err();
        assert!(onto.contains("existing folder"), "{onto}");
        drop(restore);
    }

    #[test]
    fn moving_from_chat_needs_the_card_and_rechecks_policy() {
        use crate::api::{Ctx, OWNER, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::write(home.shown("Documents/plan.txt"), "plan").unwrap();
        fs::create_dir_all(home.home.join("Documents").join("Reports")).unwrap();
        fs::write(home.shown("Documents/song.txt"), "song").unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let mut attachments: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };

        let pending = tool(
            &store,
            "thread-move",
            true,
            "tidy my desk",
            "local_files_move",
            &json!({
                "path": home.shown("Documents/plan.txt"),
                "destination": home.shown("Documents/Reports")
            }),
            &mut files,
        );
        assert!(!pending.is_error, "{}", pending.content);
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(
            payload["note"]
                .as_str()
                .unwrap()
                .contains("Nothing has moved")
        );
        assert!(home.home.join("Documents/plan.txt").exists());
        assert_eq!(files.notes.len(), 0);
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();

        let mut paths = kept_out_paths(&store, OWNER);
        paths.push(shown_path(
            &home.home.join("Documents/Reports").canonicalize().unwrap(),
        ));
        store.set_setting(&keep_out_key(OWNER), &json!(paths));

        let forbidden = tool(
            &store,
            "thread-move",
            true,
            "don't move plan.txt to Reports",
            "local_files_move",
            &json!({
                "path": home.shown("Documents/plan.txt"),
                "destination": home.shown("Documents/Reports")
            }),
            &mut files,
        );
        assert!(forbidden.is_error);
        assert!(forbidden.content.contains("asked not to move"));

        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decision = dispatch(&Ctx {
            method: "POST",
            path: &decision_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(decision.status, 200, "{:?}", decision.body);
        assert_eq!(decision.body["status"], "failed");
        assert!(
            decision.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("keeps Nod out"),
            "{}",
            decision.body
        );
        assert!(home.home.join("Documents/plan.txt").exists());
        assert!(!home.home.join("Documents/Reports/plan.txt").exists());

        let covered = tool(
            &store,
            "thread-move",
            true,
            "move song.txt to Downloads",
            "local_files_move",
            &json!({
                "path": home.shown("Documents/song.txt"),
                "destination": home.shown("Downloads")
            }),
            &mut files,
        );
        assert!(!covered.is_error, "{}", covered.content);
        assert!(home.home.join("Downloads/song.txt").exists());
        assert_eq!(files.notes.len(), 1);

        let scheduled = tool(
            &store,
            "thread-move",
            false,
            "move song.txt to Documents",
            "local_files_move",
            &json!({
                "path": home.shown("Downloads/song.txt"),
                "destination": home.shown("Documents")
            }),
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));

        drop(restore);
    }

    #[test]
    fn trash_keeps_files_restorable_and_refuses_overwrite() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }
        fs::write(home.shown("Documents/report.txt"), "quarterly report").unwrap();
        fs::write(home.shown("Documents/private/a.txt"), "private").unwrap();
        fs::write(home.shown("Documents/.hidden.txt"), "hidden").unwrap();
        fs::write(home.shown("other/out.txt"), "outside").unwrap();
        fs::create_dir_all(home.home.join("Documents").join("Reports")).unwrap();

        let store = Store::open_at(home.base.join("data")).unwrap();
        store.set_setting(
            &keep_out_key(crate::api::OWNER),
            &json!([shown_path(
                &home
                    .home
                    .join("Documents")
                    .join("private")
                    .canonicalize()
                    .unwrap()
            )]),
        );

        let trashed = trash_file(&store, &home.shown("Documents/report.txt")).unwrap();
        assert_eq!(trashed["ok"], json!(true));
        assert_eq!(trashed["trashed"], json!("report.txt"));
        assert_eq!(trashed["folder"], json!("Documents"));
        let id = trashed["id"].as_str().unwrap().to_string();
        assert!(valid_trash_id(&id));
        assert!(!home.home.join("Documents/report.txt").exists());

        let entry = store.directory.join("trash").join(&id).join("report.txt");
        assert_eq!(fs::read_to_string(&entry).unwrap(), "quarterly report");

        let items = trash_list(&store);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], json!(id));
        assert_eq!(items[0]["name"], json!("report.txt"));
        assert_eq!(items[0]["folder"], json!("Documents"));
        assert_eq!(
            items[0]["path"],
            json!(shown_path(
                &home.home.join("Documents").canonicalize().unwrap()
            ))
        );
        assert_eq!(items[0]["size"], json!(16));
        assert!(items[0].get("originalFolder").is_none());

        let restored = restore_trashed(&store, &id).unwrap();
        assert_eq!(restored["ok"], json!(true));
        assert_eq!(restored["restored"], json!("report.txt"));
        assert_eq!(
            PathBuf::from(restored["path"].as_str().unwrap())
                .canonicalize()
                .unwrap(),
            home.home
                .join("Documents/report.txt")
                .canonicalize()
                .unwrap()
        );
        assert_eq!(
            fs::read_to_string(home.home.join("Documents/report.txt")).unwrap(),
            "quarterly report"
        );
        assert!(trash_list(&store).is_empty());

        let again = trash_file(&store, &home.shown("Documents/report.txt")).unwrap();
        let second = again["id"].as_str().unwrap().to_string();
        fs::write(home.shown("Documents/report.txt"), "new report").unwrap();
        let conflict = restore_trashed(&store, &second).unwrap_err();
        assert_eq!(conflict.0, 409);
        assert!(
            conflict.1.contains("already a file named"),
            "{}",
            conflict.1
        );
        assert_eq!(
            fs::read_to_string(home.home.join("Documents/report.txt")).unwrap(),
            "new report"
        );
        assert_eq!(trash_list(&store).len(), 1);
        assert!(
            store
                .directory
                .join("trash")
                .join(&second)
                .join("report.txt")
                .is_file()
        );

        let erased = erase_trashed(&store, &second).unwrap();
        assert_eq!(erased["ok"], json!(true));
        assert_eq!(erased["deleted"], json!("report.txt"));
        assert!(!store.directory.join("trash").join(&second).exists());
        assert!(trash_list(&store).is_empty());
        let gone = erase_trashed(&store, &second).unwrap_err();
        assert_eq!(gone.0, 404);

        let folder = trash_file(&store, &home.shown("Documents/Reports")).unwrap_err();
        assert!(folder.contains("not folders"), "{folder}");

        let outside = trash_file(&store, &home.shown("other/out.txt")).unwrap_err();
        assert!(outside.contains("outside"), "{outside}");
        assert!(home.home.join("other/out.txt").exists());

        let kept = trash_file(&store, &home.shown("Documents/private/a.txt")).unwrap_err();
        assert!(kept.contains("keeps Nod out"), "{kept}");
        assert!(home.home.join("Documents/private/a.txt").exists());

        let hidden = trash_file(&store, &home.shown("Documents/.hidden.txt")).unwrap_err();
        assert!(hidden.contains("sensitive"), "{hidden}");
        assert!(home.home.join("Documents/.hidden.txt").exists());

        let missing = trash_file(&store, &home.shown("Documents/missing.txt")).unwrap_err();
        assert!(missing.contains("no longer exists"), "{missing}");

        let malformed = trash_approved(&store, &json!({}));
        assert_eq!(malformed["ok"], json!(false));
        assert!(malformed["error"].as_str().unwrap().contains("Name a file"));

        drop(restore);
    }

    #[test]
    fn trashing_from_chat_needs_the_card_and_rechecks_policy() {
        use crate::api::{Ctx, OWNER, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::write(home.shown("Documents/plan.txt"), "plan").unwrap();
        fs::write(home.shown("Documents/report.txt"), "report").unwrap();
        fs::write(home.shown("Downloads/song.txt"), "song").unwrap();
        fs::write(home.shown("Downloads/reject.txt"), "reject").unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let mut attachments: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };

        let forbidden = tool(
            &store,
            "thread-trash",
            true,
            "Don't delete report.txt.",
            "local_files_trash",
            &json!({ "path": home.shown("Documents/report.txt") }),
            &mut files,
        );
        assert!(forbidden.is_error);
        assert!(forbidden.content.contains("asked not to trash"));
        assert!(home.home.join("Documents/report.txt").exists());

        let pending = tool(
            &store,
            "thread-trash",
            true,
            "What does plan.txt say?",
            "local_files_trash",
            &json!({ "path": home.shown("Documents/plan.txt") }),
            &mut files,
        );
        assert!(!pending.is_error, "{}", pending.content);
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(
            payload["note"]
                .as_str()
                .unwrap()
                .contains("Nothing has been trashed")
        );
        assert!(home.home.join("Documents/plan.txt").exists());
        assert_eq!(files.notes.len(), 0);
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();

        let mut paths = kept_out_paths(&store, OWNER);
        paths.push(shown_path(
            &home.home.join("Documents").canonicalize().unwrap(),
        ));
        store.set_setting(&keep_out_key(OWNER), &json!(paths));

        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decision = dispatch(&Ctx {
            method: "POST",
            path: &decision_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(decision.status, 200, "{:?}", decision.body);
        assert_eq!(decision.body["status"], "failed");
        assert!(
            decision.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("keeps Nod out"),
            "{}",
            decision.body
        );
        assert!(home.home.join("Documents/plan.txt").exists());
        assert!(trash_list(&store).is_empty());

        let denied = tool(
            &store,
            "thread-trash",
            true,
            "Look at reject.txt.",
            "local_files_trash",
            &json!({ "path": home.shown("Downloads/reject.txt") }),
            &mut files,
        );
        assert!(!denied.is_error, "{}", denied.content);
        let denied_payload: Value = serde_json::from_str(&denied.content).unwrap();
        assert_eq!(denied_payload["status"], "approval_required");
        let denied_id = denied_payload["approvalId"].as_str().unwrap().to_string();
        let deny_path = format!("/api/approvals/{denied_id}/decision");
        let denied = dispatch(&Ctx {
            method: "POST",
            path: &deny_path,
            query: &HashMap::new(),
            body: json!({ "decision": "deny", "reason": "keep it" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(denied.status, 200);
        assert_eq!(denied.body["status"], "denied");
        assert_eq!(denied.body["reason"], "keep it");
        assert!(home.home.join("Downloads/reject.txt").exists());

        fs::write(home.shown("Downloads/contacts.csv"), "name\nA\nA\n").unwrap();
        for (prompt, name) in [
            ("Please trash song.txt.", "song.txt"),
            ("remove duplicates from contacts.csv", "contacts.csv"),
        ] {
            let asked = tool(
                &store,
                "thread-trash",
                true,
                prompt,
                "local_files_trash",
                &json!({ "path": home.shown(&format!("Downloads/{name}")) }),
                &mut files,
            );
            assert!(!asked.is_error, "{}", asked.content);
            let asked: Value = serde_json::from_str(&asked.content).unwrap();
            assert_eq!(asked["status"], "approval_required", "{prompt}");
            assert!(home.home.join("Downloads").join(name).exists(), "{prompt}");
        }
        assert_eq!(files.notes.len(), 0);
        assert!(trash_list(&store).is_empty());

        let scheduled = tool(
            &store,
            "thread-trash",
            false,
            "Please trash report.txt.",
            "local_files_trash",
            &json!({ "path": home.shown("Documents/report.txt") }),
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));
        assert!(home.home.join("Documents/report.txt").exists());

        drop(restore);
    }

    #[test]
    fn trash_routes_work_while_local_files_are_off() {
        use crate::api::{Ctx, OWNER, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::write(home.shown("Documents/route.txt"), "route").unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        store.set_setting("preferences", &json!({ "localFilesEnabled": false }));
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let query = HashMap::new();

        let trashed = trash_file(&store, &home.shown("Documents/route.txt")).unwrap();
        let id = trashed["id"].as_str().unwrap().to_string();

        let listed = dispatch(&Ctx {
            method: "GET",
            path: "/api/local-files/trash",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(listed.status, 200, "{:?}", listed.body);
        assert_eq!(listed.body["items"].as_array().unwrap().len(), 1);
        assert_eq!(listed.body["items"][0]["name"], json!("route.txt"));

        let malformed = dispatch(&Ctx {
            method: "GET",
            path: "/api/local-files/trash/nope/restore",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(malformed.status, 404);

        let missing_path = format!("/api/local-files/trash/{}", uuid());
        let missing = dispatch(&Ctx {
            method: "DELETE",
            path: &missing_path,
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(missing.status, 404);

        let closed = dispatch(&Ctx {
            method: "GET",
            path: "/api/local-files",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(closed.status, 403);
        assert_eq!(closed.body["status"], json!("disabled"));

        let restore_path = format!("/api/local-files/trash/{id}/restore");
        let restored = dispatch(&Ctx {
            method: "POST",
            path: &restore_path,
            query: &query,
            body: json!({}),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(restored.status, 200, "{:?}", restored.body);
        assert_eq!(restored.body["restored"], json!("route.txt"));
        assert!(home.home.join("Documents/route.txt").exists());

        let trashed = trash_file(&store, &home.shown("Documents/route.txt")).unwrap();
        let second = trashed["id"].as_str().unwrap().to_string();
        let erase_path = format!("/api/local-files/trash/{second}");
        let erased = dispatch(&Ctx {
            method: "DELETE",
            path: &erase_path,
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(erased.status, 200, "{:?}", erased.body);
        assert_eq!(erased.body["deleted"], json!("route.txt"));
        assert!(!home.home.join("Documents/route.txt").exists());

        drop(restore);
    }

    #[test]
    fn restore_rechecks_the_keep_out_list() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::write(home.shown("Documents/plan.txt"), "plan").unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Store::open_at(home.base.join("data")).unwrap();
        let trashed = trash_file(&store, &home.shown("Documents/plan.txt")).unwrap();
        let id = trashed["id"].as_str().unwrap().to_string();
        let documents = shown_path(&home.home.join("Documents").canonicalize().unwrap());
        store.set_setting(&keep_out_key(crate::api::OWNER), &json!([documents]));

        let kept = restore_trashed(&store, &id).unwrap_err();
        assert_eq!(kept.0, 409);
        assert!(kept.1.contains("keeps Nod out"), "{}", kept.1);
        assert!(!home.home.join("Documents/plan.txt").exists());
        assert_eq!(trash_list(&store).len(), 1);

        store.set_setting(&keep_out_key(crate::api::OWNER), &json!([]));
        let restored = restore_trashed(&store, &id).unwrap();
        assert_eq!(restored["restored"], json!("plan.txt"));
        assert_eq!(
            fs::read_to_string(home.home.join("Documents/plan.txt")).unwrap(),
            "plan"
        );

        drop(restore);
    }

    #[test]
    fn trash_stops_at_the_cap() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::write(home.shown("Documents/extra.txt"), "extra").unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Store::open_at(home.base.join("data")).unwrap();
        for _ in 0..TRASH_LIMIT {
            let id = uuid();
            store
                .put(
                    "trash",
                    &id,
                    &json!({
                        "id": id,
                        "name": format!("{id}.txt"),
                        "folder": "Documents",
                        "originalFolder": home.shown("Documents"),
                        "size": 1,
                        "trashedAt": iso_now(),
                        "status": "pending"
                    }),
                )
                .unwrap();
        }

        let full = trash_file(&store, &home.shown("Documents/extra.txt")).unwrap_err();
        assert!(full.contains("at most 200"), "{full}");
        assert!(home.home.join("Documents/extra.txt").exists());

        drop(restore);
    }

    fn attach_artifact(store: &Store, thread: &str, name: &str, bytes: &[u8]) -> String {
        let id = store.put_blob(bytes).unwrap();
        let artifact = json!({
            "id": id,
            "name": name,
            "mimeType": "application/octet-stream",
            "size": bytes.len(),
            "url": format!("/api/artifacts/{id}")
        });
        store.put("artifacts", &id, &artifact).unwrap();
        let message_id = uuid();
        store
            .put(
                "messages",
                &message_id,
                &json!({
                    "id": message_id,
                    "threadId": thread,
                    "role": "user",
                    "text": "",
                    "attachments": [artifact],
                    "createdAt": iso_now()
                }),
            )
            .unwrap();
        id
    }

    #[test]
    fn export_copies_attached_files_without_overwriting() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }
        fs::create_dir_all(home.home.join("Downloads").join("Exports")).unwrap();
        fs::create_dir_all(home.home.join("Downloads").join("SaveHere")).unwrap();
        fs::create_dir_all(home.home.join("Downloads").join("private")).unwrap();
        fs::create_dir_all(home.home.join("Downloads").join(".hidden")).unwrap();

        let store = Store::open_at(home.base.join("data")).unwrap();
        let source = attach_artifact(&store, "thread-export", "report.pdf", b"report-bytes");
        let artifact = store.get("artifacts", &source).unwrap();

        let plan = plan_export(&store, &artifact, &home.shown("Downloads/report.pdf")).unwrap();
        assert_eq!(plan.source_name, "report.pdf");
        assert_eq!(plan.name, "report.pdf");
        assert!(!plan.target.exists());
        let saved = perform_export(&plan).unwrap();
        assert_eq!(saved["ok"], json!(true));
        assert_eq!(saved["saved"], json!("report.pdf"));
        assert_eq!(
            fs::read(home.home.join("Downloads/report.pdf")).unwrap(),
            b"report-bytes"
        );
        assert_eq!(store.get_blob(&source).unwrap(), b"report-bytes");

        fs::write(home.home.join("Downloads/report.pdf"), "keep me").unwrap();
        let taken =
            plan_export(&store, &artifact, &home.shown("Downloads/report.pdf")).unwrap_err();
        assert!(taken.contains("already a file"), "{taken}");
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/report.pdf")).unwrap(),
            "keep me"
        );

        let renamed =
            plan_export(&store, &artifact, &home.shown("Downloads/Exports/copy.pdf")).unwrap();
        assert_eq!(renamed.name, "copy.pdf");
        perform_export(&renamed).unwrap();
        assert_eq!(
            fs::read(home.home.join("Downloads/Exports/copy.pdf")).unwrap(),
            b"report-bytes"
        );

        let into_folder =
            plan_export(&store, &artifact, &home.shown("Downloads/SaveHere")).unwrap();
        assert_eq!(into_folder.name, "report.pdf");
        perform_export(&into_folder).unwrap();
        assert!(home.home.join("Downloads/SaveHere/report.pdf").is_file());

        let outside = plan_export(&store, &artifact, &home.shown("other/out.pdf")).unwrap_err();
        assert!(outside.contains("outside"), "{outside}");

        store.set_setting(
            &keep_out_key(crate::api::OWNER),
            &json!([shown_path(
                &home
                    .home
                    .join("Downloads")
                    .join("private")
                    .canonicalize()
                    .unwrap()
            )]),
        );
        let kept = plan_export(
            &store,
            &artifact,
            &home.shown("Downloads/private/report.pdf"),
        )
        .unwrap_err();
        assert!(kept.contains("keeps Nod out"), "{kept}");
        store.set_setting(&keep_out_key(crate::api::OWNER), &json!([]));

        let hidden_folder = plan_export(
            &store,
            &artifact,
            &home.shown("Downloads/.hidden/report.pdf"),
        )
        .unwrap_err();
        assert!(hidden_folder.contains("sensitive"), "{hidden_folder}");

        let hidden_file =
            plan_export(&store, &artifact, &home.shown("Downloads/.report")).unwrap_err();
        assert!(hidden_file.contains("sensitive"), "{hidden_file}");

        let secret = plan_export(&store, &artifact, &home.shown("Downloads/.env")).unwrap_err();
        assert!(secret.contains("sensitive"), "{secret}");

        let program =
            plan_export(&store, &artifact, &home.shown("Downloads/report.bat")).unwrap_err();
        assert!(program.contains("executable files or scripts"), "{program}");

        let installer = attach_artifact(&store, "thread-export", "setup.exe", b"setup");
        let installer_artifact = store.get("artifacts", &installer).unwrap();
        let source_program = plan_export(
            &store,
            &installer_artifact,
            &home.shown("Downloads/safe.txt"),
        )
        .unwrap_err();
        assert!(
            source_program.contains("executable files or scripts"),
            "{source_program}"
        );

        #[cfg(windows)]
        {
            let reserved =
                plan_export(&store, &artifact, &home.shown("Downloads/CON.txt")).unwrap_err();
            assert!(reserved.contains("not valid on Windows"), "{reserved}");
        }

        let missing_folder = plan_export(
            &store,
            &artifact,
            &home.shown("Downloads/Missing/report.pdf"),
        )
        .unwrap_err();
        assert!(
            missing_folder.contains("no longer exists"),
            "{missing_folder}"
        );

        let mut damaged = store.get("artifacts", &source).unwrap();
        damaged["size"] = json!(1);
        store.put("artifacts", &source, &damaged).unwrap();
        let changed =
            plan_export(&store, &damaged, &home.shown("Downloads/other.pdf")).unwrap_err();
        assert!(
            changed.contains("changed while Nod was opening"),
            "{changed}"
        );

        let missing = export_approved(&store, &json!({}));
        assert_eq!(missing["ok"], json!(false));
        assert!(missing["error"].as_str().unwrap().contains("incomplete"));

        drop(restore);
    }

    #[test]
    fn exporting_from_chat_needs_the_card_and_rechecks_policy() {
        use crate::api::{Ctx, OWNER, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::create_dir_all(home.home.join("Downloads").join("Nested")).unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        attach_artifact(&store, "thread-export-chat", "report.pdf", b"chat-report");
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let mut attachments: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };

        let pending = tool(
            &store,
            "thread-export-chat",
            true,
            "Put that file in Downloads.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/from-chat.txt")
            }),
            &mut files,
        );
        assert!(!pending.is_error, "{}", pending.content);
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(
            payload["note"]
                .as_str()
                .unwrap()
                .contains("Nothing has been saved")
        );
        assert!(!home.home.join("Downloads/from-chat.txt").exists());
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();

        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decision = dispatch(&Ctx {
            method: "POST",
            path: &decision_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(decision.status, 200, "{:?}", decision.body);
        assert_eq!(decision.body["status"], "done");
        assert_eq!(decision.body["result"]["saved"], json!("from-chat.txt"));
        assert_eq!(
            fs::read(home.home.join("Downloads/from-chat.txt")).unwrap(),
            b"chat-report"
        );

        fs::write(home.home.join("Downloads/taken.txt"), "keep").unwrap();
        let taken = tool(
            &store,
            "thread-export-chat",
            true,
            "Save report.pdf to Downloads as taken.txt.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/taken.txt")
            }),
            &mut files,
        );
        assert!(taken.is_error);
        assert!(
            taken.content.contains("already a file"),
            "{}",
            taken.content
        );
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/taken.txt")).unwrap(),
            "keep"
        );

        store.set_setting("preferences", &json!({ "localFilesEnabled": false }));
        let closed = tool(
            &store,
            "thread-export-chat",
            true,
            "Save report.pdf to Downloads as closed.txt.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/closed.txt")
            }),
            &mut files,
        );
        assert!(closed.is_error);
        assert!(closed.content.contains("Local files are off"));
        store.set_setting("preferences", &json!({ "localFilesEnabled": true }));

        let switch_pending = tool(
            &store,
            "thread-export-chat",
            true,
            "Put that file in Downloads.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/switch.txt")
            }),
            &mut files,
        );
        assert!(!switch_pending.is_error, "{}", switch_pending.content);
        let switch_payload: Value = serde_json::from_str(&switch_pending.content).unwrap();
        let switch_id = switch_payload["approvalId"].as_str().unwrap().to_string();
        store.set_setting("preferences", &json!({ "localFilesEnabled": false }));
        let switch_path = format!("/api/approvals/{switch_id}/decision");
        let switched = dispatch(&Ctx {
            method: "POST",
            path: &switch_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(switched.status, 200);
        assert_eq!(switched.body["status"], "failed");
        assert!(
            switched.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("turned off or unavailable")
        );
        assert!(!home.home.join("Downloads/switch.txt").exists());
        store.set_setting("preferences", &json!({ "localFilesEnabled": true }));

        let blocked_pending = tool(
            &store,
            "thread-export-chat",
            true,
            "Put that file in Downloads.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/blocked.txt")
            }),
            &mut files,
        );
        assert!(!blocked_pending.is_error, "{}", blocked_pending.content);
        let blocked_payload: Value = serde_json::from_str(&blocked_pending.content).unwrap();
        let blocked_id = blocked_payload["approvalId"].as_str().unwrap().to_string();
        let mut paths = kept_out_paths(&store, OWNER);
        paths.push(shown_path(
            &home.home.join("Downloads").canonicalize().unwrap(),
        ));
        store.set_setting(&keep_out_key(OWNER), &json!(paths));
        let blocked_path = format!("/api/approvals/{blocked_id}/decision");
        let blocked = dispatch(&Ctx {
            method: "POST",
            path: &blocked_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(blocked.status, 200);
        assert_eq!(blocked.body["status"], "failed");
        assert!(
            blocked.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("keeps Nod out")
        );
        assert!(!home.home.join("Downloads/blocked.txt").exists());
        store.set_setting(&keep_out_key(OWNER), &json!([]));
        *files.exports = 0;

        let forbidden = tool(
            &store,
            "thread-export-chat",
            true,
            "Don't save report.pdf to Downloads as nope.txt.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/nope.txt")
            }),
            &mut files,
        );
        assert!(forbidden.is_error);
        assert!(forbidden.content.contains("asked not to save"));
        assert!(!home.home.join("Downloads/nope.txt").exists());

        let direct = tool(
            &store,
            "thread-export-chat",
            true,
            "Save report.pdf to Downloads as direct.txt.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/direct.txt")
            }),
            &mut files,
        );
        assert!(!direct.is_error, "{}", direct.content);
        assert_eq!(
            fs::read(home.home.join("Downloads/direct.txt")).unwrap(),
            b"chat-report"
        );
        assert_eq!(files.notes.len(), 1);

        let scheduled = tool(
            &store,
            "thread-export-chat",
            false,
            "Save report.pdf to Downloads as later.txt.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/later.txt")
            }),
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));
        assert!(!home.home.join("Downloads/later.txt").exists());

        let after_pending = tool(
            &store,
            "thread-export-chat",
            true,
            "Put that file in Downloads.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/after.txt")
            }),
            &mut files,
        );
        assert!(!after_pending.is_error, "{}", after_pending.content);
        let after_payload: Value = serde_json::from_str(&after_pending.content).unwrap();
        let after_id = after_payload["approvalId"].as_str().unwrap().to_string();
        fs::write(home.home.join("Downloads/after.txt"), "manual").unwrap();
        let after_path = format!("/api/approvals/{after_id}/decision");
        let after = dispatch(&Ctx {
            method: "POST",
            path: &after_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(after.status, 200);
        assert_eq!(after.body["status"], "failed");
        assert!(
            after.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("already a file")
        );
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/after.txt")).unwrap(),
            "manual"
        );

        let other = tool(
            &store,
            "thread-other",
            true,
            "Save report.pdf to Downloads as other.txt.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/other.txt")
            }),
            &mut files,
        );
        assert!(other.is_error);
        assert!(other.content.contains("not attached to this chat"));

        *files.exports = EXPORT_LIMIT;
        let capped = tool(
            &store,
            "thread-export-chat",
            true,
            "Save report.pdf to Downloads as capped.txt.",
            "local_files_export",
            &json!({
                "name": "report.pdf",
                "path": home.shown("Downloads/capped.txt")
            }),
            &mut files,
        );
        assert!(capped.is_error);
        assert!(capped.content.contains("at most 3"));
        assert!(!home.home.join("Downloads/capped.txt").exists());

        drop(restore);
    }

    #[test]
    fn export_approval_rechecks_the_source_hash() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Store::open_at(home.base.join("data")).unwrap();
        let source = attach_artifact(&store, "thread-export-approval", "plan.txt", b"plan");
        let artifact = store.get("artifacts", &source).unwrap();
        let plan = plan_export(&store, &artifact, &home.shown("Downloads/plan.txt")).unwrap();
        let target = shown_path(&plan.target);
        let action = json!({
            "artifactId": source,
            "threadId": "thread-export-approval",
            "path": target,
            "name": "plan.txt",
            "sourceName": "plan.txt",
            "size": 4,
            "sha256": "0".repeat(64)
        });

        let changed = export_approved(&store, &action);
        assert_eq!(changed["ok"], json!(false));
        assert!(
            changed["error"]
                .as_str()
                .unwrap()
                .contains("changed after this save was checked")
        );
        assert!(!home.home.join("Downloads/plan.txt").exists());

        let mut wrong_thread = action.clone();
        wrong_thread["sha256"] = json!(sha256_hex(&plan.bytes));
        wrong_thread["threadId"] = json!("thread-other");
        let missing = export_approved(&store, &wrong_thread);
        assert_eq!(missing["ok"], json!(false));
        assert!(
            missing["error"]
                .as_str()
                .unwrap()
                .contains("not attached to this chat")
        );
        assert!(!home.home.join("Downloads/plan.txt").exists());

        let mut correct = action;
        correct["sha256"] = json!(sha256_hex(&plan.bytes));
        let saved = export_approved(&store, &correct);
        assert_eq!(saved["ok"], json!(true));
        assert_eq!(saved["saved"], json!("plan.txt"));
        assert_eq!(
            fs::read(home.home.join("Downloads/plan.txt")).unwrap(),
            b"plan"
        );

        drop(restore);
    }

    #[test]
    fn writing_and_editing_keep_a_trash_copy() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }
        fs::create_dir_all(home.home.join("Downloads").join("Notes")).unwrap();
        fs::create_dir_all(home.home.join("Downloads").join("MissingParent")).unwrap();
        fs::create_dir_all(home.home.join("Downloads").join(".hidden")).unwrap();

        let store = Store::open_at(home.base.join("data")).unwrap();

        let first = plan_write(&store, &home.shown("Downloads/Notes/todo.txt"), "first\n").unwrap();
        assert!(first.before.is_none());
        let saved = perform_write(&store, &first).unwrap();
        assert_eq!(saved["ok"], json!(true));
        assert_eq!(saved["written"], json!("todo.txt"));
        assert_eq!(saved["replaced"], json!(false));
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/todo.txt")).unwrap(),
            "first\n"
        );
        assert!(trash_list(&store).is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(home.home.join("Downloads/Notes/todo.txt"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0);
            fs::set_permissions(
                home.home.join("Downloads/Notes/todo.txt"),
                fs::Permissions::from_mode(0o600),
            )
            .unwrap();
        }

        let second =
            plan_write(&store, &home.shown("Downloads/Notes/todo.txt"), "second\n").unwrap();
        assert!(second.before.is_some());
        let saved = perform_write(&store, &second).unwrap();
        assert_eq!(saved["replaced"], json!(true));
        let trash_id = saved["trashId"].as_str().unwrap().to_string();
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/todo.txt")).unwrap(),
            "second\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(home.home.join("Downloads/Notes/todo.txt"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(trash_list(&store).len(), 1);
        assert_eq!(
            fs::read_to_string(
                store
                    .directory
                    .join("trash")
                    .join(&trash_id)
                    .join("todo.txt")
            )
            .unwrap(),
            "first\n"
        );

        let third = plan_write(&store, &home.shown("Downloads/Notes/todo.txt"), "third\n").unwrap();
        fs::write(home.shown("Downloads/Notes/todo.txt"), "outside\n").unwrap();
        let stale = perform_write(&store, &third).unwrap_err();
        assert!(stale.contains("changed after this write"), "{stale}");
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/todo.txt")).unwrap(),
            "outside\n"
        );
        assert_eq!(trash_list(&store).len(), 1);

        let appearance = plan_write(
            &store,
            &home.shown("Downloads/MissingParent/later.txt"),
            "later\n",
        )
        .unwrap();
        fs::write(home.shown("Downloads/MissingParent/later.txt"), "manual\n").unwrap();
        let taken = perform_write(&store, &appearance).unwrap_err();
        assert!(taken.contains("already a file"), "{taken}");
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/MissingParent/later.txt")).unwrap(),
            "manual\n"
        );

        let clear = plan_edit(
            &store,
            &home.shown("Downloads/Notes/todo.txt"),
            &[json!({ "oldText": "outside\n", "newText": "" })],
        )
        .unwrap();
        let clear_write = WritePlan {
            target: clear.target,
            name: clear.name,
            folder: clear.folder,
            text: clear.after_text,
            before: Some(clear.before),
            before_size: clear.before_size,
        };
        perform_write(&store, &clear_write).unwrap();
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/todo.txt")).unwrap(),
            ""
        );
        assert_eq!(trash_list(&store).len(), 2);

        let edit = plan_edit(
            &store,
            &home.shown("Downloads/Notes/todo.txt"),
            &[
                json!({ "oldText": "two", "newText": "three" }),
                json!({ "oldText": "four", "newText": "five" }),
            ],
        );
        assert!(edit.unwrap_err().contains("was not found"));

        fs::write(home.shown("Downloads/Notes/edit.txt"), "one two four\n").unwrap();
        let edit = plan_edit(
            &store,
            &home.shown("Downloads/Notes/edit.txt"),
            &[
                json!({ "oldText": "two", "newText": "three" }),
                json!({ "oldText": "four", "newText": "five" }),
            ],
        )
        .unwrap();
        assert_eq!(edit.after_text, "one three five\n");
        assert_eq!(edit.after_size, 15);
        assert!(edit.preview.contains("Remove:\ntwo"));
        assert!(edit.preview.contains("Add:\nthree"));
        let edit_write = WritePlan {
            target: edit.target,
            name: edit.name,
            folder: edit.folder,
            text: edit.after_text,
            before: Some(edit.before),
            before_size: edit.before_size,
        };
        perform_write(&store, &edit_write).unwrap();
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/edit.txt")).unwrap(),
            "one three five\n"
        );

        fs::write(home.shown("Downloads/Notes/dupe.txt"), "same same\n").unwrap();
        let dupe = plan_edit(
            &store,
            &home.shown("Downloads/Notes/dupe.txt"),
            &[json!({ "oldText": "same", "newText": "other" })],
        )
        .unwrap_err();
        assert!(dupe.contains("was found 2 times"), "{dupe}");

        let missing = plan_edit(
            &store,
            &home.shown("Downloads/Notes/edit.txt"),
            &[json!({ "oldText": "absent", "newText": "x" })],
        )
        .unwrap_err();
        assert!(missing.contains("was not found"), "{missing}");

        let same = plan_edit(
            &store,
            &home.shown("Downloads/Notes/edit.txt"),
            &[json!({ "oldText": "one", "newText": "one" })],
        )
        .unwrap_err();
        assert!(same.contains("does not change"), "{same}");

        fs::write(home.shown("Downloads/Notes/raw.txt"), b"a\xffb").unwrap();
        let raw = plan_write(
            &store,
            &home.shown("Downloads/Notes/raw.txt"),
            "replacement\n",
        )
        .unwrap_err();
        assert!(raw.contains("UTF-8"), "{raw}");

        let long = "x".repeat(WRITE_CHARS + 1);
        let long = plan_write(&store, &home.shown("Downloads/Notes/long.txt"), &long).unwrap_err();
        assert!(long.contains("at most"), "{long}");

        let folder = plan_write(&store, &home.shown("Downloads"), "x").unwrap_err();
        assert!(folder.contains("not a folder"), "{folder}");

        let missing_folder =
            plan_write(&store, &home.shown("Downloads/Missing/note.txt"), "x").unwrap_err();
        assert!(
            missing_folder.contains("no longer exists"),
            "{missing_folder}"
        );

        let hidden_file = plan_write(&store, &home.shown("Downloads/.note"), "x").unwrap_err();
        assert!(hidden_file.contains("sensitive"), "{hidden_file}");

        let hidden_folder =
            plan_write(&store, &home.shown("Downloads/.hidden/note.txt"), "x").unwrap_err();
        assert!(hidden_folder.contains("sensitive"), "{hidden_folder}");

        let program = plan_write(&store, &home.shown("Downloads/setup.exe"), "x").unwrap_err();
        assert!(program.contains("executable files or scripts"), "{program}");

        let outside = plan_write(&store, &home.shown("other/out.txt"), "x").unwrap_err();
        assert!(outside.contains("outside"), "{outside}");

        store.set_setting(
            &keep_out_key(crate::api::OWNER),
            &json!([shown_path(
                &home
                    .home
                    .join("Documents")
                    .join("private")
                    .canonicalize()
                    .unwrap()
            )]),
        );
        let kept = plan_write(&store, &home.shown("Documents/private/note.txt"), "x").unwrap_err();
        assert!(kept.contains("keeps Nod out"), "{kept}");
        store.set_setting(&keep_out_key(crate::api::OWNER), &json!([]));

        #[cfg(windows)]
        {
            let reserved = plan_write(&store, &home.shown("Downloads/CON.txt"), "x").unwrap_err();
            assert!(reserved.contains("not valid on Windows"), "{reserved}");
        }

        fs::write(home.shown("Downloads/Notes/close.txt"), b"a\0b").unwrap();
        let binary = plan_write(
            &store,
            &home.shown("Downloads/Notes/close.txt"),
            "replacement\n",
        )
        .unwrap_err();
        assert!(binary.contains("not text"), "{binary}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = home.home.join("Downloads/Notes/script.txt");
            fs::write(&script, "echo hi\n").unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            let executable =
                plan_write(&store, &home.shown("Downloads/Notes/script.txt"), "x").unwrap_err();
            assert!(executable.contains("executable"), "{executable}");
        }

        drop(restore);
    }

    #[test]
    fn writing_from_chat_always_shows_the_text() {
        use crate::api::{Ctx, OWNER, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::create_dir_all(home.home.join("Downloads").join("Notes")).unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let mut attachments: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };
        let note = home.shown("Downloads/Notes/note.txt");

        let pending = tool(
            &store,
            "thread-write",
            true,
            "Make a note saying hello.",
            "local_files_write",
            &json!({ "path": note, "text": "hello\nworld\n" }),
            &mut files,
        );
        assert!(!pending.is_error, "{}", pending.content);
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(
            payload["note"]
                .as_str()
                .unwrap()
                .contains("Nothing has been written")
        );
        assert!(!home.home.join("Downloads/Notes/note.txt").exists());
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();

        let view = store
            .all("approvals")
            .into_iter()
            .find(|approval| text(approval, "id") == approval_id)
            .unwrap();
        assert_eq!(
            view["preview"],
            json!("New text for \"note.txt\":\n\nhello\nworld\n")
        );
        assert_eq!(view["previewCut"], json!(false));

        let mut query = HashMap::new();
        query.insert("threadId".to_string(), "thread-write".to_string());
        let listed = dispatch(&Ctx {
            method: "GET",
            path: "/api/approvals",
            query: &query,
            body: Value::Null,
            body_bytes: &[],
            content_type: "",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(listed.status, 200);
        assert_eq!(listed.body["approvals"][0]["preview"], view["preview"]);

        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decision = dispatch(&Ctx {
            method: "POST",
            path: &decision_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(decision.status, 200, "{:?}", decision.body);
        assert_eq!(decision.body["status"], "done");
        assert_eq!(decision.body["result"]["written"], json!("note.txt"));
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/note.txt")).unwrap(),
            "hello\nworld\n"
        );

        *files.changes = 0;
        let replace = tool(
            &store,
            "thread-write",
            true,
            "Replace the note.",
            "local_files_write",
            &json!({ "path": note, "text": "second\n" }),
            &mut files,
        );
        assert!(!replace.is_error, "{}", replace.content);
        let replace: Value = serde_json::from_str(&replace.content).unwrap();
        assert_eq!(replace["status"], "approval_required");
        assert_eq!(replace["title"], json!("Replace \"note.txt\""));
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/note.txt")).unwrap(),
            "hello\nworld\n"
        );
        fs::write(home.shown("Downloads/Notes/note.txt"), "manual\n").unwrap();
        let replace_path = format!(
            "/api/approvals/{}/decision",
            replace["approvalId"].as_str().unwrap()
        );
        let replace_decision = dispatch(&Ctx {
            method: "POST",
            path: &replace_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(replace_decision.status, 200);
        assert_eq!(replace_decision.body["status"], "failed");
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/note.txt")).unwrap(),
            "manual\n"
        );
        assert!(trash_list(&store).is_empty());

        *files.changes = 0;
        let appearance = tool(
            &store,
            "thread-write",
            true,
            "Write a later note.",
            "local_files_write",
            &json!({
                "path": home.shown("Downloads/Notes/appears.txt"),
                "text": "later\n"
            }),
            &mut files,
        );
        assert!(!appearance.is_error, "{}", appearance.content);
        let appearance: Value = serde_json::from_str(&appearance.content).unwrap();
        fs::write(home.shown("Downloads/Notes/appears.txt"), "manual\n").unwrap();
        let appear_path = format!(
            "/api/approvals/{}/decision",
            appearance["approvalId"].as_str().unwrap()
        );
        let appear = dispatch(&Ctx {
            method: "POST",
            path: &appear_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(appear.status, 200);
        assert_eq!(appear.body["status"], "failed");
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/appears.txt")).unwrap(),
            "manual\n"
        );

        *files.changes = 0;
        let off = tool(
            &store,
            "thread-write",
            true,
            "Write an off note.",
            "local_files_write",
            &json!({
                "path": home.shown("Downloads/Notes/off.txt"),
                "text": "off\n"
            }),
            &mut files,
        );
        assert!(!off.is_error, "{}", off.content);
        let off: Value = serde_json::from_str(&off.content).unwrap();
        store.set_setting("preferences", &json!({ "localFilesEnabled": false }));
        let off_path = format!(
            "/api/approvals/{}/decision",
            off["approvalId"].as_str().unwrap()
        );
        let off_decision = dispatch(&Ctx {
            method: "POST",
            path: &off_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(off_decision.status, 200);
        assert_eq!(off_decision.body["status"], "failed");
        assert!(
            off_decision.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("turned off or unavailable")
        );
        assert!(!home.home.join("Downloads/Notes/off.txt").exists());
        store.set_setting("preferences", &json!({ "localFilesEnabled": true }));

        let forbidden = tool(
            &store,
            "thread-write",
            true,
            "Don't write anything to never.txt.",
            "local_files_write",
            &json!({
                "path": home.shown("Downloads/Notes/never.txt"),
                "text": "never\n"
            }),
            &mut files,
        );
        assert!(forbidden.is_error);
        assert!(forbidden.content.contains("asked not to write"));
        assert!(!home.home.join("Downloads/Notes/never.txt").exists());

        let scheduled = tool(
            &store,
            "thread-write",
            false,
            "Write a later note.",
            "local_files_write",
            &json!({
                "path": home.shown("Downloads/Notes/scheduled.txt"),
                "text": "later\n"
            }),
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));

        *files.changes = CHANGE_LIMIT;
        let capped = tool(
            &store,
            "thread-write",
            true,
            "Write a capped note.",
            "local_files_write",
            &json!({
                "path": home.shown("Downloads/Notes/capped.txt"),
                "text": "capped\n"
            }),
            &mut files,
        );
        assert!(capped.is_error);
        assert!(capped.content.contains("at most 3"));
        assert!(!home.home.join("Downloads/Notes/capped.txt").exists());

        drop(restore);
    }

    #[test]
    fn editing_from_chat_always_shows_each_change() {
        use crate::api::{Ctx, OWNER, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        fs::create_dir_all(home.home.join("Downloads").join("Notes")).unwrap();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let mut attachments: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };
        let path = home.shown("Downloads/Notes/edit.txt");
        fs::write(home.shown("Downloads/Notes/edit.txt"), "one two two\n").unwrap();

        let duplicate = tool(
            &store,
            "thread-edit",
            true,
            "Change two to three.",
            "local_files_edit",
            &json!({
                "path": path,
                "edits": [{ "oldText": "two", "newText": "three" }]
            }),
            &mut files,
        );
        assert!(duplicate.is_error);
        assert!(duplicate.content.contains("found 2 times"));

        let pending = tool(
            &store,
            "thread-edit",
            true,
            "Change two to three.",
            "local_files_edit",
            &json!({
                "path": path,
                "edits": [
                    { "oldText": "two", "newText": "three" },
                    { "oldText": "one", "newText": "ONE" }
                ]
            }),
            &mut files,
        );
        assert!(pending.is_error);
        assert!(pending.content.contains("found 2 times"));

        fs::write(home.shown("Downloads/Notes/edit.txt"), "one two three\n").unwrap();
        let pending = tool(
            &store,
            "thread-edit",
            true,
            "Change two to three.",
            "local_files_edit",
            &json!({
                "path": path,
                "edits": [
                    { "oldText": "one", "newText": "first" },
                    { "oldText": "two", "newText": "second" }
                ]
            }),
            &mut files,
        );
        assert!(!pending.is_error, "{}", pending.content);
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(
            payload["summary"]
                .as_str()
                .unwrap()
                .contains("2 replacements")
        );
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/edit.txt")).unwrap(),
            "one two three\n"
        );
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        let view = store
            .all("approvals")
            .into_iter()
            .find(|approval| text(approval, "id") == approval_id)
            .unwrap();
        assert!(
            view["preview"]
                .as_str()
                .unwrap()
                .contains("Remove:\none\n\nAdd:\nfirst")
        );

        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decision = dispatch(&Ctx {
            method: "POST",
            path: &decision_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(decision.status, 200, "{:?}", decision.body);
        assert_eq!(decision.body["status"], "done");
        assert_eq!(decision.body["result"]["written"], json!("edit.txt"));
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/edit.txt")).unwrap(),
            "first second three\n"
        );
        let items = trash_list(&store);
        assert_eq!(items.len(), 1);
        assert_eq!(
            fs::read_to_string(
                store
                    .directory
                    .join("trash")
                    .join(items[0]["id"].as_str().unwrap())
                    .join("edit.txt")
            )
            .unwrap(),
            "one two three\n"
        );

        *files.changes = 0;
        fs::write(home.shown("Downloads/Notes/edit.txt"), "alpha beta\n").unwrap();
        let stale = tool(
            &store,
            "thread-edit",
            true,
            "Change beta.",
            "local_files_edit",
            &json!({
                "path": path,
                "edits": [{ "oldText": "beta", "newText": "BETA" }]
            }),
            &mut files,
        );
        assert!(!stale.is_error, "{}", stale.content);
        let stale: Value = serde_json::from_str(&stale.content).unwrap();
        fs::write(home.shown("Downloads/Notes/edit.txt"), "manual beta\n").unwrap();
        let stale_path = format!(
            "/api/approvals/{}/decision",
            stale["approvalId"].as_str().unwrap()
        );
        let stale_decision = dispatch(&Ctx {
            method: "POST",
            path: &stale_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(stale_decision.status, 200);
        assert_eq!(stale_decision.body["status"], "failed");
        assert!(
            stale_decision.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("changed after this edit")
        );
        assert_eq!(
            fs::read_to_string(home.home.join("Downloads/Notes/edit.txt")).unwrap(),
            "manual beta\n"
        );

        let unchanged = tool(
            &store,
            "thread-edit",
            true,
            "Keep beta.",
            "local_files_edit",
            &json!({
                "path": path,
                "edits": [{ "oldText": "beta", "newText": "beta" }]
            }),
            &mut files,
        );
        assert!(unchanged.is_error);
        assert!(unchanged.content.contains("does not change"));

        let scheduled = tool(
            &store,
            "thread-edit",
            false,
            "Change beta.",
            "local_files_edit",
            &json!({
                "path": path,
                "edits": [{ "oldText": "beta", "newText": "BETA" }]
            }),
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));

        drop(restore);
    }

    #[test]
    fn folder_create_stays_inside_and_never_replaces() {
        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        fs::create_dir_all(home.home.join("Downloads").join("private")).unwrap();
        let store = Store::open_at(home.base.join("data")).unwrap();
        let plan = plan_folder(&store, &home.shown("Downloads/Archive")).unwrap();
        assert_eq!(plan.name, "Archive");
        let created = perform_folder(&plan).unwrap();
        assert_eq!(created["ok"], json!(true));
        assert_eq!(created["created"], json!("Archive"));
        assert!(home.home.join("Downloads/Archive").is_dir());

        let again = plan_folder(&store, &home.shown("Downloads/Archive")).unwrap_err();
        assert!(again.contains("already"), "{again}");

        let nested = plan_folder(&store, &home.shown("Downloads/Archive/2026")).unwrap();
        perform_folder(&nested).unwrap();
        assert!(home.home.join("Downloads/Archive/2026").is_dir());

        let missing = plan_folder(&store, &home.shown("Downloads/Missing/Archive")).unwrap_err();
        assert!(missing.contains("no longer exists"), "{missing}");

        let hidden = plan_folder(&store, &home.shown("Downloads/.Archive")).unwrap_err();
        assert!(hidden.contains("sensitive"), "{hidden}");

        let secret = plan_folder(&store, &home.shown("Downloads/.env")).unwrap_err();
        assert!(secret.contains("sensitive"), "{secret}");

        let program = plan_folder(&store, &home.shown("Downloads/setup.exe")).unwrap_err();
        assert!(program.contains("executable files or scripts"), "{program}");

        let outside = plan_folder(&store, &home.shown("other/Archive")).unwrap_err();
        assert!(outside.contains("outside"), "{outside}");

        store.set_setting(
            &keep_out_key(crate::api::OWNER),
            &json!([shown_path(
                &home
                    .home
                    .join("Downloads")
                    .join("private")
                    .canonicalize()
                    .unwrap()
            )]),
        );
        let kept = plan_folder(&store, &home.shown("Downloads/private/Archive")).unwrap_err();
        assert!(kept.contains("keeps Nod out"), "{kept}");
        store.set_setting(&keep_out_key(crate::api::OWNER), &json!([]));

        let missing_approved = folder_approved(&store, &json!({}));
        assert_eq!(missing_approved["ok"], json!(false));
        assert!(
            missing_approved["error"]
                .as_str()
                .unwrap()
                .contains("incomplete")
        );

        drop(restore);
    }

    #[test]
    fn creating_a_folder_from_chat_needs_the_words_or_a_card() {
        use crate::api::{Ctx, OWNER, dispatch, seed as seed_all};
        use crate::runtime::RuntimeManager;
        use crate::server::Live;
        use std::collections::HashMap;
        use std::sync::Arc;

        let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let home = Home::new();
        let restore = EnvGuard {
            user: std::env::var_os("USERPROFILE"),
            home: std::env::var_os("HOME"),
        };
        unsafe {
            std::env::set_var("USERPROFILE", &home.home);
            std::env::set_var("HOME", &home.home);
        }

        let store = Arc::new(Store::open_at(home.base.join("data")).unwrap());
        seed_all(&store);
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        let mut attachments: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut imports = 0;
        let mut exports = 0;
        let mut changes = 0;
        let mut files = TurnFiles {
            attachments: &mut attachments,
            notes: &mut notes,
            imports: &mut imports,
            exports: &mut exports,
            changes: &mut changes,
        };
        let folder = home.shown("Downloads/Archive");

        let direct = tool(
            &store,
            "thread-folder",
            true,
            "Create a folder Archive in Downloads.",
            "local_files_create_folder",
            &json!({ "path": folder }),
            &mut files,
        );
        assert!(!direct.is_error, "{}", direct.content);
        let direct: Value = serde_json::from_str(&direct.content).unwrap();
        assert_eq!(direct["ok"], json!(true));
        assert_eq!(direct["created"], json!("Archive"));
        assert!(home.home.join("Downloads/Archive").is_dir());
        assert_eq!(files.notes.len(), 1);

        let again = tool(
            &store,
            "thread-folder",
            true,
            "Create the Archive folder in Downloads.",
            "local_files_create_folder",
            &json!({ "path": folder }),
            &mut files,
        );
        assert!(again.is_error);
        assert!(again.content.contains("already"));

        *files.changes = 0;
        let pending = tool(
            &store,
            "thread-folder",
            true,
            "Make a place for the new folder.",
            "local_files_create_folder",
            &json!({ "path": home.shown("Downloads/Room") }),
            &mut files,
        );
        assert!(!pending.is_error, "{}", pending.content);
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(!home.home.join("Downloads/Room").is_dir());
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();

        fs::create_dir(home.home.join("Downloads/Room")).unwrap();
        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decision = dispatch(&Ctx {
            method: "POST",
            path: &decision_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(decision.status, 200);
        assert_eq!(decision.body["status"], "failed");
        assert!(
            decision.body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("already")
        );

        *files.changes = 0;
        let pending = tool(
            &store,
            "thread-folder",
            true,
            "Make a place for the new folder.",
            "local_files_create_folder",
            &json!({ "path": home.shown("Downloads/Reports") }),
            &mut files,
        );
        assert!(!pending.is_error, "{}", pending.content);
        let payload: Value = serde_json::from_str(&pending.content).unwrap();
        assert_eq!(payload["status"], "approval_required");
        assert!(
            payload["note"]
                .as_str()
                .unwrap()
                .contains("Nothing has been created")
        );
        let approval_id = payload["approvalId"].as_str().unwrap().to_string();
        let decision_path = format!("/api/approvals/{approval_id}/decision");
        let decision = dispatch(&Ctx {
            method: "POST",
            path: &decision_path,
            query: &HashMap::new(),
            body: json!({ "decision": "allow" }),
            body_bytes: &[],
            content_type: "application/json",
            store: &store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        });
        assert_eq!(decision.status, 200);
        assert_eq!(decision.body["status"], "done");
        assert_eq!(decision.body["result"]["created"], json!("Reports"));
        assert!(home.home.join("Downloads/Reports").is_dir());

        *files.changes = CHANGE_LIMIT;
        let capped = tool(
            &store,
            "thread-folder",
            true,
            "Create a folder More in Downloads.",
            "local_files_create_folder",
            &json!({ "path": home.shown("Downloads/More") }),
            &mut files,
        );
        assert!(capped.is_error);
        assert!(capped.content.contains("at most 3"));
        assert!(!home.home.join("Downloads/More").is_dir());

        let scheduled = tool(
            &store,
            "thread-folder",
            false,
            "Create a folder Later in Downloads.",
            "local_files_create_folder",
            &json!({ "path": home.shown("Downloads/Later") }),
            &mut files,
        );
        assert!(scheduled.is_error);
        assert!(scheduled.content.contains("Only work the owner started"));

        drop(restore);
    }
}

#[cfg(all(test, unix))]
mod expand_home_tests {
    use super::expand_home;
    use std::path::{Path, PathBuf};

    #[test]
    fn absolute_paths_keep_their_root() {
        assert_eq!(
            expand_home(Path::new("/home/owner"), "/tmp/report.txt"),
            PathBuf::from("/tmp/report.txt"),
        );
        assert_eq!(
            expand_home(Path::new("/home/owner"), "~/Downloads"),
            PathBuf::from("/home/owner/Downloads"),
        );
    }
}

#[cfg(test)]
mod hidden_name_tests {
    use super::*;

    #[test]
    fn a_local_file_name_with_a_hidden_or_override_character_is_refused() {
        for name in [
            "report\u{202e}fdp.txt",
            "note\u{200b}.txt",
            "a\u{2066}b.txt",
        ] {
            let error = save_name(name).unwrap_err();
            assert!(error.contains("hidden or direction-changing"), "{error}");
        }
        assert!(save_name("تقرير شهري.txt").is_ok());
    }
}
