pub mod bridge;
#[cfg(feature = "desktop")]
pub mod extension;
mod frame;
pub mod host;
#[cfg(windows)]
pub mod register;

use bridge::{BridgeEvent, ChromeBridge};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[cfg(windows)]
pub const HOST_NAME: &str = "com.nodrs.chrome";
pub const EXTENSION_ID: &str = "ginhjibgfaphffallppgciiffionmdno";
pub const EXTENSION_ORIGIN: &str = "chrome-extension://ginhjibgfaphffallppgciiffionmdno/";
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

static BRIDGE: Mutex<Option<ChromeBridge>> = Mutex::new(None);

pub fn bridge_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("chrome-bridge")
}

pub fn endpoint_path(bridge_dir: &Path) -> PathBuf {
    bridge_dir.join("endpoint.json")
}

pub fn disconnected_flag_path(bridge_dir: &Path) -> PathBuf {
    bridge_dir.join("disconnected")
}

#[cfg(windows)]
pub fn manifest_path(bridge_dir: &Path) -> PathBuf {
    bridge_dir.join(format!("{HOST_NAME}.json"))
}

pub fn extension_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("chrome-extension")
}

pub fn current() -> Option<ChromeBridge> {
    BRIDGE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

pub fn start(sink: impl Fn(BridgeEvent) + Send + Sync + 'static) -> Result<(), String> {
    let data = crate::db::data_directory();
    let dir = bridge_dir(&data);
    #[cfg(feature = "desktop")]
    extension::extract(&extension_dir(&data))
        .map_err(|error| format!("Could not write the Chrome extension folder: {error}"))?;
    let bridge = ChromeBridge::start(&dir, sink)?;
    let previous = BRIDGE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .replace(bridge);
    if let Some(previous) = previous {
        previous.shutdown();
    }
    if let Err(error) = register_host(&dir) {
        let _ = stop();
        return Err(error);
    }
    Ok(())
}

pub fn stop() -> Result<(), String> {
    let previous = BRIDGE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
    if let Some(previous) = previous {
        previous.shutdown();
    }
    remove_host_registration()
}

pub fn registered_browsers() -> Vec<&'static str> {
    #[cfg(windows)]
    {
        register::registered(
            &bridge_dir(&crate::db::data_directory()),
            &register::WindowsRegistry::current_user(),
        )
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub fn installed_browsers() -> Vec<&'static str> {
    #[cfg(windows)]
    {
        register::detect(
            &register::Folders::from_environment(),
            &register::WindowsRegistry::current_user(),
        )
        .into_iter()
        .map(|browser| browser.name)
        .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

fn register_host(dir: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()
            .map_err(|error| format!("Could not find the Nod program: {error}"))?;
        register::register(
            dir,
            &exe,
            &register::Folders::from_environment(),
            &register::WindowsRegistry::current_user(),
        )
        .map(|_| ())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Ok(())
    }
}

pub fn remove_host_registration() -> Result<(), String> {
    #[cfg(windows)]
    {
        register::unregister(
            &bridge_dir(&crate::db::data_directory()),
            &register::WindowsRegistry::current_user(),
        )
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}
