pub mod assets;
pub mod background;
pub mod browser_bridge;
pub mod browser_run;
pub mod chrome;
pub mod confined;
pub mod ego;
pub mod errors;
pub mod health;
pub mod image_update;
pub mod mode;
pub mod outbound;
pub mod platform;
pub mod process;
pub mod registries;
pub mod state;
pub mod storage;
pub mod tools;
pub mod windows;
pub mod workspace;
pub mod wsl;

use crate::runtime::assets::RuntimeManifest;
use crate::runtime::errors::{
    NOD_COMPUTER_NETWORK_INVALID, NOD_WSL_COMMAND_FAILED, Redactor, RuntimeError,
    is_missing_wsl_exit, is_unrepairable_wsl_code, parse_wsl_code,
};
use crate::runtime::health::{
    DockerTransport, LiveHealth, ServiceHealth, browser_container, browser_network,
    control_network, workspace_container, workspace_network,
};
use crate::runtime::image_update::{UpdateFailure, UpdateStep};
use crate::runtime::state::{PersistedState, Phase, SetupPlan, Status};
use crate::runtime::storage::RuntimePaths;
use crate::runtime::wsl::Wsl;
use crate::server::Live;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

const LABEL_MANAGED_BY: &str = "io.nod.managed=true";
const STOP_TIMEOUT_SECS: &str = "20";
const LIVE_HEALTH_TTL: Duration = Duration::from_secs(5);
pub const START_PATIENCE: Duration = Duration::from_secs(60);

const PROTECT_NETWORKS_SCRIPT: &str = r#"set -eu
ensure_chain() {
  local table="$1"
  local chain="$2"
  iptables -t "$table" -nL "$chain" >/dev/null 2>&1 || iptables -t "$table" -N "$chain"
  iptables -t "$table" -F "$chain"
}
ensure_jump() {
  local table="$1"
  local parent="$2"
  local target="$3"
  if ! iptables -t "$table" -C "$parent" -j "$target" >/dev/null 2>&1; then
    iptables -t "$table" -I "$parent" 1 -j "$target"
  fi
}
ensure_chain filter NOD-WORKLOADS
for cidr in 169.254.0.0/16 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10; do
  iptables -A NOD-WORKLOADS -i nod-workspace -d "$cidr" -j REJECT
  iptables -A NOD-WORKLOADS -i nod-browser -d "$cidr" -j REJECT
done
iptables -A NOD-WORKLOADS -o nod-control -m conntrack --ctstate NEW -j REJECT
iptables -A NOD-WORKLOADS -j RETURN
ensure_jump filter DOCKER-USER NOD-WORKLOADS
if ! iptables -C INPUT -i nod-workspace -j DROP >/dev/null 2>&1; then
  iptables -I INPUT 1 -i nod-workspace -j DROP
fi
if ! iptables -C INPUT -i nod-browser -j DROP >/dev/null 2>&1; then
  iptables -I INPUT 1 -i nod-browser -j DROP
fi
"#;

const LIMIT_MEMORY_SCRIPT: &str = r#"cg=/sys/fs/cgroup
grep -qw memory "$cg/cgroup.controllers" 2>/dev/null || { echo no-controller; exit 0; }
[ -e "$cg/docker/memory.swap.max" ] || { echo no-swap-control; exit 0; }
echo 0 > "$cg/docker/memory.swap.max" 2>/dev/null || { echo not-writable; exit 0; }
[ "$(cat "$cg/docker/memory.swap.max")" = 0 ] && echo enforced || echo not-applied
"#;

type BridgeCallback = Box<dyn Fn(&str, Value) + Send + Sync>;

#[cfg(test)]
pub(crate) type BrowserScript = Arc<
    dyn Fn(&str, &Value, Option<&[u8]>) -> Result<Value, browser_bridge::BridgeError> + Send + Sync,
>;

const NOTICE_DISMISSED: &str = "runtimeNoticeDismissed";

fn older_browser_notice(
    older: Option<bool>,
    server: bool,
    dismissed: Option<&str>,
) -> Option<bool> {
    (older == Some(true) && !server).then(|| dismissed != Some(env!("NOD_DESKTOP_VERSION")))
}

pub enum BrowserEntryCheck {
    Present,
    Older,
    Unchecked(browser_bridge::BridgeError),
}

pub struct BrowserFile {
    pub name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

pub struct RuntimeManager {
    paths: RwLock<RuntimePaths>,
    status: Mutex<Status>,
    setup_gate: (Mutex<bool>, Condvar),
    cancelled: AtomicBool,
    holder: Mutex<Option<Child>>,
    persisted: Mutex<Option<PersistedState>>,
    live_health: LiveHealth,
    live: Arc<Live>,
    bridge: Mutex<Option<BridgeCallback>>,
    server: Option<mode::ServerRuntime>,
    memory: Mutex<Option<String>>,
    browser_older: Mutex<Option<bool>>,
    updating_images: AtomicBool,
    update_cancelled: AtomicBool,
    update_step: Mutex<(UpdateStep, Option<f64>)>,
    update_error: Mutex<Option<UpdateFailure>>,
    refused_archive: Mutex<Option<String>>,
    #[cfg(test)]
    browser_script: Mutex<Option<BrowserScript>>,
    #[cfg(test)]
    workspace_files: Mutex<Option<std::collections::HashMap<String, Vec<u8>>>>,
}

impl RuntimeManager {
    pub fn new(live: Arc<Live>) -> Arc<Self> {
        let mut paths = RuntimePaths::discover();
        let saved_settings = storage::read_json(&paths.settings_path);
        if let Some(custom_dir) = saved_settings
            .as_ref()
            .and_then(|v| v.get("computerDirectory"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            paths.computer_root = PathBuf::from(custom_dir).join(&paths.distribution);
        }
        let saved_state = read_persisted_state(&paths.state_path);
        let dist = Some(paths.distribution.clone());
        let initial = Status::idle("Private computer is idle.", dist);
        let server = mode::server_runtime();
        let manager = Arc::new(Self {
            paths: RwLock::new(paths),
            status: Mutex::new(initial),
            setup_gate: (Mutex::new(false), Condvar::new()),
            cancelled: AtomicBool::new(false),
            holder: Mutex::new(None),
            persisted: Mutex::new(saved_state),
            live_health: LiveHealth::new(LIVE_HEALTH_TTL),
            live,
            bridge: Mutex::new(None),
            server,
            memory: Mutex::new(None),
            browser_older: Mutex::new(None),
            updating_images: AtomicBool::new(false),
            update_cancelled: AtomicBool::new(false),
            update_step: Mutex::new(Default::default()),
            update_error: Mutex::new(None),
            refused_archive: Mutex::new(None),
            #[cfg(test)]
            browser_script: Mutex::new(None),
            #[cfg(test)]
            workspace_files: Mutex::new(None),
        });
        manager.live.set_runtime(Arc::downgrade(&manager));
        manager.log_line("Nod runtime manager initialized.");
        manager
    }

    pub fn set_bridge_notifier(&self, cb: BridgeCallback) {
        if let Ok(mut guard) = self.bridge.lock() {
            *guard = Some(cb);
        }
    }

    #[cfg(test)]
    pub(crate) fn force_ready_for_test(&self) {
        self.live_health.hold(ServiceHealth {
            docker_ready: true,
            workspace_ready: true,
            browser_ready: true,
            checked_at: storage::now_iso(),
            detail: None,
            memory: None,
        });
        self.transition_status(Phase::Ready, "Private computer is ready.", None);
    }

    pub fn status(&self) -> Status {
        self.status
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    pub fn status_json(&self) -> Value {
        let status = self.status();
        let mut json = status.to_json();
        if status.state == Phase::Ready && self.browser_older() == Some(true) {
            let dismissed = storage::read_json(&self.paths_snapshot().preferences_path)
                .and_then(|saved| saved[NOTICE_DISMISSED].as_str().map(str::to_string));
            if let Some(announce) = older_browser_notice(
                self.browser_older(),
                self.server.is_some(),
                dismissed.as_deref(),
            ) {
                json["runtime"]["olderBrowser"] = json!(true);
                json["runtime"]["announceOlderBrowser"] = json!(announce);
            }
        }
        if self.updating_images() {
            let (step, progress) = self.update_step();
            json["runtime"]["updatingImages"] = json!(true);
            json["runtime"]["updateStep"] = json!(step);
            json["runtime"]["updateProgress"] = json!(progress);
        }
        if let Some(failure) = self
            .update_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            json["runtime"]["updateError"] = json!(failure);
        }
        json
    }

    fn browser_older(&self) -> Option<bool> {
        *self
            .browser_older
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn updating_images(&self) -> bool {
        self.updating_images.load(Ordering::SeqCst)
    }

    pub fn dismiss_runtime_notice(&self) -> Result<Value, String> {
        self.set_update_error(None);
        self.save_preferences(json!({ NOTICE_DISMISSED: env!("NOD_DESKTOP_VERSION") }))?;
        self.broadcast_status();
        Ok(self.status_json())
    }

    fn set_update_error(&self, error: Option<UpdateFailure>) {
        *self
            .update_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = error;
    }

    pub fn is_ready(&self) -> bool {
        self.status().state == Phase::Ready
    }

    pub fn set_up_before(&self) -> bool {
        self.server.is_none()
            && self.persisted.lock().is_ok_and(|saved| {
                saved
                    .as_ref()
                    .is_some_and(|state| state.services_ready && !state.initializing)
            })
    }

    pub fn wait_until_started(&self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let (lock, cvar) = &self.setup_gate;
        let mut active = lock.lock().unwrap_or_else(|error| error.into_inner());
        while *active {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            active = cvar
                .wait_timeout(active, left)
                .unwrap_or_else(|error| error.into_inner())
                .0;
        }
        drop(active);
        self.is_ready()
    }

    pub fn browser_ready(&self) -> bool {
        self.is_ready()
            && self
                .live_health
                .current(|| self.probe_live_health())
                .is_some_and(|health| health.browser_ready)
    }

    fn probe_live_health(&self) -> Option<ServiceHealth> {
        let paths = self.paths.read().ok()?.clone();
        let docker = self.docker_transport(&paths)?;
        let identity = storage::identity_for(&paths.distribution);
        Some(health::probe_all(&docker, &identity))
    }

    pub fn browser_request(
        &self,
        bot: &str,
        thread: &str,
        method: &str,
        input: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, browser_bridge::BridgeError> {
        self.browser_call(
            bot,
            thread,
            method,
            input,
            timeout,
            browser_bridge::Transfer::None,
        )
        .map(|answer| answer.result)
    }

    pub fn browser_entry_check(&self, bot: &str, timeout: Duration) -> BrowserEntryCheck {
        match self.browser_has_entry_check(bot, timeout) {
            Ok(true) => BrowserEntryCheck::Present,
            Ok(false) => BrowserEntryCheck::Older,
            Err(error) if error.stopped_before_answering() => BrowserEntryCheck::Older,
            Err(error) => BrowserEntryCheck::Unchecked(error),
        }
    }

    pub fn refresh_browser_image(&self) {
        let hello = self.browser_request(
            crate::api::bots::MAIN_BOT_ID,
            "",
            "hello",
            None,
            Duration::from_secs(10),
        );
        let known = match hello {
            Ok(answer) => Some(!browser_bridge::is_current_image(&answer)),
            Err(error) if error.stopped_before_answering() => Some(true),
            Err(_) => None,
        };
        *self
            .browser_older
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = known;
        self.broadcast_status();
    }

    fn check_browser_image_soon(&self) {
        *self
            .browser_older
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        if let Some(manager) = self.live.runtime() {
            thread::spawn(move || manager.refresh_browser_image());
        }
    }

    pub fn browser_has_entry_check(
        &self,
        bot: &str,
        timeout: Duration,
    ) -> Result<bool, browser_bridge::BridgeError> {
        self.browser_request(bot, "", "hello", None, timeout)
            .map(|answer| browser_bridge::has_entry_check(&answer))
    }

    pub fn browser_download(
        &self,
        bot: &str,
        thread: &str,
        input: Value,
        timeout: Duration,
    ) -> Result<BrowserFile, browser_bridge::BridgeError> {
        let answer = self.browser_call(
            bot,
            thread,
            "download",
            Some(input),
            timeout,
            browser_bridge::Transfer::Download,
        )?;
        let text = |key: &str| {
            answer
                .result
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let size = answer.result.get("size").and_then(Value::as_u64);
        if answer.bytes.is_empty() || size.is_some_and(|size| size != answer.bytes.len() as u64) {
            return Err(browser_bridge::BridgeError::uncertain_download());
        }
        Ok(BrowserFile {
            name: text("name"),
            mime_type: text("mimeType"),
            bytes: answer.bytes,
        })
    }

    pub fn browser_upload(
        &self,
        bot: &str,
        thread: &str,
        input: Value,
        bytes: &[u8],
        timeout: Duration,
    ) -> Result<Value, browser_bridge::BridgeError> {
        if bytes.is_empty() || bytes.len() > browser_bridge::FILE_LIMIT {
            return Err(browser_bridge::BridgeError::unavailable(
                "A browser upload takes a file of 1 byte up to 32 MiB.",
            ));
        }
        self.browser_call(
            bot,
            thread,
            "upload",
            Some(input),
            timeout,
            browser_bridge::Transfer::Upload(bytes),
        )
        .map(|answer| answer.result)
    }

    pub fn browser_hold(
        &self,
        bot: &str,
        thread: &str,
        held: bool,
    ) -> Result<(), browser_bridge::BridgeError> {
        self.browser_request(
            bot,
            thread,
            "hold",
            Some(serde_json::json!({ "held": held })),
            Duration::from_secs(15),
        )
        .map(|_| ())
    }

    fn browser_call(
        &self,
        bot: &str,
        thread: &str,
        method: &str,
        input: Option<Value>,
        timeout: Duration,
        transfer: browser_bridge::Transfer<'_>,
    ) -> Result<browser_bridge::Answer, browser_bridge::BridgeError> {
        #[cfg(test)]
        if let Some(script) = self
            .browser_script
            .lock()
            .ok()
            .and_then(|script| script.clone())
        {
            let empty = Value::Null;
            let sent = match &transfer {
                browser_bridge::Transfer::Upload(bytes) => Some(*bytes),
                _ => None,
            };
            let result = script(method, input.as_ref().unwrap_or(&empty), sent)?;
            if matches!(transfer, browser_bridge::Transfer::Download) {
                let bytes = result
                    .get("data")
                    .and_then(Value::as_str)
                    .and_then(crate::util::base64_decode)
                    .unwrap_or_default();
                return Ok(browser_bridge::Answer { result, bytes });
            }
            return Ok(browser_bridge::Answer {
                result,
                bytes: Vec::new(),
            });
        }
        let paths = self
            .paths
            .read()
            .map_err(|_| browser_bridge::BridgeError::unavailable("Runtime paths unavailable."))?
            .clone();
        let docker = self.docker_transport(&paths).ok_or_else(|| {
            browser_bridge::BridgeError::unavailable("Nod's private browser is not configured.")
        })?;
        let identity = storage::identity_for(&paths.distribution);
        let container = docker.browser_name(&identity);
        browser_bridge::call(
            &docker,
            &container,
            &paths.data_dir,
            browser_bridge::Session { bot, thread },
            method,
            input.as_ref(),
            timeout,
            transfer,
        )
    }

    #[cfg(test)]
    pub(crate) fn fake_workspace_for_test(&self, files: Vec<(&str, Vec<u8>)>) {
        if let Ok(mut slot) = self.workspace_files.lock() {
            *slot = Some(
                files
                    .into_iter()
                    .map(|(path, bytes)| (path.to_string(), bytes))
                    .collect(),
            );
        }
    }

    #[cfg(test)]
    pub(crate) fn fake_workspace_file(&self, path: &str) -> Option<Vec<u8>> {
        self.workspace_files
            .lock()
            .ok()?
            .as_ref()?
            .get(path)
            .cloned()
    }

    #[cfg(test)]
    pub(crate) fn fake_workspace_paths(&self) -> Vec<String> {
        self.workspace_files
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|files| files.keys().cloned().collect()))
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn has_scripted_browser_for_test(&self) -> bool {
        self.browser_script
            .lock()
            .is_ok_and(|script| script.is_some())
    }

    #[cfg(test)]
    pub(crate) fn script_browser_for_test(&self, script: BrowserScript) {
        if let Ok(mut slot) = self.browser_script.lock() {
            *slot = Some(script);
        }
    }

    pub fn warmup(self: &Arc<Self>) {
        if self.status().state != Phase::Idle {
            return;
        }
        let me = Arc::clone(self);
        thread::spawn(move || {
            let _ = me.prepare(false);
        });
    }

    pub fn prepare(&self, retry: bool) -> Status {
        let (lock, cvar) = &self.setup_gate;
        let mut active = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if *active {
            while *active {
                active = match cvar.wait(active) {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
            }
            return self.status();
        }
        let current = self.status();
        if !retry && current.state == Phase::Ready {
            return current;
        }
        if !retry && matches!(current.state, Phase::NeedsWsl | Phase::Error) {
            return current;
        }
        *active = true;
        drop(active);

        self.cancelled.store(false, Ordering::SeqCst);
        let result = self.run_prepare_sequence();
        if let Err(failure) = result {
            self.fail_status(&failure);
        }

        self.release_setup();
        self.status()
    }

    fn release_setup(&self) {
        let (lock, cvar) = &self.setup_gate;
        let mut active = lock.lock().unwrap_or_else(|error| error.into_inner());
        *active = false;
        cvar.notify_all();
    }

    pub fn install_wsl(&self) -> Status {
        if self.server.is_some() {
            return self.fail_server_action(
                "This Linux server uses its host Docker daemon. There is no WSL to install.",
            );
        }
        let redactor = self.redactor();
        let paths = self.paths_snapshot();
        record_wsl_install_marker(
            &paths.wsl_install_path,
            json!({
                "requestedAt": storage::now_iso(),
                "trigger": "manual",
            }),
        );
        self.transition_status(
            Phase::CheckingWsl,
            "Installing Windows Subsystem for Linux…",
            Some(0.05),
        );
        match wsl::install_wsl() {
            Ok(()) => {
                record_wsl_install_marker(
                    &paths.wsl_install_path,
                    json!({ "installedAt": storage::now_iso() }),
                );
                let probe_ok = Wsl::discover().and_then(|wsl| wsl.probe(&redactor)).is_ok();
                if probe_ok {
                    self.log_line(
                        "WSL installation completed cleanly; continuing automatic runtime setup.",
                    );
                    return self.prepare(true);
                }
                let err = RuntimeError::new(
                    errors::NOD_WSL_REQUIRED,
                    "WSL has been installed. Restart Windows once, then reopen Nod to finish setup automatically.",
                )
                .step("wsl")
                .needs_wsl()
                .restart_required(true);
                self.fail_status(&err);
            }
            Err((exit_code, msg)) => {
                let err = install_wsl_failure(exit_code, msg, &redactor);
                self.fail_status(&err);
            }
        }
        self.status()
    }

    pub fn import_runtime(&self, archive: Option<PathBuf>) -> Status {
        if self.server.is_some() {
            return self.fail_server_action(
                "A Linux server loads its runtime images with Docker Compose.",
            );
        }
        let redactor = self.redactor();
        let chosen = match archive {
            Some(path) => Some(path),
            None => match windows::pick_runtime_archive(None) {
                Ok(path) => path,
                Err(err) => {
                    self.fail_status(&RuntimeError::archive_required(err));
                    return self.status();
                }
            },
        };
        let Some(archive_path) = chosen else {
            return self.status();
        };
        self.transition_status(
            Phase::VerifyingRuntime,
            "Checking the selected runtime archive…",
            Some(0.35),
        );
        let paths = match self.paths.read() {
            Ok(guard) => guard.clone(),
            Err(_) => return self.status(),
        };
        match assets::install_runtime_archive(&archive_path, &paths, &redactor) {
            Ok(_) => {
                self.log_line("Imported user-selected Windows runtime archive.");
                self.prepare(true)
            }
            Err(failure) => {
                self.fail_status(&failure);
                self.status()
            }
        }
    }

    pub fn choose_computer_directory(&self, dir: Option<PathBuf>) -> Status {
        if self.server.is_some() {
            return self.fail_server_action(
                "A Linux server keeps its private computer in the Compose project volumes.",
            );
        }
        let paths_snapshot = match self.paths.read() {
            Ok(guard) => guard.clone(),
            Err(_) => return self.status(),
        };
        let chosen = match dir {
            Some(path) => Some(path),
            None => match windows::pick_folder(
                "Choose a folder with enough free space for Nod's private computer",
                Some(&paths_snapshot.runtime_root),
            ) {
                Ok(path) => path,
                Err(err) => {
                    self.fail_status(&RuntimeError::new(errors::NOD_COMPUTER_STORAGE_FULL, err));
                    return self.status();
                }
            },
        };
        let Some(selected) = chosen else {
            return self.status();
        };
        let mut settings = self.get_settings();
        if let Some(obj) = settings.as_object_mut() {
            obj.insert(
                "computerDirectory".to_string(),
                Value::String(selected.to_string_lossy().to_string()),
            );
        }
        let _ = self.save_settings(settings);
        if let Ok(mut guard) = self.paths.write() {
            guard.computer_root = selected.join(&guard.distribution);
        }
        self.log_line("Updated private computer storage directory.");
        self.prepare(true)
    }

    pub fn stop(&self) -> Result<Status, RuntimeError> {
        self.cancelled.store(true, Ordering::SeqCst);
        self.cancel_image_update();
        let redactor = self.redactor();
        if self.server.is_some() {
            self.live_health.clear();
            self.transition_status(
                Phase::Idle,
                "Nod server stopped; its Docker containers stay running.",
                None,
            );
            self.log_line("Server runtime left Docker containers running.");
            return Ok(self.status());
        }
        self.transition_status(Phase::Stopping, "Stopping private computer…", None);
        let (setup_lock, setup_cvar) = &self.setup_gate;
        let mut setup_active = match setup_lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        while *setup_active {
            setup_active = match setup_cvar.wait(setup_active) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        drop(setup_active);

        let paths = self
            .paths
            .read()
            .map_err(|_| RuntimeError::stop_failed("Runtime paths locked.", &redactor))?
            .clone();
        let identity = storage::identity_for(&paths.distribution);
        let has_computer = paths.state_path.is_file() || paths.computer_root.exists();

        if has_computer {
            let docker = if let Ok(Some(manifest)) = assets::find_manifest(&paths) {
                Some(DockerTransport::for_manifest(
                    &manifest,
                    paths.distribution.clone(),
                    paths.control_root.join("docker-config"),
                ))
            } else {
                let wsl_bin = windows::wsl_exe();
                windows::is_trusted_windows_binary(&wsl_bin).then(|| DockerTransport {
                    exe: wsl_bin,
                    distribution: paths.distribution.clone(),
                    docker_config: paths.control_root.join("docker-config"),
                    server: None,
                })
            };
            if let Some(docker) = docker {
                for container in [browser_container(&identity), workspace_container(&identity)] {
                    let _ = docker.run_recovering(
                        &["stop", "--time", STOP_TIMEOUT_SECS, &container],
                        Duration::from_secs(30),
                    );
                }
            }

            let stop_result = (|| {
                let wsl = Wsl::discover()
                    .map_err(|error| RuntimeError::stop_failed(error.message, &redactor))?;
                let distributions = wsl
                    .distributions(&redactor)
                    .map_err(|error| RuntimeError::stop_failed(error.message, &redactor))?;
                if distributions.registered.contains(&paths.distribution) {
                    wsl.terminate(&paths.distribution)
                        .map_err(|error| RuntimeError::stop_failed(error, &redactor))?;
                }
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    let running = wsl
                        .list_running(&redactor)
                        .map_err(|error| RuntimeError::stop_failed(error.message, &redactor))?;
                    if !running.contains(&paths.distribution) {
                        break;
                    }
                    if Instant::now() >= deadline {
                        return Err(RuntimeError::stop_failed(
                            "The WSL distribution remained running after stop.",
                            &redactor,
                        ));
                    }
                    thread::sleep(Duration::from_millis(250));
                }
                Ok(())
            })();
            if let Ok(mut holder) = self.holder.lock()
                && let Some(mut child) = holder.take()
            {
                let _ = child.kill();
                let _ = child.wait();
            }
            if let Err(error) = stop_result {
                self.fail_status(&error);
                return Err(error);
            }
        }
        self.live_health.clear();
        self.transition_status(Phase::Idle, "Private computer stopped.", None);
        self.log_line("Private computer stopped cleanly.");
        Ok(self.status())
    }

    pub fn reset_computer(&self) -> Status {
        match self.remove_private_computer() {
            Ok(()) => self.prepare(true),
            Err(failure) => {
                self.fail_status(&failure);
                self.status()
            }
        }
    }

    pub(crate) fn remove_private_computer(&self) -> Result<(), RuntimeError> {
        if self.server.is_some() {
            return Err(RuntimeError::new(
                errors::NOD_SERVER_MANAGED,
                "This private computer belongs to the Docker server. Run docker compose down --volumes to remove it.",
            )
            .step("storage")
            .retryable(false));
        }
        self.stop()?;
        let redactor = self.redactor();
        let paths = self.paths_snapshot();
        let saved = read_persisted_state(&paths.state_path);
        let wsl =
            Wsl::discover().map_err(|error| RuntimeError::stop_failed(error.message, &redactor))?;
        if wsl
            .list_all(&redactor)
            .map_err(|error| RuntimeError::stop_failed(error.message, &redactor))?
            .contains(&paths.distribution)
        {
            wsl.unregister(&paths.distribution)
                .map_err(|error| RuntimeError::stop_failed(error, &redactor))?;
        }
        if let Some(saved) = saved {
            saved
                .validate(&paths.distribution)
                .map_err(|error| RuntimeError::configuration_invalid(error, &redactor))?;
            if let Some(path) = saved.computer_path {
                remove_managed_computer_path(&paths, Path::new(&path))?;
            }
        }
        remove_managed_computer_path(&paths, &paths.computer_root)?;
        Ok(())
    }

    pub fn startup_log_path(&self) -> PathBuf {
        self.paths
            .read()
            .map(|p| p.startup_log_path.clone())
            .unwrap_or_else(|_| RuntimePaths::discover().startup_log_path)
    }

    pub fn get_settings(&self) -> Value {
        let paths = self.paths_snapshot();
        let existing = storage::read_json(&paths.settings_path).unwrap_or_else(|| json!({}));
        let prefs = self.get_preferences();
        let preference_step = match existing.get("onboardingPreferenceStep") {
            Some(Value::String(s)) if s == "complete" || s == "launchAtLogin" => s.as_str(),
            Some(Value::Bool(true)) => "complete",
            _ => "launchAtLogin",
        };
        json!({
            "version": 2,
            "mode": "local",
            "computerDirectory": existing.get("computerDirectory").cloned().unwrap_or(Value::Null),
            "onboardingPreferenceStep": preference_step,
            "welcome": existing.get("welcome").cloned().unwrap_or_else(|| json!({ "seen": false })),
            "theme": prefs.get("theme").cloned().unwrap_or_else(|| json!("system")),
            "launchAtLogin": prefs.get("launchAtLogin").cloned().unwrap_or(Value::Bool(false)),
            "notifications": prefs.get("notifications").cloned().unwrap_or(Value::Bool(false)),
            "notificationSound": prefs
                .get("notificationSound")
                .cloned()
                .unwrap_or(Value::Bool(false)),
            "keepAwake": prefs.get("keepAwake").cloned().unwrap_or(Value::Bool(true)),
        })
    }

    pub fn save_settings(&self, patch: Value) -> Result<Value, String> {
        let paths = self.paths_snapshot();
        let mut current = storage::read_json(&paths.settings_path)
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let mut pref_patch = serde_json::Map::new();
        if let Some(obj) = patch.as_object() {
            for (k, v) in obj {
                if matches!(
                    k.as_str(),
                    "theme" | "launchAtLogin" | "notifications" | "notificationSound" | "keepAwake"
                ) {
                    pref_patch.insert(k.clone(), v.clone());
                } else {
                    current.insert(k.clone(), v.clone());
                }
            }
        }
        current.insert("version".to_string(), json!(2));
        storage::write_json(&paths.settings_path, &Value::Object(current))
            .map_err(|err| err.to_string())?;
        if !pref_patch.is_empty() {
            let _ = self.save_preferences(Value::Object(pref_patch))?;
        }
        Ok(self.get_settings())
    }

    pub fn get_preferences(&self) -> Value {
        let paths = self.paths_snapshot();
        let existing = storage::read_json(&paths.preferences_path).unwrap_or_else(|| json!({}));
        let theme = existing
            .get("theme")
            .and_then(Value::as_str)
            .and_then(crate::api::normalize_theme)
            .unwrap_or("system");
        let resolved_theme = match theme {
            "light" => "light",
            "amoled" => "amoled",
            "semi-amoled" => "semi-amoled",
            "cmlk" => "cmlk",
            _ => "dark",
        };
        json!({
            "theme": theme,
            "resolvedTheme": resolved_theme,
            "launchAtLogin": existing.get("launchAtLogin").and_then(Value::as_bool).unwrap_or(false),
            "notifications": existing.get("notifications").and_then(Value::as_bool).unwrap_or(false),
            "notificationSound": existing
                .get("notificationSound")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            "keepAwake": existing.get("keepAwake").and_then(Value::as_bool).unwrap_or(true),
        })
    }

    pub fn save_preferences(&self, patch: Value) -> Result<Value, String> {
        let paths = self.paths_snapshot();
        let mut current = storage::read_json(&paths.preferences_path)
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        if let Some(obj) = patch.as_object() {
            for (k, v) in obj {
                if k == "theme" {
                    let Some(raw) = v.as_str() else {
                        return Err("Unsupported theme preference.".to_string());
                    };
                    let Some(canonical) = crate::api::normalize_theme(raw) else {
                        return Err("Unsupported theme preference.".to_string());
                    };
                    current.insert(k.clone(), json!(canonical));
                    continue;
                }
                current.insert(k.clone(), v.clone());
            }
        }
        if let Some(enabled) = patch.get("launchAtLogin").and_then(Value::as_bool) {
            windows::set_launch_at_login(enabled)?;
        }
        storage::write_json(&paths.preferences_path, &Value::Object(current))
            .map_err(|err| err.to_string())?;
        let prefs = self.get_preferences();
        self.push_bridge("nod:preferences", prefs.clone());
        Ok(prefs)
    }

    pub fn get_chat_read_cursor(&self, owner_id: &str, thread_id: &str) -> Value {
        let paths = self.paths_snapshot();
        let all = storage::read_json(&paths.chat_read_cursors_path).unwrap_or_else(|| json!({}));
        all.get(owner_id)
            .and_then(|owner| owner.get(thread_id))
            .cloned()
            .unwrap_or(Value::Null)
    }

    pub fn set_chat_read_cursor(
        &self,
        owner_id: &str,
        thread_id: &str,
        cursor: Value,
    ) -> Result<(), String> {
        let paths = self.paths_snapshot();
        let mut all = storage::read_json(&paths.chat_read_cursors_path)
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let owner_entry = all
            .entry(owner_id.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut();
        if let Some(map) = owner_entry {
            map.insert(thread_id.to_string(), cursor);
        }
        storage::write_json(&paths.chat_read_cursors_path, &Value::Object(all))
            .map_err(|err| err.to_string())
    }

    fn run_prepare_sequence(&self) -> Result<(), RuntimeError> {
        let paths = self.paths_snapshot();
        let redactor = self.redactor();
        if let Some(server) = self.server.as_ref() {
            return self.prepare_server(server, &paths, &redactor);
        }
        if let Some((message, detail)) = platform::Platform::current().unsupported_reason() {
            return Err(RuntimeError::unsupported_platform(message, detail));
        }

        self.transition_status(
            Phase::CheckingWsl,
            "Checking Windows Subsystem for Linux…",
            Phase::CheckingWsl.progress_start(),
        );
        let wsl = Wsl::discover()?;
        wsl.probe(&redactor)
            .map_err(|err| wsl_probe_with_marker(&paths.wsl_install_path, err))?;
        let dists = wsl.distributions(&redactor)?;
        let registered = dists.registered.contains(&paths.distribution);
        let running = dists.running.contains(&paths.distribution);

        let saved_state = read_persisted_state(&paths.state_path);
        let effective_saved = match saved_state.as_ref() {
            Some(s) if !registered && !s.initializing && !has_existing_vhdx(&paths, s) => {
                self.log_line("Saved runtime state had no WSL distribution and no virtual disk; preparing clean reinstall.");
                None
            }
            _ => saved_state.as_ref(),
        };
        let mut plan = state::classify(effective_saved, registered, running, &paths.distribution)?;
        let saved_state = if effective_saved.is_none() {
            None
        } else {
            saved_state
        };
        self.log_line(&format!(
            "Setup classified as {plan:?} (registered={registered}, running={running})."
        ));

        self.transition_status(
            Phase::PreparingStorage,
            "Preparing private computer storage…",
            Phase::PreparingStorage.progress_start(),
        );
        paths.ensure_roots().map_err(|err| {
            RuntimeError::new(
                errors::NOD_COMPUTER_STORAGE_FULL,
                format!("Could not prepare runtime directory: {err}"),
            )
            .step("storage")
        })?;
        fs::create_dir_all(&paths.computer_root).map_err(|err| {
            RuntimeError::new(
                errors::NOD_COMPUTER_STORAGE_FULL,
                format!("Could not prepare VM directory: {err}"),
            )
            .step("storage")
        })?;
        if let Err(err) =
            windows::protect_profile_directory(&[&paths.control_root, &paths.computer_root])
        {
            self.log_line(&format!("Storage ACL warning: {}", redactor.message(&err)));
        }

        let mut registered = registered;
        if plan == SetupPlan::ResumeImport && registered {
            let guest_ok = wsl
                .guest(
                    &paths.distribution,
                    &["test", "-f", "/usr/local/lib/nod/windows-guest.py"],
                    None,
                    Duration::from_secs(15),
                )
                .map(|out| out.success())
                .unwrap_or(false);
            if !guest_ok {
                self.log_line("Interrupted WSL import is incomplete; unregistering partial distribution before retrying.");
                wsl.unregister(&paths.distribution)
                    .map_err(|err| RuntimeError::import_failed(err, &redactor))?;
                registered = false;
                plan = SetupPlan::Fresh;
            }
        }

        let found_manifest = match assets::find_manifest(&paths) {
            Ok(found) => found,
            Err(err) => {
                self.log_line(&format!(
                    "Ignoring unreadable cached manifest ({}); recovering runtime manifest.",
                    err.message
                ));
                None
            }
        };
        let mut manifest = match found_manifest {
            Some(found) => found,
            None if registered
                && matches!(
                    plan,
                    SetupPlan::StartExisting | SetupPlan::AlreadyReady | SetupPlan::ResumeImport
                ) =>
            {
                self.log_line("Host runtime manifest missing; recovering manifest from existing WSL distribution.");
                match assets::recover_manifest_from_wsl(
                    &wsl,
                    &paths,
                    saved_state.as_ref(),
                    &redactor,
                ) {
                    Ok(found) => found,
                    Err(recover_err) => {
                        self.log_line(&format!(
                            "WSL manifest recovery skipped ({}); fetching official Windows runtime release.",
                            recover_err.message
                        ));
                        self.transition_status(
                            Phase::PreparingStorage,
                            "Fetching Nod Windows runtime information…",
                            Some(0.10),
                        );
                        assets::fetch_latest_windows_runtime_manifest(
                            &paths.import_assets_root(),
                            &redactor,
                        )?
                    }
                }
            }
            None => {
                let sidecar = [
                    std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(|d| d.join("nod-Runtime-win32-x64.tar.gz"))),
                    std::env::current_exe().ok().and_then(|p| {
                        p.parent().map(|d| {
                            d.join("resources")
                                .join("engine")
                                .join("windows-runtime")
                                .join("nod-Runtime-win32-x64.tar.gz")
                        })
                    }),
                ]
                .into_iter()
                .flatten()
                .find(|p| p.is_file());
                if let Some(archive_path) = sidecar {
                    self.log_line("Installing bundled Windows runtime archive.");
                    self.transition_status(
                        Phase::VerifyingRuntime,
                        "Preparing bundled Alpine WSL2 runtime…",
                        Some(0.25),
                    );
                    assets::install_runtime_archive(&archive_path, &paths, &redactor)?
                } else {
                    self.log_line("Local runtime manifest missing; checking official Windows runtime release.");
                    self.transition_status(
                        Phase::PreparingStorage,
                        "Fetching Nod Windows runtime information…",
                        Some(0.10),
                    );
                    assets::fetch_latest_windows_runtime_manifest(
                        &paths.import_assets_root(),
                        &redactor,
                    )?
                }
            }
        };

        let needs_download_or_import = match plan {
            SetupPlan::Fresh => true,
            SetupPlan::ResumeImport => !registered,
            SetupPlan::StartExisting | SetupPlan::AlreadyReady => false,
        };
        if needs_download_or_import && manifest.guest.bytes == 0 {
            self.log_line("Cached manifest has no guest archive metadata; fetching official Windows runtime release.");
            self.transition_status(
                Phase::PreparingStorage,
                "Fetching Nod Windows runtime information…",
                Some(0.10),
            );
            manifest = assets::fetch_latest_windows_runtime_manifest(
                &paths.import_assets_root(),
                &redactor,
            )?;
        }
        if needs_download_or_import {
            let required = assets::required_bytes(&manifest);
            storage::check_space(&paths.computer_root, required)?;
        } else {
            let _ = manifest.installed_bytes();
        }

        let persisted = match plan {
            SetupPlan::Fresh => {
                manifest = self.prepare_fresh_assets(&paths, manifest, &redactor)?;
                let expanded_tar = self.expand_guest_for_import(&manifest, &paths, &redactor)?;
                let mut state_val =
                    PersistedState::new(paths.distribution.clone(), manifest.guest.sha256.clone());
                state_val.computer_path = Some(paths.computer_root.to_string_lossy().to_string());
                save_persisted_state(&paths.state_path, &state_val, &redactor)?;
                self.import_distro(&wsl, &paths, &expanded_tar, &redactor)?;
                assets::cleanup_expanded_image(Path::new(&expanded_tar));
                state_val.initializing = false;
                save_persisted_state(&paths.state_path, &state_val, &redactor)?;
                state_val
            }
            SetupPlan::ResumeImport => {
                let mut state_val = saved_state.ok_or_else(RuntimeError::configuration_missing)?;
                if registered {
                    state_val.initializing = false;
                    save_persisted_state(&paths.state_path, &state_val, &redactor)?;
                } else {
                    manifest = self.prepare_fresh_assets(&paths, manifest, &redactor)?;
                    let expanded_tar =
                        self.expand_guest_for_import(&manifest, &paths, &redactor)?;
                    self.import_distro(&wsl, &paths, &expanded_tar, &redactor)?;
                    assets::cleanup_expanded_image(Path::new(&expanded_tar));
                    state_val.initializing = false;
                    save_persisted_state(&paths.state_path, &state_val, &redactor)?;
                }
                state_val
            }
            SetupPlan::StartExisting | SetupPlan::AlreadyReady => {
                saved_state.ok_or_else(RuntimeError::configuration_missing)?
            }
        };

        let identity = storage::identity_for(&paths.distribution);
        let docker = DockerTransport::for_manifest(
            &manifest,
            paths.distribution.clone(),
            paths.control_root.join("docker-config"),
        );

        if plan == SetupPlan::AlreadyReady && !persisted.updating {
            let probe = health::probe_all(&docker, &identity);
            if probe.all_ready() {
                self.mark_ready(persisted, probe, &paths.state_path, &redactor)?;
                return Ok(());
            }
        }

        self.start_guest_and_docker(&wsl, &paths.distribution, &identity, &docker, &redactor)?;
        let mut persisted = persisted;
        if persisted.updating {
            manifest = self.restore_images(&wsl, &paths, &identity, &docker, &persisted.guest)?;
            persisted.updating = false;
            save_persisted_state(&paths.state_path, &persisted, &redactor)?;
        }
        let health_report =
            self.start_containers(&wsl, &manifest, &paths, &identity, &docker, &redactor)?;
        self.mark_ready(persisted, health_report, &paths.state_path, &redactor)?;
        Ok(())
    }

    fn prepare_fresh_assets(
        &self,
        paths: &RuntimePaths,
        mut manifest: RuntimeManifest,
        redactor: &Redactor,
    ) -> Result<RuntimeManifest, RuntimeError> {
        if !manifest.guest_path().is_file() {
            self.transition_status(
                Phase::DownloadingRuntime,
                "Downloading private computer runtime…",
                Phase::DownloadingRuntime.progress_start(),
            );
            let dl_attempt = assets::download_guest(
                &manifest,
                redactor,
                |fraction, seconds| {
                    self.update_progress(
                        Phase::DownloadingRuntime,
                        "Downloading private computer runtime…",
                        0.16 + fraction * 0.18,
                        seconds,
                    );
                },
                || self.cancelled.load(Ordering::SeqCst),
            );
            if let Err(first_err) = dl_attempt {
                if self.cancelled.load(Ordering::SeqCst) {
                    return Err(first_err);
                }
                self.log_line(&format!(
                    "Initial runtime download failed ({}); refreshing latest Windows release descriptor.",
                    first_err.message
                ));
                manifest = assets::fetch_latest_windows_runtime_manifest(
                    &paths.import_assets_root(),
                    redactor,
                )?;
                assets::download_guest(
                    &manifest,
                    redactor,
                    |fraction, seconds| {
                        self.update_progress(
                            Phase::DownloadingRuntime,
                            "Downloading private computer runtime…",
                            0.16 + fraction * 0.18,
                            seconds,
                        );
                    },
                    || self.cancelled.load(Ordering::SeqCst),
                )?;
            }
        }
        self.transition_status(
            Phase::VerifyingRuntime,
            "Verifying runtime files…",
            Phase::VerifyingRuntime.progress_start(),
        );
        assets::verify_runtime_files(&manifest, redactor, |p, msg| {
            self.update_progress(Phase::VerifyingRuntime, &msg, 0.34 + p * 0.10, None);
        })?;
        Ok(manifest)
    }

    fn expand_guest_for_import(
        &self,
        manifest: &RuntimeManifest,
        paths: &RuntimePaths,
        redactor: &Redactor,
    ) -> Result<String, RuntimeError> {
        let staging = assets::expansion_directory(
            storage::available_bytes(&manifest.root),
            manifest.guest.expanded_bytes,
            &manifest.root,
            &paths.computer_root,
        );
        self.transition_status(
            Phase::VerifyingRuntime,
            "Preparing private computer image…",
            Some(0.40),
        );
        assets::decompress_guest(
            manifest,
            &staging,
            redactor,
            |p| {
                self.update_progress(
                    Phase::VerifyingRuntime,
                    "Preparing private computer image…",
                    0.35 + p * 0.10,
                    None,
                );
            },
            || self.cancelled.load(Ordering::SeqCst),
        )
    }

    fn import_distro(
        &self,
        wsl: &Wsl,
        paths: &RuntimePaths,
        guest_tar: &str,
        _redactor: &Redactor,
    ) -> Result<(), RuntimeError> {
        self.transition_status(
            Phase::ImportingDistribution,
            "Creating Nod’s private computer…",
            Phase::ImportingDistribution.progress_start(),
        );
        let dir = paths.computer_root.to_string_lossy().to_string();
        wsl.import(&paths.distribution, &dir, guest_tar)
    }

    fn start_guest_and_docker(
        &self,
        wsl: &Wsl,
        distribution: &str,
        identity: &str,
        docker: &DockerTransport,
        redactor: &Redactor,
    ) -> Result<(), RuntimeError> {
        self.transition_status(
            Phase::StartingGuest,
            "Starting private computer…",
            Phase::StartingGuest.progress_start(),
        );
        self.ensure_holder(wsl, distribution)?;
        let payload = json!({ "identity": identity }).to_string();
        let out = wsl
            .guest_stdin(
                distribution,
                &[
                    "/usr/bin/python3",
                    "/usr/local/lib/nod/windows-guest.py",
                    "start",
                ],
                &payload,
                Duration::from_secs(330),
            )
            .map_err(|err| {
                RuntimeError::command_failed(
                    "guest",
                    "Could not start guest VM.",
                    err,
                    None,
                    redactor,
                )
            })?;

        if is_missing_wsl_exit(out.code) {
            return Err(RuntimeError::wsl_required());
        }
        if !out.success() {
            let combined = out.combined();
            if guest_engine_failed(&combined) {
                return Err(RuntimeError::engine_unavailable(combined, redactor));
            }
            if is_unrepairable_wsl_code(&combined) {
                return Err(RuntimeError::command_failed(
                    "guest",
                    "Windows could not start the private computer.",
                    combined,
                    out.code.map(i64::from),
                    redactor,
                ));
            }
            return Err(RuntimeError::wsl_broken(
                parse_wsl_code(&combined),
                combined,
                redactor,
            ));
        }
        health::check_docker(docker)
            .map_err(|err| RuntimeError::engine_unavailable(err, redactor))?;
        Ok(())
    }

    fn prepare_server(
        &self,
        server: &mode::ServerRuntime,
        paths: &RuntimePaths,
        redactor: &Redactor,
    ) -> Result<(), RuntimeError> {
        server.validate().map_err(|detail| {
            RuntimeError::server_unavailable(
                "Nod's server mode needs the workspace and browser containers from Docker Compose.",
                detail,
                redactor,
            )
            .retryable(false)
        })?;
        self.transition_status(
            Phase::CheckingDocker,
            "Checking Docker on this server…",
            Phase::CheckingDocker.progress_start(),
        );
        let docker = DockerTransport::host(server.workspace.clone(), server.browser.clone());
        health::check_docker(&docker).map_err(|detail| {
            RuntimeError::server_unavailable(
                "Nod could not reach the Docker daemon on this server.",
                detail,
                redactor,
            )
        })?;
        self.transition_status(
            Phase::StartingServices,
            "Waiting for the private workspace and browser…",
            Phase::StartingServices.progress_start(),
        );
        let identity = storage::identity_for(&paths.distribution);
        let deadline = Instant::now() + Duration::from_secs(server.timeout_secs());
        loop {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(RuntimeError::not_ready(
                    "Nod setup was cancelled.",
                    redactor,
                ));
            }
            let report = health::probe_all(&docker, &identity);
            if report.all_ready() {
                self.note_memory(server_memory_note(&docker, &identity));
                self.mark_server_ready(report);
                return Ok(());
            }
            if Instant::now() >= deadline {
                let detail = report.detail.unwrap_or_else(|| {
                    "The workspace and browser containers did not report healthy.".to_string()
                });
                return Err(RuntimeError::server_unavailable(
                    "The private workspace and browser did not become ready on this server.",
                    detail,
                    redactor,
                ));
            }
            thread::sleep(Duration::from_millis(750));
        }
    }

    fn with_memory_note(&self, mut report: ServiceHealth) -> ServiceHealth {
        report.memory = self
            .memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        report
    }

    fn note_memory(&self, note: Option<String>) {
        *self
            .memory
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = note;
    }

    fn mark_server_ready(&self, report: ServiceHealth) {
        let report = self.with_memory_note(report);
        self.live_health.record(report.clone());
        if let Ok(mut guard) = self.status.lock() {
            guard.health = Some(report.to_json());
            guard.transition(Phase::Ready, "Private computer is ready.", Some(1.0));
        }
        self.broadcast_status();
        self.log_line("Nod server runtime is ready.");
        self.check_browser_image_soon();
    }

    fn docker_transport(&self, paths: &RuntimePaths) -> Option<DockerTransport> {
        if let Some(server) = self.server.as_ref() {
            return Some(DockerTransport::host(
                server.workspace.clone(),
                server.browser.clone(),
            ));
        }
        let manifest = assets::find_manifest(paths).ok()??;
        Some(DockerTransport::for_manifest(
            &manifest,
            paths.distribution.clone(),
            paths.control_root.join("docker-config"),
        ))
    }

    fn fail_server_action(&self, message: &str) -> Status {
        self.fail_status(
            &RuntimeError::new(errors::NOD_SERVER_MANAGED, message)
                .step("platform")
                .retryable(false),
        );
        self.status()
    }

    #[allow(clippy::too_many_arguments)]
    fn start_services(
        &self,
        wsl: &Wsl,
        manifest: &RuntimeManifest,
        paths: &RuntimePaths,
        identity: &str,
        docker: &DockerTransport,
        redactor: &Redactor,
    ) -> Result<(), RuntimeError> {
        self.transition_status(
            Phase::StartingServices,
            "Starting workspace and private browser services…",
            Phase::StartingServices.progress_start(),
        );
        thread::scope(|scope| {
            let steps = manifest
                .images
                .iter()
                .map(|image| {
                    scope.spawn(move || ensure_image(wsl, docker, paths, identity, image, redactor))
                })
                .collect();
            join_steps(steps)
        })?;
        let networks = [
            (control_network(identity), "172.31.80.0/24", "nod-control"),
            (
                workspace_network(identity),
                "172.31.81.0/24",
                "nod-workspace",
            ),
            (browser_network(identity), "172.31.82.0/24", "nod-browser"),
        ];
        let volumes =
            ["workspace", "tools", "browser"].map(|kind| format!("nod-{kind}-{identity}"));
        thread::scope(|scope| {
            let mut steps = Vec::new();
            for (name, subnet, bridge) in &networks {
                steps.push(
                    scope.spawn(move || ensure_network(docker, name, subnet, bridge, redactor)),
                );
            }
            for volume in &volumes {
                steps.push(scope.spawn(move || {
                    let _ = docker.run(
                        &["volume", "create", "--label", LABEL_MANAGED_BY, volume],
                        Duration::from_secs(15),
                        false,
                    );
                    Ok(())
                }));
            }
            join_steps(steps)
        })?;

        let fw_out = wsl
            .guest_stdin(
                &paths.distribution,
                &["/bin/sh", "-s"],
                PROTECT_NETWORKS_SCRIPT,
                Duration::from_secs(30),
            )
            .map_err(|err| {
                RuntimeError::command_failed(
                    "network",
                    "Could not apply runtime network isolation.",
                    err,
                    None,
                    redactor,
                )
            })?;
        if !fw_out.success() {
            return Err(RuntimeError::new(
                NOD_COMPUTER_NETWORK_INVALID,
                "Nod could not isolate its private container networks.",
            )
            .step("network")
            .details(fw_out.combined(), redactor));
        }

        thread::scope(|scope| {
            let steps = vec![
                scope.spawn(|| ensure_workspace_container(docker, manifest, identity, redactor)),
                scope.spawn(|| ensure_browser_container(docker, manifest, identity, redactor)),
            ];
            join_steps(steps)
        })?;
        let applied = wsl.guest_stdin(
            &paths.distribution,
            &["/bin/sh", "-s"],
            LIMIT_MEMORY_SCRIPT,
            Duration::from_secs(20),
        );
        self.note_memory(match applied {
            Ok(output) => memory_note(output.stdout.trim()),
            Err(error) => Some(format!(
                "Nod could not check whether container memory limits are enforced: {error}"
            )),
        });
        Ok(())
    }

    fn ensure_holder(&self, wsl: &Wsl, distribution: &str) -> Result<(), RuntimeError> {
        let mut guard = self.holder.lock().map_err(|_| {
            RuntimeError::new(NOD_WSL_COMMAND_FAILED, "Holder process lock unavailable.")
        })?;
        if let Some(child) = guard.as_mut()
            && let Ok(None) = child.try_wait()
        {
            return Ok(());
        }
        *guard = Some(wsl.spawn_holder(distribution)?);
        Ok(())
    }

    fn mark_ready(
        &self,
        mut persisted: PersistedState,
        report: ServiceHealth,
        state_path: &Path,
        redactor: &Redactor,
    ) -> Result<(), RuntimeError> {
        persisted.initializing = false;
        persisted.services_ready = true;
        persisted.ready_at = Some(storage::now_iso());
        save_persisted_state(state_path, &persisted, redactor)?;
        if let Ok(mut guard) = self.persisted.lock() {
            *guard = Some(persisted);
        }
        let report = self.with_memory_note(report);
        self.live_health.record(report.clone());
        if let Ok(mut guard) = self.status.lock() {
            guard.health = Some(report.to_json());
            guard.transition(Phase::Ready, "Private computer is ready.", Some(1.0));
        }
        self.broadcast_status();
        let wsl_install_path = self.paths_snapshot().wsl_install_path;
        if wsl_install_path.is_file() {
            record_wsl_install_marker(&wsl_install_path, json!({ "readyAt": storage::now_iso() }));
        }
        self.log_line("Private computer is ready.");
        self.check_browser_image_soon();
        self.remove_stale_images_later();
        Ok(())
    }

    fn transition_status(&self, phase: Phase, message: &str, progress: Option<f64>) {
        if let Ok(mut guard) = self.status.lock() {
            guard.transition(phase, message, progress);
        }
        self.log_line(message);
        self.broadcast_status();
    }

    fn update_progress(
        &self,
        phase: Phase,
        message: &str,
        progress: f64,
        seconds_left: Option<u64>,
    ) {
        if let Ok(mut guard) = self.status.lock() {
            guard.transition(phase, message, Some(progress.clamp(0.0, 1.0)));
            guard.seconds_left = seconds_left;
        }
        self.broadcast_status();
    }

    fn fail_status(&self, failure: &RuntimeError) {
        let redactor = self.redactor();
        let redacted_msg = redactor.message(&failure.message);
        let mut sanitized = failure.clone();
        sanitized.message = redacted_msg;
        sanitized.details = redactor.redact(&failure.details, 32 * 1024);
        if let Ok(mut guard) = self.status.lock() {
            guard.fail(&sanitized);
        }
        self.log_line(&format!(
            "ERROR [{}]: {} ({})",
            sanitized.code, sanitized.message, sanitized.details
        ));
        self.broadcast_status();
    }

    fn broadcast_status(&self) {
        let payload = self.status_json();
        self.live.notify("runtime");
        self.live.notify("session");
        self.push_bridge("nod:status", payload);
    }

    fn push_bridge(&self, channel: &str, payload: Value) {
        if let Ok(guard) = self.bridge.lock()
            && let Some(cb) = guard.as_ref()
        {
            cb(channel, payload);
        }
    }

    fn paths_snapshot(&self) -> RuntimePaths {
        self.paths
            .read()
            .map(|p| p.clone())
            .unwrap_or_else(|_| RuntimePaths::discover())
    }

    fn redactor(&self) -> Redactor {
        let paths = self.paths_snapshot();
        let mut redactor = Redactor::default()
            .with_path(paths.runtime_root.to_string_lossy(), "<runtime>")
            .with_path(paths.computer_root.to_string_lossy(), "<computer>");
        if let Ok(profile) = std::env::var("USERPROFILE") {
            redactor = redactor.with_path(profile, "<user>");
        }
        redactor
    }

    fn log_line(&self, line: &str) {
        let path = self.startup_log_path();
        let redactor = self.redactor();
        storage::append_log_line(&path, &redactor.message(line));
    }
}

impl Drop for RuntimeManager {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.holder.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn memory_note(outcome: &str) -> Option<String> {
    match outcome {
        "enforced" => None,
        "no-controller" => Some(
            "The private computer's Linux kernel has no memory controller, so a container's memory limit is not enforced.".to_string(),
        ),
        other => Some(format!(
            "Nod could not stop containers from using swap ({other}), so a command can use more memory than its limit."
        )),
    }
}

fn server_memory_note(docker: &DockerTransport, identity: &str) -> Option<String> {
    let name = docker.workspace_name(identity);
    let limit = docker
        .run(
            &["inspect", "-f", "{{.HostConfig.Memory}}", &name],
            Duration::from_secs(8),
            false,
        )
        .ok()
        .filter(|output| output.success())
        .and_then(|output| output.stdout.trim().parse::<u64>().ok());
    match limit {
        Some(0) => Some("The workspace container has no memory limit set.".to_string()),
        Some(_) => None,
        None => Some("Nod could not read the workspace container's memory limit.".to_string()),
    }
}

fn guest_engine_failed(output: &str) -> bool {
    output.contains("Docker did not start")
}

fn remove_managed_computer_path(paths: &RuntimePaths, path: &Path) -> Result<(), RuntimeError> {
    let redactor = Redactor::default()
        .with_path(paths.runtime_root.to_string_lossy(), "<runtime>")
        .with_path(paths.computer_root.to_string_lossy(), "<computer>");
    if !path.is_absolute() {
        return Err(RuntimeError::configuration_invalid(
            "The saved private computer path is not absolute.",
            &redactor,
        ));
    }
    let normalized = storage::normalize(path);
    let default_path = storage::normalize(&paths.computer_root);
    let managed_name = normalized
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name == paths.distribution
                || name
                    .strip_prefix(&format!("{}-", paths.distribution))
                    .is_some_and(|suffix| {
                        suffix.len() == 6
                            && suffix
                                .chars()
                                .all(|character| character.is_ascii_alphanumeric())
                    })
        });
    if normalized != default_path && !managed_name {
        return Err(RuntimeError::configuration_invalid(
            "The saved private computer path is not managed by Nod.",
            &redactor,
        ));
    }
    if normalized.exists() {
        fs::remove_dir_all(&normalized).map_err(|error| {
            RuntimeError::stop_failed(
                format!("Could not delete the private computer files: {error}"),
                &redactor,
            )
        })?;
    }
    Ok(())
}

fn has_existing_vhdx(paths: &RuntimePaths, saved: &PersistedState) -> bool {
    if paths.computer_root.join("ext4.vhdx").is_file() {
        return true;
    }
    if let Some(custom) = saved.computer_path.as_deref()
        && Path::new(custom).join("ext4.vhdx").is_file()
    {
        return true;
    }
    false
}

fn read_persisted_state(path: &Path) -> Option<PersistedState> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_persisted_state(
    path: &Path,
    state: &PersistedState,
    redactor: &Redactor,
) -> Result<(), RuntimeError> {
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|err| RuntimeError::configuration_invalid(err.to_string(), redactor))?;
    storage::atomic_write(path, &bytes).map_err(|err| {
        RuntimeError::new(
            errors::NOD_COMPUTER_STORAGE_FULL,
            format!("Could not save runtime state: {err}"),
        )
        .step("storage")
    })
}

fn join_steps(
    steps: Vec<thread::ScopedJoinHandle<'_, Result<(), RuntimeError>>>,
) -> Result<(), RuntimeError> {
    let results: Vec<_> = steps
        .into_iter()
        .map(|step| {
            step.join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
        .collect();
    results.into_iter().collect()
}

fn ensure_image(
    wsl: &Wsl,
    docker: &DockerTransport,
    paths: &RuntimePaths,
    identity: &str,
    image: &assets::ImageAsset,
    redactor: &Redactor,
) -> Result<(), RuntimeError> {
    let inspect = docker.run(
        &["image", "inspect", "--format", "{{.Id}}", &image.reference],
        Duration::from_secs(10),
        false,
    );
    let loaded = inspect
        .map(|o| o.success() && o.stdout.trim() == image.id)
        .unwrap_or(false);
    if !loaded {
        let payload = json!({ "identity": identity, "name": image.name }).to_string();
        let out = wsl
            .guest_stdin(
                &paths.distribution,
                &[
                    "/usr/bin/python3",
                    "/usr/local/lib/nod/windows-guest.py",
                    "image",
                ],
                &payload,
                Duration::from_secs(600),
            )
            .map_err(|err| {
                RuntimeError::command_failed(
                    "services",
                    format!("Could not load {} container image.", image.name),
                    err,
                    None,
                    redactor,
                )
            })?;
        if !out.success() {
            return Err(RuntimeError::not_ready(out.combined(), redactor));
        }
    }
    Ok(())
}

fn ensure_network(
    docker: &DockerTransport,
    name: &str,
    subnet: &str,
    bridge_name: &str,
    redactor: &Redactor,
) -> Result<(), RuntimeError> {
    let inspect = docker.run(
        &["network", "inspect", name],
        Duration::from_secs(10),
        false,
    );
    if inspect.map(|o| o.success()).unwrap_or(false) {
        return Ok(());
    }
    let out = docker
        .run(
            &[
                "network",
                "create",
                "--driver",
                "bridge",
                "--subnet",
                subnet,
                "--opt",
                "com.docker.network.bridge.enable_icc=false",
                "--opt",
                &format!("com.docker.network.bridge.name={bridge_name}"),
                "--label",
                LABEL_MANAGED_BY,
                name,
            ],
            Duration::from_secs(20),
            false,
        )
        .map_err(|err| {
            RuntimeError::new(
                NOD_COMPUTER_NETWORK_INVALID,
                format!("Could not create network {name}: {err}"),
            )
            .step("network")
        })?;
    if !out.success() {
        return Err(RuntimeError::new(
            NOD_COMPUTER_NETWORK_INVALID,
            format!("Docker network {name} failed to create."),
        )
        .step("network")
        .details(out.combined(), redactor));
    }
    Ok(())
}

const LOW_MEMORY_HOST_BYTES: u64 = 8 * 1024 * 1024 * 1024;

fn default_container_memory(total_memory_bytes: Option<u64>, is_browser: bool) -> &'static str {
    if total_memory_bytes.is_some_and(|bytes| bytes <= LOW_MEMORY_HOST_BYTES) {
        if is_browser { "768m" } else { "512m" }
    } else {
        "1g"
    }
}

fn browser_scratch_sizes(browser_memory: &str) -> (String, String) {
    if browser_memory == "768m" {
        (
            "/tmp:size=256m".to_string(),
            "/home/node:uid=1000,gid=1000,mode=700,size=64m".to_string(),
        )
    } else {
        (
            "/tmp:size=512m".to_string(),
            "/home/node:uid=1000,gid=1000,mode=700,size=128m".to_string(),
        )
    }
}

fn host_total_memory_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let content = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
                return Some(kb.saturating_mul(1024));
            }
        }
        None
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
        }
        let mut status = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok != 0 && status.ull_total_phys > 0 {
            Some(status.ull_total_phys)
        } else {
            None
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

fn container_memory_budget(env_key: &str, is_browser: bool) -> String {
    std::env::var(env_key)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| {
            default_container_memory(host_total_memory_bytes(), is_browser).to_string()
        })
}

fn container_cpus(docker: &DockerTransport) -> String {
    let engine = docker
        .run(
            &["info", "--format", "{{.NCPU}}"],
            Duration::from_secs(10),
            false,
        )
        .ok()
        .filter(|out| out.success())
        .and_then(|out| out.stdout.trim().parse::<u32>().ok());
    cpu_limit(engine).to_string()
}

fn cpu_limit(engine_cpus: Option<u32>) -> u32 {
    engine_cpus.filter(|n| *n > 0).map_or(2, |n| n.min(2))
}

fn ensure_workspace_container(
    docker: &DockerTransport,
    manifest: &RuntimeManifest,
    identity: &str,
    redactor: &Redactor,
) -> Result<(), RuntimeError> {
    let name = workspace_container(identity);
    let net = workspace_network(identity);
    let image = manifest
        .image("workspace")
        .ok_or_else(|| RuntimeError::archive_required("Missing workspace image metadata."))?;
    let ws_vol = format!("nod-workspace-{identity}:/workspace");
    let tools_vol = format!("nod-tools-{identity}:/home/node");
    if container_ensure_or_remove(docker, &name) {
        return Ok(());
    }
    let ws_mem = container_memory_budget("NOD_WORKSPACE_MEMORY", false);
    let cpus = container_cpus(docker);
    let out = docker
        .run(
            &[
                "run",
                "-d",
                "--name",
                &name,
                "--label",
                LABEL_MANAGED_BY,
                "--init",
                "--network",
                &net,
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges:true",
                "--pids-limit",
                "512",
                "--memory",
                &ws_mem,
                "--memory-swap",
                &ws_mem,
                "--cpus",
                &cpus,
                "--volume",
                &ws_vol,
                "--volume",
                &tools_vol,
                "--entrypoint",
                "/usr/bin/sleep",
                &image.reference,
                "infinity",
            ],
            Duration::from_secs(30),
            false,
        )
        .map_err(|err| RuntimeError::not_ready(err, redactor))?;
    if !out.success() {
        return Err(RuntimeError::not_ready(out.combined(), redactor));
    }
    Ok(())
}

fn ensure_browser_container(
    docker: &DockerTransport,
    manifest: &RuntimeManifest,
    identity: &str,
    redactor: &Redactor,
) -> Result<(), RuntimeError> {
    let name = browser_container(identity);
    let net = browser_network(identity);
    let image = manifest
        .image("browser")
        .ok_or_else(|| RuntimeError::archive_required("Missing browser image metadata."))?;
    let data_vol = format!("nod-browser-{identity}:/data");
    if container_ensure_or_remove(docker, &name) {
        return Ok(());
    }
    let browser_mem = container_memory_budget("NOD_BROWSER_MEMORY", true);
    let cpus = container_cpus(docker);
    let (browser_tmp, browser_home) = browser_scratch_sizes(&browser_mem);
    let out = docker
        .run(
            &[
                "run",
                "-d",
                "--name",
                &name,
                "--label",
                LABEL_MANAGED_BY,
                "--init",
                "--network",
                &net,
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges:true",
                "--read-only",
                "--pids-limit",
                "512",
                "--memory",
                &browser_mem,
                "--memory-swap",
                &browser_mem,
                "--cpus",
                &cpus,
                "--shm-size",
                "256m",
                "--tmpfs",
                &browser_tmp,
                "--tmpfs",
                &browser_home,
                "--volume",
                &data_vol,
                &image.reference,
            ],
            Duration::from_secs(30),
            false,
        )
        .map_err(|err| RuntimeError::not_ready(err, redactor))?;
    if !out.success() {
        return Err(RuntimeError::not_ready(out.combined(), redactor));
    }
    Ok(())
}

fn container_ensure_or_remove(docker: &DockerTransport, name: &str) -> bool {
    if health::container_running(docker, name).unwrap_or(false) {
        return true;
    }
    if docker
        .run(&["inspect", name], Duration::from_secs(8), false)
        .map(|o| o.success())
        .unwrap_or(false)
    {
        if docker
            .run(&["start", name], Duration::from_secs(20), false)
            .map(|o| o.success())
            .unwrap_or(false)
        {
            return true;
        }
        let _ = docker.run(&["rm", "-f", name], Duration::from_secs(15), false);
    }
    false
}

fn record_wsl_install_marker(path: &Path, patch: Value) {
    let mut current = storage::read_json(path)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    if let Some(obj) = patch.as_object() {
        for (k, v) in obj {
            current.insert(k.clone(), v.clone());
        }
    }
    let _ = storage::write_json(path, &Value::Object(current));
}

fn wsl_hypervisor_missing_after_install(marker_path: &Path, failure: &RuntimeError) -> bool {
    if failure.wsl_code.as_deref() != Some("HCS_E_HYPERV_NOT_INSTALLED") {
        return false;
    }
    let Some(marker) = storage::read_json(marker_path) else {
        return false;
    };
    let installed = marker
        .get("installedAt")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let ready = marker
        .get("readyAt")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    installed && !ready
}

fn wsl_probe_with_marker(marker_path: &Path, err: RuntimeError) -> RuntimeError {
    if !wsl_hypervisor_missing_after_install(marker_path, &err) {
        return err;
    }
    let mut updated = RuntimeError::new(
        errors::NOD_WSL_COMMAND_FAILED,
        "WSL is installed, but Windows can’t start its virtual machine on this PC (HCS_E_HYPERV_NOT_INSTALLED), so installing WSL again won’t help. Turn on virtualization in your PC’s firmware (BIOS or UEFI) settings and check that the Virtual Machine Platform Windows feature is on. If Windows runs in a virtual machine, turn on nested virtualization for it. Then restart your PC.",
    )
    .step("wsl")
    .wsl_code(err.wsl_code)
    .exit_code(err.exit_code);
    updated.details = err.details;
    updated
}

fn install_wsl_failure(
    exit_code: Option<i64>,
    detail: String,
    redactor: &Redactor,
) -> RuntimeError {
    let message = if exit_code == Some(1223) {
        "WSL wasn’t installed because the Windows administrator prompt was cancelled. Select Install WSL to try again.".to_string()
    } else {
        let code_suffix = exit_code
            .map(|code| format!(" (exit code {code})"))
            .unwrap_or_default();
        format!(
            "Windows couldn’t install WSL{code_suffix}. Select Install WSL to try again. If it fails again, run wsl.exe --install in Windows, then restart your PC."
        )
    };
    RuntimeError::new(errors::NOD_WSL_REQUIRED, message)
        .step("wsl")
        .needs_wsl()
        .exit_code(exit_code)
        .details(detail, redactor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_private_browser_is_announced_once_per_version_and_never_offered_on_a_server() {
        let version = env!("NOD_DESKTOP_VERSION");
        assert_eq!(older_browser_notice(Some(true), false, None), Some(true));
        assert_eq!(
            older_browser_notice(Some(true), false, Some("0.0.1")),
            Some(true)
        );
        assert_eq!(older_browser_notice(Some(false), false, None), None);
        assert_eq!(older_browser_notice(None, false, None), None);
        assert_eq!(older_browser_notice(Some(true), true, None), None);
        assert_eq!(
            older_browser_notice(Some(true), false, Some(version)),
            Some(false)
        );
    }

    #[test]
    fn containers_never_ask_for_more_cpus_than_the_engine_has() {
        assert_eq!(cpu_limit(Some(1)), 1);
        assert_eq!(cpu_limit(Some(8)), 2);
        assert_eq!(cpu_limit(Some(0)), 2);
        assert_eq!(cpu_limit(None), 2);
    }

    #[test]
    fn settings_and_preferences_round_trip() {
        let dir = std::env::temp_dir().join(format!("nod-rt-test-{}", storage::random_suffix(8)));
        let _ = fs::remove_dir_all(&dir);
        let paths = RuntimePaths {
            data_dir: dir.clone(),
            runtime_root: dir.clone(),
            control_root: dir.join("desktop-runtime"),
            computer_root: dir.join("desktop-runtime").join("wsl"),
            logs_root: dir.join("logs"),
            settings_path: dir.join("settings.json"),
            preferences_path: dir.join("preferences.json"),
            chat_read_cursors_path: dir.join("chat-read-cursors.json"),
            state_path: dir.join("desktop-runtime").join("state.json"),
            startup_log_path: dir.join("logs").join("startup.log"),
            wsl_install_path: dir.join("wsl-install.json"),
            distribution: "nod-test123456".into(),
        };
        let live = Arc::new(Live::new());
        let manager = Arc::new(RuntimeManager {
            paths: RwLock::new(paths),
            status: Mutex::new(Status::idle("Idle", Some("nod-test123456".into()))),
            setup_gate: (Mutex::new(false), Condvar::new()),
            cancelled: AtomicBool::new(false),
            holder: Mutex::new(None),
            persisted: Mutex::new(None),
            live_health: LiveHealth::new(LIVE_HEALTH_TTL),
            live,
            bridge: Mutex::new(None),
            server: None,
            memory: Mutex::new(None),
            browser_older: Mutex::new(None),
            updating_images: AtomicBool::new(false),
            update_cancelled: AtomicBool::new(false),
            update_step: Mutex::new(Default::default()),
            update_error: Mutex::new(None),
            refused_archive: Mutex::new(None),
            browser_script: Mutex::new(None),
            workspace_files: Mutex::new(None),
        });
        for (theme, resolved) in [
            ("light", "light"),
            ("dark", "dark"),
            ("amoled", "amoled"),
            ("semi-amoled", "semi-amoled"),
            ("cmlk", "cmlk"),
            ("catppuccin-mocha", "cmlk"),
        ] {
            assert!(manager.save_preferences(json!({ "theme": theme })).is_ok());
            assert_eq!(manager.get_preferences()["theme"], json!(resolved));
            assert_eq!(manager.get_preferences()["resolvedTheme"], json!(resolved));
        }
        assert!(
            manager
                .save_preferences(json!({ "theme": "neon" }))
                .is_err()
        );

        let saved = manager
            .save_settings(json!({ "onboardingPreferenceStep": true }))
            .unwrap();
        assert_eq!(saved["onboardingPreferenceStep"], json!("complete"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_container_engine_offers_a_reset_and_keeps_the_guest_reason() {
        let output =
            "Docker did not start after 5 restarts: failed to start daemon: pid file found";
        assert!(guest_engine_failed(output));
        assert!(!guest_engine_failed("The Nod computer identity changed."));
        let failure = RuntimeError::engine_unavailable(output, &Redactor::default());
        let shown = failure.to_json();
        assert_eq!(
            shown["code"],
            json!(errors::NOD_COMPUTER_DOCKER_UNAVAILABLE)
        );
        assert_eq!(shown["needsComputerReset"], json!(true));
        assert_eq!(shown["needsWsl"], json!(false));
        assert!(
            shown["details"]
                .as_str()
                .unwrap()
                .contains("pid file found")
        );
        let mut status = Status::idle("x", None);
        status.fail(&failure);
        assert_eq!(
            status.to_json()["runtime"]["needsComputerReset"],
            json!(true)
        );
    }

    #[test]
    fn error_mapping_and_busy_lock_reflect_real_contract() {
        let dir = std::env::temp_dir().join(format!("nod-rt-err-{}", storage::random_suffix(8)));
        let _ = fs::remove_dir_all(&dir);
        let paths = RuntimePaths {
            data_dir: dir.clone(),
            runtime_root: dir.clone(),
            control_root: dir.join("desktop-runtime"),
            computer_root: dir.join("desktop-runtime").join("wsl"),
            logs_root: dir.join("logs"),
            settings_path: dir.join("settings.json"),
            preferences_path: dir.join("preferences.json"),
            chat_read_cursors_path: dir.join("chat-read-cursors.json"),
            state_path: dir.join("desktop-runtime").join("state.json"),
            startup_log_path: dir.join("logs").join("startup.log"),
            wsl_install_path: dir.join("wsl-install.json"),
            distribution: "nod-test654321".into(),
        };
        let live = Arc::new(Live::new());
        let manager = Arc::new(RuntimeManager {
            paths: RwLock::new(paths),
            status: Mutex::new(Status::idle("Idle", Some("nod-test654321".into()))),
            setup_gate: (Mutex::new(false), Condvar::new()),
            cancelled: AtomicBool::new(false),
            holder: Mutex::new(None),
            persisted: Mutex::new(None),
            live_health: LiveHealth::new(LIVE_HEALTH_TTL),
            live,
            bridge: Mutex::new(None),
            server: None,
            memory: Mutex::new(None),
            browser_older: Mutex::new(None),
            updating_images: AtomicBool::new(false),
            update_cancelled: AtomicBool::new(false),
            update_step: Mutex::new(Default::default()),
            update_error: Mutex::new(None),
            refused_archive: Mutex::new(None),
            browser_script: Mutex::new(None),
            workspace_files: Mutex::new(None),
        });

        assert!(!manager.is_ready());
        assert!(!manager.browser_ready());

        assert!(!manager.set_up_before());
        let mut saved = PersistedState::new("nod-test654321".into(), "b".repeat(64));
        *manager.persisted.lock().unwrap() = Some(saved.clone());
        assert!(!manager.set_up_before());
        saved.initializing = false;
        saved.services_ready = true;
        *manager.persisted.lock().unwrap() = Some(saved);
        assert!(manager.set_up_before());

        assert!(!manager.wait_until_started(Duration::from_secs(30)));
        *manager.setup_gate.0.lock().unwrap() = true;
        assert!(!manager.wait_until_started(Duration::from_millis(20)));
        let starting = Arc::clone(&manager);
        let start = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            starting.force_ready_for_test();
            *starting.setup_gate.0.lock().unwrap() = false;
            starting.setup_gate.1.notify_all();
        });
        assert!(manager.wait_until_started(Duration::from_secs(30)));
        start.join().unwrap();

        manager.fail_status(&RuntimeError::wsl_required());
        let wsl_json = manager.status_json();
        assert_eq!(wsl_json["phase"], json!("error"));
        assert_eq!(wsl_json["state"], json!("needs_wsl"));
        assert_eq!(wsl_json["needsWsl"], json!(true));
        assert_eq!(wsl_json["engineReady"], json!(false));

        manager.fail_status(&RuntimeError::storage_full(1024, 10_000_000_000));
        let disk_json = manager.status_json();
        assert_eq!(disk_json["needsStorage"], json!(true));
        assert_eq!(disk_json["state"], json!("error"));

        let res = manager.prepare(false);
        assert_eq!(res.state, Phase::Error);
        assert!(!manager.is_ready());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_platform_offers_a_server_instead_of_wsl() {
        let mut status = Status::idle("Private computer is idle.", None);
        status.fail(&RuntimeError::unsupported_platform(
            "This Linux build connects to a Nod server, but it cannot start a local private computer yet.",
            "The local computer needs the Lima guest runtime.",
        ));
        let json = status.to_json();
        assert_eq!(
            json["platform"],
            json!(platform::Platform::current().js_name())
        );
        assert_eq!(json["state"], json!("error"));
        assert_eq!(json["unsupported"], json!(true));
        assert_eq!(json["needsWsl"], json!(false));
        assert_eq!(json["needsServerConnection"], json!(true));
        assert_eq!(json["engineReady"], json!(false));
        assert_eq!(json["runtime"]["unsupported"], json!(true));
        assert_eq!(json["runtime"]["needsServerConnection"], json!(true));
    }

    #[test]
    fn container_memory_tier_scales_for_low_memory_hosts() {
        let eight_gb = 8 * 1024 * 1024 * 1024;
        let sixteen_gb = 16 * 1024 * 1024 * 1024;
        assert_eq!(default_container_memory(Some(eight_gb), false), "512m");
        assert_eq!(default_container_memory(Some(eight_gb), true), "768m");
        assert_eq!(default_container_memory(Some(sixteen_gb), false), "1g");
        assert_eq!(default_container_memory(Some(sixteen_gb), true), "1g");
        assert_eq!(default_container_memory(None, false), "1g");
        assert_eq!(browser_scratch_sizes("768m").0, "/tmp:size=256m");
        assert_eq!(browser_scratch_sizes("1g").0, "/tmp:size=512m");
    }

    #[test]
    fn install_wsl_failure_keeps_needs_wsl_and_explains_uac_cancel() {
        let redactor = Redactor::default();
        let cancelled = install_wsl_failure(Some(1223), "cancelled".to_string(), &redactor);
        assert!(cancelled.needs_wsl);
        assert_eq!(cancelled.exit_code, Some(1223));
        assert!(
            cancelled
                .message
                .contains("administrator prompt was cancelled")
        );

        let failed = install_wsl_failure(Some(5), "denied".to_string(), &redactor);
        assert!(failed.needs_wsl);
        assert_eq!(failed.exit_code, Some(5));
        assert!(failed.message.contains("exit code 5"));
    }

    #[test]
    fn the_memory_setup_writes_only_the_swap_limit_of_nods_own_docker_group() {
        let writes: Vec<&str> = LIMIT_MEMORY_SCRIPT
            .lines()
            .filter(|line| line.contains("> \""))
            .collect();
        assert_eq!(writes.len(), 1, "{writes:?}");
        assert!(writes[0].contains("echo 0 > \"$cg/docker/memory.swap.max\""));
        assert!(!LIMIT_MEMORY_SCRIPT.contains("wslconfig"));
        assert!(!LIMIT_MEMORY_SCRIPT.contains("wsl.conf"));
        assert!(!LIMIT_MEMORY_SCRIPT.contains("swapoff"));
    }

    #[test]
    fn the_memory_note_is_empty_only_when_the_swap_limit_was_applied() {
        assert_eq!(memory_note("enforced"), None);
        assert!(
            memory_note("no-controller")
                .unwrap()
                .contains("no memory controller")
        );
        for outcome in ["no-swap-control", "not-writable", "not-applied", ""] {
            assert!(
                memory_note(outcome)
                    .unwrap()
                    .contains("use more memory than its limit"),
                "{outcome}"
            );
        }
    }

    #[test]
    fn hypervisor_missing_after_wsl_install_stops_offering_install() {
        let dir = std::env::temp_dir().join(format!("nod-wsl-hyp-{}", storage::random_suffix(8)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("wsl-install.json");
        let base_err = RuntimeError::wsl_broken(
            Some("HCS_E_HYPERV_NOT_INSTALLED".into()),
            "HCS_E_HYPERV_NOT_INSTALLED",
            &Redactor::default(),
        );

        let before_install = wsl_probe_with_marker(&marker, base_err.clone());
        assert!(before_install.needs_wsl);

        record_wsl_install_marker(&marker, json!({ "installedAt": storage::now_iso() }));
        let after_restart = wsl_probe_with_marker(&marker, base_err.clone());
        assert!(!after_restart.needs_wsl);
        assert_eq!(after_restart.code, errors::NOD_WSL_COMMAND_FAILED);
        assert!(after_restart.message.contains("HCS_E_HYPERV_NOT_INSTALLED"));
        assert!(after_restart.message.contains("virtualization"));

        record_wsl_install_marker(&marker, json!({ "readyAt": storage::now_iso() }));
        let after_ready = wsl_probe_with_marker(&marker, base_err);
        assert!(after_ready.needs_wsl);

        let _ = fs::remove_dir_all(&dir);
    }
}
