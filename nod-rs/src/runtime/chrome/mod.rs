#![allow(dead_code)]

pub mod bridge;
#[cfg(feature = "desktop")]
pub mod extension;
mod frame;
pub mod host;
pub mod register;

use std::path::{Path, PathBuf};

pub const HOST_NAME: &str = "com.nodrs.chrome";
pub const EXTENSION_ID: &str = "ginhjibgfaphffallppgciiffionmdno";
pub const EXTENSION_ORIGIN: &str = "chrome-extension://ginhjibgfaphffallppgciiffionmdno/";
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

pub fn bridge_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("chrome-bridge")
}

pub fn endpoint_path(bridge_dir: &Path) -> PathBuf {
    bridge_dir.join("endpoint.json")
}

pub fn disconnected_flag_path(bridge_dir: &Path) -> PathBuf {
    bridge_dir.join("disconnected")
}

pub fn manifest_path(bridge_dir: &Path) -> PathBuf {
    bridge_dir.join(format!("{HOST_NAME}.json"))
}

pub fn extension_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("chrome-extension")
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
