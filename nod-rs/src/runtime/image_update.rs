use crate::runtime::assets::{self, RuntimeManifest};
use crate::runtime::errors::{Redactor, RuntimeError};
use crate::runtime::health::{
    self, DockerTransport, ServiceHealth, browser_container, workspace_container,
};
use crate::runtime::state::{PersistedState, Phase, Status};
use crate::runtime::storage::{self, RuntimePaths};
use crate::runtime::wsl::Wsl;
use crate::runtime::{LABEL_MANAGED_BY, RuntimeManager, browser_bridge, ensure_image};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs::File;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

const WAIT_STEP: Duration = Duration::from_millis(500);
const CLEAN_UP_AFTER: Duration = Duration::from_secs(300);

const STAGE_SCRIPT: &str = "set -eu
rm -rf /var/lib/nod/update /opt/nod-assets.previous
mkdir -p /var/lib/nod/update
";
const SWAP_SCRIPT: &str = "set -eu
mv /opt/nod-assets /opt/nod-assets.previous
mv /var/lib/nod/update/opt/nod-assets /opt/nod-assets
";
const RESTORE_SCRIPT: &str = "set -eu
pkill -f 'windows-guest.py image' || true
pkill -f 'docker load' || true
if [ -d /opt/nod-assets.previous ]; then
  rm -rf /opt/nod-assets
  mv /opt/nod-assets.previous /opt/nod-assets
fi
rm -rf /var/lib/nod/update
";
const COMMIT_SCRIPT: &str = "set -eu
mv -f /var/lib/nod/update/usr/local/lib/nod/windows-guest.py /usr/local/lib/nod/windows-guest.py
rm -rf /var/lib/nod/update /opt/nod-assets.previous
fstrim / || true
";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateStep {
    #[default]
    Downloading,
    Waiting,
    Installing,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFailure {
    pub reason: &'static str,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needed_bytes: Option<u64>,
}

impl UpdateFailure {
    fn known(reason: &'static str) -> Self {
        Self {
            reason,
            detail: String::new(),
            needed_bytes: None,
        }
    }

    fn caused(reason: &'static str, error: &RuntimeError, redactor: &Redactor) -> Self {
        let detail = if error.details.trim().is_empty() {
            redactor.message(&error.message)
        } else {
            redactor.redact(&error.details, 300)
        };
        Self {
            detail: detail.trim().to_string(),
            ..Self::known(reason)
        }
    }
}

impl RuntimeManager {
    pub fn check_image_update(&self) -> Value {
        match self.update_manifest(&self.paths_snapshot()) {
            Ok(manifest) => {
                let partial =
                    storage::file_size(&manifest.root.join("guest.tar.gz.part")).unwrap_or(0);
                let left = if manifest.guest_path().is_file() {
                    0
                } else {
                    manifest.guest.bytes.saturating_sub(partial)
                };
                json!({ "downloadBytes": left })
            }
            Err(failure) => {
                self.set_update_error(Some(failure));
                self.broadcast_status();
                json!({ "failed": true })
            }
        }
    }

    pub fn preload_update_images(&self, busy: impl Fn() -> bool) -> Status {
        self.run_image_update(
            &busy,
            || self.download_update(),
            |manifest| self.install_update(&manifest),
        )
    }

    pub fn cancel_image_update(&self) {
        self.update_cancelled.store(true, Ordering::SeqCst);
    }

    pub(super) fn update_step(&self) -> (UpdateStep, Option<f64>) {
        *self
            .update_step
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set_update_step(&self, step: UpdateStep, progress: Option<f64>) {
        let percent = |value: Option<f64>| value.map(|value| (value * 100.0) as u64);
        {
            let mut current = self
                .update_step
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if current.0 == step && percent(current.1) == percent(progress) {
                return;
            }
            *current = (step, progress);
        }
        self.broadcast_status();
    }

    fn update_stopped(&self) -> bool {
        self.update_cancelled.load(Ordering::SeqCst) || self.cancelled.load(Ordering::SeqCst)
    }

    fn run_image_update<T>(
        &self,
        busy: &dyn Fn() -> bool,
        download: impl FnOnce() -> Result<T, UpdateFailure>,
        install: impl FnOnce(T) -> Result<(), UpdateFailure>,
    ) -> Status {
        if self.server.is_some()
            || !self.is_ready()
            || self.updating_images.swap(true, Ordering::SeqCst)
        {
            return self.status();
        }
        self.update_cancelled.store(false, Ordering::SeqCst);
        self.set_update_error(None);
        *self
            .update_step
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Default::default();
        self.broadcast_status();
        let outcome = download().and_then(|staged| {
            if !self.claim_idle_computer(busy) {
                return Ok(());
            }
            let installed = install(staged);
            self.release_setup();
            installed
        });
        if let Err(failure) = outcome
            && !self.update_stopped()
        {
            self.log_line(&format!(
                "The private browser update failed ({}): {}",
                failure.reason, failure.detail
            ));
            self.set_update_error(Some(failure));
        }
        self.updating_images.store(false, Ordering::SeqCst);
        self.broadcast_status();
        self.status()
    }

    fn claim_idle_computer(&self, busy: &dyn Fn() -> bool) -> bool {
        loop {
            while busy() {
                if self.update_stopped() {
                    return false;
                }
                self.set_update_step(UpdateStep::Waiting, None);
                thread::sleep(WAIT_STEP);
            }
            let (lock, cvar) = &self.setup_gate;
            let mut active = lock.lock().unwrap_or_else(|error| error.into_inner());
            while *active {
                active = cvar.wait(active).unwrap_or_else(|error| error.into_inner());
            }
            if self.update_stopped() {
                return false;
            }
            *active = true;
            drop(active);
            if !busy() {
                self.set_update_step(UpdateStep::Installing, None);
                return true;
            }
            self.release_setup();
        }
    }

    fn update_manifest(&self, paths: &RuntimePaths) -> Result<RuntimeManifest, UpdateFailure> {
        let redactor = self.redactor();
        let unavailable = |error: RuntimeError| UpdateFailure::caused("release", &error, &redactor);
        let installed = self
            .persisted
            .lock()
            .ok()
            .and_then(|saved| saved.as_ref().map(|saved| saved.guest.clone()))
            .ok_or_else(|| unavailable(RuntimeError::configuration_missing()))?;
        let refused = self.refused_archive.lock().ok().and_then(|sha| sha.clone());
        if let Ok(Some(local)) = assets::find_manifest(paths)
            && worth_trying(&local.guest.sha256, &installed, refused.as_deref())
            && storage::file_size(&local.guest_path()) == Some(local.guest.bytes)
        {
            return Ok(local);
        }
        let manifest =
            assets::fetch_latest_windows_runtime_manifest(&paths.update_assets_root(), &redactor)
                .map_err(unavailable)?;
        if manifest.guest.sha256 == installed {
            return Err(UpdateFailure::known("same"));
        }
        Ok(manifest)
    }

    fn refuse_archive(&self, manifest: &RuntimeManifest) {
        if let Ok(mut refused) = self.refused_archive.lock() {
            *refused = Some(manifest.guest.sha256.clone());
        }
    }

    fn download_update(&self) -> Result<RuntimeManifest, UpdateFailure> {
        let redactor = self.redactor();
        let paths = self.paths_snapshot();
        let manifest = self.update_manifest(&paths)?;
        let needed = assets::required_bytes(&manifest);
        storage::check_space(&paths.computer_root, needed).map_err(|error| UpdateFailure {
            needed_bytes: Some(needed),
            ..UpdateFailure::caused("space", &error, &redactor)
        })?;
        if manifest.guest_path().is_file() {
            let found =
                storage::sha256_file(&manifest.guest_path(), |_, _| {}).map_err(|error| {
                    UpdateFailure::caused(
                        "download",
                        &RuntimeError::archive_required(format!(
                            "Could not hash runtime file: {error}"
                        )),
                        &redactor,
                    )
                })?;
            if found != manifest.guest.sha256 {
                self.refuse_archive(&manifest);
                return Err(UpdateFailure::known("integrity"));
            }
        } else {
            assets::download_guest(
                &manifest,
                &redactor,
                |fraction, _| self.set_update_step(UpdateStep::Downloading, Some(fraction)),
                || self.update_stopped(),
            )
            .map_err(|error| UpdateFailure::caused("download", &error, &redactor))?;
        }
        Ok(manifest)
    }

    fn install_update(&self, manifest: &RuntimeManifest) -> Result<(), UpdateFailure> {
        self.transition_status(
            Phase::StartingServices,
            "Updating the private browser…",
            None,
        );
        self.swap_images(manifest).map_err(|error| {
            let redactor = self.redactor();
            if let Err(failure) = self.run_prepare_sequence() {
                self.fail_status(&failure);
            }
            if error.older {
                UpdateFailure::known("older")
            } else {
                UpdateFailure::caused("install", &error.cause, &redactor)
            }
        })
    }

    fn swap_images(&self, manifest: &RuntimeManifest) -> Result<(), SwapError> {
        let redactor = self.redactor();
        let paths = self.paths_snapshot();
        let mut state = storage::read_json(&paths.state_path)
            .and_then(|saved| serde_json::from_value::<PersistedState>(saved).ok())
            .ok_or_else(RuntimeError::configuration_missing)?;
        let wsl = Wsl::discover()?;
        let identity = storage::identity_for(&paths.distribution);
        let saved = guest(
            &wsl,
            &paths,
            &["/bin/cat", "/var/lib/nod/identity"],
            &redactor,
        )?;
        if saved.trim() != identity {
            return Err(
                RuntimeError::not_ready("The Nod computer identity changed.", &redactor).into(),
            );
        }
        guest_script(&wsl, &paths, STAGE_SCRIPT, &redactor)?;
        let archive = File::open(manifest.guest_path()).map_err(|error| {
            RuntimeError::archive_required(format!("Could not open runtime file: {error}"))
        })?;
        let unpacked = wsl
            .guest_file(
                &paths.distribution,
                &[
                    "/bin/tar",
                    "-xzf",
                    "-",
                    "-C",
                    "/var/lib/nod/update",
                    "opt/nod-assets",
                    "usr/local/lib/nod/windows-guest.py",
                ],
                archive,
                Duration::from_secs(900),
            )
            .map_err(|error| RuntimeError::not_ready(error, &redactor))?;
        if !unpacked.success() {
            return Err(RuntimeError::not_ready(unpacked.combined(), &redactor).into());
        }
        state.updating = true;
        super::save_persisted_state(&paths.state_path, &state, &redactor)?;
        guest_script(&wsl, &paths, SWAP_SCRIPT, &redactor)?;
        let docker = DockerTransport::for_manifest(
            manifest,
            paths.distribution.clone(),
            paths.control_root.join("docker-config"),
        );
        self.preload_runtime_images(&wsl, manifest, &paths, &identity, &docker, &redactor)?;
        remove_containers(&docker, &identity, &redactor)?;
        let report =
            self.start_containers(&wsl, manifest, &paths, &identity, &docker, &redactor)?;
        let answer = self
            .browser_request(
                crate::api::bots::MAIN_BOT_ID,
                "",
                "hello",
                None,
                Duration::from_secs(30),
            )
            .map_err(|error| RuntimeError::not_ready(error.message, &redactor))?;
        if !browser_bridge::is_current_image(&answer) {
            self.refuse_archive(manifest);
            return Err(SwapError {
                older: true,
                cause: RuntimeError::not_ready(
                    "The new private browser is still older than this Nod.",
                    &redactor,
                ),
            });
        }
        state.updating = false;
        state.guest = manifest.guest.sha256.clone();
        super::save_persisted_state(&paths.state_path, &state, &redactor)?;
        remove_stale_images(&mut docker_runner(&docker));
        if let Err(failure) = guest_script(&wsl, &paths, COMMIT_SCRIPT, &redactor) {
            self.log_line(&format!("Update cleanup failed: {}", failure.message));
        }
        if manifest.root == paths.update_assets_root() {
            assets::replace_assets_dir(&manifest.root, &paths.import_assets_root())?;
        }
        self.mark_ready(state, report, &paths.state_path, &redactor)?;
        Ok(())
    }

    pub(super) fn remove_stale_images_later(&self) {
        if self.server.is_some() {
            return;
        }
        let Some(manager) = self.live.runtime() else {
            return;
        };
        thread::spawn(move || {
            thread::sleep(CLEAN_UP_AFTER);
            let paths = manager.paths_snapshot();
            let identity = storage::identity_for(&paths.distribution);
            if manager.is_ready()
                && !manager.updating_images()
                && let Some(docker) = manager.docker_transport(&paths)
                && [workspace_container(&identity), browser_container(&identity)]
                    .iter()
                    .all(|name| health::container_running(&docker, name) == Ok(true))
            {
                remove_stale_images(&mut docker_runner(&docker));
            }
        });
    }

    fn preload_runtime_images(
        &self,
        wsl: &Wsl,
        manifest: &RuntimeManifest,
        paths: &RuntimePaths,
        identity: &str,
        docker: &DockerTransport,
        redactor: &Redactor,
    ) -> Result<(), RuntimeError> {
        for image in &manifest.images {
            ensure_image(wsl, docker, paths, identity, image, redactor)?;
        }
        Ok(())
    }

    pub(super) fn restore_images(
        &self,
        wsl: &Wsl,
        paths: &RuntimePaths,
        identity: &str,
        docker: &DockerTransport,
        installed: &str,
    ) -> Result<RuntimeManifest, RuntimeError> {
        let redactor = self.redactor();
        self.log_line("Restoring the private browser from before the unfinished update.");
        guest_script(wsl, paths, RESTORE_SCRIPT, &redactor)?;
        remove_containers(docker, identity, &redactor)?;
        guest_manifest(wsl, paths, installed, &redactor)
    }

    pub(super) fn start_containers(
        &self,
        wsl: &Wsl,
        manifest: &RuntimeManifest,
        paths: &RuntimePaths,
        identity: &str,
        docker: &DockerTransport,
        redactor: &Redactor,
    ) -> Result<ServiceHealth, RuntimeError> {
        reload_once(
            || {
                self.start_services(wsl, manifest, paths, identity, docker, redactor)?;
                self.transition_status(
                    Phase::CheckingHealth,
                    "Verifying the workspace and private browser...",
                    Phase::CheckingHealth.progress_start(),
                );
                health::wait_until_ready(
                    docker,
                    identity,
                    Duration::from_secs(90),
                    redactor,
                    &|| self.cancelled.load(Ordering::SeqCst),
                )
            },
            || {
                [workspace_container(identity), browser_container(identity)]
                    .iter()
                    .any(|name| health::container_running(docker, name) == Ok(false))
            },
            || {
                self.transition_status(
                    Phase::StartingServices,
                    "Repairing your private computer…",
                    None,
                );
                remove_containers(docker, identity, redactor)?;
                for image in &manifest.images {
                    let _ = docker.run(
                        &["image", "rm", "--force", &image.reference],
                        Duration::from_secs(60),
                        false,
                    );
                }
                Ok(())
            },
        )
    }
}

fn reload_once<T, E>(
    mut start: impl FnMut() -> Result<T, E>,
    stopped: impl FnOnce() -> bool,
    reload: impl FnOnce() -> Result<(), E>,
) -> Result<T, E> {
    match start() {
        Err(_) if stopped() => {
            reload()?;
            start()
        }
        result => result,
    }
}

fn guest(
    wsl: &Wsl,
    paths: &RuntimePaths,
    command: &[&str],
    redactor: &Redactor,
) -> Result<String, RuntimeError> {
    let out = wsl
        .guest(&paths.distribution, command, None, Duration::from_secs(60))
        .map_err(|error| RuntimeError::not_ready(error, redactor))?;
    if !out.success() {
        return Err(RuntimeError::not_ready(out.combined(), redactor));
    }
    Ok(out.stdout)
}

fn guest_script(
    wsl: &Wsl,
    paths: &RuntimePaths,
    script: &str,
    redactor: &Redactor,
) -> Result<(), RuntimeError> {
    let out = wsl
        .guest_stdin(
            &paths.distribution,
            &["/bin/sh", "-s"],
            script,
            Duration::from_secs(300),
        )
        .map_err(|error| RuntimeError::not_ready(error, redactor))?;
    if !out.success() {
        return Err(RuntimeError::not_ready(out.combined(), redactor));
    }
    Ok(())
}

fn guest_manifest(
    wsl: &Wsl,
    paths: &RuntimePaths,
    installed: &str,
    redactor: &Redactor,
) -> Result<RuntimeManifest, RuntimeError> {
    let text = guest(
        wsl,
        paths,
        &["/bin/cat", "/opt/nod-assets/manifest.json"],
        redactor,
    )?;
    let value: Value = serde_json::from_str(text.trim()).map_err(|error| {
        RuntimeError::archive_required("The guest runtime manifest is invalid.")
            .reason(error.to_string())
    })?;
    assets::parse_guest_manifest(&value, &paths.import_assets_root(), Some(installed))
}

fn remove_containers(
    docker: &DockerTransport,
    identity: &str,
    redactor: &Redactor,
) -> Result<(), RuntimeError> {
    let out = docker
        .run(
            &[
                "rm",
                "--force",
                &workspace_container(identity),
                &browser_container(identity),
            ],
            Duration::from_secs(60),
            false,
        )
        .map_err(|error| RuntimeError::not_ready(error, redactor))?;
    if !out.success() && !out.combined().contains("No such container") {
        return Err(RuntimeError::not_ready(out.combined(), redactor));
    }
    Ok(())
}

fn docker_runner(docker: &DockerTransport) -> impl FnMut(&[&str]) + '_ {
    |args| {
        let _ = docker.run(args, Duration::from_secs(120), false);
    }
}

fn remove_stale_images(docker: &mut dyn FnMut(&[&str])) {
    let ours = format!("label={LABEL_MANAGED_BY}");
    docker(&[
        "container",
        "prune",
        "--force",
        "--filter",
        &ours,
        "--filter",
        "until=1h",
    ]);
    docker(&["image", "prune", "--force"]);
}

struct SwapError {
    older: bool,
    cause: RuntimeError,
}

impl From<RuntimeError> for SwapError {
    fn from(cause: RuntimeError) -> Self {
        Self {
            older: false,
            cause,
        }
    }
}

fn worth_trying(found: &str, installed: &str, refused: Option<&str>) -> bool {
    found != installed && refused != Some(found)
}

#[cfg(test)]
mod tests {
    use super::{UpdateFailure, UpdateStep, reload_once, remove_stale_images, worth_trying};
    use crate::runtime::RuntimeManager;
    use crate::server::Live;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    fn ready_computer() -> Arc<RuntimeManager> {
        let manager = RuntimeManager::new(Arc::new(Live::new()));
        manager.force_ready_for_test();
        manager
    }

    #[test]
    fn the_computer_stays_usable_during_the_download_and_the_install_waits_for_running_work() {
        let manager = ready_computer();
        let working = Arc::new(AtomicBool::new(false));
        let waited = Arc::new(AtomicBool::new(false));
        let mut installed = false;
        manager.run_image_update(
            &|| working.load(Ordering::SeqCst),
            || {
                assert!(manager.is_ready());
                assert!(manager.wait_until_started(Duration::ZERO));
                assert!(manager.updating_images());
                working.store(true, Ordering::SeqCst);
                let (manager, working, waited) = (manager.clone(), working.clone(), waited.clone());
                std::thread::spawn(move || {
                    while manager.update_step().0 != UpdateStep::Waiting {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    waited.store(manager.wait_until_started(Duration::ZERO), Ordering::SeqCst);
                    working.store(false, Ordering::SeqCst);
                });
                Ok(())
            },
            |()| {
                assert!(!working.load(Ordering::SeqCst));
                assert_eq!(manager.update_step().0, UpdateStep::Installing);
                assert!(*manager.setup_gate.0.lock().unwrap());
                installed = true;
                Ok(())
            },
        );
        assert!(installed);
        assert!(waited.load(Ordering::SeqCst));
        assert!(!manager.updating_images());
        assert!(!*manager.setup_gate.0.lock().unwrap());
    }

    #[test]
    fn a_cancelled_download_installs_nothing_and_a_failed_one_keeps_its_reason() {
        let manager = ready_computer();
        let mut installed = false;
        manager.run_image_update(
            &|| false,
            || {
                manager.cancel_image_update();
                Err::<(), _>(UpdateFailure::known("download"))
            },
            |()| {
                installed = true;
                Ok(())
            },
        );
        assert!(
            manager.status_json()["runtime"]
                .get("updateError")
                .is_none()
        );
        manager.run_image_update(
            &|| true,
            || {
                manager.cancel_image_update();
                Ok(())
            },
            |()| {
                installed = true;
                Ok(())
            },
        );
        manager.run_image_update(
            &|| false,
            || {
                Err::<(), _>(UpdateFailure {
                    detail: "HTTP 503".to_string(),
                    ..UpdateFailure::known("download")
                })
            },
            |()| Ok(()),
        );
        assert!(!installed);
        assert!(manager.is_ready());
        let shown = manager.status_json()["runtime"]["updateError"].clone();
        assert_eq!(shown["reason"], "download");
        assert_eq!(shown["detail"], "HTTP 503");
    }

    #[test]
    fn old_images_go_once_no_container_needs_them_and_running_ones_are_never_touched() {
        struct Container(&'static str, &'static str, bool, u32);
        let mut containers = vec![
            Container("proxy", "old-workspace", false, 200),
            Container("finished-job", "old-workspace", false, 3),
            Container("running-job", "old-browser", true, 3),
            Container("fresh-job", "old-tools", false, 0),
        ];
        let mut images = vec![
            ("old-workspace", false),
            ("old-browser", false),
            ("old-tools", false),
            ("current", true),
        ];
        let mut docker = |args: &[&str]| {
            if args.starts_with(&["container", "prune"]) {
                assert!(args.contains(&"label=io.nod.managed=true"));
                let old_enough = u32::from(args.contains(&"until=1h"));
                containers.retain(|container| container.2 || container.3 < old_enough);
            } else if args.starts_with(&["image", "prune"]) {
                images.retain(|(id, tagged)| {
                    *tagged || containers.iter().any(|container| container.1 == *id)
                });
            }
        };
        remove_stale_images(&mut docker);
        let left: Vec<&str> = images.iter().map(|(id, _)| *id).collect();
        assert_eq!(left, ["old-browser", "old-tools", "current"]);
        let names: Vec<&str> = containers.iter().map(|container| container.0).collect();
        assert_eq!(names, ["running-job", "fresh-job"]);
    }

    #[test]
    fn a_local_archive_that_is_installed_or_was_refused_gives_way_to_the_download() {
        assert!(worth_trying("new", "old", None));
        assert!(!worth_trying("old", "old", None));
        assert!(!worth_trying("stale", "old", Some("stale")));
        assert!(worth_trying("new", "old", Some("stale")));
    }

    #[test]
    fn a_stopped_container_gets_fresh_images_once_and_other_failures_do_not() {
        for (stops, failures, expected, starts, reloads) in [
            (true, 1, true, 2, 1),
            (true, 2, false, 2, 1),
            (false, 1, false, 1, 0),
            (true, 0, true, 1, 0),
        ] {
            let (mut started, mut reloaded) = (0, 0);
            let result: Result<(), ()> = reload_once(
                || {
                    started += 1;
                    if started > failures { Ok(()) } else { Err(()) }
                },
                || stops,
                || {
                    reloaded += 1;
                    Ok(())
                },
            );
            assert_eq!(
                (result.is_ok(), started, reloaded),
                (expected, starts, reloads)
            );
        }
    }
}
