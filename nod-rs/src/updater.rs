use crate::db::data_directory;
use crate::runtime::storage;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const CHECK_WAIT: Duration = Duration::from_secs(600);
const DEFAULT_REPO: &str = "amr-ahmed-exe/nod";

fn update_repo() -> String {
    std::env::var("NOD_UPDATE_REPO")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_REPO.to_string())
}

pub fn release_page_url() -> String {
    format!("https://github.com/{}/releases/latest", update_repo())
}

pub static REPLACING: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Restart,
    Quit,
    Shutdown,
}

#[derive(Clone, Debug)]
struct UpdateFailure {
    id: u64,
    phase: String,
    message: String,
    dismissed: bool,
}

#[derive(Clone, Debug)]
struct UpdateState {
    phase: String,
    checking: bool,
    progress: Option<u8>,
    ready_version: Option<String>,
    dismissed_version: Option<String>,
    failure: Option<UpdateFailure>,
    next_failure_id: u64,
    staged_path: Option<PathBuf>,
    staged_sha256: Option<String>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            phase: "idle".to_string(),
            checking: false,
            progress: None,
            ready_version: None,
            dismissed_version: None,
            failure: None,
            next_failure_id: 1,
            staged_path: None,
            staged_sha256: None,
        }
    }
}

type StatusListener = Box<dyn Fn(Value) + Send + Sync>;
type BeforeApply = Box<dyn Fn(Moment) + Send>;

pub struct UpdateManager {
    current_version: String,
    state: Mutex<UpdateState>,
    listener: Mutex<Option<StatusListener>>,
    before_apply: Mutex<Option<BeforeApply>>,
    busy: AtomicBool,
    updates_dir: PathBuf,
    signing_key: [u8; 32],
}

impl UpdateManager {
    pub fn new() -> Arc<Self> {
        let updates_dir = data_directory().join("updates");
        let _ = fs::create_dir_all(&updates_dir);
        if let Ok(exe) = std::env::current_exe() {
            remove_replaced(&exe);
        }
        Arc::new(Self {
            current_version: env!("NOD_DESKTOP_VERSION").to_string(),
            state: Mutex::new(UpdateState::default()),
            listener: Mutex::new(None),
            before_apply: Mutex::new(None),
            busy: AtomicBool::new(false),
            updates_dir,
            signing_key: update_signing_key(),
        })
    }

    pub fn set_listener(&self, cb: StatusListener) {
        if let Ok(mut guard) = self.listener.lock() {
            *guard = Some(cb);
        }
    }

    pub fn set_before_apply(&self, action: BeforeApply) {
        if let Ok(mut guard) = self.before_apply.lock() {
            *guard = Some(action);
        }
    }

    pub fn status_json(&self) -> Value {
        let guard = self.state.lock().ok();
        let st = guard.as_deref().cloned().unwrap_or_default();
        state_to_json(&st)
    }

    pub fn ready_version(&self) -> Option<String> {
        self.state.lock().ok().and_then(|s| {
            (s.phase == "ready")
                .then(|| s.ready_version.clone())
                .flatten()
        })
    }

    pub fn start_background_checks(self: &Arc<Self>) {
        if std::env::var_os("NOD_DISABLE_AUTO_UPDATE").is_some() {
            return;
        }
        let mgr = Arc::clone(self);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(15));
            loop {
                mgr.run_check(false);
                thread::sleep(Duration::from_secs(6 * 3600));
            }
        });
    }

    pub fn trigger_check(self: &Arc<Self>, manual: bool) {
        if self.busy.load(Ordering::SeqCst) {
            return;
        }
        let mgr = Arc::clone(self);
        thread::spawn(move || {
            mgr.run_check(manual);
        });
    }

    pub fn dismiss(&self, version_or_id: &str) -> Value {
        if let Ok(mut st) = self.state.lock() {
            if let Ok(fid) = version_or_id.parse::<u64>()
                && let Some(ref mut f) = st.failure
                && f.id == fid
            {
                f.dismissed = true;
            } else if !version_or_id.is_empty() {
                st.dismissed_version = Some(version_or_id.to_string());
            }
        }
        let snap = self.status_json();
        self.emit(snap.clone());
        snap
    }

    pub fn is_restart_failure(&self, id: u64) -> bool {
        self.state
            .lock()
            .ok()
            .and_then(|st| {
                st.failure
                    .as_ref()
                    .map(|f| f.id == id && f.phase == "restart")
            })
            .unwrap_or(false)
    }

    pub fn retry(self: &Arc<Self>, _id: u64) -> Value {
        self.trigger_check(true);
        self.status_json()
    }

    pub fn restart_and_apply(&self) -> Result<(), String> {
        let res = self
            .refresh_staged()
            .and_then(|()| self.restart_and_apply_inner());
        if let Err(ref msg) = res {
            self.set_failure("restart", msg.clone(), true);
        }
        res
    }

    fn refresh_staged(&self) -> Result<(), String> {
        let staged = self
            .state
            .lock()
            .map_err(|_| "Updater state unavailable.".to_string())?
            .staged_path
            .is_some();
        if !staged {
            return Ok(());
        }
        let started = Instant::now();
        while self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            if started.elapsed() > CHECK_WAIT {
                return Err(
                    "An update check is still running. Try restarting again in a moment."
                        .to_string(),
                );
            }
            thread::sleep(Duration::from_millis(200));
        }
        let checked = self.perform_update_check();
        self.busy.store(false, Ordering::SeqCst);
        if let Err((phase, message)) = checked {
            eprintln!(
                "Nod could not look for a newer update before restarting ({phase}): {message}"
            );
            self.set_failure(phase, message, false);
        }
        let restore = self
            .state
            .lock()
            .ok()
            .is_some_and(|st| st.staged_path.is_some() && st.phase != "ready");
        if restore {
            self.set_phase("ready", false, Some(100));
        }
        Ok(())
    }

    fn restart_and_apply_inner(&self) -> Result<(), String> {
        let current_exe = std::env::current_exe()
            .map_err(|e| format!("Could not resolve current executable: {e}"))?;
        if !self.apply(&current_exe, Moment::Restart)? {
            return Err("No downloaded update is ready yet.".to_string());
        }
        run_after_exit(
            "Start-Process -FilePath $env:NOD_UPD_DST",
            "exec \"$NOD_UPD_DST\"",
            &[("NOD_UPD_DST", &current_exe)],
        )
    }

    pub fn apply_on_exit(&self, current_exe: &Path, moment: Moment) -> bool {
        self.apply(current_exe, moment).unwrap_or_else(|reason| {
            log_update(&format!("Update could not replace nod: {reason}"));
            false
        })
    }

    fn apply(&self, current_exe: &Path, moment: Moment) -> Result<bool, String> {
        let (staged, expected_sha) = {
            let st = self
                .state
                .lock()
                .map_err(|_| "Updater state unavailable.".to_string())?;
            let Some(path) = st.staged_path.clone() else {
                return Ok(false);
            };
            let sha = st
                .staged_sha256
                .clone()
                .ok_or_else(|| "Staged update checksum is missing.".to_string())?;
            (path, sha)
        };
        if !staged.is_file() {
            return Err("The downloaded update file could not be found.".to_string());
        }
        if sha256_file(&staged)? != expected_sha {
            return Err("The staged update failed its SHA-256 verification check.".to_string());
        }
        if let Ok(guard) = self.before_apply.lock()
            && let Some(action) = guard.as_ref()
        {
            action(moment);
        }
        replace_executable(current_exe, &staged)?;
        Ok(true)
    }

    fn emit(&self, payload: Value) {
        if let Ok(guard) = self.listener.lock()
            && let Some(cb) = guard.as_ref()
        {
            cb(payload);
        }
    }

    fn set_phase(&self, phase: &str, checking: bool, progress: Option<u8>) {
        let snap = {
            let Ok(mut st) = self.state.lock() else {
                return;
            };
            st.phase = phase.to_string();
            st.checking = checking;
            st.progress = progress;
            if checking {
                st.failure = None;
            }
            state_to_json(&st)
        };
        self.emit(snap);
    }

    fn set_failure(&self, phase: &str, message: String, report: bool) {
        let snap = {
            let Ok(mut st) = self.state.lock() else {
                return;
            };
            st.phase = "idle".to_string();
            st.checking = false;
            st.progress = None;
            if report {
                let id = st.next_failure_id;
                st.next_failure_id += 1;
                st.failure = Some(UpdateFailure {
                    id,
                    phase: phase.to_string(),
                    message,
                    dismissed: false,
                });
            }
            state_to_json(&st)
        };
        self.emit(snap);
    }

    fn run_check(&self, manual: bool) {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let res = self.perform_update_check();
        self.busy.store(false, Ordering::SeqCst);
        if let Err((phase, msg)) = res {
            self.set_failure(phase, msg, manual);
        }
    }

    fn perform_update_check(&self) -> Result<(), (&'static str, String)> {
        self.set_phase("checking", true, None);
        let repo = update_repo();
        let api_url = std::env::var("NOD_UPDATE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| format!("https://api.github.com/repos/{repo}/releases/latest"));

        if !is_safe_release_url(&api_url) {
            return Err(("checking", "Invalid update feed URL.".to_string()));
        }

        let allow_loopback = cfg!(test) || std::env::var_os("NOD_UPDATE_URL").is_some();
        let (_, resp) = crate::runtime::outbound::open_get_with_redirects(
            &api_url,
            crate::runtime::outbound::RequestClass::UpdateDownload,
            3,
            (Duration::from_secs(12), Duration::from_secs(30)),
            &[("Accept", "application/vnd.github+json")],
            allow_loopback,
            &crate::runtime::outbound::SystemDnsResolver,
        )
        .map_err(|e| ("checking", format!("Could not check for updates: {e}")))?;
        let raw_release = crate::runtime::outbound::read_bounded_bytes(resp, 4 * 1024 * 1024)
            .map_err(|e| ("checking", format!("Invalid update feed response: {e}")))?;
        let release: Value = serde_json::from_slice(&raw_release)
            .map_err(|e| ("checking", format!("Invalid update feed response: {e}")))?;

        if release.get("draft").and_then(Value::as_bool) == Some(true) {
            self.set_phase("idle", false, None);
            return Ok(());
        }

        let tag = release
            .get("tag_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let remote_ver = normalize_version(tag);
        if remote_ver.is_empty() || !is_newer_version(&remote_ver, &self.current_version) {
            self.set_phase("idle", false, None);
            return Ok(());
        }

        if let Some(existing_ready) = self.ready_version()
            && existing_ready == remote_ver
        {
            self.set_phase("ready", false, Some(100));
            return Ok(());
        }

        let assets = release
            .get("assets")
            .and_then(Value::as_array)
            .ok_or(("preparing", "Release assets are missing.".to_string()))?;
        let target_asset_name = platform_asset_name();
        let asset = assets
            .iter()
            .find(|a| a.get("name").and_then(Value::as_str) == Some(target_asset_name))
            .ok_or((
                "preparing",
                format!("Release {remote_ver} does not include {target_asset_name}."),
            ))?;
        let dl_url = asset
            .get("browser_download_url")
            .and_then(Value::as_str)
            .ok_or(("preparing", "Update asset URL missing.".to_string()))?;
        if !is_safe_release_url(dl_url) {
            return Err((
                "preparing",
                "Update download URL must use HTTPS.".to_string(),
            ));
        }
        let expected_size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);

        let expected_sha = resolve_asset_sha256(
            asset,
            assets,
            target_asset_name,
            allow_loopback,
            &self.signing_key,
        )
        .map_err(|e| ("preparing", e))?;

        let staged = self.updates_dir.join(target_asset_name);
        if staged.is_file()
            && let Ok(existing_hash) = sha256_file(&staged)
            && existing_hash == expected_sha
        {
            self.mark_ready(remote_ver, staged, expected_sha);
            return Ok(());
        }

        self.set_phase("downloading", true, Some(0));
        let part_path = self.updates_dir.join(format!("{target_asset_name}.part"));
        let (_, dl_resp) = crate::runtime::outbound::open_get_with_redirects(
            dl_url,
            crate::runtime::outbound::RequestClass::UpdateDownload,
            3,
            (Duration::from_secs(12), Duration::from_secs(30)),
            &[],
            allow_loopback,
            &crate::runtime::outbound::SystemDnsResolver,
        )
        .map_err(|e| ("downloading", format!("Update download failed: {e}")))?;

        let total = expected_size.max(
            dl_resp
                .header("Content-Length")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0),
        );
        let mut reader = dl_resp.into_reader();
        let mut file = File::create(&part_path)
            .map_err(|e| ("downloading", format!("Could not write staged update: {e}")))?;
        let mut buf = [0u8; 32 * 1024];
        let mut hasher = Sha256::new();
        let mut received: u64 = 0;
        let mut last_pct: u8 = 0;
        loop {
            let n = reader.read(&mut buf).map_err(|e| {
                (
                    "downloading",
                    format!("Interrupted while downloading update: {e}"),
                )
            })?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| {
                (
                    "downloading",
                    format!("Disk write error during update: {e}"),
                )
            })?;
            hasher.update(&buf[..n]);
            received += n as u64;
            if received > download_limit(expected_size) {
                drop(file);
                let _ = fs::remove_file(&part_path);
                return Err((
                    "downloading",
                    format!(
                        "The update download is larger than the {} bytes the release lists.",
                        download_limit(expected_size)
                    ),
                ));
            }
            if let Some(raw_pct) = received.saturating_mul(100).checked_div(total) {
                let pct = raw_pct.min(99) as u8;
                if pct >= last_pct.saturating_add(5) {
                    last_pct = pct;
                    self.set_phase("downloading", true, Some(pct));
                }
            }
        }
        file.flush().map_err(|e| {
            (
                "downloading",
                format!("Could not finalize update file: {e}"),
            )
        })?;
        drop(file);

        let actual_sha: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if actual_sha != expected_sha {
            let _ = fs::remove_file(&part_path);
            return Err((
                "downloading",
                "Downloaded update failed its SHA-256 verification check.".to_string(),
            ));
        }

        storage::replace_file(&part_path, &staged).map_err(|e| {
            (
                "downloading",
                format!("Could not stage verified update: {e}"),
            )
        })?;

        self.mark_ready(remote_ver, staged, expected_sha);
        Ok(())
    }

    fn mark_ready(&self, version: String, staged: PathBuf, sha: String) {
        let snap = {
            let Ok(mut st) = self.state.lock() else {
                return;
            };
            st.phase = "ready".to_string();
            st.checking = false;
            st.progress = Some(100);
            st.ready_version = Some(version);
            st.failure = None;
            st.staged_path = Some(staged);
            st.staged_sha256 = Some(sha);
            state_to_json(&st)
        };
        self.emit(snap);
    }
}

fn state_to_json(st: &UpdateState) -> Value {
    let failure_val = st.failure.as_ref().map(|f| {
        json!({
            "id": f.id,
            "phase": f.phase,
            "message": f.message,
            "dismissed": f.dismissed,
        })
    });
    json!({
        "phase": st.phase,
        "checking": st.checking,
        "progress": st.progress,
        "readyVersion": st.ready_version,
        "dismissedVersion": st.dismissed_version,
        "failure": failure_val,
    })
}

fn platform_asset_name() -> &'static str {
    if cfg!(windows) {
        "nod-windows-x86_64.exe"
    } else if cfg!(target_arch = "aarch64") {
        "nod-linux-aarch64"
    } else {
        "nod-linux-x86_64"
    }
}

fn is_safe_release_url(raw: &str) -> bool {
    raw.starts_with("https://")
        || (cfg!(test) && raw.starts_with("http://127.0.0.1:"))
        || std::env::var_os("NOD_UPDATE_URL")
            .map(|_| raw.starts_with("http://127.0.0.1:"))
            .unwrap_or(false)
}

const UPDATE_SIGNING_KEY: &str = include_str!("../../desktop/update-signing-key.pub");
const SUMS_ASSET: &str = "SHA256SUMS.txt";
const SIGNATURE_ASSET: &str = "SHA256SUMS.sig";

fn update_signing_key() -> [u8; 32] {
    crate::util::base64_decode(UPDATE_SIGNING_KEY.trim())
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .expect("desktop/update-signing-key.pub holds a 32-byte Ed25519 key")
}

fn fetch_release_file(
    assets: &[Value],
    name: &str,
    limit: usize,
    allow_loopback: bool,
) -> Result<Vec<u8>, String> {
    let url = assets
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|a| a.get("browser_download_url"))
        .and_then(Value::as_str)
        .filter(|url| is_safe_release_url(url))
        .ok_or_else(|| format!("The release has no {name}, so Nod will not install it."))?;
    let (_, response) = crate::runtime::outbound::open_get_with_redirects(
        url,
        crate::runtime::outbound::RequestClass::UpdateDownload,
        3,
        (Duration::from_secs(12), Duration::from_secs(30)),
        &[],
        allow_loopback,
        &crate::runtime::outbound::SystemDnsResolver,
    )
    .map_err(|e| format!("Could not fetch {name}: {e}"))?;
    crate::runtime::outbound::read_bounded_bytes(response, limit)
        .map_err(|e| format!("Could not read {name}: {e}"))
}

fn resolve_asset_sha256(
    asset: &Value,
    assets: &[Value],
    asset_name: &str,
    allow_loopback: bool,
    signing_key: &[u8; 32],
) -> Result<String, String> {
    let sums = fetch_release_file(assets, SUMS_ASSET, 256 * 1024, allow_loopback)?;
    let signature = fetch_release_file(assets, SIGNATURE_ASSET, 1024, allow_loopback)?;
    let signed = signed_sha256(&sums, &signature, signing_key, asset_name)?;
    if let Some(digest) = asset
        .get("digest")
        .and_then(Value::as_str)
        .and_then(|d| d.strip_prefix("sha256:"))
        && !digest.trim().eq_ignore_ascii_case(&signed)
    {
        return Err(format!(
            "GitHub's checksum for {asset_name} does not match the signed checksum."
        ));
    }
    Ok(signed)
}

fn signed_sha256(
    sums: &[u8],
    signature: &[u8],
    signing_key: &[u8; 32],
    asset_name: &str,
) -> Result<String, String> {
    let key = ed25519_compact::PublicKey::new(*signing_key);
    let signature = std::str::from_utf8(signature)
        .ok()
        .and_then(|text| crate::util::base64_decode(text.trim()))
        .and_then(|bytes| ed25519_compact::Signature::from_slice(&bytes).ok())
        .ok_or_else(|| format!("{SIGNATURE_ASSET} is not a valid signature."))?;
    key.verify(sums, &signature).map_err(|_| {
        format!("{SUMS_ASSET} is not signed by Nod's release key, so Nod will not install it.")
    })?;
    let text = std::str::from_utf8(sums).map_err(|_| format!("{SUMS_ASSET} is not text."))?;
    text.lines()
        .filter_map(|line| line.split_once("  "))
        .find(|(_, name)| name.trim_start_matches('*') == asset_name)
        .map(|(hash, _)| hash)
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| format!("The signed {SUMS_ASSET} has no checksum for {asset_name}."))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("Could not open update file: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("Could not hash file: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub fn normalize_version(tag: &str) -> String {
    let t = tag.trim();
    let t = t.strip_prefix("nod-v").unwrap_or(t);
    let t = t.strip_prefix('v').unwrap_or(t);
    t.trim().to_string()
}

pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let core = s.split(['-', '+']).next().unwrap_or("");
        let mut it = core.split('.');
        let maj = it.next()?.parse().ok()?;
        let min = it.next().unwrap_or("0").parse().ok()?;
        let pat = it.next().unwrap_or("0").parse().ok()?;
        Some((maj, min, pat))
    };
    match (parse(candidate), parse(current)) {
        (Some(cand), Some(cur)) => cand > cur,
        _ => false,
    }
}

const MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;

fn download_limit(expected_size: u64) -> u64 {
    if expected_size == 0 {
        MAX_UPDATE_BYTES
    } else {
        expected_size.min(MAX_UPDATE_BYTES)
    }
}

pub(crate) fn run_after_exit(
    windows_script: &str,
    unix_script: &str,
    env: &[(&str, &Path)],
) -> Result<(), String> {
    let pid = std::process::id().to_string();
    #[cfg(windows)]
    let mut cmd = {
        use crate::runtime::windows;
        let script = format!(
            "$ErrorActionPreference = 'Stop'; \
            while (Get-Process -Id $env:NOD_AFTER_PID -ErrorAction SilentlyContinue) {{ Start-Sleep -Milliseconds 200 }}; \
            {windows_script}"
        );
        let mut cmd = std::process::Command::new(windows::powershell_exe());
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ]);
        windows::hide_console(&mut cmd);
        cmd
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let _ = windows_script;
        let script = format!(
            "while kill -0 \"$NOD_AFTER_PID\" 2>/dev/null; do sleep 0.2; done; {unix_script}"
        );
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", &script]);
        cmd
    };
    #[cfg(windows)]
    let _ = unix_script;
    cmd.env_remove("DATABASE_URL");
    cmd.env("NOD_AFTER_PID", &pid);
    for (name, value) in env {
        cmd.env(name, value);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start the helper that runs after Nod quits: {e}"))
}

const REPLACED_SUFFIX: &str = ".replaced-";

fn replaced_prefix(current_exe: &Path) -> Option<String> {
    let name = current_exe.file_name()?.to_str()?;
    Some(format!("{name}{REPLACED_SUFFIX}"))
}

fn remove_replaced(current_exe: &Path) {
    let (Some(prefix), Some(folder)) = (replaced_prefix(current_exe), current_exe.parent()) else {
        return;
    };
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn replace_executable(current_exe: &Path, staged: &Path) -> Result<(), String> {
    let prefix = replaced_prefix(current_exe)
        .ok_or_else(|| "Nod's program file has no readable name.".to_string())?;
    let replaced = current_exe.with_file_name(format!("{prefix}{}", storage::random_suffix(8)));
    let fresh = current_exe.with_file_name(format!("{prefix}new"));
    let copied = fs::copy(staged, &fresh)
        .and_then(|_| fs::OpenOptions::new().write(true).open(&fresh)?.sync_all());
    #[cfg(unix)]
    let copied = copied.and_then(|()| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fresh, fs::Permissions::from_mode(0o755))
    });
    if let Err(error) = copied {
        let _ = fs::remove_file(&fresh);
        return Err(format!("Could not copy the update next to Nod: {error}"));
    }
    let _held = REPLACING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Err(error) = fs::rename(current_exe, &replaced) {
        let _ = fs::remove_file(&fresh);
        return Err(format!("Could not move the old program aside: {error}"));
    }
    if let Err(error) = fs::rename(&fresh, current_exe) {
        let restored = fs::rename(&replaced, current_exe);
        let _ = fs::remove_file(&fresh);
        return Err(match restored {
            Ok(()) => format!("Could not put the new program in place: {error}"),
            Err(back) => format!(
                "Could not put the new program in place ({error}), and could not restore the old one: {back}"
            ),
        });
    }
    let _ = fs::remove_file(staged);
    Ok(())
}

fn log_update(message: &str) {
    eprintln!("{message}");
    storage::append_log_line(&data_directory().join("logs").join("update.log"), message);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_compact::{KeyPair, Seed};
    use tiny_http::{Header, Response, Server, StatusCode};

    fn test_keys() -> KeyPair {
        KeyPair::from_seed(Seed::new([7u8; 32]))
    }

    fn sign(keys: &KeyPair, sums: &str) -> String {
        crate::util::base64_encode(keys.sk.sign(sums.as_bytes(), None).as_ref())
    }

    static FEED: Mutex<()> = Mutex::new(());

    fn digest(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn serve_release(
        tag: &'static str,
        bytes: Vec<u8>,
        signer: KeyPair,
        requests: usize,
    ) -> (u16, thread::JoinHandle<()>) {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let asset = platform_asset_name();
        let sums = format!("{}  {asset}\n", digest(&bytes));
        let signature = sign(&signer, &sums);
        let handle = thread::spawn(move || {
            for _ in 0..requests {
                let Ok(req) = server.recv() else { break };
                let body = match req.url() {
                    "/latest" => json!({
                        "tag_name": tag,
                        "draft": false,
                        "assets": [
                            { "name": asset, "size": bytes.len(), "browser_download_url": format!("http://127.0.0.1:{port}/download") },
                            { "name": "SHA256SUMS.txt", "size": 128, "browser_download_url": format!("http://127.0.0.1:{port}/SHA256SUMS.txt") },
                            { "name": "SHA256SUMS.sig", "size": 89, "browser_download_url": format!("http://127.0.0.1:{port}/SHA256SUMS.sig") }
                        ]
                    })
                    .to_string()
                    .into_bytes(),
                    "/SHA256SUMS.txt" => sums.clone().into_bytes(),
                    "/SHA256SUMS.sig" => signature.clone().into_bytes(),
                    _ => bytes.clone(),
                };
                let _ = req.respond(Response::from_data(body).with_status_code(StatusCode(200)));
            }
        });
        (port, handle)
    }

    fn manager_with_staged(
        keys: &KeyPair,
        version: &str,
        bytes: &[u8],
    ) -> (Arc<UpdateManager>, PathBuf) {
        let root = std::env::temp_dir().join(format!("nod-upd-test-{}", storage::random_suffix(8)));
        let updates_dir = root.join("updates");
        fs::create_dir_all(&updates_dir).unwrap();
        let staged = updates_dir.join(platform_asset_name());
        fs::write(&staged, bytes).unwrap();
        let mgr = Arc::new(UpdateManager {
            current_version: "0.1.0".to_string(),
            state: Mutex::new(UpdateState::default()),
            listener: Mutex::new(None),
            before_apply: Mutex::new(None),
            busy: AtomicBool::new(false),
            updates_dir,
            signing_key: *keys.pk,
        });
        mgr.mark_ready(version.to_string(), staged.clone(), digest(bytes));
        (mgr, root)
    }

    fn refresh_from(mgr: &UpdateManager, port: u16) -> Result<(), String> {
        let _feed = FEED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        unsafe {
            std::env::set_var("NOD_UPDATE_URL", format!("http://127.0.0.1:{port}/latest"));
        }
        let result = mgr.refresh_staged();
        unsafe {
            std::env::remove_var("NOD_UPDATE_URL");
        }
        result
    }

    #[test]
    fn only_checksums_signed_by_the_release_key_are_trusted() {
        assert_eq!(update_signing_key().len(), 32);
        let keys = test_keys();
        let key = *keys.pk;
        let hash = "a".repeat(64);
        let sums = format!(
            "{hash}  nod-windows-x86_64.exe\n{}  other\n",
            "b".repeat(64)
        );
        let signature = sign(&keys, &sums);
        assert_eq!(
            signed_sha256(
                sums.as_bytes(),
                signature.as_bytes(),
                &key,
                "nod-windows-x86_64.exe"
            ),
            Ok(hash.clone())
        );
        let tampered = sums.replace(&hash, &"c".repeat(64));
        assert!(
            signed_sha256(
                tampered.as_bytes(),
                signature.as_bytes(),
                &key,
                "nod-windows-x86_64.exe"
            )
            .unwrap_err()
            .contains("not signed by Nod's release key")
        );
        let other = KeyPair::from_seed(Seed::new([9u8; 32]));
        assert!(
            signed_sha256(
                sums.as_bytes(),
                sign(&other, &sums).as_bytes(),
                &key,
                "other"
            )
            .is_err()
        );
        assert!(signed_sha256(sums.as_bytes(), b"not base64!", &key, "other").is_err());
        assert!(
            signed_sha256(sums.as_bytes(), signature.as_bytes(), &key, "missing")
                .unwrap_err()
                .contains("no checksum for missing")
        );
        assert!(
            fetch_release_file(&[], SIGNATURE_ASSET, 1024, true)
                .unwrap_err()
                .contains("has no SHA256SUMS.sig")
        );
    }

    #[test]
    fn semver_parsing_compares_versions_accurately() {
        assert_eq!(normalize_version("nod-v0.10.2"), "0.10.2");
        assert_eq!(normalize_version("v1.0.0"), "1.0.0");
        assert!(is_newer_version("0.2.0", "0.1.0"));
        assert!(is_newer_version("0.10.0", "0.9.6"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.0.9", "0.1.0"));
    }

    #[test]
    fn updater_downloads_and_verifies_sha256_before_marking_ready() {
        let binary_bytes = b"fake-nod-binary-payload-v0.99.0".to_vec();
        let expected_sha: String = Sha256::digest(&binary_bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let asset_name = platform_asset_name().to_string();

        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let srv_asset = asset_name.clone();
        let srv_bytes = binary_bytes.clone();
        let keys = test_keys();
        let srv_sums = format!("{expected_sha}  {asset_name}\n");
        let srv_sig = sign(&keys, &srv_sums);

        let handle = thread::spawn(move || {
            for _ in 0..4 {
                let Ok(req) = server.recv() else { break };
                let path = req.url().to_string();
                if path == "/latest" {
                    let body = json!({
                        "tag_name": "v0.99.0",
                        "draft": false,
                        "assets": [
                            {
                                "name": srv_asset,
                                "size": srv_bytes.len(),
                                "browser_download_url": format!("http://127.0.0.1:{port}/download/{srv_asset}")
                            },
                            {
                                "name": "SHA256SUMS.txt",
                                "size": 128,
                                "browser_download_url": format!("http://127.0.0.1:{port}/SHA256SUMS.txt")
                            },
                            {
                                "name": "SHA256SUMS.sig",
                                "size": 89,
                                "browser_download_url": format!("http://127.0.0.1:{port}/SHA256SUMS.sig")
                            }
                        ]
                    })
                    .to_string();
                    let mut r = Response::from_string(body).with_status_code(StatusCode(200));
                    if let Ok(h) = Header::from_bytes("Content-Type", "application/json") {
                        r.add_header(h);
                    }
                    let _ = req.respond(r);
                } else if path == "/SHA256SUMS.txt" {
                    let _ = req.respond(
                        Response::from_string(srv_sums.clone()).with_status_code(StatusCode(200)),
                    );
                } else if path == "/SHA256SUMS.sig" {
                    let _ = req.respond(
                        Response::from_string(srv_sig.clone()).with_status_code(StatusCode(200)),
                    );
                } else {
                    let _ = req.respond(
                        Response::from_data(srv_bytes.clone()).with_status_code(StatusCode(200)),
                    );
                }
            }
        });

        let temp_dir =
            std::env::temp_dir().join(format!("nod-upd-test-{}", storage::random_suffix(8)));
        let updates_dir = temp_dir.join("updates");
        let _ = fs::create_dir_all(&updates_dir);
        let mgr = Arc::new(UpdateManager {
            current_version: "0.1.0".to_string(),
            state: Mutex::new(UpdateState::default()),
            listener: Mutex::new(None),
            before_apply: Mutex::new(None),
            busy: AtomicBool::new(false),
            updates_dir,
            signing_key: *keys.pk,
        });

        {
            let _feed = FEED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            unsafe {
                std::env::set_var("NOD_UPDATE_URL", format!("http://127.0.0.1:{port}/latest"));
            }
            mgr.run_check(true);
            unsafe {
                std::env::remove_var("NOD_UPDATE_URL");
            }
        }

        let snap = mgr.status_json();
        assert_eq!(snap["phase"], json!("ready"));
        assert_eq!(snap["readyVersion"], json!("0.99.0"));
        assert_eq!(mgr.ready_version().as_deref(), Some("0.99.0"));
        handle.join().unwrap();
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn quitting_puts_the_downloaded_release_in_place_of_the_program_after_the_backup() {
        let keys = test_keys();
        let (mgr, root) = manager_with_staged(&keys, "0.99.0", b"new-program");
        let program = root.join("nod.exe");
        fs::write(&program, b"old-program").unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (moments, at_backup) = (Arc::clone(&seen), program.clone());
        mgr.set_before_apply(Box::new(move |moment| {
            moments
                .lock()
                .unwrap()
                .push((moment, fs::read(&at_backup).unwrap()));
        }));
        assert!(mgr.apply_on_exit(&program, Moment::Quit));
        assert_eq!(fs::read(&program).unwrap(), b"new-program");
        assert_eq!(
            *seen.lock().unwrap(),
            vec![(Moment::Quit, b"old-program".to_vec())]
        );
        assert!(!root.join("updates").join(platform_asset_name()).exists());
        remove_replaced(&program);
        let left: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn a_program_that_is_running_can_be_replaced() {
        let keys = test_keys();
        let (mgr, root) = manager_with_staged(&keys, "0.99.0", b"new-program");
        let program = root.join("nod.exe");
        fs::copy(
            crate::runtime::windows::system32().join("PING.EXE"),
            &program,
        )
        .unwrap();
        let mut running = std::process::Command::new(&program)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let applied = mgr.apply_on_exit(&program, Moment::Quit);
        let still_running = running.try_wait().unwrap().is_none();
        let _ = running.kill();
        let _ = running.wait();
        assert!(applied);
        assert!(still_running);
        assert_eq!(fs::read(&program).unwrap(), b"new-program");
        remove_replaced(&program);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_replacement_leaves_the_old_program_and_is_tried_again() {
        let keys = test_keys();
        let (mgr, root) = manager_with_staged(&keys, "0.99.0", b"new-program");
        let program = root.join("nod.exe");
        fs::write(&program, b"old-program").unwrap();
        let staged = root.join("updates").join(platform_asset_name());

        fs::write(&staged, b"tampered").unwrap();
        assert!(!mgr.apply_on_exit(&program, Moment::Quit));
        assert_eq!(fs::read(&program).unwrap(), b"old-program");
        fs::write(&staged, b"new-program").unwrap();

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&program)
                .unwrap();
            assert!(!mgr.apply_on_exit(&program, Moment::Shutdown));
            drop(held);
            assert_eq!(fs::read(&program).unwrap(), b"old-program");
            assert_eq!(fs::read(&staged).unwrap(), b"new-program");
        }

        assert!(mgr.apply_on_exit(&program, Moment::Quit));
        assert_eq!(fs::read(&program).unwrap(), b"new-program");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restarting_to_update_installs_a_newer_release_than_the_downloaded_one() {
        let keys = test_keys();
        let (mgr, root) = manager_with_staged(&keys, "0.98.0", b"older-release");
        let newer = b"newer-release".to_vec();
        let (port, server) = serve_release("v0.99.0", newer.clone(), test_keys(), 4);
        refresh_from(&mgr, port).unwrap();
        server.join().unwrap();
        let snap = mgr.status_json();
        assert_eq!(snap["phase"], json!("ready"));
        assert_eq!(snap["readyVersion"], json!("0.99.0"));
        assert_eq!(snap["failure"], Value::Null);
        let staged = root.join("updates").join(platform_asset_name());
        assert_eq!(fs::read(&staged).unwrap(), newer);
        assert_eq!(
            mgr.state.lock().unwrap().staged_sha256.as_deref(),
            Some(digest(&newer).as_str())
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restarting_to_update_keeps_the_downloaded_release_when_the_newer_one_cannot_be_trusted() {
        let keys = test_keys();
        let (mgr, root) = manager_with_staged(&keys, "0.98.0", b"older-release");
        let forger = KeyPair::from_seed(Seed::new([9u8; 32]));
        let (port, server) = serve_release("v0.99.0", b"forged-release".to_vec(), forger, 3);
        refresh_from(&mgr, port).unwrap();
        server.join().unwrap();
        let snap = mgr.status_json();
        assert_eq!(snap["phase"], json!("ready"));
        assert_eq!(snap["readyVersion"], json!("0.98.0"));
        assert_eq!(snap["failure"], Value::Null);
        let staged = root.join("updates").join(platform_asset_name());
        assert_eq!(fs::read(&staged).unwrap(), b"older-release");
        let _ = fs::remove_dir_all(&root);
    }
}
