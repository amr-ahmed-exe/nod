use super::{artifacts, card_text, local_files, pages, schedules, text};
use crate::db::Store;
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

const CHUNK: u64 = 1024 * 1024;
const NAME_CHARS: usize = 120;
const COPIES: u32 = 1000;
const REMEMBERED: usize = 64;
const DOWNLOAD_PREFIX: &str = "download:";
const UNAVAILABLE: &str = "That file is not available.";
const PROGRAM_NOTE: &str =
    "Nod does not open programs or scripts, so it showed the file in its folder instead.";
const HIDDEN_NOTE: &str = "The name of this file has hidden or direction-changing characters, so Nod did not open it. It showed the file in its folder instead.";

struct Remembered {
    key: String,
    path: PathBuf,
    plain: bool,
}

struct Reserved {
    uri: String,
    path: PathBuf,
    plain: bool,
}

static SAVED: Mutex<Vec<Remembered>> = Mutex::new(Vec::new());
static RESERVED: Mutex<Vec<Reserved>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Open,
    Reveal,
}

pub fn download_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut clean: String = base
        .chars()
        .filter(|character| !character.is_control() && !schedules::hidden_character(*character))
        .map(|character| {
            if matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                character
            }
        })
        .collect();
    if clean.chars().count() > NAME_CHARS {
        let extension = artifacts::suffix_of(&clean).to_string();
        let extension = if extension.chars().count() <= 16 {
            extension
        } else {
            String::new()
        };
        let stem: String = clean[..clean.len() - extension.len()]
            .chars()
            .take(NAME_CHARS - extension.chars().count())
            .collect();
        clean = format!("{stem}{extension}");
    }
    let clean = clean.trim_matches(|character: char| character == ' ' || character == '.');
    if clean.is_empty() {
        return "file".to_string();
    }
    if reserved_device(clean) {
        return format!("_{clean}");
    }
    clean.to_string()
}

fn reserved_device(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9');
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered
}

fn create_unique(dir: &Path, name: &str) -> std::io::Result<(File, PathBuf)> {
    let extension = artifacts::suffix_of(name).to_string();
    let stem = &name[..name.len() - extension.len()];
    for copy in 0..COPIES {
        let candidate = if copy == 0 {
            name.to_string()
        } else {
            format!("{stem} ({copy}){extension}")
        };
        let path = dir.join(candidate);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        "there are already too many files with that name",
    ))
}

fn failure(error: &std::io::Error, dir: &Path) -> String {
    let folder = dir.display();
    match error.kind() {
        ErrorKind::StorageFull => format!(
            "The disk is full, so Nod could not save the file to {folder}. Free some space and try again."
        ),
        ErrorKind::QuotaExceeded => format!(
            "Your storage quota is used up, so Nod could not save the file to {folder}. Free some space and try again."
        ),
        ErrorKind::PermissionDenied => format!(
            "Nod has no permission to write to {folder}. Allow it to write there, or close the program that is blocking the folder, and try again."
        ),
        ErrorKind::NotFound => format!("The folder {folder} does not exist."),
        _ => format!("Nod could not save the file to {folder}: {error}"),
    }
}

fn mark_downloaded(path: &Path) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_os_string();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(windows))]
    let _ = path;
}

fn write_new(
    mut file: File,
    path: &Path,
    read: impl Fn(u64, u64) -> Result<Vec<u8>, String>,
    size: u64,
    chunk: u64,
    dir: &Path,
) -> Result<(), String> {
    let copied = copy_into(read, size, chunk, &mut file, dir);
    drop(file);
    if copied.is_err() {
        let _ = std::fs::remove_file(path);
    }
    copied
}

fn copy_into(
    read: impl Fn(u64, u64) -> Result<Vec<u8>, String>,
    size: u64,
    chunk: u64,
    file: &mut File,
    dir: &Path,
) -> Result<(), String> {
    let mut at = 0;
    while at < size {
        let length = chunk.min(size - at);
        let bytes = read(at, length)?;
        if bytes.len() as u64 != length {
            return Err("The stored file ended early, so it was not saved.".to_string());
        }
        file.write_all(&bytes)
            .map_err(|error| failure(&error, dir))?;
        at += length;
    }
    file.sync_all().map_err(|error| failure(&error, dir))
}

fn owned(store: &Store, owner: &str, id: &str) -> Result<Value, String> {
    let valid = !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    if !valid {
        return Err(UNAVAILABLE.to_string());
    }
    store
        .get("artifacts", id)
        .filter(|doc| pages::owner_ok(doc, owner))
        .ok_or_else(|| UNAVAILABLE.to_string())
}

fn plain(raw: &str) -> bool {
    card_text::refuse_hidden(raw).is_ok()
}

fn label(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn remember(key: String, path: PathBuf, plain: bool) {
    let mut saved = SAVED.lock().unwrap_or_else(|poison| poison.into_inner());
    saved.retain(|entry| entry.key != key);
    saved.push(Remembered { key, path, plain });
    let excess = saved.len().saturating_sub(REMEMBERED);
    saved.drain(..excess);
}

fn recall(key: &str) -> Option<(PathBuf, bool)> {
    let saved = SAVED.lock().unwrap_or_else(|poison| poison.into_inner());
    saved
        .iter()
        .find(|entry| entry.key == key)
        .filter(|entry| entry.path.is_file())
        .map(|entry| (entry.path.clone(), entry.plain))
}

fn save_into(
    store: &Store,
    owner: &str,
    id: &str,
    downloads: &Path,
    chunk: u64,
) -> Result<PathBuf, String> {
    let doc = owned(store, owner, id)?;
    let raw = text(&doc, "name");
    let name = download_name(&raw);
    let stored = store.blob_size(id)?;
    let content = doc
        .get("content")
        .and_then(Value::as_str)
        .map(|content| content.as_bytes().to_vec());
    let size = match (&stored, &content) {
        (Some(size), _) => *size,
        (None, Some(content)) => content.len() as u64,
        (None, None) => return Err(UNAVAILABLE.to_string()),
    };
    std::fs::create_dir_all(downloads).map_err(|error| failure(&error, downloads))?;
    let (file, path) =
        create_unique(downloads, &name).map_err(|error| failure(&error, downloads))?;
    write_new(
        file,
        &path,
        |from, length| match &content {
            Some(content) if stored.is_none() => {
                Ok(content[from as usize..(from + length) as usize].to_vec())
            }
            _ => store.blob_range(id, from, length),
        },
        size,
        chunk,
        downloads,
    )?;
    mark_downloaded(&path);
    remember(id.to_string(), path.clone(), plain(&raw));
    Ok(path)
}

pub fn save(store: &Store, owner: &str, id: &str, downloads: &Path) -> Result<PathBuf, String> {
    save_into(store, owner, id, downloads, CHUNK)
}

pub fn act_in(
    store: &Store,
    owner: &str,
    id: &str,
    action: &str,
    downloads: &Path,
    perform: &dyn Fn(Step, &Path) -> Result<(), String>,
) -> Result<Value, String> {
    if action == "save" {
        let path = save(store, owner, id, downloads)?;
        return Ok(json!({ "name": label(&path), "saved": true }));
    }
    if !matches!(action, "open" | "show") {
        return Err("That file action is not available.".to_string());
    }
    let download = id.starts_with(DOWNLOAD_PREFIX);
    if !download {
        owned(store, owner, id)?;
    }
    let mut fresh = false;
    if recall(id).is_none() {
        if download {
            return Err("That download is no longer available.".to_string());
        }
        save(store, owner, id, downloads)?;
        fresh = true;
    }
    let (path, plain) = recall(id).ok_or_else(|| UNAVAILABLE.to_string())?;
    let name = label(&path);
    let blocked = if !plain {
        Some(HIDDEN_NOTE)
    } else if local_files::is_program_name(&name) {
        Some(PROGRAM_NOTE)
    } else {
        None
    };
    if action == "open" && blocked.is_none() {
        perform(Step::Open, &path)?;
        return Ok(json!({ "name": name, "saved": fresh }));
    }
    perform(Step::Reveal, &path)?;
    let mut done = json!({ "name": name, "saved": fresh });
    if action == "open" {
        done["note"] = json!(blocked);
    }
    Ok(done)
}

pub fn act(store: &Store, owner: &str, id: &str, action: &str) -> Result<Value, String> {
    act_in(store, owner, id, action, &downloads_dir()?, &perform)
}

pub fn start_download(uri: &str, suggested: &Path, downloads: &Path) -> Result<PathBuf, String> {
    let raw = label(suggested);
    std::fs::create_dir_all(downloads).map_err(|error| failure(&error, downloads))?;
    let (file, path) = create_unique(downloads, &download_name(&raw))
        .map_err(|error| failure(&error, downloads))?;
    drop(file);
    let mut reserved = RESERVED.lock().unwrap_or_else(|poison| poison.into_inner());
    reserved.push(Reserved {
        uri: uri.to_string(),
        path: path.clone(),
        plain: plain(&raw),
    });
    let excess = reserved.len().saturating_sub(REMEMBERED);
    reserved.drain(..excess);
    Ok(path)
}

pub fn finish_download(uri: &str, path: Option<PathBuf>, success: bool) -> Option<Value> {
    let reserved = {
        let mut reserved = RESERVED.lock().unwrap_or_else(|poison| poison.into_inner());
        let index = reserved.iter().position(|entry| entry.uri == uri)?;
        reserved.remove(index)
    };
    if !success {
        let _ = std::fs::remove_file(&reserved.path);
        return Some(json!({
            "ok": false,
            "message": "The download did not finish, so Nod removed the partial file."
        }));
    }
    let path = path.unwrap_or(reserved.path);
    mark_downloaded(&path);
    let key = format!("{DOWNLOAD_PREFIX}{}", crate::util::uuid());
    let name = label(&path);
    remember(key.clone(), path, reserved.plain);
    Some(json!({ "ok": true, "key": key, "name": name }))
}

#[cfg(not(windows))]
fn user_directory(config: &str, home: &str) -> Option<PathBuf> {
    config
        .lines()
        .find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))
        .map(|value| value.trim().trim_matches('"').replace("$HOME", home))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(windows)]
pub fn downloads_dir() -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

    let mut raw: *mut u16 = std::ptr::null_mut();
    let result =
        unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut raw) };
    let found = if result == 0 && !raw.is_null() {
        let mut length = 0;
        while unsafe { *raw.add(length) } != 0 {
            length += 1;
        }
        let units = unsafe { std::slice::from_raw_parts(raw, length) };
        Some(PathBuf::from(std::ffi::OsString::from_wide(units)))
    } else {
        None
    };
    unsafe { CoTaskMemFree(raw as *const std::ffi::c_void) };
    found
        .or_else(|| local_files::home_directory().map(|home| home.join("Downloads")))
        .ok_or_else(|| "Windows could not tell Nod where your Downloads folder is.".to_string())
}

#[cfg(not(windows))]
pub fn downloads_dir() -> Result<PathBuf, String> {
    let home = local_files::home_directory().ok_or_else(|| {
        "Nod could not find your home folder, so it could not find Downloads.".to_string()
    })?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let listed = std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .and_then(|config| user_directory(&config, &home.to_string_lossy()));
    Ok(std::env::var_os("XDG_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or(listed)
        .unwrap_or_else(|| home.join("Downloads")))
}

pub fn perform(step: Step, path: &Path) -> Result<(), String> {
    match step {
        Step::Open => open(path),
        Step::Reveal => reveal(path),
    }
}

#[cfg(windows)]
fn open(path: &Path) -> Result<(), String> {
    crate::runtime::windows::open_path(path)
}

#[cfg(windows)]
fn reveal(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let explorer = crate::runtime::windows::system_root().join("explorer.exe");
    Command::new(explorer)
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Windows could not show the file in its folder: {error}"))
}

#[cfg(not(windows))]
fn open(path: &Path) -> Result<(), String> {
    launch(path)
}

#[cfg(not(windows))]
fn reveal(path: &Path) -> Result<(), String> {
    launch(path.parent().unwrap_or(path))
}

#[cfg(not(windows))]
fn launch(target: &Path) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Nod could not ask the desktop to open that: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn folder(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nod-save-{label}-{}-{}",
            std::process::id(),
            crate::util::uuid()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn artifact(store: &Store, name: &str, bytes: &[u8], owner: Option<&str>) -> String {
        let id = store.put_blob(bytes).unwrap();
        let mut doc = json!({ "id": id, "name": name, "mimeType": "text/plain" });
        if let Some(owner) = owner {
            doc["owner"] = json!(owner);
        }
        store.put("artifacts", &id, &doc).unwrap();
        id
    }

    #[test]
    fn a_download_name_is_one_safe_file_name_with_its_extension_kept() {
        assert_eq!(download_name("report.pdf"), "report.pdf");
        assert_eq!(download_name("..\\..\\secret\\plan.txt"), "plan.txt");
        assert_eq!(download_name("a/b/c.csv"), "c.csv");
        assert_eq!(
            download_name("what?<is>:this|*.txt"),
            "what__is__this__.txt"
        );
        assert_eq!(download_name("  trailing. . "), "trailing");
        assert_eq!(download_name("..."), "file");
        assert_eq!(download_name(""), "file");
        assert_eq!(download_name("nul.txt"), "_nul.txt");
        assert_eq!(download_name("COM3"), "_COM3");
        assert_eq!(download_name("com0.txt"), "com0.txt");
        assert_eq!(download_name("report\u{202e}fdp.exe"), "reportfdp.exe");
        assert_eq!(download_name("a\nb\u{0}c.txt"), "abc.txt");
        assert_eq!(
            download_name("\u{062A}\u{0642} \u{0631}.pdf"),
            "\u{062A}\u{0642} \u{0631}.pdf"
        );
        let long = format!("{}.tar.gz", "x".repeat(300));
        let shortened = download_name(&long);
        assert_eq!(shortened.chars().count(), NAME_CHARS);
        assert!(shortened.ends_with(".tar.gz"));
    }

    #[test]
    fn a_name_that_is_taken_gets_a_number_and_nothing_is_overwritten() {
        let dir = folder("names");
        std::fs::write(dir.join("plan.txt"), "mine").unwrap();
        std::fs::write(dir.join("plan (1).txt"), "also mine").unwrap();
        std::fs::write(dir.join("data.tar.gz"), "mine").unwrap();
        let (file, path) = create_unique(&dir, "plan.txt").unwrap();
        drop(file);
        assert_eq!(label(&path), "plan (2).txt");
        let (file, path) = create_unique(&dir, "data.tar.gz").unwrap();
        drop(file);
        assert_eq!(label(&path), "data (1).tar.gz");
        let (file, path) = create_unique(&dir, "fresh").unwrap();
        drop(file);
        assert_eq!(label(&path), "fresh");
        assert_eq!(
            std::fs::read_to_string(dir.join("plan.txt")).unwrap(),
            "mine"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("plan (1).txt")).unwrap(),
            "also mine"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saving_copies_the_whole_file_in_pieces_and_a_second_save_keeps_both() {
        let store = Store::open_in_memory().unwrap();
        let dir = folder("pieces");
        let bytes: Vec<u8> = (0..2500u32).map(|n| (n % 251) as u8).collect();
        let id = artifact(&store, "numbers.bin", &bytes, Some("owner-a"));
        let first = save_into(&store, "owner-a", &id, &dir, 1000).unwrap();
        let second = save_into(&store, "owner-a", &id, &dir, 1000).unwrap();
        assert_eq!(label(&first), "numbers.bin");
        assert_eq!(label(&second), "numbers (1).bin");
        assert_eq!(std::fs::read(&first).unwrap(), bytes);
        assert_eq!(std::fs::read(&second).unwrap(), bytes);
        assert_eq!(recall(&id).unwrap().0, second);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_has_only_inline_text_is_saved_too() {
        let store = Store::open_in_memory().unwrap();
        let dir = folder("inline");
        let id = crate::util::uuid();
        store
            .put(
                "artifacts",
                &id,
                &json!({ "id": id, "name": "note.txt", "content": "inline words" }),
            )
            .unwrap();
        let saved = save_into(&store, "anyone", &id, &dir, 5).unwrap();
        assert_eq!(std::fs::read_to_string(saved).unwrap(), "inline words");
        let empty = crate::util::uuid();
        store
            .put(
                "artifacts",
                &empty,
                &json!({ "id": empty, "name": "gone.txt" }),
            )
            .unwrap();
        assert_eq!(
            save_into(&store, "anyone", &empty, &dir, 5).unwrap_err(),
            UNAVAILABLE
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_owners_file_and_a_made_up_id_are_not_available_and_write_nothing() {
        let store = Store::open_in_memory().unwrap();
        let dir = folder("foreign");
        let id = artifact(&store, "private.txt", b"secret", Some("owner-a"));
        let long = "x".repeat(300);
        for wrong in [
            id.as_str(),
            "missing",
            "",
            "../escape",
            "a/b",
            "download:abc",
            long.as_str(),
        ] {
            assert_eq!(
                save(&store, "owner-b", wrong, &dir).unwrap_err(),
                UNAVAILABLE,
                "{wrong}"
            );
            assert_eq!(
                act_in(&store, "owner-b", wrong, "show", &dir, &|_, _| Ok(())).unwrap_err(),
                if wrong.starts_with(DOWNLOAD_PREFIX) {
                    "That download is no longer available."
                } else {
                    UNAVAILABLE
                },
                "{wrong}"
            );
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_save_that_fails_part_way_removes_the_partial_file() {
        let dir = folder("partial");
        let (file, path) = create_unique(&dir, "half.bin").unwrap();
        let reads = RefCell::new(0);
        let result = write_new(
            file,
            &path,
            |_, length| {
                *reads.borrow_mut() += 1;
                if *reads.borrow() == 2 {
                    Err("The database failed: connection lost".to_string())
                } else {
                    Ok(vec![7; length as usize])
                }
            },
            300,
            100,
            &dir,
        );
        assert_eq!(result.unwrap_err(), "The database failed: connection lost");
        assert!(!path.exists());
        let (file, short) = create_unique(&dir, "short.bin").unwrap();
        let ended = write_new(
            file,
            &short,
            |_, length| Ok(vec![0; length as usize - 1]),
            10,
            10,
            &dir,
        );
        assert!(ended.unwrap_err().contains("ended early"));
        assert!(!short.exists());
        let (file, whole) = create_unique(&dir, "whole.bin").unwrap();
        write_new(
            file,
            &whole,
            |_, length| Ok(vec![1; length as usize]),
            250,
            100,
            &dir,
        )
        .unwrap();
        assert_eq!(std::fs::read(&whole).unwrap().len(), 250);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_full_disk_and_a_missing_permission_are_named_plainly() {
        let dir = Path::new("downloads");
        let full = failure(&std::io::Error::from(ErrorKind::StorageFull), dir);
        assert!(full.starts_with("The disk is full"), "{full}");
        let denied = failure(&std::io::Error::from(ErrorKind::PermissionDenied), dir);
        assert!(denied.starts_with("Nod has no permission"), "{denied}");
        let other = failure(&std::io::Error::other("device not ready"), dir);
        assert!(other.contains("device not ready"), "{other}");
    }

    #[test]
    fn a_save_into_a_place_that_is_a_file_fails_with_the_reason() {
        let store = Store::open_in_memory().unwrap();
        let dir = folder("blocked");
        let blocker = dir.join("not-a-folder");
        std::fs::write(&blocker, "x").unwrap();
        let id = artifact(&store, "a.txt", b"abc", None);
        let error = save(&store, "owner", &id, &blocker).unwrap_err();
        assert!(error.contains("not-a-folder"), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn acted(
        store: &Store,
        id: &str,
        action: &str,
        dir: &Path,
    ) -> (Result<Value, String>, Vec<(Step, String)>) {
        let steps = RefCell::new(Vec::new());
        let result = act_in(store, "owner", id, action, dir, &|step, path| {
            steps.borrow_mut().push((step, label(path)));
            Ok(())
        });
        (result, steps.into_inner())
    }

    #[test]
    fn open_runs_a_plain_file_and_show_only_reveals_it() {
        let store = Store::open_in_memory().unwrap();
        let dir = folder("open");
        let id = artifact(&store, "notes.txt", b"hello", None);
        let (saved, steps) = acted(&store, &id, "save", &dir);
        assert_eq!(
            saved.unwrap(),
            json!({ "name": "notes.txt", "saved": true })
        );
        assert!(steps.is_empty());
        let (opened, steps) = acted(&store, &id, "open", &dir);
        assert_eq!(
            opened.unwrap(),
            json!({ "name": "notes.txt", "saved": false })
        );
        assert_eq!(steps, [(Step::Open, "notes.txt".to_string())]);
        let (shown, steps) = acted(&store, &id, "show", &dir);
        assert_eq!(shown.unwrap()["saved"], json!(false));
        assert_eq!(steps, [(Step::Reveal, "notes.txt".to_string())]);
        let (unknown, _) = acted(&store, &id, "drag", &dir);
        assert!(unknown.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn open_on_a_file_that_was_not_saved_yet_saves_it_first_and_says_so() {
        let store = Store::open_in_memory().unwrap();
        let dir = folder("first");
        let id = artifact(&store, "fresh.txt", b"hello", None);
        let (opened, steps) = acted(&store, &id, "open", &dir);
        assert_eq!(
            opened.unwrap(),
            json!({ "name": "fresh.txt", "saved": true })
        );
        assert_eq!(steps.len(), 1);
        assert!(dir.join("fresh.txt").is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn programs_scripts_and_hidden_names_are_only_shown_in_their_folder() {
        let store = Store::open_in_memory().unwrap();
        let dir = folder("programs");
        for name in [
            "setup.exe",
            "run.BAT",
            "do.cmd",
            "x.ps1",
            "a.vbs",
            "b.js",
            "c.lnk",
            "d.scr",
            "e.reg",
            "f.hta",
            "g.jar",
            "h.url",
            "i.msi",
        ] {
            let id = artifact(&store, name, b"x", None);
            let (opened, steps) = acted(&store, &id, "open", &dir);
            assert_eq!(opened.unwrap()["note"], json!(PROGRAM_NOTE), "{name}");
            assert_eq!(steps.len(), 1, "{name}");
            assert_eq!(steps[0].0, Step::Reveal, "{name}");
        }
        let id = artifact(&store, "invoice\u{202e}fdp.txt", b"x", None);
        let (opened, steps) = acted(&store, &id, "open", &dir);
        assert_eq!(opened.unwrap()["note"], json!(HIDDEN_NOTE));
        assert_eq!(steps[0].0, Step::Reveal);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_link_download_is_reserved_in_downloads_marked_and_remembered_for_open() {
        let dir = folder("link");
        std::fs::write(dir.join("sheet.csv"), "mine").unwrap();
        let uri = format!("blob:http://127.0.0.1:1/{}", crate::util::uuid());
        let chosen = start_download(&uri, Path::new("C:/elsewhere/sheet.csv"), &dir).unwrap();
        assert_eq!(label(&chosen), "sheet (1).csv");
        assert_eq!(
            std::fs::read_to_string(dir.join("sheet.csv")).unwrap(),
            "mine"
        );
        std::fs::write(&chosen, "rows").unwrap();
        let done = finish_download(&uri, Some(chosen.clone()), true).unwrap();
        assert_eq!(done["ok"], json!(true));
        assert_eq!(done["name"], json!("sheet (1).csv"));
        let key = done["key"].as_str().unwrap().to_string();
        assert!(key.starts_with(DOWNLOAD_PREFIX));
        assert!(finish_download(&uri, None, true).is_none());
        let store = Store::open_in_memory().unwrap();
        let (shown, steps) = acted(&store, &key, "show", &dir);
        assert_eq!(shown.unwrap()["name"], json!("sheet (1).csv"));
        assert_eq!(steps.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_link_download_that_fails_removes_its_placeholder() {
        let dir = folder("failed-link");
        let uri = format!("blob:http://127.0.0.1:1/{}", crate::util::uuid());
        let chosen = start_download(&uri, Path::new("report.json"), &dir).unwrap();
        assert!(chosen.is_file());
        let done = finish_download(&uri, None, false).unwrap();
        assert_eq!(done["ok"], json!(false));
        assert!(!chosen.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_link_download_with_a_hidden_name_is_never_opened() {
        let dir = folder("hidden-link");
        let uri = format!("blob:http://127.0.0.1:1/{}", crate::util::uuid());
        let chosen = start_download(&uri, Path::new("memo\u{202e}txt.pdf"), &dir).unwrap();
        std::fs::write(&chosen, "x").unwrap();
        let done = finish_download(&uri, Some(chosen), true).unwrap();
        let key = done["key"].as_str().unwrap().to_string();
        let store = Store::open_in_memory().unwrap();
        let (opened, steps) = acted(&store, &key, "open", &dir);
        assert_eq!(opened.unwrap()["note"], json!(HIDDEN_NOTE));
        assert_eq!(steps[0].0, Step::Reveal);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(not(windows))]
    #[test]
    fn the_downloads_folder_comes_from_the_user_dirs_file() {
        let config = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/Telechargements\"\n";
        let home = "/home/me";
        let found = user_directory(config, home).unwrap();
        assert!(found.ends_with("Telechargements"));
        assert!(user_directory("XDG_DOWNLOAD_DIR=\"relative\"", home).is_none());
        assert!(user_directory("", home).is_none());
    }
}
