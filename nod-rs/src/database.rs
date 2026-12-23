use crate::runtime::storage;
use postgres::NoTls;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

const VERSION: u8 = 1;
const PASSWORD_BYTES: usize = 32;
const START_ATTEMPTS: u8 = 3;
const WINDOWS_DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;
const WINDOWS_POSTGRES_FILES: [&str; 10] = [
    "initdb.exe",
    "postgres.exe",
    "pg_ctl.exe",
    "libpq.dll",
    "libintl-9.dll",
    "libiconv-2.dll",
    "libcrypto-3-x64.dll",
    "libssl-3-x64.dll",
    "icuuc67.dll",
    "icudt67.dll",
];

static RUNNING: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);

pub fn start() -> Result<String, String> {
    let root = crate::db::data_directory().join("database");
    create_directory(&root)?;
    let state_path = root.join("state.json");
    let saved = read_state(&state_path)?;
    let data = native_path(&root.join("data"));
    if let Some(state) = &saved
        && data.join("postmaster.pid").is_file()
        && let Some(url) = resumed(state)
    {
        if let Ok(bin) = postgres_bin() {
            *RUNNING.lock().unwrap_or_else(|error| error.into_inner()) =
                Some((native_path(&bin), data));
        }
        return Ok(url);
    }
    if saved.is_none() && data.join("PG_VERSION").is_file() {
        return Err(format!(
            "Nod's database settings are missing, so Nod can't open its saved database. Remove {} to start a new one.",
            data.display()
        ));
    }
    clear_stale_lock(&data);
    let password = match saved
        .as_ref()
        .and_then(|state| state["password"].as_str())
        .map(str::to_string)
    {
        Some(value) => value,
        None => storage::try_random_hex(PASSWORD_BYTES)
            .map_err(|error| format!("Could not generate database credentials: {error}"))?,
    };
    let bin = native_path(&postgres_bin()?);
    let log = native_path(&root.join("postgres.log"));
    let mut last = String::new();
    for attempt in 0..START_ATTEMPTS {
        let port = free_port()?;
        write_state(
            &state_path,
            &json!({ "version": VERSION, "password": password, "port": port }),
        )?;
        if !data.join("PG_VERSION").is_file() {
            initdb(&bin, &root, &data, &password)?;
        }
        match start_ctl(&bin, &data, &log, port).and_then(|()| create_database(port, &password)) {
            Ok(()) => {
                *RUNNING.lock().unwrap_or_else(|error| error.into_inner()) = Some((bin, data));
                return Ok(url(port, &password));
            }
            Err(error) => last = error,
        }
        if attempt + 1 < START_ATTEMPTS {
            thread::sleep(Duration::from_millis(500));
        }
    }
    Err(last)
}

pub fn stop() {
    let Some((bin, data)) = RUNNING
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take()
    else {
        return;
    };
    let _ = command(&bin.join(tool("pg_ctl")))
        .arg("stop")
        .arg("--pgdata")
        .arg(&data)
        .arg("--mode")
        .arg("fast")
        .arg("--wait")
        .arg("--timeout")
        .arg("60")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn lock_predates_boot(lock: &str, boot: u64) -> bool {
    lock.lines()
        .nth(2)
        .and_then(|line| line.trim().parse::<u64>().ok())
        .is_some_and(|started| started.saturating_add(1) < boot)
}

#[cfg(windows)]
fn boot_time() -> Option<u64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let uptime = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    now.checked_sub(uptime)
}

#[cfg(not(windows))]
fn boot_time() -> Option<u64> {
    None
}

fn clear_stale_lock(data: &Path) {
    let lock = data.join("postmaster.pid");
    let (Ok(text), Some(boot)) = (fs::read_to_string(&lock), boot_time()) else {
        return;
    };
    if lock_predates_boot(&text, boot) {
        let _ = fs::remove_file(&lock);
    }
}

fn url(port: u16, password: &str) -> String {
    format!("postgres://nod:{password}@127.0.0.1:{port}/nod")
}

fn resumed(state: &Value) -> Option<String> {
    let password = state["password"].as_str()?;
    let port = u16::try_from(state["port"].as_u64()?).ok()?;
    connect(port, password, "postgres").ok()?;
    Some(url(port, password))
}

fn create_directory(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))
}

fn postgres_bin() -> Result<PathBuf, String> {
    if let Ok(value) = std::env::var("NOD_POSTGRES_BIN")
        && !value.trim().is_empty()
    {
        return Ok(PathBuf::from(value));
    }
    let exe = std::env::current_exe()
        .map_err(|error| format!("Could not locate the Nod binary: {error}"))?;
    let base = exe.parent().unwrap_or(Path::new("."));
    for candidate in [
        base.join("postgres").join("bin"),
        base.join("..")
            .join("lib")
            .join("nod")
            .join("postgres")
            .join("bin"),
        base.join("..")
            .join("Resources")
            .join("postgres")
            .join("bin"),
    ] {
        if candidate.join(tool("initdb")).is_file() {
            let missing = missing_postgres_files(&candidate, cfg!(windows));
            if !missing.is_empty() {
                return Err(format!(
                    "Nod's database files are missing from the installation ({}). Reinstall Nod or check whether security software quarantined files in the Nod folder.",
                    missing.join(", ")
                ));
            }
            return Ok(candidate);
        }
    }
    Err("Nod's bundled PostgreSQL is missing. Reinstall Nod.".to_string())
}

fn missing_postgres_files(bin: &Path, windows: bool) -> Vec<&'static str> {
    if !windows {
        return Vec::new();
    }
    WINDOWS_POSTGRES_FILES
        .into_iter()
        .filter(|name| !bin.join(name).is_file())
        .collect()
}

fn tool_failure(action: &str, code: Option<i32>, detail: &str) -> String {
    if code == Some(WINDOWS_DLL_NOT_FOUND) {
        return format!(
            "{action}: Windows could not load a required library (0xC0000135). Install the latest Microsoft Visual C++ Redistributable (x64) or reinstall Nod, and check whether security software is blocking Nod's database files."
        );
    }
    format!("{action}: {detail}")
}

fn tool(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn read_state(path: &Path) -> Result<Option<Value>, String> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!("Nod could not read its database settings: {error}"));
        }
    };
    let state = serde_json::from_str::<Value>(&raw)
        .map_err(|error| format!("Nod could not read its database settings: {error}"))?;
    if !valid_state(&state) {
        return Err("Nod's database settings are invalid.".to_string());
    }
    Ok(Some(state))
}

fn valid_state(state: &Value) -> bool {
    state.get("version").and_then(Value::as_u64) == Some(VERSION as u64)
        && state
            .get("password")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                value.len() == PASSWORD_BYTES * 2
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
        && state
            .get("port")
            .and_then(Value::as_u64)
            .is_some_and(|port| port > 0 && port <= u16::MAX as u64)
}

fn write_state(path: &Path, value: &Value) -> Result<(), String> {
    let temporary = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|error| format!("Could not write the database settings: {error}"))?;
    file.write_all(value.to_string().as_bytes())
        .map_err(|error| format!("Could not write the database settings: {error}"))?;
    file.sync_all().ok();
    drop(file);
    fs::rename(&temporary, path)
        .map_err(|error| format!("Could not save the database settings: {error}"))
}

fn initdb(bin: &Path, root: &Path, data: &Path, password: &str) -> Result<(), String> {
    let password_file = native_path(&root.join("password.tmp"));
    fs::write(&password_file, format!("{password}\n"))
        .map_err(|error| format!("Could not create the database password: {error}"))?;
    let result = command(&bin.join(tool("initdb")))
        .arg("--pgdata")
        .arg(data)
        .arg("--username")
        .arg("nod")
        .arg("--auth")
        .arg("scram-sha-256")
        .arg("--pwfile")
        .arg(&password_file)
        .arg("--encoding")
        .arg("UTF8")
        .arg("--no-locale")
        .arg("--locale-provider")
        .arg("builtin")
        .arg("--builtin-locale")
        .arg("C.UTF-8")
        .arg("--no-instructions")
        .output();
    let _ = fs::remove_file(&password_file);
    let output = result.map_err(|error| format!("Could not create Nod's database: {error}"))?;
    if !output.status.success() {
        return Err(tool_failure(
            "Could not create Nod's database",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    let config = data.join("postgresql.conf");
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(&config)
        .map_err(|error| format!("Could not configure Nod's database: {error}"))?;
    file.write_all(
        b"\nlisten_addresses = '127.0.0.1'\nunix_socket_directories = ''\ntimezone = 'UTC'\nlog_timezone = 'UTC'\n",
    )
    .map_err(|error| format!("Could not configure Nod's database: {error}"))
}

fn start_ctl(bin: &Path, data: &Path, log: &Path, port: u16) -> Result<(), String> {
    let status = command(&bin.join(tool("pg_ctl")))
        .arg("start")
        .arg("--pgdata")
        .arg(data)
        .arg("--log")
        .arg(log)
        .arg("--wait")
        .arg("--timeout")
        .arg("300")
        .arg("--options")
        .arg(format!("-p {port}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("Could not start Nod's database: {error}"))?;
    if !status.success() {
        let details = fs::read_to_string(log).unwrap_or_default();
        let tail = details
            .chars()
            .rev()
            .take(4000)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>();
        return Err(tool_failure(
            "Could not start Nod's database",
            status.code(),
            &tail,
        ));
    }
    Ok(())
}

fn create_database(port: u16, password: &str) -> Result<(), String> {
    let mut client = connect(port, password, "postgres")?;
    let exists = client
        .query_opt("SELECT 1 FROM pg_database WHERE datname='nod'", &[])
        .map_err(|error| format!("Could not read Nod's database: {error}"))?
        .is_some();
    if !exists {
        client
            .batch_execute("CREATE DATABASE nod")
            .map_err(|error| format!("Could not create Nod's database: {error}"))?;
    }
    Ok(())
}

fn connect(port: u16, password: &str, database: &str) -> Result<postgres::Client, String> {
    postgres::Client::connect(
        &format!("postgres://nod:{password}@127.0.0.1:{port}/{database}?connect_timeout=10"),
        NoTls,
    )
    .map_err(|error| format!("The database is unavailable: {error}"))
}

fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("Could not reserve a database port: {error}"))?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|error| format!("Could not read the database port: {error}"))
}

fn command(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.env_clear();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
        let root = std::env::var("SYSTEMROOT").unwrap_or_else(|_| "C:\\Windows".to_string());
        for name in ["SYSTEMROOT", "USERPROFILE", "LOCALAPPDATA", "TEMP", "TMP"] {
            if let Ok(value) = std::env::var(name) {
                command.env(name, value);
            }
        }
        let system32 = Path::new(&root).join("System32");
        let search = match path.parent() {
            Some(bin) => std::env::join_paths([bin, system32.as_path()])
                .unwrap_or_else(|_| system32.clone().into_os_string()),
            None => system32.into_os_string(),
        };
        command.env("PATH", search);
    }
    #[cfg(not(windows))]
    {
        command.env("PATH", "/usr/bin:/bin");
        if let Ok(home) = std::env::var("HOME") {
            command.env("HOME", home);
        }
    }
    command
}

#[cfg(windows)]
fn native_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text
        .bytes()
        .all(|byte| byte.is_ascii_graphic() || byte == b' ')
    {
        return path.to_path_buf();
    }
    let root = std::env::var("SYSTEMROOT").unwrap_or_else(|_| "C:\\Windows".to_string());
    let powershell = Path::new(&root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let mut command = command(&powershell);
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(New-Object -ComObject Scripting.FileSystemObject).GetFolder($env:NOD_LONG_PATH).ShortPath",
        ])
        .env("NOD_LONG_PATH", text.as_ref())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let short = command
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && value.is_ascii());
    match short {
        Some(value) => PathBuf::from(value),
        None => path.to_path_buf(),
    }
}

#[cfg(not(windows))]
fn native_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_install_missing_database_files_names_them() {
        let bin = std::env::temp_dir().join(format!("nod-pg-bin-{}", std::process::id()));
        fs::create_dir_all(&bin).unwrap();
        for name in WINDOWS_POSTGRES_FILES {
            fs::write(bin.join(name), b"").unwrap();
        }
        assert!(missing_postgres_files(&bin, true).is_empty());
        fs::remove_file(bin.join("icuuc67.dll")).unwrap();
        fs::remove_file(bin.join("libpq.dll")).unwrap();
        assert_eq!(
            missing_postgres_files(&bin, true),
            vec!["libpq.dll", "icuuc67.dll"]
        );
        assert!(missing_postgres_files(&bin, false).is_empty());
        let _ = fs::remove_dir_all(bin);
        assert!(
            tool_failure("Could not start", Some(WINDOWS_DLL_NOT_FOUND), "").contains("0xC0000135")
        );
        assert_eq!(
            tool_failure("Could not start", Some(1), "bad config"),
            "Could not start: bad config"
        );
    }

    #[test]
    fn a_lock_written_before_the_computer_started_is_stale() {
        let lock = "4242\n/data\n1000\n55432\n\n\n\n1\n";
        assert!(lock_predates_boot(lock, 5000));
        assert!(!lock_predates_boot(lock, 1000));
        assert!(!lock_predates_boot(lock, 900));
        assert!(!lock_predates_boot("4242\n/data\nsoon\n", 5000));
    }

    #[test]
    fn state_requires_a_lowercase_password_and_a_real_port() {
        assert!(valid_state(&json!({
            "version": 1,
            "password": "a".repeat(64),
            "port": 5432,
        })));
        assert!(!valid_state(&json!({
            "version": 1,
            "password": "A".repeat(64),
            "port": 5432,
        })));
        assert!(!valid_state(&json!({
            "version": 1,
            "password": "a".repeat(63),
            "port": 5432,
        })));
        assert!(!valid_state(&json!({
            "version": 1,
            "password": "a".repeat(64),
            "port": 0,
        })));
        assert!(!valid_state(&json!({
            "version": 2,
            "password": "a".repeat(64),
            "port": 5432,
        })));
    }
}
