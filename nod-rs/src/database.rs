use crate::runtime::storage;
use postgres::NoTls;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

const VERSION: u8 = 1;

pub fn start() -> Result<String, String> {
    let root = crate::db::data_directory().join("database");
    fs::create_dir_all(&root)
        .map_err(|error| format!("Could not create {}: {error}", root.display()))?;
    let state_path = root.join("state.json");
    let mut state = read_state(&state_path);
    if let Some(port) = state.get("port").and_then(Value::as_u64)
        && let Some(password) = state.get("password").and_then(Value::as_str)
        && connect(port as u16, password, "postgres").is_ok()
    {
        return Ok(url(port as u16, password));
    }
    let bin = postgres_bin()?;
    let data = root.join("data");
    let password = state
        .get("password")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| storage::random_hex(32));
    if !data.join("PG_VERSION").is_file() {
        initdb(&bin, &root, &data, &password)?;
    }
    let port = free_port()?;
    start_ctl(&bin, &data, &root, port)?;
    state = json!({ "version": VERSION, "password": password, "port": port });
    write_state(&state_path, &state)?;
    create_database(port, &password)?;
    for _ in 0..60 {
        if connect(port, &password, "nod").is_ok() {
            return Ok(url(port, &password));
        }
        thread::sleep(Duration::from_millis(500));
    }
    Err("Nod's database did not become ready.".to_string())
}

fn url(port: u16, password: &str) -> String {
    format!("postgres://nod:{password}@127.0.0.1:{port}/nod")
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
            return Ok(candidate);
        }
    }
    Err("Nod's bundled PostgreSQL is missing. Reinstall Nod.".to_string())
}

fn tool(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn read_state(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|value| value.get("version").and_then(Value::as_u64) == Some(VERSION as u64))
        .unwrap_or(Value::Null)
}

fn write_state(path: &Path, value: &Value) -> Result<(), String> {
    let temporary = path.with_extension("tmp");
    let mut file = fs::File::create(&temporary)
        .map_err(|error| format!("Could not write the database settings: {error}"))?;
    file.write_all(value.to_string().as_bytes())
        .map_err(|error| format!("Could not write the database settings: {error}"))?;
    file.sync_all().ok();
    drop(file);
    fs::rename(&temporary, path)
        .map_err(|error| format!("Could not save the database settings: {error}"))?;
    Ok(())
}

fn initdb(bin: &Path, root: &Path, data: &Path, password: &str) -> Result<(), String> {
    let password_file = root.join("password.tmp");
    if data.exists() {
        fs::remove_dir_all(data)
            .map_err(|error| format!("Could not reset Nod's database: {error}"))?;
    }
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
        .arg("--no-instructions")
        .output();
    let _ = fs::remove_file(&password_file);
    let output = result.map_err(|error| format!("Could not create Nod's database: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not create Nod's database: {}",
            String::from_utf8_lossy(&output.stderr).trim()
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
    .map_err(|error| format!("Could not configure Nod's database: {error}"))?;
    Ok(())
}

fn start_ctl(bin: &Path, data: &Path, root: &Path, port: u16) -> Result<(), String> {
    let log = root.join("postgres.log");
    let output = command(&bin.join(tool("pg_ctl")))
        .arg("start")
        .arg("--pgdata")
        .arg(data)
        .arg("--log")
        .arg(&log)
        .arg("--wait")
        .arg("--timeout")
        .arg("300")
        .arg("--options")
        .arg(format!("-p {port}"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("Could not start Nod's database: {error}"))?;
    if !output.success() {
        let details = fs::read_to_string(&log)
            .unwrap_or_default()
            .chars()
            .rev()
            .take(4000)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>();
        return Err(format!("Could not start Nod's database: {details}"));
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
        &format!("postgres://nod:{password}@127.0.0.1:{port}/{database}"),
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
    #[allow(unused_mut)]
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}
