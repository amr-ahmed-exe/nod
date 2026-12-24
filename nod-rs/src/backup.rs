use crate::db::Store;
use crate::runtime::storage;
use crate::util::iso_now;
use chrono::{DateTime, Days, Local, NaiveDateTime, NaiveTime};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use postgres::{Client, NoTls};
use serde_json::{Map, Value, json};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::Duration;

pub const KEEP: usize = 7;
const FORMAT: u64 = 1;
const SPACE_MARGIN: u64 = 200 * 1024 * 1024;
const NIGHT_HOUR: u32 = 3;
const MANIFEST: &str = "manifest.json";
const PARTIAL: &str = ".partial";
const STATE: &str = "state.json";
const PENDING: &str = "restore.json";
const DEFERRED: &str = "beforeUpdate";
const UNCHANGED: &str = "Your current data is unchanged. ";
const UNCOPIED: &str = "Nod could not keep a copy of it first. ";
const UNOPENED: &str = "The restored database did not open. ";
const BUSY: &str = "A backup is already running.";
const MISSING: &str = "That backup is no longer in the folder.";
const INCOMPLETE: &str = "That backup is incomplete.";
const INTERRUPTED: &str = "The restore was interrupted twice, so Nod stopped trying. The copy made before it is in the backup folder.";
const STEPS: [(&str, &str); 15] = [
    ("open the database", "backup_database"),
    ("read the database", "backup_database"),
    ("measure the database", "backup_database"),
    ("close the database", "backup_database"),
    ("remove an old database copy", "backup_database"),
    ("prepare the restored database", "backup_database"),
    ("switch to the restored database", "backup_database"),
    ("write the backup", "backup_files"),
    ("copy the settings files", "backup_files"),
    ("create the backup folder", "backup_files"),
    ("save the backup", "backup_files"),
    ("save the backup settings", "backup_files"),
    ("load the backup", "backup_load"),
    ("prepare the restore", "backup_start"),
    ("start the restore", "backup_start"),
];
const RESTORE_TRIES: u64 = 2;
const TABLES: [(&str, &str); 4] = [
    ("docs", "collection,id,seq,body,updated_at"),
    ("settings", "key,body"),
    ("counters", "name,value"),
    ("blobs", "id,body,created_at"),
];
const PROFILE_FILES: [&str; 3] = [
    "settings.json",
    "preferences.json",
    "chat-read-cursors.json",
];
const HOLD_BACK_PAST_WORK: &str = r#"
UPDATE docs SET body = body || '{"status":"expired"}' WHERE collection IN ('approvals','trust_approvals') AND body->>'status' = 'pending';
UPDATE docs SET body = body || '{"status":"uncertain"}' WHERE collection IN ('approvals','trust_approvals') AND body->>'status' = 'executing';
UPDATE docs SET body = body || '{"status":"expired"}' WHERE collection = 'card_interactions' AND body->>'status' = 'open';
UPDATE docs SET body = body || '{"state":"discarded"}' WHERE collection = 'channel_outbox' AND body->>'state' IN ('pending','failed');
UPDATE docs SET body = body || '{"state":"uncertain"}' WHERE collection = 'channel_outbox' AND body->>'state' = 'sending';
UPDATE docs SET body = body || '{"state":"interrupted"}' WHERE collection = 'channel_inbox' AND body->>'state' = 'received';
UPDATE docs SET body = body - 'nextCheck' WHERE collection = 'tasks';
UPDATE docs SET body = body || '{"enabled":false}' WHERE collection = 'schedules';
UPDATE settings SET body = body || '{"proactivePaused":true}' WHERE key = 'preferences';
SELECT setval(pg_get_serial_sequence('docs','seq'), GREATEST(COALESCE(max(seq), 0), 1)) FROM docs;
"#;

static WORKING: Mutex<()> = Mutex::new(());
static STATE_WRITE: Mutex<()> = Mutex::new(());
static INSTALLED: OnceLock<Installed> = OnceLock::new();

#[derive(Clone)]
pub struct Source {
    pub url: String,
    pub data: PathBuf,
    pub profile: PathBuf,
}

pub struct Installed {
    pub source: Source,
    pub restart: Box<dyn Fn() + Send + Sync>,
}

impl Source {
    pub fn new(url: String) -> Self {
        let data = crate::db::data_directory();
        let profile = storage::runtime_root_for(&data);
        Self { url, data, profile }
    }

    pub fn folder(&self) -> PathBuf {
        self.data.join("backups")
    }
}

pub fn install(source: Source, restart: Box<dyn Fn() + Send + Sync>) {
    let _ = INSTALLED.set(Installed { source, restart });
}

pub fn installed() -> Option<&'static Installed> {
    INSTALLED.get()
}

fn working() -> Result<MutexGuard<'static, ()>, String> {
    match WORKING.try_lock() {
        Ok(guard) => Ok(guard),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => Err(BUSY.to_string()),
    }
}

pub fn running() -> bool {
    matches!(WORKING.try_lock(), Err(std::sync::TryLockError::WouldBlock))
}

fn failed(action: &str) -> impl Fn(io::Error) -> String + '_ {
    move |error| format!("Could not {action}: {error}")
}

fn refused(action: &str) -> impl Fn(postgres::Error) -> String + '_ {
    move |error| match error.as_db_error() {
        Some(detail) => format!("Could not {action}: {}", detail.message()),
        None => format!("Could not {action}: {error}"),
    }
}

fn connect(url: &str) -> Result<Client, String> {
    Client::connect(url, NoTls).map_err(refused("open the database"))
}

fn database_of(url: &str) -> Result<(&str, &str), String> {
    url.rsplit_once('/')
        .filter(|(_, name)| !name.is_empty() && !name.contains('?'))
        .ok_or_else(|| "The database address does not name a database.".to_string())
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn manifest(folder: &Path) -> Option<Value> {
    let manifest = storage::read_json(&folder.join(MANIFEST))?;
    let complete = manifest["format"] == json!(FORMAT)
        && TABLES
            .iter()
            .all(|(table, _)| folder.join(format!("{table}.copy.gz")).is_file());
    complete.then_some(manifest)
}

fn size_of(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

pub fn list(folder: &Path) -> Vec<Value> {
    let mut found: Vec<Value> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let id = entry.file_name().into_string().ok()?;
            if id.ends_with(PARTIAL) {
                return None;
            }
            let manifest = manifest(&entry.path())?;
            Some(json!({
                "id": id,
                "createdAt": manifest["createdAt"],
                "kind": manifest["kind"],
                "bytes": size_of(&entry.path()),
            }))
        })
        .collect();
    found.sort_by(|left, right| {
        let key = |item: &Value| (item["createdAt"].to_string(), item["id"].to_string());
        key(right).cmp(&key(left))
    });
    found
}

fn write_table(client: &mut Client, table: &str, columns: &str, to: &Path) -> Result<u64, String> {
    let action = "read the database";
    let rows: i64 = client
        .query_one(&format!("SELECT count(*) FROM {table}"), &[])
        .map_err(refused(action))?
        .get(0);
    let mut reader = client
        .copy_out(&format!(
            "COPY {table}({columns}) TO STDOUT (FORMAT binary)"
        ))
        .map_err(refused(action))?;
    let file = File::create(to).map_err(failed("write the backup"))?;
    let mut packed = GzEncoder::new(BufWriter::new(file), Compression::fast());
    io::copy(&mut reader, &mut packed).map_err(failed("write the backup"))?;
    packed
        .finish()
        .and_then(|buffered| {
            buffered
                .into_inner()
                .map_err(io::IntoInnerError::into_error)
        })
        .and_then(|file| file.sync_all())
        .map_err(failed("write the backup"))?;
    Ok(rows as u64)
}

fn require_space(at: &Path, what: &str, needed: u64) -> Result<(), String> {
    match storage::available_bytes(at) {
        Some(free) if free < needed => Err(format!(
            "{what} needs {} MB free and this disk has {} MB.",
            needed.div_ceil(1024 * 1024),
            free / (1024 * 1024)
        )),
        _ => Ok(()),
    }
}

fn write(source: &Source, kind: &str, to: &Path) -> Result<(), String> {
    let mut client = connect(&source.url)?;
    let size: i64 = client
        .query_one("SELECT pg_database_size(current_database())", &[])
        .map_err(refused("measure the database"))?
        .get(0);
    require_space(to, "A backup", size as u64 + SPACE_MARGIN)?;
    client
        .batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .map_err(refused("read the database"))?;
    let mut rows = Map::new();
    for (table, columns) in TABLES {
        let file = to.join(format!("{table}.copy.gz"));
        let count = write_table(&mut client, table, columns, &file)?;
        rows.insert(table.to_string(), json!(count));
    }
    for name in PROFILE_FILES {
        let from = source.profile.join(name);
        if from.is_file() {
            fs::read(&from)
                .and_then(|bytes| storage::atomic_write(&to.join(name), &bytes))
                .map_err(failed("copy the settings files"))?;
        }
    }
    let manifest = json!({
        "format": FORMAT,
        "app": env!("NOD_DESKTOP_VERSION"),
        "createdAt": iso_now(),
        "kind": kind,
        "size": size,
        "rows": rows,
    });
    storage::write_json(&to.join(MANIFEST), &manifest)
        .map_err(|error| format!("Could not write the backup: {error}"))
}

fn create(source: &Source, kind: &str) -> Result<String, String> {
    let folder = source.folder();
    fs::create_dir_all(&folder).map_err(failed("create the backup folder"))?;
    for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().ends_with(PARTIAL) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let stamp = Local::now().format("%Y-%m-%d_%H%M%S").to_string();
    let id = std::iter::once(stamp.clone())
        .chain((2..).map(|count| format!("{stamp}-{count}")))
        .find(|id| !folder.join(id).exists())
        .unwrap_or(stamp);
    let partial = folder.join(format!("{id}{PARTIAL}"));
    fs::create_dir(&partial).map_err(failed("create the backup folder"))?;
    let written = write(source, kind, &partial)
        .and_then(|()| fs::rename(&partial, folder.join(&id)).map_err(failed("save the backup")));
    if written.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    written.map(|()| id)
}

fn rows(folder: &Path) -> u64 {
    manifest(folder)
        .and_then(|manifest| {
            manifest["rows"]
                .as_object()
                .map(|rows| rows.values().filter_map(Value::as_u64).sum())
        })
        .unwrap_or(0)
}

fn prune(folder: &Path, newest: &str) {
    let ids: Vec<String> = list(folder)
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect();
    let far_more = rows(&folder.join(newest)).saturating_mul(2);
    let fuller = ids.iter().find(|id| rows(&folder.join(id)) > far_more);
    for old in ids.iter().skip(KEEP) {
        if old != newest && Some(old) != fuller {
            let _ = fs::remove_dir_all(folder.join(old));
        }
    }
}

fn backup(source: &Source, kind: &str) -> Result<String, String> {
    let _working = working()?;
    let id = create(source, kind)?;
    prune(&source.folder(), &id);
    Ok(id)
}

fn load(url: &str, from: &Path) -> Result<(), String> {
    let manifest = manifest(from).ok_or(INCOMPLETE)?;
    drop(Store::open_database(url, from.to_path_buf())?);
    let mut client = connect(url)?;
    let action = "load the backup";
    let mut load = client.transaction().map_err(refused(action))?;
    for (table, columns) in TABLES {
        load.batch_execute(&format!("TRUNCATE {table}"))
            .map_err(refused(action))?;
        let file = File::open(from.join(format!("{table}.copy.gz"))).map_err(failed(action))?;
        let mut writer = load
            .copy_in(&format!(
                "COPY {table}({columns}) FROM STDIN (FORMAT binary)"
            ))
            .map_err(refused(action))?;
        io::copy(&mut GzDecoder::new(BufReader::new(file)), &mut writer).map_err(failed(action))?;
        let rows = writer.finish().map_err(refused(action))?;
        if manifest["rows"][table] != json!(rows) {
            return Err(format!("That backup is damaged: {table} is not complete."));
        }
    }
    load.batch_execute(HOLD_BACK_PAST_WORK)
        .map_err(refused(action))?;
    load.commit().map_err(refused(action))
}

fn close_sessions(admin: &mut Client, names: &[&str]) -> Result<(), String> {
    admin
        .execute(
            "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity WHERE datname = ANY($1) AND pid <> pg_backend_pid()",
            &[&names],
        )
        .map(drop)
        .map_err(refused("close the database"))
}

fn drop_database(admin: &mut Client, name: &str) -> Result<(), String> {
    admin
        .batch_execute(&format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            quoted(name)
        ))
        .map_err(refused("remove an old database copy"))
}

fn rename_pair(
    admin: &mut Client,
    first: (&str, &str),
    second: (&str, &str),
) -> Result<(), String> {
    let sql = |(from, to): (&str, &str)| {
        format!("ALTER DATABASE {} RENAME TO {}", quoted(from), quoted(to))
    };
    let action = "switch to the restored database";
    close_sessions(admin, &[first.0, second.0])?;
    let mut change = admin.transaction().map_err(refused(action))?;
    change.batch_execute(&sql(first)).map_err(refused(action))?;
    change
        .batch_execute(&sql(second))
        .map_err(refused(action))?;
    change.commit().map_err(refused(action))
}

fn restore_files(source: &Source, from: &Path) -> Result<(), String> {
    for name in PROFILE_FILES {
        let Some(mut value) = storage::read_json(&from.join(name)) else {
            continue;
        };
        let to = source.profile.join(name);
        if name == "settings.json"
            && let Some(settings) = value.as_object_mut()
        {
            settings.remove("computerDirectory");
            if let Some(folder) =
                storage::read_json(&to).and_then(|now| now.get("computerDirectory").cloned())
            {
                settings.insert("computerDirectory".to_string(), folder);
            }
        }
        storage::write_json(&to, &value).map_err(|error| {
            format!("The chats were restored, but {name} could not be written: {error}")
        })?;
    }
    Ok(())
}

pub fn restore(source: &Source, id: &str) -> Result<(), String> {
    let _working = working()?;
    if !list(&source.folder()).iter().any(|item| item["id"] == id) {
        return Err(MISSING.to_string());
    }
    let from = source.folder().join(id);
    replace_database(source, &from).map_err(|error| format!("{UNCHANGED}{error}"))?;
    restore_files(source, &from)
}

fn replace_database(source: &Source, from: &Path) -> Result<(), String> {
    create(source, "restore").map_err(|error| format!("{UNCOPIED}{error}"))?;
    let size = manifest(from).map_or(0, |manifest| manifest["size"].as_u64().unwrap_or(0));
    require_space(
        &source.data,
        "Restoring",
        size.saturating_mul(2).saturating_add(SPACE_MARGIN),
    )?;
    let (server, live) = database_of(&source.url)?;
    let staging = format!("{live}_restore");
    let previous = format!("{live}_previous");
    let mut admin = connect(&format!("{server}/postgres"))?;
    drop_database(&mut admin, &staging)?;
    admin
        .batch_execute(&format!("CREATE DATABASE {}", quoted(&staging)))
        .map_err(refused("prepare the restored database"))?;
    let loaded = load(&format!("{server}/{staging}"), from).and_then(|()| {
        drop_database(&mut admin, &previous)?;
        rename_pair(&mut admin, (live, &previous), (&staging, live))
    });
    if let Err(error) = loaded {
        let _ = drop_database(&mut admin, &staging);
        return Err(error);
    }
    if let Err(error) = Store::open_database(&source.url, source.data.clone()).map(drop) {
        rename_pair(&mut admin, (live, &staging), (&previous, live))?;
        return Err(format!("{UNOPENED}{error}"));
    }
    Ok(())
}

pub fn explain(message: &str) -> (Option<&'static str>, Map<String, Value>) {
    let mut values = Map::new();
    let mut put = |name: &str, value: &str| values.insert(name.to_string(), json!(value));
    let mut rest = message;
    for (name, lead) in [
        ("unchanged", UNCHANGED),
        ("uncopied", UNCOPIED),
        ("unopened", UNOPENED),
    ] {
        if let Some(after) = rest.strip_prefix(lead) {
            put(name, "yes");
            rest = after;
        }
    }
    let space = rest.split_once(" needs ").and_then(|(_, sizes)| {
        sizes
            .strip_suffix(" MB.")?
            .split_once(" MB free and this disk has ")
    });
    let damaged = rest
        .strip_prefix("That backup is damaged: ")
        .and_then(|after| after.strip_suffix(" is not complete."));
    let partial = rest
        .strip_prefix("The chats were restored, but ")
        .and_then(|after| after.split_once(" could not be written: "));
    let step = STEPS.iter().find_map(|(action, code)| {
        let cause = rest.strip_prefix(&format!("Could not {action}: "))?;
        Some((*code, cause))
    });
    let code = match rest {
        BUSY => Some("backup_busy"),
        MISSING => Some("backup_missing"),
        INCOMPLETE => Some("backup_incomplete"),
        INTERRUPTED => Some("backup_interrupted"),
        _ => {
            if let Some((need, free)) = space {
                put("need", need);
                put("free", free);
                Some("backup_space")
            } else if let Some(table) = damaged {
                put("table", table);
                Some("backup_damaged")
            } else if let Some((name, cause)) = partial {
                put("name", name);
                put("cause", cause);
                Some("backup_partial")
            } else if let Some((code, cause)) = step {
                put("cause", cause);
                Some(code)
            } else {
                put("cause", rest);
                None
            }
        }
    };
    (code, values)
}

pub fn state(folder: &Path) -> Value {
    storage::read_json(&folder.join(STATE))
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

pub fn set_state(folder: &Path, field: &str, value: Value) -> Result<(), String> {
    let _write = STATE_WRITE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut state = state(folder);
    state[field] = value;
    fs::create_dir_all(folder).map_err(failed("create the backup folder"))?;
    storage::write_json(&folder.join(STATE), &state)
        .map_err(|error| format!("Could not save the backup settings: {error}"))
}

pub fn enabled(folder: &Path) -> bool {
    state(folder)["enabled"] != json!(false)
}

pub fn run(source: &Source, kind: &str) -> Result<String, String> {
    let folder = source.folder();
    let result = backup(source, kind);
    let _ = set_state(&folder, "lastAttempt", json!(iso_now()));
    let failure = match &result {
        Ok(_) => Value::Null,
        Err(message) => {
            eprintln!("Nod could not back up: {message}");
            let reported = state(&folder)["failure"]["dismissed"].as_bool();
            json!({
                "message": message,
                "at": iso_now(),
                "dismissed": reported.unwrap_or(kind == "manual"),
            })
        }
    };
    let _ = set_state(&folder, "failure", failure);
    result
}

fn local(value: &Value) -> Option<NaiveDateTime> {
    DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|at| at.with_timezone(&Local).naive_local())
}

pub fn due(folder: &Path, now: NaiveDateTime) -> bool {
    let night = NaiveTime::from_hms_opt(NIGHT_HOUR, 0, 0).unwrap_or(NaiveTime::MIN);
    let tonight = now.date().and_time(night);
    let boundary = if now >= tonight {
        tonight
    } else {
        tonight.checked_sub_days(Days::new(1)).unwrap_or(tonight)
    };
    let newest = list(folder)
        .first()
        .and_then(|item| local(&item["createdAt"]));
    newest
        .max(local(&state(folder)["lastAttempt"]))
        .is_none_or(|last| last < boundary)
}

fn background(on: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
            THREAD_MODE_BACKGROUND_END,
        };
        SetThreadPriority(
            GetCurrentThread(),
            if on {
                THREAD_MODE_BACKGROUND_BEGIN
            } else {
                THREAD_MODE_BACKGROUND_END
            },
        );
    }
    #[cfg(not(windows))]
    let _ = on;
}

pub fn start_nightly(source: Source, busy: impl Fn() -> bool + Send + 'static) {
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(120));
        loop {
            let folder = source.folder();
            if enabled(&folder) && due(&folder, Local::now().naive_local()) && !busy() {
                background(true);
                let _ = run(&source, "nightly");
                background(false);
            }
            thread::sleep(Duration::from_secs(300));
        }
    });
}

pub fn request_restore(folder: &Path, id: &str) -> Result<(), String> {
    if !list(folder).iter().any(|item| item["id"] == id) {
        return Err(MISSING.to_string());
    }
    storage::write_json(&folder.join(PENDING), &json!({ "id": id }))
        .map_err(|error| format!("Could not prepare the restore: {error}"))
}

pub fn defer_update_backup(folder: &Path) -> Result<(), String> {
    set_state(folder, DEFERRED, json!(true))
}

pub fn run_deferred(source: &Source) {
    let folder = source.folder();
    if state(&folder)[DEFERRED] != json!(true) {
        return;
    }
    let _ = set_state(&folder, DEFERRED, Value::Null);
    if enabled(&folder) {
        let _ = run(source, "update");
    }
}

pub fn apply_pending(source: &Source) {
    let folder = source.folder();
    let marker = folder.join(PENDING);
    let Some(mut pending) = storage::read_json(&marker) else {
        return;
    };
    let tries = pending["tries"].as_u64().unwrap_or(0);
    let outcome = if tries < RESTORE_TRIES {
        pending["tries"] = json!(tries + 1);
        storage::write_json(&marker, &pending)
            .map_err(failed("start the restore"))
            .and_then(|()| restore(source, pending["id"].as_str().unwrap_or_default()))
    } else {
        Err(INTERRUPTED.to_string())
    };
    if let Err(message) = &outcome {
        eprintln!("Nod could not restore the backup: {message}");
    }
    let _ = set_state(
        &folder,
        "restore",
        json!({
            "ok": outcome.is_ok(),
            "message": outcome.err(),
            "at": iso_now(),
            "dismissed": false,
        }),
    );
    let _ = fs::remove_file(&marker);
}

#[cfg(test)]
mod tests {
    use super::*;

    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    struct Rig {
        _turn: MutexGuard<'static, ()>,
        source: Source,
        root: PathBuf,
        server: String,
        name: String,
    }

    impl Rig {
        fn new() -> Self {
            let turn = ONE_AT_A_TIME
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let url = std::env::var("NOD_TEST_DATABASE_URL")
                .expect("NOD_TEST_DATABASE_URL must point to a disposable PostgreSQL database");
            let server = database_of(&url).unwrap().0.to_string();
            let name = format!("nod_bk_test_{}", storage::random_hex(6));
            connect(&format!("{server}/postgres"))
                .unwrap()
                .batch_execute(&format!("CREATE DATABASE {name}"))
                .unwrap();
            let root = std::env::temp_dir().join(&name);
            fs::create_dir_all(&root).unwrap();
            let source = Source {
                url: format!("{server}/{name}"),
                data: root.clone(),
                profile: root.clone(),
            };
            Self {
                _turn: turn,
                source,
                root,
                server,
                name,
            }
        }

        fn store(&self) -> Store {
            Store::open_database(&self.source.url, self.root.clone()).unwrap()
        }

        fn ids(&self) -> Vec<String> {
            list(&self.source.folder())
                .iter()
                .map(|item| item["id"].as_str().unwrap().to_string())
                .collect()
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            if let Ok(mut admin) = connect(&format!("{}/postgres", self.server)) {
                for suffix in ["", "_restore", "_previous"] {
                    let _ = drop_database(&mut admin, &format!("{}{suffix}", self.name));
                }
            }
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_restore_brings_the_data_back_keeps_the_current_data_aside_and_holds_back_past_work() {
        let rig = Rig::new();
        let store = rig.store();
        store
            .put("messages", "m1", &json!({ "text": "kept" }))
            .unwrap();
        for (collection, record) in [
            ("approvals", json!({ "status": "pending" })),
            ("approvals-done", json!({ "status": "pending" })),
            ("schedules", json!({ "enabled": true })),
            ("channel_outbox", json!({ "state": "pending" })),
            ("tasks", json!({ "nextCheck": "2026-01-01T00:00:00Z" })),
        ] {
            store.put(collection, "a", &record).unwrap();
        }
        store.set_setting("preferences", &json!({ "proactivePaused": false }));
        let blob = store.put_blob(&[0, 159, 146, 150]).unwrap();
        let settings = rig.root.join("settings.json");
        fs::write(&settings, r#"{"computerDirectory":"D:\\old","welcome":1}"#).unwrap();
        let id = run(&rig.source, "manual").unwrap();

        store
            .put("messages", "m2", &json!({ "text": "later" }))
            .unwrap();
        store.delete_blob(&blob);
        fs::write(&settings, r#"{"computerDirectory":"E:\\now","welcome":2}"#).unwrap();
        drop(store);
        request_restore(&rig.source.folder(), &id).unwrap();
        apply_pending(&rig.source);

        let outcome = state(&rig.source.folder())["restore"].clone();
        assert_eq!(outcome["ok"], json!(true), "{outcome}");
        let store = rig.store();
        let get = |collection: &str, id: &str| store.get(collection, id).unwrap_or_default();
        assert_eq!(get("messages", "m1")["text"], "kept");
        assert!(store.get("messages", "m2").is_none());
        assert_eq!(store.get_blob(&blob).unwrap(), vec![0, 159, 146, 150]);
        assert_eq!(get("approvals", "a")["status"], "expired");
        assert_eq!(get("approvals-done", "a")["status"], "pending");
        assert_eq!(get("schedules", "a")["enabled"], false);
        assert_eq!(get("channel_outbox", "a")["state"], "discarded");
        assert!(get("tasks", "a").get("nextCheck").is_none());
        assert_eq!(
            store.setting("preferences").unwrap()["proactivePaused"],
            true
        );
        store.put("messages", "m3", &json!({})).unwrap();
        assert_eq!(store.all("messages").len(), 2);
        let restored = storage::read_json(&settings).unwrap();
        assert_eq!(restored["computerDirectory"], "E:\\now");
        assert_eq!(restored["welcome"], 1);
        drop(store);

        let aside = list(&rig.source.folder());
        let aside = aside.iter().find(|item| item["kind"] == "restore").unwrap();
        restore(&rig.source, aside["id"].as_str().unwrap()).unwrap();
        assert!(rig.store().get("messages", "m2").is_some());
    }

    #[test]
    fn a_reason_keeps_its_cause_from_windows_or_the_database_under_a_stable_code() {
        let denied = "Your current data is unchanged. Nod could not keep a copy of it first. Could not write the backup: Access is denied. (os error 5)";
        let (code, values) = explain(denied);
        assert_eq!(code, Some("backup_files"));
        assert_eq!(values["unchanged"], "yes");
        assert_eq!(values["uncopied"], "yes");
        assert_eq!(values["cause"], "Access is denied. (os error 5)");
        let (code, values) = explain("db error: FATAL: the database is starting up");
        assert_eq!(code, None);
        assert_eq!(
            values["cause"],
            "db error: FATAL: the database is starting up"
        );
        assert_eq!(explain(BUSY).0, Some("backup_busy"));
    }

    #[test]
    fn only_the_newest_seven_stay_and_a_failure_or_damaged_backup_loses_nothing() {
        let rig = Rig::new();
        let store = rig.store();
        store
            .put("messages", "m1", &json!({ "text": "kept" }))
            .unwrap();
        for _ in 0..KEEP + 2 {
            run(&rig.source, "nightly").unwrap();
        }
        let kept = rig.ids();
        assert_eq!(kept.len(), KEEP);

        let broken = Source {
            url: format!("{}/{}_missing", rig.server, rig.name),
            ..rig.source.clone()
        };
        assert!(
            run(&broken, "nightly")
                .unwrap_err()
                .contains("does not exist")
        );
        assert_eq!(rig.ids(), kept);
        let folder = rig.source.folder();
        assert_eq!(state(&folder)["failure"]["dismissed"], false);
        set_state(&folder, "failure", json!({ "dismissed": true })).unwrap();
        run(&broken, "nightly").unwrap_err();
        assert_eq!(state(&folder)["failure"]["dismissed"], true);
        assert!(
            !fs::read_dir(&folder)
                .unwrap()
                .flatten()
                .any(|entry| { entry.file_name().to_string_lossy().ends_with(PARTIAL) })
        );

        drop(store);
        fs::write(folder.join(&kept[0]).join("docs.copy.gz"), b"broken").unwrap();
        assert!(restore(&rig.source, &kept[0]).is_err());
        assert!(restore(&rig.source, "..").is_err());
        assert_eq!(rig.store().get("messages", "m1").unwrap()["text"], "kept");
    }

    #[test]
    fn a_much_fuller_backup_outlives_an_emptied_database() {
        let rig = Rig::new();
        let store = rig.store();
        for number in 0..40 {
            store
                .put("messages", &format!("m{number}"), &json!({}))
                .unwrap();
        }
        let full = run(&rig.source, "nightly").unwrap();
        for number in 1..40 {
            store.delete("messages", &format!("m{number}"));
        }
        for _ in 0..KEEP + 2 {
            run(&rig.source, "nightly").unwrap();
        }
        let kept = rig.ids();
        assert_eq!(kept.len(), KEEP + 1);
        assert_eq!(kept.last(), Some(&full));
    }

    #[cfg(windows)]
    #[test]
    fn a_restore_without_room_is_refused_and_keeps_the_current_data() {
        let rig = Rig::new();
        let store = rig.store();
        for id in ["m0", "m1"] {
            store.put("messages", id, &json!({})).unwrap();
        }
        let full = run(&rig.source, "manual").unwrap();
        store.delete("messages", "m1");
        drop(store);

        let file = rig.source.folder().join(&full).join(MANIFEST);
        let mut manifest = storage::read_json(&file).unwrap();
        assert!(manifest["size"].as_u64().unwrap() > 0);
        manifest["size"] = json!(u64::MAX / 4);
        storage::write_json(&file, &manifest).unwrap();
        let refused = restore(&rig.source, &full).unwrap_err();
        assert!(
            refused.contains("Your current data is unchanged. Restoring needs"),
            "{refused}"
        );
        let (code, values) = explain(&refused);
        assert_eq!(code, Some("backup_space"), "{values:?}");
        assert_eq!(values["unchanged"], "yes");
        assert!(values["need"].as_str().unwrap().parse::<u64>().unwrap() > 0);
        assert_eq!(rig.store().all("messages").len(), 1);
    }

    #[test]
    fn a_backup_planned_at_shutdown_is_made_once_before_the_next_start_opens_the_data() {
        let rig = Rig::new();
        drop(rig.store());
        run_deferred(&rig.source);
        assert!(rig.ids().is_empty());
        defer_update_backup(&rig.source.folder()).unwrap();
        run_deferred(&rig.source);
        run_deferred(&rig.source);
        let made = list(&rig.source.folder());
        assert_eq!(made.len(), 1);
        assert_eq!(made[0]["kind"], "update");
    }

    #[test]
    fn power_off_leaves_no_half_backup_and_an_interrupted_restore_finishes_at_the_next_start() {
        let rig = Rig::new();
        let store = rig.store();
        store.put("messages", "m1", &json!({})).unwrap();
        let id = run(&rig.source, "manual").unwrap();
        let folder = rig.source.folder();
        let half = folder.join(format!("2099-01-01_000000{PARTIAL}"));
        for unfinished in [&half, &folder.join("2099-01-02_000000")] {
            fs::create_dir_all(unfinished).unwrap();
            fs::write(unfinished.join("docs.copy.gz"), b"half").unwrap();
        }
        assert_eq!(rig.ids(), vec![id.clone()]);
        assert!(request_restore(&folder, "2099-01-02_000000").is_err());
        run(&rig.source, "manual").unwrap();
        assert!(!half.exists());

        store.put("messages", "m2", &json!({})).unwrap();
        drop(store);
        connect(&format!("{}/postgres", rig.server))
            .unwrap()
            .batch_execute(&format!("CREATE DATABASE {}_restore", rig.name))
            .unwrap();
        let marker = folder.join(PENDING);
        storage::write_json(&marker, &json!({ "id": id, "tries": RESTORE_TRIES })).unwrap();
        apply_pending(&rig.source);
        assert_eq!(state(&folder)["restore"]["ok"], false);
        assert!(!marker.exists());
        assert_eq!(rig.store().all("messages").len(), 2);

        storage::write_json(&marker, &json!({ "id": id, "tries": 1 })).unwrap();
        apply_pending(&rig.source);
        assert_eq!(state(&folder)["restore"]["ok"], true);
        assert!(!marker.exists());
        assert_eq!(rig.store().all("messages").len(), 1);
    }

    #[test]
    fn a_backup_covers_every_table_and_column_of_the_database() {
        let rig = Rig::new();
        drop(rig.store());
        let found: Vec<(String, String)> = connect(&rig.source.url)
            .unwrap()
            .query(
                "SELECT table_name::text, string_agg(column_name::text, ',' ORDER BY ordinal_position) FROM information_schema.columns WHERE table_schema = 'public' GROUP BY table_name ORDER BY table_name",
                &[],
            )
            .unwrap()
            .iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect();
        let mut listed: Vec<(String, String)> = TABLES
            .iter()
            .map(|(table, columns)| (table.to_string(), columns.to_string()))
            .collect();
        listed.sort();
        assert_eq!(found, listed);
    }

    #[test]
    fn a_backup_is_due_once_each_night_or_at_the_next_start() {
        let folder = std::env::temp_dir().join(format!("nod-bk-due-{}", storage::random_hex(6)));
        let day = Local::now().date_naive();
        let at = |days: u64, hour: u32| (day - Days::new(days)).and_hms_opt(hour, 0, 0).unwrap();
        let tried = |when: NaiveDateTime| {
            let when = when.and_local_timezone(Local).earliest().unwrap();
            set_state(&folder, "lastAttempt", json!(when.to_rfc3339())).unwrap();
        };
        assert!(due(&folder, at(0, 12)));
        tried(at(1, 4));
        assert!(!due(&folder, at(0, 2)));
        assert!(due(&folder, at(0, 4)));
        tried(at(0, 4));
        assert!(!due(&folder, at(0, 23)));
        let _ = fs::remove_dir_all(folder);
    }
}
