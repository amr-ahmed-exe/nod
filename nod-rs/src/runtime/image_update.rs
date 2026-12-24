use crate::runtime::assets::{self, RuntimeManifest};
use crate::runtime::errors::{Redactor, RuntimeError};
use crate::runtime::health::{
    self, DockerTransport, ServiceHealth, browser_container, workspace_container,
};
use crate::runtime::state::{PersistedState, Phase, Status};
use crate::runtime::storage::{self, RuntimePaths};
use crate::runtime::wsl::Wsl;
use crate::runtime::{RuntimeManager, browser_bridge, ensure_image};
use serde_json::Value;
use std::fs::File;
use std::sync::atomic::Ordering;
use std::time::Duration;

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

impl RuntimeManager {
    pub fn image_update_download_bytes(&self) -> Result<u64, String> {
        let manifest = self
            .update_manifest(&self.paths_snapshot())
            .map_err(|failure| self.redactor().message(&failure.message))?;
        if manifest.guest_path().is_file() {
            return Ok(0);
        }
        let partial = storage::file_size(&manifest.root.join("guest.tar.gz.part")).unwrap_or(0);
        Ok(manifest.guest.bytes.saturating_sub(partial))
    }

    pub fn preload_update_images(&self) -> Status {
        if self.server.is_some() || !self.is_ready() {
            return self.status();
        }
        {
            let mut active = self
                .setup_gate
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if *active {
                return self.status();
            }
            *active = true;
        }
        self.cancelled.store(false, Ordering::SeqCst);
        self.set_update_error(None);
        self.updating_images.store(true, Ordering::SeqCst);
        if let Err(failure) = self.update_images() {
            let redactor = self.redactor();
            let reason = redactor.redact(&format!("{} {}", failure.message, failure.details), 600);
            self.log_line(&format!("The private browser update failed: {reason}"));
            let shown = if failure.details.trim().is_empty() {
                redactor.message(&failure.message)
            } else {
                redactor.redact(&failure.details, 300)
            };
            if let Err(failure) = self.run_prepare_sequence() {
                self.fail_status(&failure);
            }
            self.set_update_error(Some(shown.trim().to_string()));
        }
        self.updating_images.store(false, Ordering::SeqCst);
        self.broadcast_status();
        self.release_setup();
        self.status()
    }

    fn update_manifest(&self, paths: &RuntimePaths) -> Result<RuntimeManifest, RuntimeError> {
        let installed = self
            .persisted
            .lock()
            .ok()
            .and_then(|saved| saved.as_ref().map(|saved| saved.guest.clone()))
            .ok_or_else(RuntimeError::configuration_missing)?;
        let refused = self.refused_archive.lock().ok().and_then(|sha| sha.clone());
        if let Ok(Some(local)) = assets::find_manifest(paths)
            && worth_trying(&local.guest.sha256, &installed, refused.as_deref())
            && storage::file_size(&local.guest_path()) == Some(local.guest.bytes)
        {
            return Ok(local);
        }
        let manifest = assets::fetch_latest_windows_runtime_manifest(
            &paths.update_assets_root(),
            &self.redactor(),
        )?;
        if manifest.guest.sha256 == installed {
            return Err(RuntimeError::archive_required(
                "The latest Nod release has the same private browser you already have.",
            ));
        }
        Ok(manifest)
    }

    fn refuse_archive(&self, manifest: &RuntimeManifest) {
        if let Ok(mut refused) = self.refused_archive.lock() {
            *refused = Some(manifest.guest.sha256.clone());
        }
    }

    fn update_images(&self) -> Result<(), RuntimeError> {
        let redactor = self.redactor();
        let paths = self.paths_snapshot();
        let mut state = storage::read_json(&paths.state_path)
            .and_then(|saved| serde_json::from_value::<PersistedState>(saved).ok())
            .ok_or_else(RuntimeError::configuration_missing)?;
        let manifest = self.update_manifest(&paths)?;
        storage::check_space(&paths.computer_root, assets::required_bytes(&manifest))?;
        if manifest.guest_path().is_file() {
            let found =
                storage::sha256_file(&manifest.guest_path(), |_, _| {}).map_err(|error| {
                    RuntimeError::archive_required(format!("Could not hash runtime file: {error}"))
                })?;
            if found != manifest.guest.sha256 {
                self.refuse_archive(&manifest);
                return Err(RuntimeError::archive_required(
                    "The runtime file failed its integrity check.",
                ));
            }
        } else {
            let message = "Downloading the new private browser…";
            self.transition_status(Phase::DownloadingRuntime, message, Some(0.0));
            assets::download_guest(
                &manifest,
                &redactor,
                |fraction, seconds| {
                    self.update_progress(Phase::DownloadingRuntime, message, fraction, seconds)
                },
                || self.cancelled.load(Ordering::SeqCst),
            )?;
        }
        self.transition_status(
            Phase::StartingServices,
            "Updating the private browser…",
            None,
        );
        let wsl = Wsl::discover()?;
        let identity = storage::identity_for(&paths.distribution);
        let saved = guest(
            &wsl,
            &paths,
            &["/bin/cat", "/var/lib/nod/identity"],
            &redactor,
        )?;
        if saved.trim() != identity {
            return Err(RuntimeError::not_ready(
                "The Nod computer identity changed.",
                &redactor,
            ));
        }
        let previous = guest_manifest(&wsl, &paths, &state.guest, &redactor)?;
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
            return Err(RuntimeError::not_ready(unpacked.combined(), &redactor));
        }
        state.updating = true;
        super::save_persisted_state(&paths.state_path, &state, &redactor)?;
        guest_script(&wsl, &paths, SWAP_SCRIPT, &redactor)?;
        let docker = DockerTransport::for_manifest(
            &manifest,
            paths.distribution.clone(),
            paths.control_root.join("docker-config"),
        );
        self.preload_runtime_images(&wsl, &manifest, &paths, &identity, &docker, &redactor)?;
        remove_containers(&docker, &identity, &redactor)?;
        let report =
            self.start_containers(&wsl, &manifest, &paths, &identity, &docker, &redactor)?;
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
            self.refuse_archive(&manifest);
            return Err(RuntimeError::not_ready(
                "The new private browser is still older than this Nod.",
                &redactor,
            ));
        }
        state.updating = false;
        state.guest = manifest.guest.sha256.clone();
        super::save_persisted_state(&paths.state_path, &state, &redactor)?;
        remove_stale_images(&docker, &previous, &manifest);
        if let Err(failure) = guest_script(&wsl, &paths, COMMIT_SCRIPT, &redactor) {
            self.log_line(&format!("Update cleanup failed: {}", failure.message));
        }
        if manifest.root == paths.update_assets_root() {
            assets::replace_assets_dir(&manifest.root, &paths.import_assets_root())?;
        }
        self.mark_ready(state, report, &paths.state_path, &redactor)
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

fn remove_stale_images(
    docker: &DockerTransport,
    previous: &RuntimeManifest,
    current: &RuntimeManifest,
) {
    for old in &previous.images {
        if current.images.iter().all(|image| image.id != old.id) {
            let _ = docker.run(&["image", "rm", &old.id], Duration::from_secs(60), false);
        }
    }
}

fn worth_trying(found: &str, installed: &str, refused: Option<&str>) -> bool {
    found != installed && refused != Some(found)
}

#[cfg(test)]
mod tests {
    use super::{reload_once, worth_trying};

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
