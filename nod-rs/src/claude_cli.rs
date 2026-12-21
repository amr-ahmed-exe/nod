use crate::util::{derived_uuid, sha256_hex, try_random_base64url};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MINIMUM_VERSION: [u32; 3] = [2, 1, 280];
const TOOL_PREFIX: &str = "mcp__nod__";
const UPSTREAM: &str = "https://api.anthropic.com";
const TURN_LIMIT: usize = 3;
const LINE_CAP: usize = 4 * 1024 * 1024;
const REQUEST_CAP: usize = 16 * 1024 * 1024;
const ERROR_BODY_CAP: usize = 64 * 1024;
const STATUS_TIMEOUT: Duration = Duration::from_secs(8);
const PICKER_TIMEOUT: Duration = Duration::from_secs(30);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(600);
const ACK_TIMEOUT: Duration = Duration::from_secs(30);
const START_TIMEOUT: Duration = Duration::from_secs(90);
const TURN_TIMEOUT: Duration = Duration::from_secs(1800);
const FRESH_FOR: Duration = Duration::from_secs(600);

pub const INSTALL_HINT: &str = "Nod could not find Claude Code on this computer. Install it with Anthropic's installer: `curl -fsSL https://claude.ai/install.sh | bash` on macOS or Linux, or `irm https://claude.ai/install.ps1 | iex` in PowerShell on Windows. Then run `claude auth login` and connect again.";
const LOGIN_HINT: &str =
    "Claude Code is not signed in to a Claude plan. Run `claude auth login`, then connect again.";
const RECONNECT_HINT: &str = "Reconnect the Claude plan in Settings > Models.";

const POSIX_HOME_PREFIXES: [&str; 13] = [
    ".local/bin",
    ".claude/local",
    "bin",
    ".npm-global/bin",
    ".bun/bin",
    ".volta/bin",
    "Library/pnpm",
    ".local/share/pnpm",
    ".nvm/versions/node/*/bin",
    ".local/share/fnm/node-versions/*/installation/bin",
    "Library/Application Support/fnm/node-versions/*/installation/bin",
    ".local/share/mise/installs/node/*/bin",
    ".asdf/installs/nodejs/*/bin",
];
const WINDOWS_HOME_PREFIXES: [&str; 11] = [
    ".local/bin",
    ".claude/local",
    "bin",
    ".bun/bin",
    ".volta/bin",
    "AppData/Roaming/npm",
    "AppData/Local/pnpm",
    "AppData/Roaming/nvm/*",
    "AppData/Roaming/fnm/node-versions/*/installation",
    "AppData/Local/fnm/node-versions/*/installation",
    "AppData/Local/mise/installs/node/*",
];
const FIXED_CHILD_ENV: [(&str, &str); 16] = [
    ("CLAUDE_CODE_ENTRYPOINT", "nod"),
    ("CLAUDE_CODE_DISABLE_ARTIFACT", "1"),
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
    ("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1"),
    ("CLAUDE_CODE_DISABLE_FILE_MENTIONS", "1"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ("CLAUDE_CODE_DISABLE_TERMINAL_TITLE", "1"),
    ("CLAUDE_CODE_TOTAL_TOKENS_REMINDER", "off"),
    ("CLAUDE_CODE_MAX_RETRIES", "0"),
    ("DISABLE_AUTOUPDATER", "1"),
    ("DISABLE_TELEMETRY", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("DISABLE_FEEDBACK_COMMAND", "1"),
    ("DISABLE_AUTO_COMPACT", "1"),
    ("DISABLE_COMPACT", "1"),
    ("ENABLE_TOOL_SEARCH", "false"),
];
const DROPPED_CHILD_ENV: [&str; 9] = [
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_EXTRA_BODY",
    "CLAUDE_CODE_EFFORT_LEVEL",
    "CLAUDE_CODE_SIMPLE",
    "MCP_TOOL_TIMEOUT",
    "CLAUDE_CONFIG_DIR",
];
const SECRET_SUFFIXES: [&str; 5] = ["_API_KEY", "_SECRET", "_TOKEN", "_PASSWORD", "_ACCESS_KEY"];

#[derive(Debug, Clone)]
pub struct CliError {
    pub message: String,
    pub reconnect: bool,
}

impl CliError {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            reconnect: false,
        }
    }

    fn reconnect(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            reconnect: true,
        }
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub account_id: String,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub config_dir: Option<String>,
    pub checked_at: i64,
}

impl Account {
    pub fn to_json(&self) -> Value {
        let mut value = json!({ "accountId": self.account_id, "checkedAt": self.checked_at });
        if let Some(email) = &self.email {
            value["email"] = json!(email);
        }
        if let Some(plan) = &self.plan {
            value["plan"] = json!(plan);
        }
        if let Some(config_dir) = &self.config_dir {
            value["configDir"] = json!(config_dir);
        }
        value
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        let account_id = value.get("accountId")?.as_str()?.trim().to_string();
        if account_id.is_empty() || account_id.len() > 1000 {
            return None;
        }
        let optional = |key: &str, limit: usize| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.len() <= limit)
                .map(str::to_string)
        };
        Some(Self {
            account_id,
            email: optional("email", 320),
            plan: optional("plan", 100),
            config_dir: optional("configDir", 2000),
            checked_at: value.get("checkedAt").and_then(Value::as_i64).unwrap_or(0),
        })
    }
}

#[derive(Debug, Clone)]
pub struct PickerModel {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Default, Clone)]
struct AuthStatus {
    logged_in: bool,
    auth_method: String,
    api_provider: String,
    email: Option<String>,
    org_id: Option<String>,
    subscription_type: Option<String>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn executable(candidate: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(candidate) else {
        return false;
    };
    #[cfg(unix)]
    let runnable = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let runnable = true;
    metadata.is_file() && runnable
}

fn natural_key(name: &str) -> Vec<(bool, u64, String)> {
    let mut parts = Vec::new();
    let mut digits = String::new();
    let mut letters = String::new();
    for character in name.chars() {
        if character.is_ascii_digit() {
            if !letters.is_empty() {
                parts.push((false, 0, std::mem::take(&mut letters)));
            }
            digits.push(character);
        } else {
            if !digits.is_empty() {
                parts.push((true, digits.parse().unwrap_or(0), String::new()));
                digits.clear();
            }
            letters.push(character);
        }
    }
    if !digits.is_empty() {
        parts.push((true, digits.parse().unwrap_or(0), String::new()));
    }
    if !letters.is_empty() {
        parts.push((false, 0, letters));
    }
    parts
}

fn expand_folders(base: &Path, pattern: &str) -> Vec<PathBuf> {
    let Some(star) = pattern.find('*') else {
        return vec![if pattern.is_empty() {
            base.to_path_buf()
        } else {
            base.join(pattern)
        }];
    };
    let before = pattern[..star].trim_end_matches(['/', '\\']);
    let after = pattern[star + 1..].trim_start_matches(['/', '\\']);
    let parent = if before.is_empty() {
        base.to_path_buf()
    } else {
        base.join(before)
    };
    let Ok(entries) = std::fs::read_dir(&parent) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_by_key(|name| std::cmp::Reverse(natural_key(name)));
    names
        .into_iter()
        .map(|name| {
            if after.is_empty() {
                parent.join(name)
            } else {
                parent.join(name).join(after)
            }
        })
        .collect()
}

fn env_managed_folders(env: &HashMap<String, String>) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    let mut add = |name: &str, pattern: &str| {
        if let Some(base) = env
            .get(name)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
        {
            folders.extend(expand_folders(Path::new(base), pattern));
        }
    };
    add("PNPM_HOME", "");
    if cfg!(windows) {
        add("APPDATA", "npm");
        add("LOCALAPPDATA", "pnpm");
        add("NVM_HOME", "*");
        add("FNM_DIR", "node-versions/*/installation");
        add("APPDATA", "fnm/node-versions/*/installation");
        add("LOCALAPPDATA", "fnm/node-versions/*/installation");
        add("MISE_DATA_DIR", "installs/node/*");
        add("LOCALAPPDATA", "mise/installs/node/*");
    } else {
        add("NVM_DIR", "versions/node/*/bin");
        add("FNM_DIR", "node-versions/*/installation/bin");
        add("XDG_DATA_HOME", "pnpm");
        add("XDG_DATA_HOME", "fnm/node-versions/*/installation/bin");
        add("MISE_DATA_DIR", "installs/node/*/bin");
        add("XDG_DATA_HOME", "mise/installs/node/*/bin");
        add("ASDF_DATA_DIR", "installs/nodejs/*/bin");
    }
    folders
}

fn environment() -> HashMap<String, String> {
    std::env::vars()
        .map(|(name, value)| (name.to_ascii_uppercase(), value))
        .collect()
}

pub fn resolve(env: &HashMap<String, String>) -> Option<PathBuf> {
    if let Some(over) = env
        .get("NOD_CLAUDE_PATH")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        let path = PathBuf::from(over);
        return executable(&path).then_some(path);
    }
    let mut prefixes: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !prefixes.contains(&path) {
            prefixes.push(path);
        }
    };
    if let Some(path) = env.get("PATH") {
        for folder in std::env::split_paths(OsStr::new(path)) {
            if !folder.as_os_str().is_empty() {
                push(folder);
            }
        }
    }
    for folder in env_managed_folders(env) {
        push(folder);
    }
    if let Some(home) = env.get("HOME").or_else(|| env.get("USERPROFILE")) {
        let list: &[&str] = if cfg!(windows) {
            &WINDOWS_HOME_PREFIXES
        } else {
            &POSIX_HOME_PREFIXES
        };
        for pattern in list {
            for folder in expand_folders(Path::new(home), pattern) {
                push(folder);
            }
        }
    }
    if !cfg!(windows) {
        push(PathBuf::from("/opt/homebrew/bin"));
        push(PathBuf::from("/usr/local/bin"));
    }
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    let mut fallback = None;
    for prefix in &prefixes {
        for name in names {
            let candidate = prefix.join(name);
            if !executable(&candidate) {
                continue;
            }
            if version(&candidate).is_some_and(|found| at_least(found, MINIMUM_VERSION)) {
                return Some(candidate);
            }
            fallback.get_or_insert(candidate);
        }
    }
    fallback
}

pub fn locate() -> Result<PathBuf, CliError> {
    resolve(&environment()).ok_or_else(|| CliError::failed(INSTALL_HINT))
}

fn at_least(found: [u32; 3], floor: [u32; 3]) -> bool {
    found >= floor
}

fn shebang_is_node(head: &str) -> bool {
    let first = head.lines().next().unwrap_or_default();
    first.starts_with("#!")
        && first
            .split(|character: char| character == '/' || character.is_whitespace())
            .any(|token| {
                token == "node"
                    || token == "nodejs"
                    || token.strip_prefix("node").is_some_and(|rest| {
                        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
                    })
            })
}

fn is_node_script(path: &Path) -> bool {
    if path
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| matches!(extension, "js" | "mjs" | "cjs"))
    {
        return true;
    }
    let mut head = [0_u8; 128];
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let read = file.read(&mut head).unwrap_or(0);
    shebang_is_node(&String::from_utf8_lossy(&head[..read]))
}

fn shim_target(shim: &Path, contents: &str) -> Option<PathBuf> {
    let mut found = None;
    for marker in ["\"%~dp0", "\"%dp0%"] {
        let mut offset = 0;
        while let Some(at) = contents[offset..].find(marker) {
            let start = offset + at + marker.len();
            let Some(length) = contents[start..].find('"') else {
                break;
            };
            let relative = contents[start..start + length].trim_start_matches(['\\', '/']);
            if !relative.is_empty() && found.as_ref().is_none_or(|(position, _)| start > *position)
            {
                found = Some((start, relative.replace('\\', "/")));
            }
            offset = start + length;
        }
    }
    let (_, relative) = found?;
    Some(shim.parent()?.join(relative))
}

fn find_node(near: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    let mut folders: Vec<PathBuf> = near.parent().map(Path::to_path_buf).into_iter().collect();
    if let Some(path) = environment().get("PATH") {
        folders.extend(std::env::split_paths(OsStr::new(path)));
    }
    folders
        .into_iter()
        .map(|folder| folder.join(name))
        .find(|candidate| candidate.is_file())
}

fn invocation(command: &Path) -> (PathBuf, Vec<OsString>) {
    let is_batch = command
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("cmd") || extension.eq_ignore_ascii_case("bat")
        });
    let target = if is_batch {
        std::fs::read_to_string(command)
            .ok()
            .and_then(|contents| shim_target(command, &contents))
            .filter(|target| target.is_file())
            .unwrap_or_else(|| command.to_path_buf())
    } else {
        command.to_path_buf()
    };
    if is_node_script(&target)
        && let Some(node) = find_node(command)
    {
        return (node, vec![target.into_os_string()]);
    }
    (target, Vec::new())
}

fn is_secret_name(upper: &str) -> bool {
    upper.starts_with("NOD_")
        || upper == "DATABASE_URL"
        || SECRET_SUFFIXES.iter().any(|suffix| upper.ends_with(suffix))
}

pub fn child_env_from(
    base: &HashMap<String, String>,
    config_dir: Option<&str>,
) -> Vec<(String, String)> {
    let mut env: HashMap<String, String> = base
        .iter()
        .filter(|(name, _)| {
            let upper = name.to_ascii_uppercase();
            !is_secret_name(&upper) && !DROPPED_CHILD_ENV.contains(&upper.as_str())
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let home = base
        .get("HOME")
        .or_else(|| base.get("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(raw) = config_dir.map(str::trim).filter(|value| !value.is_empty()) {
        let selected = match (raw.strip_prefix("~/"), &home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(raw),
        };
        if home
            .as_ref()
            .is_none_or(|home| selected != home.join(".claude"))
        {
            env.insert(
                "CLAUDE_CONFIG_DIR".to_string(),
                selected.to_string_lossy().into_owned(),
            );
        }
    }
    for (name, value) in FIXED_CHILD_ENV {
        env.insert(name.to_string(), value.to_string());
    }
    env.into_iter().collect()
}

fn child_env(config_dir: Option<&str>) -> Vec<(String, String)> {
    child_env_from(&std::env::vars().collect(), config_dir)
}

fn spawn_cli(
    command: &Path,
    args: &[String],
    env: &[(String, String)],
    cwd: Option<&Path>,
    stdin: bool,
) -> Result<Child, CliError> {
    let (file, prefix) = invocation(command);
    let mut process = Command::new(file);
    process
        .args(prefix)
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdin(if stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        process.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        process.creation_flags(0x0800_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        process.process_group(0);
    }
    process
        .spawn()
        .map_err(|error| CliError::failed(format!("Claude Code could not start: {error}")))
}

fn kill_tree(child: &mut Child) {
    let pid = child.id();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

struct Capture {
    buffer: Arc<Mutex<Vec<u8>>>,
    handle: JoinHandle<()>,
}

impl Capture {
    fn start(mut reader: impl Read + Send + 'static, cap: usize) -> Self {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&buffer);
        let handle = std::thread::spawn(move || {
            let mut chunk = [0_u8; 8192];
            while let Ok(read) = reader.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                let mut held = shared.lock().unwrap_or_else(|p| p.into_inner());
                held.extend_from_slice(&chunk[..read]);
                if held.len() > cap {
                    let excess = held.len() - cap;
                    held.drain(..excess);
                }
            }
        });
        Self { buffer, handle }
    }

    fn text(self) -> String {
        let deadline = Instant::now() + Duration::from_secs(1);
        while !self.handle.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let held = self.buffer.lock().unwrap_or_else(|p| p.into_inner());
        String::from_utf8_lossy(&held).into_owned()
    }
}

struct Finished {
    stdout: String,
    stderr: String,
    canceled: bool,
}

fn run_capped(
    command: &Path,
    args: &[&str],
    env: &[(String, String)],
    timeout: Duration,
    cap: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Finished, CliError> {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let mut child = spawn_cli(command, &args, env, None, false)?;
    let stdout = Capture::start(child.stdout.take().expect("piped stdout"), cap);
    let stderr = Capture::start(child.stderr.take().expect("piped stderr"), cap);
    let started = Instant::now();
    let mut canceled = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => {}
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
            canceled = true;
            kill_tree(&mut child);
            break;
        }
        if started.elapsed() >= timeout {
            kill_tree(&mut child);
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(Finished {
        stdout: stdout.text(),
        stderr: stderr.text(),
        canceled,
    })
}

fn version(command: &Path) -> Option<[u32; 3]> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<[u32; 3]>>>> = OnceLock::new();
    let metadata = std::fs::metadata(command).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |elapsed| elapsed.as_nanos());
    let key = format!("{}:{modified}:{}", command.display(), metadata.len());
    let cache = CACHE.get_or_init(Default::default);
    if let Some(found) = cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key)
        .copied()
    {
        return found;
    }
    let found = run_capped(
        command,
        &["--version"],
        &child_env(None),
        STATUS_TIMEOUT,
        4096,
        None,
    )
    .ok()
    .and_then(|finished| parse_version(&finished.stdout));
    let mut held = cache.lock().unwrap_or_else(|p| p.into_inner());
    if held.len() >= 64 {
        held.clear();
    }
    held.insert(key, found);
    found
}

fn parse_version(text: &str) -> Option<[u32; 3]> {
    let digits: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < digits.len() {
        if digits[index].is_ascii_digit() {
            let rest: String = digits[index..].iter().collect();
            let token: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let parts: Vec<u32> = token
                .split('.')
                .filter_map(|part| part.parse().ok())
                .collect();
            if parts.len() >= 3 {
                return Some([parts[0], parts[1], parts[2]]);
            }
            index += token.len().max(1);
        } else {
            index += 1;
        }
    }
    None
}

fn text_field(value: &Value, key: &str, limit: usize) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(limit).collect())
}

fn auth_status(command: &Path, config_dir: Option<&str>) -> Option<AuthStatus> {
    let finished = run_capped(
        command,
        &["auth", "status"],
        &child_env(config_dir),
        STATUS_TIMEOUT,
        1024 * 1024,
        None,
    )
    .ok()?;
    let trimmed = finished.stdout.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(trimmed).ok()?;
    Some(AuthStatus {
        logged_in: value.get("loggedIn").and_then(Value::as_bool) == Some(true),
        auth_method: text_field(&value, "authMethod", 100).unwrap_or_default(),
        api_provider: text_field(&value, "apiProvider", 100).unwrap_or_default(),
        email: text_field(&value, "email", 320),
        org_id: text_field(&value, "orgId", 200),
        subscription_type: text_field(&value, "subscriptionType", 100),
    })
}

fn metered(status: &AuthStatus) -> bool {
    matches!(
        status.auth_method.as_str(),
        "api_key" | "api_key_helper" | "third_party"
    ) || (!status.api_provider.is_empty() && status.api_provider != "firstParty")
}

fn plan_account(status: &AuthStatus, config_dir: Option<&str>) -> Result<Account, CliError> {
    if !status.logged_in {
        return Err(CliError::reconnect(LOGIN_HINT));
    }
    if metered(status) {
        return Err(CliError::failed(
            "Claude Code is signed in with an API key or cloud backend, which bills API usage instead of a Claude plan. Run `claude auth login` with your Claude account, then connect again.",
        ));
    }
    let identity = status
        .email
        .as_deref()
        .or(status.org_id.as_deref())
        .unwrap_or("claude-code");
    Ok(Account {
        account_id: sha256_hex(identity.as_bytes())[..32].to_string(),
        email: status.email.clone(),
        plan: status.subscription_type.clone(),
        config_dir: config_dir.map(str::to_string),
        checked_at: now_ms(),
    })
}

pub fn sign_in(previous: Option<&Account>, cancel: &AtomicBool) -> Result<Account, CliError> {
    let command = locate()?;
    if let Some(found) = version(&command)
        && !at_least(found, MINIMUM_VERSION)
    {
        return Err(CliError::failed(too_old_message(found)));
    }
    sign_in_with(&command, previous, cancel)
}

fn sign_in_with(
    command: &Path,
    previous: Option<&Account>,
    cancel: &AtomicBool,
) -> Result<Account, CliError> {
    let config_dir = previous.and_then(|account| account.config_dir.as_deref());
    if previous.is_none()
        && let Some(status) = auth_status(command, config_dir)
        && status.logged_in
        && !metered(&status)
    {
        return plan_account(&status, config_dir);
    }
    let finished = run_capped(
        command,
        &["auth", "login", "--claudeai"],
        &child_env(config_dir),
        LOGIN_TIMEOUT,
        16 * 1024,
        Some(cancel),
    )?;
    if finished.canceled {
        return Err(CliError::failed("Claude sign-in was canceled."));
    }
    let Some(status) = auth_status(command, config_dir) else {
        let output = format!("{}{}", finished.stdout, finished.stderr);
        let tail: String = {
            let trimmed = output.trim();
            let skip = trimmed.chars().count().saturating_sub(400);
            trimmed.chars().skip(skip).collect()
        };
        return Err(CliError::failed(format!(
            "Claude sign-in did not finish. {}",
            if tail.is_empty() { LOGIN_HINT } else { &tail }
        )));
    };
    plan_account(&status, config_dir)
}

pub fn refresh(account: &Account) -> Result<Account, CliError> {
    let command = locate().map_err(|error| CliError::reconnect(error.message))?;
    refresh_with(&command, account)
}

fn refresh_with(command: &Path, account: &Account) -> Result<Account, CliError> {
    let Some(status) = auth_status(command, account.config_dir.as_deref()) else {
        return Err(CliError::failed(
            "Claude Code did not report its sign-in status. Try again.",
        ));
    };
    let next = plan_account(&status, account.config_dir.as_deref())?;
    if next.account_id != account.account_id {
        return Err(CliError::reconnect(
            "Claude Code is signed in to a different account. Reconnect the Claude plan in Models.",
        ));
    }
    Ok(next)
}

pub fn ensure_account(account_id: &str, config_dir: Option<&str>) -> Result<(), CliError> {
    static VERIFIED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let verified = VERIFIED.get_or_init(Default::default);
    let key = format!("{account_id}:{}", config_dir.unwrap_or_default());
    if verified
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key)
        .is_some_and(|at| at.elapsed() < FRESH_FOR)
    {
        return Ok(());
    }
    let account = Account {
        account_id: account_id.to_string(),
        email: None,
        plan: None,
        config_dir: config_dir.map(str::to_string),
        checked_at: 0,
    };
    refresh(&account)?;
    let mut held = verified.lock().unwrap_or_else(|p| p.into_inner());
    if held.len() >= 16 {
        held.clear();
    }
    held.insert(key, Instant::now());
    Ok(())
}

fn read_line_capped<R: Read>(reader: &mut BufReader<R>) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut overflow = false;
    loop {
        let (done, used) = {
            let buffer = reader.fill_buf()?;
            if buffer.is_empty() {
                return Ok(if line.is_empty() && !overflow {
                    None
                } else {
                    Some(line)
                });
            }
            let (chunk, done, used) = match buffer.iter().position(|byte| *byte == b'\n') {
                Some(at) => (&buffer[..at], true, at + 1),
                None => (buffer, false, buffer.len()),
            };
            if line.len() + chunk.len() > LINE_CAP {
                overflow = true;
                line.clear();
            } else if !overflow {
                line.extend_from_slice(chunk);
            }
            (done, used)
        };
        reader.consume(used);
        if done {
            return Ok(Some(line));
        }
    }
}

struct Rows {
    receiver: mpsc::Receiver<Value>,
    native_error: Arc<Mutex<Option<String>>>,
}

fn native_error_of(row: &Value) -> Option<String> {
    if row.get("type").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let code = row
        .get("error")
        .or_else(|| row.pointer("/message/error"))
        .and_then(Value::as_str)?;
    let text: String = row
        .pointer("/message/content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<&str>>()
                .join("\n")
        })
        .unwrap_or_default();
    let mut message = if text.trim().is_empty() {
        code.to_string()
    } else {
        text.trim().to_string()
    };
    if code == "authentication_failed" {
        message.push(' ');
        message.push_str(RECONNECT_HINT);
    }
    Some(message)
}

fn spawn_rows(stdout: impl Read + Send + 'static) -> Rows {
    let (sender, receiver) = mpsc::channel();
    let native_error = Arc::new(Mutex::new(None));
    let shared = Arc::clone(&native_error);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        while let Ok(Some(line)) = read_line_capped(&mut reader) {
            if line.first() != Some(&b'{') {
                continue;
            }
            let Ok(row) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if let Some(message) = native_error_of(&row) {
                *shared.lock().unwrap_or_else(|p| p.into_inner()) = Some(message);
            }
            let kind = row.get("type").and_then(Value::as_str);
            if matches!(kind, Some("result" | "control_response")) && sender.send(row).is_err() {
                break;
            }
        }
    });
    Rows {
        receiver,
        native_error,
    }
}

pub fn picker_models(config_dir: Option<&str>) -> Option<Vec<PickerModel>> {
    let command = locate().ok()?;
    picker_models_with(&command, config_dir)
}

fn picker_models_with(command: &Path, config_dir: Option<&str>) -> Option<Vec<PickerModel>> {
    let env: Vec<(String, String)> = child_env(config_dir)
        .into_iter()
        .filter(|(name, _)| {
            name != "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC" && name != "DISABLE_TELEMETRY"
        })
        .collect();
    let args: Vec<String> = [
        "-p",
        "--model",
        "sonnet",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--tools",
        "",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        "{\"mcpServers\":{}}",
        "--disable-slash-commands",
        "--no-session-persistence",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    let mut child = spawn_cli(command, &args, &env, None, true).ok()?;
    let _stderr = Capture::start(child.stderr.take()?, 4096);
    let rows = spawn_rows(child.stdout.take()?);
    if let Some(mut stdin) = child.stdin.take() {
        let request = json!({
            "type": "control_request",
            "request_id": "nod-picker",
            "request": { "subtype": "initialize" }
        });
        let _ = writeln!(stdin, "{request}");
    }
    let deadline = Instant::now() + PICKER_TIMEOUT;
    let mut models = None;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        let Ok(row) = rows.receiver.recv_timeout(remaining) else {
            break;
        };
        if row.get("type").and_then(Value::as_str) != Some("control_response") {
            continue;
        }
        models = row
            .pointer("/response/response/models")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|item| {
                        let id = text_field(item, "value", 200)?;
                        let name =
                            text_field(item, "displayName", 200).unwrap_or_else(|| id.clone());
                        Some(PickerModel { id, name })
                    })
                    .collect::<Vec<PickerModel>>()
            });
        break;
    }
    kill_tree(&mut child);
    models.filter(|list| !list.is_empty())
}

#[derive(Default)]
pub struct Assembler {
    pending: Vec<u8>,
    blocks: Vec<Value>,
    partial: Vec<String>,
    usage: Map<String, Value>,
    cut_call: Option<String>,
    cut_reason: Option<String>,
    fresh_text: String,
    fresh_thinking: String,
    stop_reason: Option<String>,
    error: Option<String>,
    stopped: bool,
}

impl Assembler {
    pub fn feed(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        while let Some(at) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=at).collect();
            self.line(&line[..line.len() - 1]);
        }
        if self.pending.len() > LINE_CAP {
            self.pending.clear();
        }
    }

    fn line(&mut self, raw: &[u8]) {
        let text = String::from_utf8_lossy(raw);
        let Some(data) = text.trim_end_matches('\r').strip_prefix("data:") else {
            return;
        };
        if let Ok(event) = serde_json::from_str::<Value>(data.trim()) {
            self.event(&event);
        }
    }

    fn slot(&mut self, event: &Value) -> Option<usize> {
        let index = event.get("index")?.as_u64()? as usize;
        if index >= 1024 {
            return None;
        }
        while self.blocks.len() <= index {
            self.blocks.push(Value::Null);
            self.partial.push(String::new());
        }
        Some(index)
    }

    fn usage(&mut self, usage: Option<&Value>) {
        let Some(usage) = usage else {
            return;
        };
        for key in [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ] {
            if let Some(count) = usage.get(key).and_then(Value::as_u64).filter(|n| *n > 0) {
                self.usage.insert(key.to_string(), json!(count));
            }
        }
    }

    fn event(&mut self, event: &Value) {
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => self.usage(event.pointer("/message/usage")),
            Some("content_block_start") => {
                let Some(index) = self.slot(event) else {
                    return;
                };
                let mut block = event.get("content_block").cloned().unwrap_or(Value::Null);
                match block.get("type").and_then(Value::as_str) {
                    Some("text") if block.get("text").is_none() => block["text"] = json!(""),
                    Some("thinking") if block.get("thinking").is_none() => {
                        block["thinking"] = json!("");
                    }
                    Some("tool_use") => block["input"] = json!({}),
                    _ => {}
                }
                self.blocks[index] = block;
            }
            Some("content_block_delta") => {
                let Some(index) = self.slot(event) else {
                    return;
                };
                let Some(delta) = event.get("delta") else {
                    return;
                };
                let kind = delta
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let append = |block: &mut Value, key: &str, extra: &str| {
                    let held = block.get(key).and_then(Value::as_str).unwrap_or_default();
                    if held.len() + extra.len() <= LINE_CAP {
                        block[key] = json!(format!("{held}{extra}"));
                    }
                };
                let text = |key: &str| delta.get(key).and_then(Value::as_str).unwrap_or_default();
                match kind {
                    "text_delta" => {
                        append(&mut self.blocks[index], "text", text("text"));
                        self.fresh_text.push_str(text("text"));
                    }
                    "thinking_delta" => {
                        append(&mut self.blocks[index], "thinking", text("thinking"));
                        self.fresh_thinking.push_str(text("thinking"));
                    }
                    "signature_delta" => {
                        self.blocks[index]["signature"] = json!(text("signature"));
                    }
                    "input_json_delta" => {
                        let partial = text("partial_json");
                        if self.partial[index].len() + partial.len() <= LINE_CAP {
                            self.partial[index].push_str(partial);
                        }
                    }
                    _ => {}
                }
            }
            Some("content_block_stop") => {
                let Some(index) = self.slot(event) else {
                    return;
                };
                if self.blocks[index].get("type").and_then(Value::as_str) == Some("tool_use")
                    && !self.partial[index].trim().is_empty()
                {
                    match serde_json::from_str::<Value>(&self.partial[index]) {
                        Ok(input) => self.blocks[index]["input"] = input,
                        Err(error) => {
                            self.cut_call = self.blocks[index]
                                .get("id")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            self.cut_reason = Some(format!(
                                "A tool call arrived with incomplete arguments: {error}"
                            ));
                        }
                    }
                }
            }
            Some("message_delta") => {
                self.usage(event.get("usage"));
                if let Some(reason) = event.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(reason.to_string());
                }
            }
            Some("message_stop") => self.stopped = true,
            Some("error") => {
                let kind = event
                    .pointer("/error/type")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                let message = event
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("The stream reported an error.");
                self.error.get_or_insert(format!("{kind}: {message}"));
            }
            _ => {}
        }
    }

    pub fn take_fresh(&mut self) -> (String, String) {
        (
            std::mem::take(&mut self.fresh_text),
            std::mem::take(&mut self.fresh_thinking),
        )
    }

    pub fn started(&self) -> bool {
        self.blocks.iter().any(|block| !block.is_null())
    }

    pub fn is_complete(&self) -> bool {
        self.stopped || self.error.is_some()
    }

    pub fn finish(self) -> Result<Value, String> {
        if let Some(error) = self.error {
            return Err(format!("Claude returned an error: {error}"));
        }
        if !self.stopped {
            return Err("The Claude response ended before it was complete.".to_string());
        }
        if let Some(reason) = self.cut_reason
            && self.stop_reason.as_deref() != Some("max_tokens")
        {
            return Err(format!("Claude returned an error: {reason}"));
        }
        let content: Vec<Value> = self
            .blocks
            .into_iter()
            .filter(|block| !block.is_null())
            .collect();
        Ok(json!({
            "content": content,
            "stop_reason": self.stop_reason,
            "cutCall": self.cut_call,
            "usage": self.usage
        }))
    }
}

#[derive(Default)]
struct RelayState {
    assembler: Assembler,
    used: bool,
    auth_retry: bool,
    last_status: u16,
    last_error: String,
    native_request: bool,
    fresh: (String, String),
    result: Option<Result<Value, String>>,
}

impl RelayState {
    fn take_fresh(&mut self) -> (String, String) {
        let (text, thinking) = self.assembler.take_fresh();
        let (held_text, held_thinking) = std::mem::take(&mut self.fresh);
        (held_text + &text, held_thinking + &thinking)
    }
}

struct Shared {
    state: Mutex<RelayState>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, RelayState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn settle(&self, result: Result<Value, String>) {
        let mut state = self.lock();
        if state.result.is_none() {
            state.result = Some(result);
        }
        self.changed.notify_all();
    }

    fn settle_stream(&self) {
        let mut state = self.lock();
        if state.result.is_none() {
            state.fresh = state.take_fresh();
            let assembler = std::mem::take(&mut state.assembler);
            state.result = Some(assembler.finish());
        }
        self.changed.notify_all();
    }
}

struct Tee {
    inner: Box<dyn Read + Send + Sync>,
    shared: Arc<Shared>,
    shutdown: Arc<AtomicBool>,
}

impl Read for Tee {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.shutdown.load(Ordering::SeqCst) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        match self.inner.read(buffer) {
            Ok(0) => {
                self.shared.settle_stream();
                Ok(0)
            }
            Ok(read) => {
                let complete = {
                    let mut state = self.shared.lock();
                    state.assembler.feed(&buffer[..read]);
                    state.assembler.is_complete()
                };
                if complete {
                    self.shared.settle_stream();
                }
                Ok(read)
            }
            Err(error) => {
                self.shared
                    .settle(Err(format!("The Claude upstream stream failed: {error}")));
                Err(error)
            }
        }
    }
}

fn upstream_error_message(status: u16, body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let detail = parsed
        .as_ref()
        .and_then(|value| value.pointer("/error/message").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| body.trim().chars().take(400).collect());
    if detail.is_empty() {
        format!("Claude plan request failed ({status}).")
    } else {
        format!("Claude plan request failed ({status}): {detail}")
    }
}

fn forwardable(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !value.chars().any(|c| c.is_control())
        && ![
            "host",
            "connection",
            "content-length",
            "transfer-encoding",
            "accept-encoding",
            "proxy-authorization",
            "proxy-connection",
            "expect",
        ]
        .contains(&name.to_ascii_lowercase().as_str())
}

fn json_reply(status: u16, body: &str) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    let mut response = tiny_http::Response::from_data(body.as_bytes().to_vec())
        .with_status_code(tiny_http::StatusCode(status));
    if let Ok(header) =
        tiny_http::Header::from_bytes(&b"content-type"[..], &b"application/json"[..])
    {
        response = response.with_header(header);
    }
    response
}

fn handle_request(
    mut request: tiny_http::Request,
    shared: &Arc<Shared>,
    shutdown: &Arc<AtomicBool>,
    prefix: &str,
    upstream: &str,
) {
    let url = request.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    if *request.method() != tiny_http::Method::Post || path != format!("{prefix}/v1/messages") {
        let _ = request.respond(json_reply(
            404,
            "{\"type\":\"error\",\"error\":{\"type\":\"not_found_error\",\"message\":\"Unknown route\"}}",
        ));
        return;
    }
    let mut body = Vec::new();
    let read = request
        .as_reader()
        .take(REQUEST_CAP as u64 + 1)
        .read_to_end(&mut body);
    if read.is_err() || body.len() > REQUEST_CAP {
        let _ = request.respond(json_reply(
            413,
            "{\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"Request too large\"}}",
        ));
        return;
    }
    let admitted = {
        let mut state = shared.lock();
        let retry = state.used
            && !state.auth_retry
            && state.last_status == 401
            && state.last_error.contains("authentication_error");
        if state.used && !retry {
            false
        } else {
            if retry {
                state.auth_retry = true;
            }
            state.used = true;
            state.native_request = true;
            state.assembler = Assembler::default();
            true
        }
    };
    if !admitted {
        let _ = request.respond(json_reply(
            400,
            "{\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"NOD_CLAUDE_ADMISSION_CONSUMED\"}}",
        ));
        return;
    }
    let safe_query = !query.is_empty()
        && query.len() <= 200
        && query
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "=&_.-%".contains(c));
    let target = if safe_query {
        format!("{upstream}/v1/messages?{query}")
    } else {
        format!("{upstream}/v1/messages")
    };
    let agent = match crate::llm::stream_agent_for(&target) {
        Ok(agent) => agent,
        Err(error) => {
            shared.settle(Err(format!("Claude upstream request failed: {error}")));
            let _ = request.respond(json_reply(
                502,
                "{\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"message\":\"Claude upstream request failed\"}}",
            ));
            return;
        }
    };
    let mut outgoing = agent.post(&target);
    for header in request.headers() {
        let name = header.field.as_str().as_str();
        let value = header.value.as_str();
        if forwardable(name, value) {
            outgoing = outgoing.set(name, value);
        }
    }
    outgoing = outgoing.set("accept-encoding", "identity");
    match outgoing.send_bytes(&body) {
        Ok(response) => {
            let status = response.status();
            let headers: Vec<tiny_http::Header> = response
                .headers_names()
                .into_iter()
                .filter(|name| {
                    ![
                        "connection",
                        "transfer-encoding",
                        "server",
                        "date",
                        "content-length",
                        "content-encoding",
                    ]
                    .contains(&name.to_ascii_lowercase().as_str())
                })
                .filter_map(|name| {
                    let value = response.header(&name)?.to_string();
                    tiny_http::Header::from_bytes(name.as_bytes(), value.as_bytes()).ok()
                })
                .collect();
            {
                let mut state = shared.lock();
                state.last_status = status;
                state.last_error.clear();
            }
            let tee = Tee {
                inner: response.into_reader(),
                shared: Arc::clone(shared),
                shutdown: Arc::clone(shutdown),
            };
            let reply =
                tiny_http::Response::new(tiny_http::StatusCode(status), headers, tee, None, None);
            let _ = request.respond(reply);
            shared.settle_stream();
        }
        Err(ureq::Error::Status(status, response)) => {
            let mut text = String::new();
            let _ = response
                .into_reader()
                .take(ERROR_BODY_CAP as u64)
                .read_to_string(&mut text);
            let retryable_auth = {
                let mut state = shared.lock();
                state.last_status = status;
                state.last_error = text.clone();
                status == 401 && !state.auth_retry && text.contains("authentication_error")
            };
            let _ = request.respond(json_reply(status, &text));
            if !retryable_auth {
                shared.settle(Err(upstream_error_message(status, &text)));
            }
        }
        Err(error) => {
            shared.settle(Err(format!(
                "Claude upstream request failed: {}",
                crate::runtime::errors::redact_url_queries(&error.to_string())
            )));
            let _ = request.respond(json_reply(
                502,
                "{\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"message\":\"Claude upstream request failed\"}}",
            ));
        }
    }
}

struct Relay {
    url: String,
    shared: Arc<Shared>,
    shutdown: Arc<AtomicBool>,
}

impl Relay {
    fn start(upstream: &str) -> Result<Self, String> {
        let server = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|error| format!("Nod could not start the Claude relay: {error}"))?;
        let port = server
            .server_addr()
            .to_ip()
            .map(|address| address.port())
            .ok_or("Nod could not start the Claude relay.")?;
        let prefix = format!(
            "/nod-{}",
            try_random_base64url(16).map_err(|_| "Nod could not create a relay path.")?
        );
        let shared = Arc::new(Shared {
            state: Mutex::new(RelayState::default()),
            changed: Condvar::new(),
        });
        let shutdown = Arc::new(AtomicBool::new(false));
        let relay = Self {
            url: format!("http://127.0.0.1:{port}{prefix}"),
            shared: Arc::clone(&shared),
            shutdown: Arc::clone(&shutdown),
        };
        let upstream = upstream.to_string();
        std::thread::spawn(move || {
            while !shutdown.load(Ordering::SeqCst) {
                match server.recv_timeout(Duration::from_millis(100)) {
                    Ok(Some(request)) => {
                        handle_request(request, &shared, &shutdown, &prefix, &upstream);
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        });
        Ok(relay)
    }
}

static ACTIVE_TURNS: Mutex<usize> = Mutex::new(0);
static TURN_RELEASED: Condvar = Condvar::new();

struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        *ACTIVE_TURNS.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        TURN_RELEASED.notify_one();
    }
}

fn acquire_slot(stopped: &dyn Fn() -> bool) -> Result<Slot, String> {
    let mut active = ACTIVE_TURNS.lock().unwrap_or_else(|p| p.into_inner());
    loop {
        if *active < TURN_LIMIT {
            *active += 1;
            return Ok(Slot);
        }
        if stopped() {
            return Err(crate::llm::TURN_STOPPED.to_string());
        }
        active = TURN_RELEASED
            .wait_timeout(active, Duration::from_millis(100))
            .unwrap_or_else(|p| p.into_inner())
            .0;
    }
}

struct Turn {
    child: Option<Child>,
    directory: PathBuf,
    shutdown: Arc<AtomicBool>,
    _slot: Slot,
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.as_mut() {
            kill_tree(child);
        }
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn wire_name(name: &str) -> String {
    let native = if name.chars().count() > 50 {
        let head: String = name.chars().take(41).collect();
        format!("{head}_{}", &sha256_hex(name.as_bytes())[..8])
    } else {
        name.to_string()
    };
    format!("{TOOL_PREFIX}{native}")
}

fn valid_model_argument(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 100
        && !model.starts_with('-')
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:-[]/".contains(c))
}

fn blocks_of(content: &Value) -> Vec<Value> {
    match content {
        Value::String(text) => vec![json!({ "type": "text", "text": text })],
        Value::Array(blocks) => blocks.clone(),
        _ => Vec::new(),
    }
}

fn frames_of(messages: &[Value], wire: &HashMap<String, String>) -> Vec<Value> {
    let mut frames: Vec<Value> = Vec::new();
    for message in messages {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("user");
        let mut content = blocks_of(message.get("content").unwrap_or(&Value::Null));
        if role == "assistant" {
            for block in &mut content {
                if block.get("type").and_then(Value::as_str) == Some("tool_use")
                    && let Some(name) = block.get("name").and_then(Value::as_str)
                    && let Some(mapped) = wire.get(name)
                {
                    block["name"] = json!(mapped);
                }
            }
            if !content.is_empty() {
                frames.push(json!({
                    "type": "assistant",
                    "message": { "role": "assistant", "content": content }
                }));
            }
        } else if role != "system" {
            if let Some(last) = frames.last_mut()
                && last.get("type").and_then(Value::as_str) == Some("user")
                && let Some(existing) = last
                    .pointer_mut("/message/content")
                    .and_then(Value::as_array_mut)
            {
                existing.extend(content);
            } else {
                frames.push(json!({
                    "type": "user",
                    "message": { "role": "user", "content": content }
                }));
            }
        }
    }
    frames
}

fn exit_error(shared: &Shared, native: &Mutex<Option<String>>, stderr: &Capture) -> String {
    {
        let state = shared.lock();
        if state.last_status != 0 && !state.last_error.is_empty() {
            return upstream_error_message(state.last_status, &state.last_error);
        }
    }
    if let Some(message) = native.lock().unwrap_or_else(|p| p.into_inner()).clone() {
        return message;
    }
    let held = stderr.buffer.lock().unwrap_or_else(|p| p.into_inner());
    let text = String::from_utf8_lossy(&held);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        "Claude Code exited before sending the request.".to_string()
    } else {
        let skip = trimmed.chars().count().saturating_sub(400);
        format!(
            "Claude Code exited before sending the request: {}",
            trimmed.chars().skip(skip).collect::<String>()
        )
    }
}

pub fn message_round(
    config_dir: Option<&str>,
    payload: &Value,
    stopped: &dyn Fn() -> bool,
    on_fresh: &mut dyn FnMut(&str, &str),
) -> Result<Value, String> {
    let command = locate().map_err(|error| error.message)?;
    if let Some(found) = version(&command)
        && !at_least(found, MINIMUM_VERSION)
    {
        return Err(too_old_message(found));
    }
    round_with(
        &command,
        config_dir,
        UPSTREAM,
        payload,
        stopped,
        on_fresh,
        START_TIMEOUT,
    )
}

fn too_old_message(found: [u32; 3]) -> String {
    format!(
        "Claude Code {}.{}.{} is too old. Run `claude update`, then connect again.",
        found[0], found[1], found[2]
    )
}

fn round_with(
    command: &Path,
    config_dir: Option<&str>,
    upstream: &str,
    payload: &Value,
    stopped: &dyn Fn() -> bool,
    on_fresh: &mut dyn FnMut(&str, &str),
    start_timeout: Duration,
) -> Result<Value, String> {
    round_unredacted(
        command,
        config_dir,
        upstream,
        payload,
        stopped,
        on_fresh,
        start_timeout,
    )
    .map_err(|error| crate::runtime::errors::Redactor::default().redact(&error, 2000))
}

fn round_unredacted(
    command: &Path,
    config_dir: Option<&str>,
    upstream: &str,
    payload: &Value,
    stopped: &dyn Fn() -> bool,
    on_fresh: &mut dyn FnMut(&str, &str),
    start_timeout: Duration,
) -> Result<Value, String> {
    let loopback = upstream.starts_with("http://127.0.0.1")
        || upstream.starts_with("http://localhost")
        || upstream.starts_with("http://[::1]");
    if !upstream.starts_with("https://") && !loopback {
        return Err("The Claude upstream must be HTTPS or a loopback test address.".to_string());
    }
    let model = payload
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("sonnet");
    if !valid_model_argument(model) {
        return Err(format!(
            "Claude Code cannot use the model name \"{model}\"."
        ));
    }
    let slot = acquire_slot(stopped)?;
    let system = payload
        .get("system")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let tools: Vec<Value> = payload
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut wire: HashMap<String, String> = HashMap::new();
    let mut bare: HashMap<String, String> = HashMap::new();
    let mut declared = Vec::new();
    for tool in &tools {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        let mapped = wire_name(name);
        wire.insert(name.to_string(), mapped.clone());
        bare.insert(mapped.clone(), name.to_string());
        declared.push(json!({
            "name": mapped,
            "description": tool.get("description").and_then(Value::as_str).unwrap_or_default(),
            "input_schema": tool
                .get("input_schema")
                .cloned()
                .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
            "eager_input_streaming": true
        }));
    }
    let messages = payload
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let frames = frames_of(&messages, &wire);
    let last_is_user = frames
        .last()
        .is_some_and(|frame| frame.get("type").and_then(Value::as_str) == Some("user"));
    if !last_is_user {
        return Err("Claude Code replay needs a final user message.".to_string());
    }
    let max_tokens = payload
        .get("max_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(8192);
    let mut extra = Map::new();
    extra.insert("max_tokens".to_string(), json!(max_tokens));
    if !declared.is_empty() {
        extra.insert("tools".to_string(), Value::Array(declared));
        if let Some(choice) = payload.get("tool_choice") {
            extra.insert("tool_choice".to_string(), choice.clone());
        }
    }
    let directory = std::env::temp_dir().join(format!(
        "nod-claude-turn-{}",
        try_random_base64url(12).map_err(|_| "Nod could not create a turn folder.")?
    ));
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("Nod could not create a turn folder: {error}"))?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let mut turn = Turn {
        child: None,
        directory: directory.clone(),
        shutdown: Arc::clone(&shutdown),
        _slot: slot,
    };
    let system_file = directory.join("system.md");
    let settings_file = directory.join("settings.json");
    std::fs::write(&system_file, system)
        .map_err(|error| format!("Nod could not write the system prompt: {error}"))?;
    std::fs::write(
        &settings_file,
        json!({ "env": { "CLAUDE_CODE_EXTRA_BODY": Value::Object(extra).to_string() } })
            .to_string(),
    )
    .map_err(|error| format!("Nod could not write the Claude settings: {error}"))?;
    let relay = Relay::start(upstream)?;
    turn.shutdown = Arc::clone(&relay.shutdown);
    let mut env = child_env(config_dir);
    env.push(("ANTHROPIC_BASE_URL".to_string(), relay.url.clone()));
    env.push((
        "CLAUDE_CODE_MAX_OUTPUT_TOKENS".to_string(),
        max_tokens.to_string(),
    ));
    let session = derived_uuid(
        "claude-session",
        &format!(
            "{system}\n{}",
            frames.first().map(Value::to_string).unwrap_or_default()
        ),
    );
    let effort = payload
        .pointer("/output_config/effort")
        .and_then(Value::as_str)
        .filter(|effort| matches!(*effort, "low" | "medium" | "high" | "xhigh" | "max"));
    let mut args: Vec<String> = [
        "-p",
        "--model",
        model,
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--tools",
        "",
        "--system-prompt-file",
        &system_file.to_string_lossy(),
        "--settings",
        &settings_file.to_string_lossy(),
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        "{\"mcpServers\":{}}",
        "--disable-slash-commands",
        "--max-turns",
        "1",
        "--permission-mode",
        "dontAsk",
        "--no-session-persistence",
        "--session-id",
        &session,
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    if let Some(effort) = effort {
        args.extend(["--effort".to_string(), effort.to_string()]);
    }
    let mut child =
        spawn_cli(command, &args, &env, Some(&directory), true).map_err(|error| error.message)?;
    let stderr = Capture::start(
        child
            .stderr
            .take()
            .ok_or("Claude Code has no error stream.")?,
        4096,
    );
    let rows = spawn_rows(
        child
            .stdout
            .take()
            .ok_or("Claude Code has no output stream.")?,
    );
    let mut stdin = child
        .stdin
        .take()
        .ok_or("Claude Code has no input stream.")?;
    turn.child = Some(child);
    let write_frame = |stdin: &mut std::process::ChildStdin, frame: &Value| {
        writeln!(stdin, "{frame}")
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("Claude Code closed its input: {error}"))
    };
    for (index, frame) in frames.iter().enumerate() {
        let mut frame = frame.clone();
        let is_user = frame.get("type").and_then(Value::as_str) == Some("user");
        let is_last = index + 1 == frames.len();
        if is_user && !is_last {
            frame["shouldQuery"] = json!(false);
            write_frame(&mut stdin, &frame)?;
            let deadline = Instant::now() + ACK_TIMEOUT;
            loop {
                if stopped() {
                    return Err(crate::llm::TURN_STOPPED.to_string());
                }
                let wait = deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(100));
                match rows.receiver.recv_timeout(wait) {
                    Ok(row)
                        if row.get("type").and_then(Value::as_str) == Some("result")
                            && row.get("num_turns").and_then(Value::as_u64) == Some(0) =>
                    {
                        break;
                    }
                    Ok(_) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                    Err(_) => {
                        let detail = rows
                            .native_error
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .clone()
                            .unwrap_or_default();
                        return Err(format!(
                            "Claude Code did not acknowledge replayed history{}",
                            if detail.is_empty() {
                                String::new()
                            } else {
                                format!(": {detail}")
                            }
                        ));
                    }
                }
            }
        } else {
            if is_user {
                frame["text_not_typed"] = json!(true);
            }
            write_frame(&mut stdin, &frame)?;
        }
    }
    drop(stdin);
    let started = Instant::now();
    let mut exited_at: Option<Instant> = None;
    loop {
        if stopped() {
            return Err(crate::llm::TURN_STOPPED.to_string());
        }
        {
            let mut state = relay.shared.lock();
            let (text, thinking) = state.take_fresh();
            if !text.is_empty() || !thinking.is_empty() {
                drop(state);
                on_fresh(&text, &thinking);
                continue;
            }
            if let Some(result) = state.result.take() {
                drop(state);
                let mut message = result?;
                if let Some(content) = message.get_mut("content").and_then(Value::as_array_mut) {
                    for block in content {
                        if block.get("type").and_then(Value::as_str) == Some("tool_use")
                            && let Some(name) = block.get("name").and_then(Value::as_str)
                            && let Some(mapped) = bare.get(name)
                        {
                            block["name"] = json!(mapped);
                        }
                    }
                }
                return Ok(message);
            }
            let _ = relay
                .shared
                .changed
                .wait_timeout(state, Duration::from_millis(50));
        }
        let native_request = relay.shared.lock().native_request;
        if !native_request && started.elapsed() > start_timeout {
            return Err(format!(
                "Claude Code did not send a request within {}s.",
                start_timeout.as_secs()
            ));
        }
        if started.elapsed() > TURN_TIMEOUT {
            return Err("The Claude plan request took too long and was stopped.".to_string());
        }
        if exited_at.is_none()
            && turn
                .child
                .as_mut()
                .is_some_and(|child| matches!(child.try_wait(), Ok(Some(_))))
        {
            exited_at = Some(Instant::now());
        }
        if let Some(at) = exited_at
            && at.elapsed() > Duration::from_secs(2)
        {
            return Err(exit_error(&relay.shared, &rows.native_error, &stderr));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SCRIPT_HEAD: &str = "#!/usr/bin/env node\n";

    fn node_available() -> bool {
        find_node(Path::new("")).is_some()
    }

    fn write_cli(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("{NODE_SCRIPT_HEAD}{body}")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nod-claude-test-{name}-{}",
            try_random_base64url(8).unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn status_cli(dir: &Path, status: &str) -> PathBuf {
        write_cli(
            dir,
            "claude.js",
            &format!(
                "const a=process.argv.slice(2);\
                 if(a[0]==='--version'){{console.log('2.1.300 (Claude Code)');process.exit(0)}}\
                 if(a[0]==='auth'&&a[1]==='status'){{console.log(JSON.stringify({status}));process.exit(0)}}\
                 if(a[0]==='auth'&&a[1]==='login'){{console.log('opened');process.exit(0)}}\
                 process.exit(2);"
            ),
        )
    }

    #[test]
    fn the_vault_keys_never_reach_a_child_process() {
        let base: HashMap<String, String> = [
            ("PATH", "/bin"),
            ("NOD_VAULT_KEY", "synthetic-vault-key"),
            ("NOD_NEW_VAULT_KEY", "synthetic-new-vault-key"),
            ("nod_vault_key", "synthetic-lowercase"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        let env = child_env_from(&base, None);
        assert!(env.iter().any(|(name, _)| name == "PATH"));
        assert!(env.iter().all(
            |(name, value)| !name.to_ascii_uppercase().contains("VAULT_KEY")
                && !value.contains("synthetic")
        ));
    }

    #[test]
    fn child_env_drops_provider_keys_owner_key_and_database_url() {
        let base: HashMap<String, String> = [
            ("PATH", "/bin"),
            ("HOME", "/home/owner"),
            ("NOD_OWNER_KEY", "owner"),
            ("DATABASE_URL", "postgres://secret"),
            ("ANTHROPIC_API_KEY", "sk-ant"),
            ("OPENAI_API_KEY", "sk-openai"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "token"),
            ("AWS_SECRET_ACCESS_KEY", "aws"),
            ("ANTHROPIC_BASE_URL", "http://elsewhere"),
            ("CLAUDE_CONFIG_DIR", "/other"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        let env: HashMap<String, String> = child_env_from(&base, None).into_iter().collect();
        for name in [
            "NOD_OWNER_KEY",
            "DATABASE_URL",
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_USE_BEDROCK",
        ] {
            assert!(!env.contains_key(name), "{name} leaked into the child");
        }
        assert_eq!(
            env.get("CLAUDE_CODE_ENTRYPOINT").map(String::as_str),
            Some("nod")
        );
        assert_eq!(env.get("PATH").map(String::as_str), Some("/bin"));
        let custom: HashMap<String, String> = child_env_from(&base, Some("/profiles/work"))
            .into_iter()
            .collect();
        assert_eq!(
            custom.get("CLAUDE_CONFIG_DIR").map(String::as_str),
            Some("/profiles/work")
        );
    }

    #[test]
    fn windows_shim_resolves_to_the_node_script() {
        let shim = Path::new("C:/npm/claude.cmd");
        let contents = "@ECHO off\r\nSETLOCAL\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n";
        assert_eq!(
            shim_target(shim, contents),
            Some(PathBuf::from(
                "C:/npm/node_modules/@anthropic-ai/claude-code/cli.js"
            ))
        );
        assert!(shebang_is_node("#!/usr/bin/env node\n"));
        assert!(shebang_is_node("#!/usr/local/bin/node18\n"));
        assert!(!shebang_is_node("#!/bin/sh\n"));
    }

    #[test]
    fn plan_accounts_reject_logged_out_and_metered_sign_ins() {
        let plan = AuthStatus {
            logged_in: true,
            auth_method: "claude.ai".to_string(),
            api_provider: "firstParty".to_string(),
            email: Some("owner@example.test".to_string()),
            subscription_type: Some("max".to_string()),
            ..Default::default()
        };
        let account = plan_account(&plan, None).unwrap();
        assert_eq!(account.plan.as_deref(), Some("max"));
        assert_eq!(account.account_id.len(), 32);
        let logged_out = AuthStatus::default();
        assert!(plan_account(&logged_out, None).unwrap_err().reconnect);
        let api = AuthStatus {
            logged_in: true,
            auth_method: "api_key".to_string(),
            ..Default::default()
        };
        assert!(
            plan_account(&api, None)
                .unwrap_err()
                .message
                .contains("bills API usage")
        );
        let cloud = AuthStatus {
            logged_in: true,
            api_provider: "bedrock".to_string(),
            ..Default::default()
        };
        assert!(plan_account(&cloud, None).is_err());
    }

    #[test]
    fn sign_in_reuses_a_plan_login_and_refresh_detects_a_different_account() {
        if !node_available() {
            return;
        }
        let dir = temp("auth");
        let command = status_cli(
            &dir,
            "{loggedIn:true,authMethod:'claude.ai',apiProvider:'firstParty',email:'a@example.test',subscriptionType:'pro'}",
        );
        let cancel = AtomicBool::new(false);
        let account = sign_in_with(&command, None, &cancel).unwrap();
        assert_eq!(account.email.as_deref(), Some("a@example.test"));
        assert_eq!(account.plan.as_deref(), Some("pro"));
        assert!(refresh_with(&command, &account).is_ok());
        let other = Account {
            account_id: "different".to_string(),
            ..account
        };
        let error = refresh_with(&command, &other).unwrap_err();
        assert!(error.reconnect);
        assert!(error.message.contains("different account"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn picker_models_come_from_the_control_response() {
        if !node_available() {
            return;
        }
        let dir = temp("picker");
        let command = write_cli(
            &dir,
            "claude.js",
            "process.stdin.on('data',()=>{console.log(JSON.stringify({type:'control_response',response:{response:{models:[{value:'sonnet',displayName:'Sonnet'},{value:'opus',resolvedModel:'claude-opus'}]}}}))});setTimeout(()=>process.exit(0),20000);",
        );
        let models = picker_models_with(&command, None).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name, "Sonnet");
        assert_eq!(models[1].id, "opus");
        let _ = std::fs::remove_dir_all(dir);
    }

    const ROUND_CLI: &str = "const http=require('http');const fs=require('fs');\
        const args=process.argv.slice(2);\
        const mode=process.env.NOD_FAKE_MODE||'';\
        const frames=[];let buf='';\
        process.stdin.on('data',c=>{buf+=c;let i;while((i=buf.indexOf('\\n'))>=0){const line=buf.slice(0,i);buf=buf.slice(i+1);if(!line.trim())continue;const f=JSON.parse(line);frames.push(f);if(f.type==='user'&&f.shouldQuery===false)console.log(JSON.stringify({type:'result',num_turns:0}))}});\
        process.stdin.on('end',()=>{\
          if(args.includes('--hang')||fs.readFileSync(args[args.indexOf('--system-prompt-file')+1],'utf8')==='hang'){setInterval(()=>{},1000);return}\
          const settings=JSON.parse(fs.readFileSync(args[args.indexOf('--settings')+1],'utf8'));\
          const extra=JSON.parse(settings.env.CLAUDE_CODE_EXTRA_BODY);\
          const body=JSON.stringify({frames:frames.map(f=>f.type),tools:(extra.tools||[]).map(t=>t.name),history:frames[0].message.content[0].text,toolUse:frames.some(f=>f.type==='assistant'&&f.message.content.some(b=>b.type==='tool_use'&&b.name.startsWith('mcp__nod__')))});\
          const url=new URL(process.env.ANTHROPIC_BASE_URL+'/v1/messages');\
          const req=http.request({host:url.hostname,port:url.port,path:url.pathname,method:'POST',headers:{'content-type':'application/json','authorization':'Bearer plan-token','x-args':args.join(' ')}},res=>{res.resume();res.on('end',()=>process.exit(0))});\
          req.write(body);req.end();\
        });";

    fn sse(events: &[Value]) -> String {
        events
            .iter()
            .map(|event| {
                format!(
                    "event: {}\ndata: {event}\n\n",
                    event["type"].as_str().unwrap()
                )
            })
            .collect()
    }

    fn upstream_reply(status: u16, body: String) -> (String, std::thread::JoinHandle<Value>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = format!(
            "http://127.0.0.1:{}",
            server.server_addr().to_ip().unwrap().port()
        );
        let handle = std::thread::spawn(move || {
            let mut request = server.recv().unwrap();
            let mut text = String::new();
            request.as_reader().read_to_string(&mut text).unwrap();
            let seen = json!({
                "path": request.url(),
                "authorization": request
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("authorization"))
                    .map(|h| h.value.to_string()),
                "args": request
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("x-args"))
                    .map(|h| h.value.to_string()),
                "body": serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)
            });
            let content_type = if status == 200 {
                "text/event-stream"
            } else {
                "application/json"
            };
            let response = tiny_http::Response::from_string(body)
                .with_status_code(status)
                .with_header(
                    tiny_http::Header::from_bytes(&b"content-type"[..], content_type.as_bytes())
                        .unwrap(),
                );
            let _ = request.respond(response);
            seen
        });
        (address, handle)
    }

    fn payload() -> Value {
        json!({
            "model": "sonnet",
            "max_tokens": 4096,
            "system": "You are Nod.",
            "messages": [
                { "role": "user", "content": "first question" },
                { "role": "assistant", "content": [
                    { "type": "tool_use", "id": "t1", "name": "lookup", "input": { "q": "x" } }
                ] },
                { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "t1", "content": "answer" }
                ] }
            ],
            "tools": [{
                "name": "lookup",
                "description": "Look something up",
                "input_schema": { "type": "object", "properties": { "q": { "type": "string" } } }
            }]
        })
    }

    #[test]
    fn a_round_replays_history_and_returns_tool_calls_under_their_own_names() {
        if !node_available() {
            return;
        }
        let dir = temp("round");
        let command = write_cli(&dir, "claude.js", ROUND_CLI);
        let stream = sse(&[
            json!({ "type": "message_start", "message": { "usage": { "input_tokens": 11, "cache_read_input_tokens": 100 } } }),
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Looking " } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "it up" } }),
            json!({ "type": "content_block_stop", "index": 0 }),
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "tool_use", "id": "t2", "name": "mcp__nod__lookup", "input": {} } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": "{\"q\":" } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": "\"y\"}" } }),
            json!({ "type": "content_block_stop", "index": 1 }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 7 } }),
            json!({ "type": "message_stop" }),
        ]);
        let (upstream, seen) = upstream_reply(200, stream);
        let message = round_with(
            &command,
            None,
            &upstream,
            &payload(),
            &|| false,
            &mut |_, _| {},
            Duration::from_secs(30),
        )
        .unwrap();
        let content = message["content"].as_array().unwrap();
        assert_eq!(content[0]["text"], "Looking it up");
        assert_eq!(content[1]["name"], "lookup");
        assert_eq!(content[1]["input"], json!({ "q": "y" }));
        assert_eq!(message["usage"]["input_tokens"], 11);
        assert_eq!(message["usage"]["cache_read_input_tokens"], 100);
        assert_eq!(message["usage"]["output_tokens"], 7);
        let seen = seen.join().unwrap();
        assert_eq!(seen["path"], "/v1/messages");
        assert_eq!(seen["authorization"], "Bearer plan-token");
        assert_eq!(seen["body"]["frames"], json!(["user", "assistant", "user"]));
        assert_eq!(seen["body"]["tools"], json!(["mcp__nod__lookup"]));
        assert_eq!(seen["body"]["toolUse"], true);
        let args = seen["args"].as_str().unwrap();
        assert!(args.contains("--max-turns 1"));
        assert!(args.contains("--permission-mode dontAsk"));
        assert!(args.contains("--no-session-persistence"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_upstream_rejection_keeps_its_status_and_reason() {
        if !node_available() {
            return;
        }
        let dir = temp("reject");
        let command = write_cli(&dir, "claude.js", ROUND_CLI);
        let (upstream, seen) = upstream_reply(
            429,
            "{\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Usage limit reached for this plan\"}}".to_string(),
        );
        let error = round_with(
            &command,
            None,
            &upstream,
            &payload(),
            &|| false,
            &mut |_, _| {},
            Duration::from_secs(30),
        )
        .unwrap_err();
        let _ = seen.join();
        assert!(error.contains("429"), "{error}");
        assert!(
            error.contains("Usage limit reached for this plan"),
            "{error}"
        );
        assert!(!error.to_ascii_lowercase().contains("billing"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn upstream_errors_are_redacted_before_they_leave_the_round() {
        if !node_available() {
            return;
        }
        let dir = temp("redact");
        let command = write_cli(&dir, "claude.js", ROUND_CLI);
        let (upstream, seen) = upstream_reply(
            400,
            "{\"type\":\"error\",\"error\":{\"message\":\"bad key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789 rejected\"}}".to_string(),
        );
        let error = round_with(
            &command,
            None,
            &upstream,
            &payload(),
            &|| false,
            &mut |_, _| {},
            Duration::from_secs(30),
        )
        .unwrap_err();
        let _ = seen.join();
        assert!(error.contains("400"), "{error}");
        assert!(
            !error.contains("abcdefghijklmnopqrstuvwxyz0123456789"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stop_ends_a_hung_turn() {
        if !node_available() {
            return;
        }
        let dir = temp("stop");
        let command = write_cli(&dir, "claude.js", ROUND_CLI);
        let mut hanging = payload();
        hanging["system"] = json!("hang");
        let started = Instant::now();
        let stop_at = started + Duration::from_millis(800);
        let error = round_with(
            &command,
            None,
            "http://127.0.0.1:9",
            &hanging,
            &|| Instant::now() >= stop_at,
            &mut |_, _| {},
            Duration::from_secs(60),
        )
        .unwrap_err();
        assert_eq!(error, crate::llm::TURN_STOPPED);
        assert!(started.elapsed() < Duration::from_secs(15));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn model_names_cannot_inject_flags_and_upstream_must_be_https_or_loopback() {
        assert!(!valid_model_argument("--dangerously-skip-permissions"));
        assert!(!valid_model_argument(""));
        assert!(valid_model_argument("claude-sonnet-4-5"));
        assert!(valid_model_argument("sonnet[1m]"));
        let error = round_with(
            Path::new("claude"),
            None,
            "http://example.test",
            &payload(),
            &|| false,
            &mut |_, _| {},
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(error.contains("HTTPS"));
    }

    #[test]
    fn long_tool_names_are_shortened_with_a_stable_hash() {
        let long = "a".repeat(80);
        let wire = wire_name(&long);
        assert!(wire.len() <= 64);
        assert_eq!(wire, wire_name(&long));
        assert_ne!(wire, wire_name(&"a".repeat(81)));
        assert_eq!(wire_name("lookup"), "mcp__nod__lookup");
    }
}
