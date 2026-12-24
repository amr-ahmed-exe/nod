use crate::runtime::errors::{Redactor, RuntimeError};
use crate::runtime::{storage, windows, wsl};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const BROWSER_SOCKET_CHECK: &str = concat!(
    "const net = require('node:net');",
    "const s = net.connect('/data/control.sock');",
    "s.on('connect', () => { s.end(); process.exit(0); });",
    "s.on('error', () => process.exit(1));",
    "setTimeout(() => process.exit(2), 3000);"
);

const SERVER_ENVIRONMENT: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "TMPDIR",
    "TEMP",
    "TMP",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "DOCKER_TLS_VERIFY",
    "DOCKER_CERT_PATH",
    "DOCKER_API_VERSION",
    "XDG_RUNTIME_DIR",
];

fn server_environment() -> Vec<(String, String)> {
    server_environment_from(
        std::env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?))),
    )
}

fn server_environment_from(
    values: impl Iterator<Item = (String, String)>,
) -> Vec<(String, String)> {
    values
        .filter(|(key, _)| {
            SERVER_ENVIRONMENT
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(key))
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct DockerTransport {
    pub exe: PathBuf,
    pub distribution: String,
    pub docker_config: PathBuf,
    pub server: Option<ServerContainers>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerContainers {
    pub workspace: String,
    pub browser: String,
}

impl DockerTransport {
    pub fn for_manifest(
        manifest: &crate::runtime::assets::RuntimeManifest,
        distribution: String,
        docker_config: PathBuf,
    ) -> Self {
        let candidate = manifest.transport_path();
        let exe = if !manifest.uses_wsl_transport() && candidate.is_file() {
            candidate
        } else {
            windows::wsl_exe()
        };
        Self {
            exe,
            distribution,
            docker_config,
            server: None,
        }
    }

    pub fn host(workspace: impl Into<String>, browser: impl Into<String>) -> Self {
        Self {
            exe: PathBuf::from("docker"),
            distribution: String::new(),
            docker_config: PathBuf::new(),
            server: Some(ServerContainers {
                workspace: workspace.into(),
                browser: browser.into(),
            }),
        }
    }

    pub fn is_server(&self) -> bool {
        self.server.is_some()
    }

    pub fn workspace_name(&self, identity: &str) -> String {
        self.server
            .as_ref()
            .map(|server| server.workspace.clone())
            .unwrap_or_else(|| workspace_container(identity))
    }

    pub fn browser_name(&self, identity: &str) -> String {
        self.server
            .as_ref()
            .map(|server| server.browser.clone())
            .unwrap_or_else(|| browser_container(identity))
    }

    fn uses_direct_wsl(&self) -> bool {
        self.server.is_none() && (self.exe == windows::wsl_exe() || !self.exe.is_file())
    }

    pub fn environment(&self, _include_secrets: bool) -> Vec<(String, String)> {
        if self.is_server() {
            return server_environment();
        }
        let system_root = windows::system_root();
        let system32 = system_root.join("System32");
        let mut env = Vec::new();
        for key in [
            "SYSTEMROOT",
            "USERPROFILE",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
            "PSModuleAnalysisCachePath",
        ] {
            if let Ok(value) = std::env::var(key)
                && !value.is_empty()
            {
                env.push((key.to_string(), value));
            }
        }
        env.push((
            "SYSTEMROOT".to_string(),
            system_root.to_string_lossy().to_string(),
        ));
        env.push(("PATH".to_string(), system32.to_string_lossy().to_string()));
        env.push((
            "NOD_WSL_DISTRIBUTION".to_string(),
            self.distribution.clone(),
        ));
        env.push((
            "DOCKER_CONFIG".to_string(),
            self.docker_config.to_string_lossy().to_string(),
        ));
        env.push(("DOCKER_HOST".to_string(), String::new()));
        env.push(("DOCKER_CONTEXT".to_string(), String::new()));
        env
    }

    pub fn run(
        &self,
        args: &[&str],
        timeout: Duration,
        _include_secrets: bool,
    ) -> Result<wsl::CommandOutput, String> {
        self.run_with_input(args, None, timeout, false)
    }

    pub fn run_recovering(
        &self,
        args: &[&str],
        timeout: Duration,
    ) -> Result<wsl::CommandOutput, String> {
        recover_daemon(
            || self.run(args, timeout, false),
            DAEMON_RECOVERY,
            thread::sleep,
        )
    }

    pub fn run_with_input(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
        timeout: Duration,
        _include_secrets: bool,
    ) -> Result<wsl::CommandOutput, String> {
        let env = self.environment(false);
        if self.uses_direct_wsl() {
            let wsl_bin = windows::wsl_exe();
            if !windows::is_trusted_windows_binary(&wsl_bin) {
                return Err("Trusted Windows wsl.exe binary is not available.".to_string());
            }
            let mut arg_strings = vec![
                "--distribution".to_string(),
                self.distribution.clone(),
                "--user".to_string(),
                "root".to_string(),
                "--exec".to_string(),
                "/usr/local/bin/nod-docker".to_string(),
            ];
            arg_strings.extend(args.iter().map(|s| (*s).to_string()));
            wsl::run_command(&wsl_bin, &arg_strings, &env, timeout, input)
        } else {
            let arg_strings: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
            wsl::run_command(&self.exe, &arg_strings, &env, timeout, input)
        }
    }
}

pub const DAEMON_RECOVERY: Duration = Duration::from_secs(15);

pub fn daemon_unavailable(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "cannot connect to the docker daemon",
        "is the docker daemon running",
        "error during connect",
        "write eof",
        "connection refused",
        "is restarting",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn recover_daemon<F, S>(
    mut attempt: F,
    window: Duration,
    mut sleep: S,
) -> Result<wsl::CommandOutput, String>
where
    F: FnMut() -> Result<wsl::CommandOutput, String>,
    S: FnMut(Duration),
{
    let started = std::time::Instant::now();
    let mut waited = Duration::ZERO;
    let mut delay = Duration::from_millis(250);
    loop {
        let result = attempt();
        let reason = match &result {
            Ok(output) if output.success() => return result,
            Ok(output) => output.combined(),
            Err(error) => error.clone(),
        };
        if !daemon_unavailable(&reason) || waited >= window || started.elapsed() >= window {
            return result;
        }
        sleep(delay);
        waited += delay;
        delay = (delay * 2).min(Duration::from_secs(1));
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceHealth {
    pub docker_ready: bool,
    pub workspace_ready: bool,
    pub browser_ready: bool,
    pub checked_at: String,
    pub detail: Option<String>,
    pub memory: Option<String>,
}

impl ServiceHealth {
    pub fn all_ready(&self) -> bool {
        self.docker_ready && self.workspace_ready && self.browser_ready
    }

    pub fn to_json(&self) -> Value {
        json!({
            "docker": self.docker_ready,
            "workspace": self.workspace_ready,
            "browser": self.browser_ready,
            "allReady": self.all_ready(),
            "checkedAt": self.checked_at,
            "detail": self.detail,
            "memoryLimit": { "enforced": self.memory.is_none(), "detail": self.memory },
        })
    }
}

pub fn workspace_container(identity: &str) -> String {
    format!("nod-workspace-{identity}")
}

pub fn browser_container(identity: &str) -> String {
    format!("nod-browser-{identity}")
}

pub fn control_network(identity: &str) -> String {
    format!("nod-control-{identity}")
}

pub fn workspace_network(identity: &str) -> String {
    format!("nod-workspace-{identity}")
}

pub fn browser_network(identity: &str) -> String {
    format!("nod-browser-{identity}")
}

pub fn check_docker(docker: &DockerTransport) -> Result<String, String> {
    let out = if docker.is_server() {
        docker.run(
            &["version", "--format", "{{.Server.APIVersion}}"],
            Duration::from_secs(10),
            false,
        )?
    } else {
        docker.run(
            &["info", "--format", "{{.ServerVersion}}"],
            Duration::from_secs(10),
            false,
        )?
    };
    if out.success() && !out.stdout.trim().is_empty() {
        Ok(out.stdout.trim().to_string())
    } else {
        Err(format!("Docker daemon not ready: {}", out.combined()))
    }
}

pub fn container_running(docker: &DockerTransport, name: &str) -> Result<bool, String> {
    let out = docker.run(
        &["inspect", "-f", "{{.State.Running}}", name],
        Duration::from_secs(8),
        false,
    )?;
    if !out.success() {
        return Ok(false);
    }
    Ok(out.stdout.trim() == "true")
}

pub fn check_workspace(docker: &DockerTransport, identity: &str) -> Result<(), String> {
    let container = docker.workspace_name(identity);
    if !container_running(docker, &container)? {
        return Err(format!("Container {container} is not running."));
    }
    let out = if docker.is_server() {
        docker.run(
            &["exec", "-u", "node", "-w", "/var/tmp", &container, "true"],
            Duration::from_secs(8),
            false,
        )?
    } else {
        docker.run(&["exec", &container, "true"], Duration::from_secs(8), false)?
    };
    if !out.success() {
        return Err(format!("Workspace probe failed: {}", out.combined()));
    }
    Ok(())
}

pub fn check_browser(docker: &DockerTransport, identity: &str) -> Result<(), String> {
    let container = docker.browser_name(identity);
    if !container_running(docker, &container)? {
        return Err(format!("Container {container} is not running."));
    }
    if docker.is_server() {
        return Ok(());
    }
    let out = docker.run(
        &["exec", &container, "node", "-e", BROWSER_SOCKET_CHECK],
        Duration::from_secs(8),
        false,
    )?;
    if !out.success() {
        return Err(format!(
            "Private browser control socket not ready: {}",
            out.combined()
        ));
    }
    Ok(())
}

pub fn probe_all(docker: &DockerTransport, identity: &str) -> ServiceHealth {
    let mut details = Vec::new();
    let docker_ready = match check_docker(docker) {
        Ok(_) => true,
        Err(err) => {
            details.push(err);
            false
        }
    };
    let (mut workspace_ready, mut browser_ready) = (false, false);
    if docker_ready {
        let (workspace, browser) = thread::scope(|scope| {
            let workspace = scope.spawn(|| check_workspace(docker, identity));
            let browser = check_browser(docker, identity);
            let workspace = workspace
                .join()
                .unwrap_or_else(|_| Err("The workspace check stopped unexpectedly.".to_string()));
            (workspace, browser)
        });
        workspace_ready = workspace.is_ok();
        browser_ready = browser.is_ok();
        details.extend([workspace.err(), browser.err()].into_iter().flatten());
    }
    ServiceHealth {
        docker_ready,
        workspace_ready,
        browser_ready,
        checked_at: storage::now_iso(),
        detail: if details.is_empty() {
            None
        } else {
            Some(details.join("; "))
        },
        memory: None,
    }
}

pub struct LiveHealth {
    ttl: Duration,
    state: Mutex<LiveState>,
    settled: Condvar,
}

#[derive(Default)]
struct LiveState {
    report: Option<(Instant, ServiceHealth)>,
    epoch: u64,
    probing: bool,
}

struct InFlight<'a>(&'a LiveHealth);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.state().probing = false;
        self.0.settled.notify_all();
    }
}

impl LiveHealth {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            state: Mutex::new(LiveState::default()),
            settled: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, LiveState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn record(&self, report: ServiceHealth) {
        let mut state = self.state();
        state.epoch += 1;
        state.report = Some((Instant::now(), report));
    }

    #[cfg(test)]
    pub fn hold(&self, report: ServiceHealth) {
        let mut state = self.state();
        state.epoch += 1;
        state.report = Some((Instant::now() + Duration::from_secs(24 * 60 * 60), report));
    }

    pub fn clear(&self) {
        let mut state = self.state();
        state.epoch += 1;
        state.report = None;
    }

    pub fn current(&self, probe: impl FnOnce() -> Option<ServiceHealth>) -> Option<ServiceHealth> {
        let mut state = self.state();
        loop {
            if let Some((at, report)) = &state.report
                && (state.probing || at.elapsed() < self.ttl)
            {
                return Some(report.clone());
            }
            if !state.probing {
                break;
            }
            state = self
                .settled
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.probing = true;
        let epoch = state.epoch;
        drop(state);
        let in_flight = InFlight(self);
        let result = probe();
        if let Some(report) = &result {
            let mut state = self.state();
            if state.epoch == epoch {
                state.report = Some((Instant::now(), report.clone()));
            }
        }
        drop(in_flight);
        result
    }
}

pub fn wait_until_ready(
    docker: &DockerTransport,
    identity: &str,
    timeout: Duration,
    redactor: &Redactor,
    cancelled: &dyn Fn() -> bool,
) -> Result<ServiceHealth, RuntimeError> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled() {
            return Err(RuntimeError::not_ready(
                "Nod setup was cancelled.",
                redactor,
            ));
        }
        let report = probe_all(docker, identity);
        if report.all_ready() {
            return Ok(report);
        }
        if Instant::now() >= deadline {
            return Err(RuntimeError::not_ready(
                report
                    .detail
                    .unwrap_or_else(|| "Guest services failed readiness checks.".to_string()),
                redactor,
            ));
        }
        thread::sleep(Duration::from_millis(750));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_health_requires_every_dependency() {
        let mut health = ServiceHealth {
            docker_ready: true,
            workspace_ready: true,
            browser_ready: false,
            checked_at: "2026-01-01T00:00:00Z".into(),
            detail: Some("control.sock pending".into()),
            memory: None,
        };
        assert!(!health.all_ready());
        health.browser_ready = true;
        assert!(health.all_ready());
    }

    #[test]
    fn health_says_whether_a_memory_limit_is_enforced() {
        let mut health = ServiceHealth {
            docker_ready: true,
            workspace_ready: true,
            browser_ready: true,
            checked_at: "2026-01-01T00:00:00Z".into(),
            detail: None,
            memory: None,
        };
        assert_eq!(health.to_json()["memoryLimit"]["enforced"], json!(true));
        health.memory = Some("Containers can use swap.".into());
        let shown = health.to_json();
        assert_eq!(shown["memoryLimit"]["enforced"], json!(false));
        assert_eq!(
            shown["memoryLimit"]["detail"],
            json!("Containers can use swap.")
        );
    }

    #[test]
    fn live_health_runs_one_probe_per_ttl_and_keeps_the_failure() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let failed = ServiceHealth {
            docker_ready: true,
            workspace_ready: true,
            browser_ready: false,
            checked_at: "2026-01-01T00:00:00Z".into(),
            detail: Some("Container nod-browser-test is not running.".into()),
            memory: None,
        };
        let probes = AtomicUsize::new(0);
        let probe = || {
            probes.fetch_add(1, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(50));
            Some(failed.clone())
        };

        let cache = LiveHealth::new(Duration::from_secs(60));
        thread::scope(|scope| {
            let callers: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| cache.current(probe)))
                .collect();
            for caller in callers {
                let report = caller.join().unwrap().unwrap();
                assert!(!report.browser_ready);
                assert_eq!(report.detail, failed.detail);
            }
        });
        for _ in 0..20 {
            assert!(!cache.current(probe).unwrap().browser_ready);
        }
        assert_eq!(probes.load(Ordering::SeqCst), 1);

        let expired = LiveHealth::new(Duration::ZERO);
        let mut healthy = failed.clone();
        healthy.browser_ready = true;
        expired.record(healthy);
        assert!(!expired.current(probe).unwrap().browser_ready);
        assert_eq!(probes.load(Ordering::SeqCst), 2);

        cache.clear();
        assert!(!cache.current(probe).unwrap().browser_ready);
        assert_eq!(probes.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn for_manifest_uses_wsl_when_host_transport_missing() {
        let raw = json!({
            "version": 1,
            "platform": "win32-x64",
            "transportMode": "wsl",
            "images": [
                {"name": "workspace", "reference": "nod-workspace:test", "id": format!("sha256:{}", "a".repeat(64)), "sha256": "b".repeat(64), "size": 100u64},
                {"name": "browser", "reference": "nod-browser:test", "id": format!("sha256:{}", "c".repeat(64)), "sha256": "d".repeat(64), "size": 200u64}
            ]
        });
        let manifest =
            crate::runtime::assets::parse_guest_manifest(&raw, std::path::Path::new("."), None)
                .unwrap();
        let transport = DockerTransport::for_manifest(
            &manifest,
            "nod-123456789abc".into(),
            PathBuf::from("C:\\tmp\\docker"),
        );
        assert!(transport.uses_direct_wsl());
        assert_eq!(transport.exe, windows::wsl_exe());
    }

    #[test]
    fn server_transport_adopts_compose_containers() {
        let transport = DockerTransport::host("nod-workspace-demo", "nod-browser-demo");
        assert!(transport.is_server());
        assert!(!transport.uses_direct_wsl());
        assert_eq!(transport.workspace_name("ignored"), "nod-workspace-demo");
        assert_eq!(transport.browser_name("ignored"), "nod-browser-demo");
    }

    fn output(code: i32, stderr: &str) -> wsl::CommandOutput {
        wsl::CommandOutput {
            code: Some(code),
            stdout: String::new(),
            stderr: stderr.to_string(),
            timed_out: false,
        }
    }

    #[test]
    fn daemon_blips_are_retried_with_backoff_and_other_failures_are_not() {
        let mut calls = 0;
        let mut pauses = Vec::new();
        let result = recover_daemon(
            || {
                calls += 1;
                if calls < 3 {
                    Ok(output(
                        1,
                        "Cannot connect to the Docker daemon at unix:///var/run/docker.sock",
                    ))
                } else {
                    Ok(output(0, ""))
                }
            },
            DAEMON_RECOVERY,
            |pause| pauses.push(pause),
        )
        .unwrap();
        assert!(result.success());
        assert_eq!(
            pauses,
            vec![Duration::from_millis(250), Duration::from_millis(500)]
        );

        let mut denied = 0;
        let failed = recover_daemon(
            || {
                denied += 1;
                Ok(output(1, "permission denied"))
            },
            DAEMON_RECOVERY,
            |_| {},
        )
        .unwrap();
        assert_eq!(denied, 1);
        assert!(!failed.success());

        let mut stuck = 0;
        let _ = recover_daemon(
            || {
                stuck += 1;
                Err("write EOF".to_string())
            },
            DAEMON_RECOVERY,
            |_| {},
        );
        assert!(stuck > 3 && stuck < 40);
    }

    #[test]
    fn server_environment_is_an_allowlist() {
        let values = [
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("DOCKER_HOST".to_string(), "tcp://runtime:2375".to_string()),
            ("docker_config".to_string(), "/tmp/docker".to_string()),
            (
                "NOD_AUTH_TOKEN".to_string(),
                "synthetic-owner-token".to_string(),
            ),
            (
                "COMPOSIO_API_KEY".to_string(),
                "synthetic-provider-key".to_string(),
            ),
        ];
        let env = server_environment_from(values.into_iter());
        assert!(
            env.iter()
                .any(|(key, value)| key == "PATH" && value == "/usr/bin")
        );
        assert!(
            env.iter()
                .any(|(key, value)| key == "DOCKER_HOST" && value == "tcp://runtime:2375")
        );
        assert!(env.iter().any(|(key, _)| key == "docker_config"));
        assert!(!env.iter().any(|(key, _)| key == "NOD_AUTH_TOKEN"));
        assert!(!env.iter().any(|(key, _)| key == "COMPOSIO_API_KEY"));
    }

    #[test]
    fn the_vault_keys_never_reach_the_container_runtime_or_the_sandbox() {
        let values = [
            ("PATH".to_string(), "/usr/bin".to_string()),
            (
                "NOD_VAULT_KEY".to_string(),
                "synthetic-vault-key".to_string(),
            ),
            (
                "NOD_NEW_VAULT_KEY".to_string(),
                "synthetic-new-vault-key".to_string(),
            ),
        ];
        let env = server_environment_from(values.into_iter());
        assert!(env.iter().all(|(key, _)| !key.contains("VAULT_KEY")));
        assert!(
            SERVER_ENVIRONMENT
                .iter()
                .all(|name| !name.starts_with("NOD_"))
        );
        let options = super::super::registries::container_options("synthetic").join(" ");
        assert!(!options.contains("VAULT_KEY"));
    }
}
