mod address;
mod code;
mod device;
mod error;
mod host;
mod http;
mod release;
#[cfg(test)]
mod tests;

pub use address::{Problem, answers_as_nod, server_address, stays_in_app};
pub use code::PairingCode;
pub use device::{Computer, Device};
pub use error::LinkError;
pub use host::{Host, HostConfig, PairedDevice};
pub use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey, endpoint::Connection};
pub use release::{LATEST_APP, NewerApp, newer_app};

pub(crate) const PROTOCOL: &[u8] = b"nod/link/1";
pub(crate) const REFUSED: u32 = 1;
pub(crate) const PING: &str = "/__link/ping";
pub(crate) const CONNECT_PATIENCE: std::time::Duration = std::time::Duration::from_secs(20);

pub async fn endpoint(key: SecretKey) -> Result<Endpoint, LinkError> {
    Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(key)
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await
        .map_err(|error| LinkError::new("Could not open a network connection", error))
}

pub async fn local_endpoint(key: SecretKey) -> Result<Endpoint, LinkError> {
    Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(key)
        .relay_mode(iroh::RelayMode::Disabled)
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await
        .map_err(|error| LinkError::new("Could not open a network connection", error))
}

pub fn load_key(path: &std::path::Path) -> Result<SecretKey, LinkError> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
                LinkError::plain("The saved device key is damaged. Pair this device again.")
            })?;
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let key = SecretKey::generate();
            save(path, &key.to_bytes())?;
            Ok(key)
        }
        Err(error) => Err(LinkError::new("Could not read the device key", error)),
    }
}

pub(crate) fn save(path: &std::path::Path, bytes: &[u8]) -> Result<(), LinkError> {
    let failed = |error| LinkError::new("Could not save the paired device", error);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    let draft = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&draft).map_err(failed)?;
    std::io::Write::write_all(&mut file, bytes).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    drop(file);
    std::fs::rename(&draft, path).map_err(failed)
}

pub(crate) fn random_secret() -> String {
    SecretKey::generate().to_bytes()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn same_secret(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

pub(crate) fn route(connection: &Connection) -> Option<String> {
    connection
        .paths()
        .iter()
        .find(|path| path.is_selected())
        .map(|path| {
            let kind = if path.is_relay() { "relay" } else { "direct" };
            format!("{kind}, {} ms", path.rtt().as_millis())
        })
}

pub(crate) fn locked<T>(value: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|error| error.into_inner())
}
