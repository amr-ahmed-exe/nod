use crate::{
    EndpointId, LinkError, PING, PROTOCOL, PairingCode, REFUSED, http, locked, random_secret,
    route, same_secret, save,
};
use iroh::{
    Endpoint,
    endpoint::{Connection, Incoming, RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const WRONG_CODES: u8 = 5;
const HELLO_LIMIT: usize = 256;
const HELLO_PATIENCE: Duration = Duration::from_secs(10);

pub struct HostConfig {
    pub port: u16,
    pub token: String,
    pub devices: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDevice {
    pub id: EndpointId,
    pub paired_at: u64,
}

struct Invitation {
    secret: String,
    until: Instant,
    wrong: u8,
}

struct Shared {
    config: HostConfig,
    devices: Mutex<Vec<PairedDevice>>,
    invitation: Mutex<Option<Invitation>>,
    connections: Mutex<HashMap<usize, Connection>>,
}

#[derive(Clone)]
pub struct Host {
    endpoint: Endpoint,
    shared: Arc<Shared>,
}

impl Host {
    pub fn saved(devices: &Path) -> Result<Vec<PairedDevice>, LinkError> {
        match std::fs::read(devices) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| LinkError::new("The list of paired devices is damaged", error)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(LinkError::new(
                "Could not read the list of paired devices",
                error,
            )),
        }
    }

    pub fn forget_saved(devices: &Path, id: &EndpointId) -> Result<(), LinkError> {
        let mut left = Self::saved(devices)?;
        left.retain(|known| known.id != *id);
        store(devices, &left)
    }

    pub fn start(endpoint: Endpoint, config: HostConfig) -> Result<Self, LinkError> {
        let devices = Self::saved(&config.devices)?;
        let host = Self {
            endpoint,
            shared: Arc::new(Shared {
                config,
                devices: Mutex::new(devices),
                invitation: Mutex::new(None),
                connections: Mutex::new(HashMap::new()),
            }),
        };
        let accepting = host.clone();
        tokio::spawn(async move {
            while let Some(incoming) = accepting.endpoint.accept().await {
                let shared = Arc::clone(&accepting.shared);
                tokio::spawn(async move {
                    let _ = shared.welcome(incoming).await;
                });
            }
        });
        Ok(host)
    }

    pub fn invite(&self, lasts: Duration) -> PairingCode {
        let secret = random_secret();
        *locked(&self.shared.invitation) = Some(Invitation {
            secret: secret.clone(),
            until: Instant::now() + lasts,
            wrong: 0,
        });
        PairingCode {
            computer: self.endpoint.addr(),
            secret,
        }
    }

    pub fn devices(&self) -> Vec<PairedDevice> {
        locked(&self.shared.devices).clone()
    }

    pub fn routes(&self) -> Vec<(EndpointId, String)> {
        locked(&self.shared.connections)
            .values()
            .filter_map(|connection| Some((connection.remote_id(), route(connection)?)))
            .collect()
    }

    pub fn forget(&self, id: &EndpointId) -> Result<(), LinkError> {
        let mut devices = locked(&self.shared.devices);
        let left: Vec<_> = devices
            .iter()
            .filter(|known| known.id != *id)
            .cloned()
            .collect();
        store(&self.shared.config.devices, &left)?;
        *devices = left;
        for connection in locked(&self.shared.connections).values() {
            if connection.remote_id() == *id {
                connection.close(REFUSED.into(), b"unpaired");
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Hello {
    pub code: Option<String>,
}

fn store(path: &Path, devices: &[PairedDevice]) -> Result<(), LinkError> {
    let bytes = serde_json::to_vec_pretty(devices)
        .map_err(|error| LinkError::new("Could not save the paired device", error))?;
    save(path, &bytes)
}

impl Shared {
    fn admit(&self, id: EndpointId, hello: &Hello) -> Result<bool, LinkError> {
        let mut devices = locked(&self.devices);
        let Some(offered) = &hello.code else {
            return Ok(devices.iter().any(|known| known.id == id));
        };
        let mut invitation = locked(&self.invitation);
        let Some(current) = invitation.as_mut() else {
            return Ok(false);
        };
        if Instant::now() >= current.until {
            *invitation = None;
            return Ok(false);
        }
        if !same_secret(&current.secret, offered) {
            current.wrong += 1;
            if current.wrong >= WRONG_CODES {
                *invitation = None;
            }
            return Ok(false);
        }
        let mut next: Vec<_> = devices
            .iter()
            .filter(|known| known.id != id)
            .cloned()
            .collect();
        next.push(PairedDevice {
            id,
            paired_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        });
        store(&self.config.devices, &next)?;
        *devices = next;
        *invitation = None;
        Ok(true)
    }

    fn knows(&self, id: &EndpointId) -> bool {
        locked(&self.devices).iter().any(|known| known.id == *id)
    }

    async fn welcome(self: Arc<Self>, incoming: Incoming) -> Result<(), LinkError> {
        let failed = |error: &dyn std::fmt::Display| LinkError::new("The connection ended", error);
        let connection = incoming
            .accept()
            .map_err(|error| failed(&error))?
            .await
            .map_err(|error| failed(&error))?;
        if connection.alpn() != PROTOCOL {
            connection.close(REFUSED.into(), b"unknown protocol");
            return Ok(());
        }
        let id = connection.remote_id();
        let greeting = async {
            let (send, mut recv) = connection.accept_bi().await.ok()?;
            let bytes = recv.read_to_end(HELLO_LIMIT).await.ok()?;
            Some((send, serde_json::from_slice::<Hello>(&bytes).ok()?))
        };
        let admitted = match tokio::time::timeout(HELLO_PATIENCE, greeting).await {
            Ok(Some((send, hello))) => self.admit(id, &hello)?.then_some(send),
            _ => None,
        };
        let Some(mut send) = admitted else {
            connection.close(REFUSED.into(), b"not paired");
            return Ok(());
        };
        let key = connection.stable_id();
        locked(&self.connections).insert(key, connection.clone());
        if !self.knows(&id) {
            connection.close(REFUSED.into(), b"unpaired");
        }
        let _ = send.write_all(b"ok").await;
        let _ = send.finish();
        while let Ok((send, recv)) = connection.accept_bi().await {
            let shared = Arc::clone(&self);
            tokio::spawn(async move { shared.serve(send, recv).await });
        }
        locked(&self.connections).remove(&key);
        Ok(())
    }

    async fn serve(&self, mut send: SendStream, mut recv: RecvStream) {
        if let Err((status, error)) = self.pass(&mut send, &mut recv).await {
            let _ = send
                .write_all(&http::failure(status, &error.to_string()))
                .await;
        }
        let _ = send.finish();
        let _ = send.stopped().await;
    }

    async fn pass(
        &self,
        send: &mut SendStream,
        recv: &mut RecvStream,
    ) -> Result<(), (&'static str, LinkError)> {
        let bad = |error| ("400 Bad Request", error);
        let Some((head, rest)) = http::Head::read(recv).await.map_err(bad)? else {
            return Ok(());
        };
        if head.path() == PING {
            let _ = send
                .write_all(&http::answer("204 No Content", "text/plain", "", ""))
                .await;
            return Ok(());
        }
        if head.only_on_the_computer() {
            return Err((
                "403 Forbidden",
                LinkError::plain("This is only available on your computer."),
            ));
        }
        let local = format!("127.0.0.1:{}", self.config.port);
        let origin = format!("http://{local}");
        let mut set = vec![
            ("host", local.as_str()),
            ("x-nod-desktop-token", self.config.token.as_str()),
            ("x-nod-phone", "1"),
        ];
        if head.header("origin").is_some() {
            set.push(("origin", origin.as_str()));
        }
        let request = head.render(&["cookie", "authorization", "referer"], &set);
        let away = |error| {
            (
                "502 Bad Gateway",
                LinkError::new("Nod isn't answering on your computer", error),
            )
        };
        let mut server = TcpStream::connect(&local).await.map_err(away)?;
        let _ = server.set_nodelay(true);
        server.write_all(&request).await.map_err(away)?;
        server.write_all(&rest).await.map_err(away)?;
        let gone = send.stopped();
        let (mut from_server, mut to_server) = server.split();
        let mut body = recv.take(head.body - rest.len() as u64);
        let upload = async {
            if tokio::io::copy(&mut body, &mut to_server).await.is_ok() && body.limit() == 0 {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            _ = tokio::io::copy(&mut from_server, send) => {}
            _ = upload => {}
            _ = gone => {}
        }
        Ok(())
    }
}
