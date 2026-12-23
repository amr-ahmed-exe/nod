use crate::{
    CONNECT_PATIENCE, EndpointAddr, LinkError, PING, PROTOCOL, PairingCode, REFUSED,
    host::Hello,
    http::{self, Head},
    locked, random_secret, route, same_secret,
};
use iroh::{
    Endpoint, TransportAddr,
    endpoint::{Connection, ConnectionError},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::{
        Arc, Mutex as StdMutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    task::AbortHandle,
};

const WAKE_PATIENCE: Duration = Duration::from_secs(2);
const SETTLED: Duration = Duration::from_secs(5);
const COOKIE: &str = "nod_link";
const OPEN: &str = "/__link/open";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    pub address: EndpointAddr,
}

impl Computer {
    pub fn load(path: &Path) -> Result<Option<Self>, LinkError> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| {
                LinkError::new(
                    "The saved computer is damaged. Pair this device again",
                    error,
                )
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(LinkError::new("Could not read the saved computer", error)),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), LinkError> {
        let bytes = serde_json::to_vec(self)
            .map_err(|error| LinkError::new("Could not save the paired device", error))?;
        crate::save(path, &bytes)
    }
}

pub struct Device {
    endpoint: Endpoint,
    computer: Computer,
    current: Mutex<Option<Connection>>,
    refused: AtomicBool,
    nearby: Arc<StdMutex<BTreeSet<SocketAddr>>>,
    access: String,
    serving: OnceLock<AbortHandle>,
    port: u16,
    home: String,
}

impl Device {
    pub async fn pair(
        endpoint: &Endpoint,
        code: &PairingCode,
    ) -> Result<(Computer, Connection), LinkError> {
        let connection = connect(endpoint, &code.computer, Some(code.secret.clone())).await?;
        let mut address = EndpointAddr::new(code.computer.id);
        for relay in code.computer.relay_urls() {
            address = address.with_relay_url(relay.clone());
        }
        Ok((Computer { address }, connection))
    }

    pub async fn open(
        endpoint: Endpoint,
        computer: Computer,
        connection: Option<Connection>,
        home: String,
        usual_port: Option<u16>,
    ) -> Result<Arc<Self>, LinkError> {
        let unavailable =
            |error| LinkError::new("Could not prepare the connection on this device", error);
        let usual = match usual_port {
            Some(port) => TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await.ok(),
            None => None,
        };
        let listener = match usual {
            Some(listener) => listener,
            None => TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                .await
                .map_err(unavailable)?,
        };
        let port = listener.local_addr().map_err(unavailable)?.port();
        let device = Arc::new(Self {
            endpoint,
            computer,
            current: Mutex::new(connection),
            refused: AtomicBool::new(false),
            nearby: Arc::default(),
            access: random_secret(),
            serving: OnceLock::new(),
            port,
            home,
        });
        if let Some(connection) = device.current.lock().await.as_ref() {
            device.remember(connection);
        }
        let answering = Arc::clone(&device);
        let task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((browser, _)) => {
                        let device = Arc::clone(&answering);
                        tokio::spawn(async move { device.answer(browser).await });
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        });
        let _ = device.serving.set(task.abort_handle());
        Ok(device)
    }

    pub async fn close(&self) {
        if let Some(serving) = self.serving.get() {
            serving.abort();
        }
        if let Some(connection) = self.current.lock().await.take() {
            connection.close(0u32.into(), b"closed");
        }
    }

    #[cfg(test)]
    pub(crate) async fn connection_id(&self) -> Option<usize> {
        self.current
            .lock()
            .await
            .as_ref()
            .map(Connection::stable_id)
    }

    #[cfg(test)]
    pub(crate) async fn drop_connection(&self) {
        if let Some(connection) = self.current.lock().await.as_ref() {
            connection.close(0u32.into(), b"dropped");
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}{OPEN}?key={}", self.port, self.access)
    }

    pub fn owns(&self, url: &url::Url) -> bool {
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == Some(self.port)
    }

    pub fn was_refused(&self) -> bool {
        self.refused.load(Ordering::Relaxed)
    }

    pub async fn wake(&self) {
        self.endpoint.network_change().await;
        let Some(connection) = self.current.lock().await.clone() else {
            return;
        };
        if !answers(&connection).await {
            connection.close(0u32.into(), b"asleep");
        }
        let _ = self.connection().await;
    }

    pub async fn route(&self) -> Option<String> {
        route(self.current.lock().await.as_ref()?)
    }

    async fn connection(&self) -> Result<Connection, LinkError> {
        let mut current = self.current.lock().await;
        if let Some(connection) = current
            .as_ref()
            .filter(|connection| connection.close_reason().is_none())
        {
            return Ok(connection.clone());
        }
        *current = None;
        let mut address = self.computer.address.clone();
        for nearby in locked(&self.nearby).iter() {
            address = address.with_ip_addr(*nearby);
        }
        let result = connect(&self.endpoint, &address, None).await;
        self.refused.store(
            result.as_ref().is_err_and(LinkError::is_refused),
            Ordering::Relaxed,
        );
        let connection = result?;
        *current = Some(connection.clone());
        self.remember(&connection);
        Ok(connection)
    }

    fn remember(&self, connection: &Connection) {
        let connection = connection.clone();
        let nearby = Arc::clone(&self.nearby);
        tokio::spawn(async move {
            tokio::time::sleep(SETTLED).await;
            let found: BTreeSet<_> = connection
                .paths()
                .iter()
                .filter_map(|path| match path.remote_addr() {
                    TransportAddr::Ip(address) => Some(*address),
                    _ => None,
                })
                .collect();
            if !found.is_empty() {
                *locked(&nearby) = found;
            }
        });
    }

    async fn answer(&self, mut browser: TcpStream) {
        let _ = browser.set_nodelay(true);
        if let Some(reply) = self.forward(&mut browser).await {
            let _ = browser.write_all(&reply).await;
        }
        let _ = browser.shutdown().await;
    }

    async fn forward(&self, browser: &mut TcpStream) -> Option<Vec<u8>> {
        let (head, rest) = match Head::read(browser).await {
            Ok(request) => request?,
            Err(error) => return Some(http::failure("400 Bad Request", &error.to_string())),
        };
        if head.header("host") != Some(&format!("127.0.0.1:{}", self.port)) {
            return Some(http::failure(
                "403 Forbidden",
                "This address isn't allowed.",
            ));
        }
        if head.path() == OPEN {
            return Some(self.enter(&head));
        }
        if !head
            .cookie(COOKIE)
            .is_some_and(|value| same_secret(value, &self.access))
        {
            return Some(http::failure(
                "403 Forbidden",
                "Open Nod from the app on this device.",
            ));
        }
        match self.relay(browser, &head, &rest).await {
            Ok(()) => None,
            Err(error) if wants_page(&head) => Some(self.unreachable(&head, &error)),
            Err(error) => Some(http::failure("502 Bad Gateway", &error.to_string())),
        }
    }

    fn enter(&self, head: &Head) -> Vec<u8> {
        let offered = head
            .target
            .split_once("?key=")
            .map(|(_, key)| key)
            .unwrap_or_default();
        if !same_secret(offered, &self.access) {
            return http::failure("403 Forbidden", "Open Nod from the app on this device.");
        }
        let extra = format!(
            "set-cookie: {COOKIE}={}; HttpOnly; SameSite=Strict; Path=/\r\nreferrer-policy: no-referrer\r\ncontent-security-policy: default-src 'none'\r\n",
            self.access
        );
        http::answer(
            "200 OK",
            "text/html; charset=utf-8",
            &extra,
            "<!doctype html><meta name=\"color-scheme\" content=\"light dark\"><meta http-equiv=\"refresh\" content=\"0;url=/\"><title>Nod</title>",
        )
    }

    fn unreachable(&self, head: &Head, error: &LinkError) -> Vec<u8> {
        let arabic = head
            .header("accept-language")
            .is_some_and(|languages| languages.trim_start().starts_with("ar"));
        let texts: serde_json::Value =
            serde_json::from_str(include_str!("unreachable.json")).unwrap_or_default();
        let mut page = include_str!("unreachable.html").to_string();
        for (slot, text) in texts[if arabic { "ar" } else { "en" }]
            .as_object()
            .into_iter()
            .flatten()
        {
            page = page.replace(
                &format!("{{{{{slot}}}}}"),
                text.as_str().unwrap_or_default(),
            );
        }
        let page = page
            .replace("{{reason}}", &escaped(&error.to_string()))
            .replace("{{home}}", &escaped(&self.home));
        http::answer(
            "502 Bad Gateway",
            "text/html; charset=utf-8",
            "content-security-policy: default-src 'none'; style-src 'unsafe-inline'\r\n",
            &page,
        )
    }

    async fn relay(
        &self,
        browser: &mut TcpStream,
        head: &Head,
        rest: &[u8],
    ) -> Result<(), LinkError> {
        let mut connection = self.connection().await?;
        let (mut send, mut recv) = match connection.open_bi().await {
            Ok(streams) => streams,
            Err(_) => {
                connection = self.connection().await?;
                connection.open_bi().await.map_err(explain)?
            }
        };
        let lost = |error: &dyn std::fmt::Display| match connection.close_reason() {
            Some(reason) => {
                let reason = explain(reason);
                if reason.is_refused() {
                    self.refused.store(true, Ordering::Relaxed);
                }
                reason
            }
            None => LinkError::new("The connection to your computer was lost", error),
        };
        let length = head.body.to_string();
        let set = if head.body > 0 {
            vec![("content-length", length.as_str())]
        } else {
            Vec::new()
        };
        send.write_all(&head.render(&["cookie"], &set))
            .await
            .map_err(|error| lost(&error))?;
        send.write_all(rest).await.map_err(|error| lost(&error))?;
        let (from_browser, mut to_browser) = browser.split();
        let left = head.body - rest.len() as u64;
        let upload = async {
            let mut body = from_browser.take(left);
            let complete = tokio::io::copy(&mut body, &mut send).await.is_ok() && body.limit() == 0;
            if complete {
                let mut end = [0u8; 1];
                let _ = body.into_inner().read(&mut end).await;
            }
        };
        let download = async {
            let mut chunk = vec![0u8; 64 * 1024];
            let mut started = false;
            loop {
                match recv.read(&mut chunk).await {
                    Ok(Some(count)) => {
                        started = true;
                        if to_browser.write_all(&chunk[..count]).await.is_err() {
                            return Ok(());
                        }
                    }
                    Ok(None) => return Ok(()),
                    Err(_) if started => return Ok(()),
                    Err(error) => return Err(lost(&error)),
                }
            }
        };
        tokio::select! {
            result = download => result,
            _ = upload => Ok(()),
        }
    }
}

async fn connect(
    endpoint: &Endpoint,
    address: &EndpointAddr,
    code: Option<String>,
) -> Result<Connection, LinkError> {
    let pairing = code.is_some();
    let attempt = async {
        let connection = endpoint
            .connect(address.clone(), PROTOCOL)
            .await
            .map_err(|error| LinkError::new("Could not reach your computer", error))?;
        let hello = serde_json::to_vec(&Hello { code })
            .map_err(|error| LinkError::new("Could not greet your computer", error))?;
        let greeting = async {
            let (mut send, mut recv) = connection.open_bi().await.ok()?;
            send.write_all(&hello).await.ok()?;
            send.finish().ok()?;
            recv.read_to_end(2).await.ok()
        };
        if greeting.await.as_deref() == Some(b"ok") {
            return Ok(connection);
        }
        let reason = explain(connection.closed().await);
        Err(if pairing && reason.is_refused() {
            LinkError::refused(
                "Your computer didn't accept this code. It may be used or expired. Make a new one.",
            )
        } else {
            reason
        })
    };
    tokio::time::timeout(CONNECT_PATIENCE, attempt)
        .await
        .unwrap_or_else(|_| {
            Err(LinkError::plain(
                "Your computer didn't answer. Check that it's on, connected to the internet and running Nod.",
            ))
        })
}

async fn answers(connection: &Connection) -> bool {
    let question = async {
        let (mut send, mut recv) = connection.open_bi().await.ok()?;
        send.write_all(format!("GET {PING} HTTP/1.1\r\n\r\n").as_bytes())
            .await
            .ok()?;
        recv.read(&mut [0u8; 8]).await.ok()?
    };
    tokio::time::timeout(WAKE_PATIENCE, question)
        .await
        .is_ok_and(|answer| answer.is_some())
}

fn wants_page(head: &Head) -> bool {
    head.method == "GET"
        && match head.header("sec-fetch-dest") {
            Some(destination) => destination == "document",
            None => head
                .header("accept")
                .is_some_and(|kinds| kinds.starts_with("text/html")),
        }
}

fn explain(error: ConnectionError) -> LinkError {
    match error {
        ConnectionError::ApplicationClosed(closed) if closed.error_code == REFUSED.into() => {
            LinkError::refused(
                "This device isn't paired with your computer anymore. Pair it again.",
            )
        }
        other => LinkError::new("The connection to your computer was lost", other),
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
