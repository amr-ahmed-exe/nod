use crate::{
    Computer, Device, Endpoint, Host, HostConfig, PROTOCOL, PairingCode, SecretKey, random_secret,
};
use iroh::{RelayMode, endpoint::presets};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};

async fn local_endpoint() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .relay_mode(RelayMode::Disabled)
        .alpns(vec![PROTOCOL.to_vec()])
        .bind()
        .await
        .unwrap()
}

fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("nod-link-{}", random_secret()))
}

async fn nod() -> (u16, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (seen, requests) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let count = stream.read(&mut chunk).await.unwrap();
                    request.extend_from_slice(&chunk[..count]);
                    let text = String::from_utf8_lossy(&request).to_string();
                    let body = text.split_once("\r\n\r\n").map(|(_, body)| body.len());
                    let length = text
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .map_or(0, |value| value.parse::<usize>().unwrap());
                    if body == Some(length) || count == 0 {
                        break;
                    }
                }
                let text = String::from_utf8(request).unwrap();
                let events = text.starts_with("GET /api/events ");
                seen.send(text).unwrap();
                if events {
                    stream
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\ndata: 1\n\n")
                        .await
                        .unwrap();
                    let closed = stream.read(&mut chunk).await;
                    seen.send(format!(
                        "events closed {}",
                        matches!(closed, Ok(0) | Err(_))
                    ))
                    .unwrap();
                } else {
                    stream
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi")
                        .await
                        .unwrap();
                }
            });
        }
    });
    (port, requests)
}

struct Pair {
    host: Host,
    code: PairingCode,
    requests: mpsc::UnboundedReceiver<String>,
    devices: PathBuf,
}

async fn computer() -> Pair {
    let (port, requests) = nod().await;
    let devices = scratch();
    let host = Host::start(
        local_endpoint().await,
        HostConfig {
            port,
            token: "owner-key".to_string(),
            devices: devices.clone(),
        },
    )
    .unwrap();
    let code = host.invite(Duration::from_secs(60));
    Pair {
        host,
        code,
        requests,
        devices,
    }
}

async fn open(endpoint: &Endpoint, code: &PairingCode) -> Arc<Device> {
    let (_, connection) = Device::pair(endpoint, code).await.unwrap();
    Device::open(
        endpoint.clone(),
        Computer {
            address: code.computer.clone(),
        },
        Some(connection),
        "app://home".to_string(),
        None,
    )
    .await
    .unwrap()
}

async fn send(device: &Device, request: &str) -> String {
    let address = url::Url::parse(&device.address()).unwrap();
    let port = address.port().unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = request.replace("HOST", &format!("127.0.0.1:{port}"));
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    answer
}

async fn cookie(device: &Device) -> String {
    let address = url::Url::parse(&device.address()).unwrap();
    let opened = send(
        device,
        &format!(
            "GET {}?{} HTTP/1.1\r\nhost: HOST\r\n\r\n",
            address.path(),
            address.query().unwrap()
        ),
    )
    .await;
    assert!(opened.starts_with("HTTP/1.1 200"), "{opened}");
    opened
        .lines()
        .find_map(|line| line.strip_prefix("set-cookie: "))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paired_device_reaches_nod_and_never_sees_the_owner_key() {
    let mut pair = computer().await;
    let device = open(&local_endpoint().await, &pair.code).await;
    let cookie = cookie(&device).await;
    let answer = send(
        &device,
        &format!("POST /api/messages HTTP/1.1\r\nhost: HOST\r\norigin: http://HOST\r\ncookie: {cookie}\r\nx-nod-desktop-token: forged\r\ncontent-length: 5\r\n\r\nhello"),
    )
    .await;
    assert!(answer.ends_with("\r\n\r\nhi"), "{answer}");
    assert!(!answer.contains("owner-key"));
    let seen = pair.requests.recv().await.unwrap();
    assert!(seen.contains("x-nod-desktop-token: owner-key\r\n"));
    assert!(!seen.contains("forged") && !seen.contains("nod_link"));
    assert!(seen.ends_with("\r\n\r\nhello"), "{seen}");
    let (_, port) = seen
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .unwrap()
        .split_once(':')
        .unwrap();
    assert!(seen.contains(&format!("origin: http://127.0.0.1:{port}\r\n")));
    std::fs::remove_file(pair.devices).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn other_apps_on_the_phone_and_computer_only_pages_are_refused() {
    let mut pair = computer().await;
    let device = open(&local_endpoint().await, &pair.code).await;
    let cookie = cookie(&device).await;
    for request in [
        "GET /api/state HTTP/1.1\r\nhost: HOST\r\n\r\n".to_string(),
        "GET /api/state HTTP/1.1\r\nhost: HOST\r\ncookie: nod_link=wrong\r\n\r\n".to_string(),
        "GET /__link/open?key=wrong HTTP/1.1\r\nhost: HOST\r\n\r\n".to_string(),
        format!("GET /api/state HTTP/1.1\r\nhost: evil.example\r\ncookie: {cookie}\r\n\r\n"),
        format!("GET /api/vault HTTP/1.1\r\nhost: HOST\r\ncookie: {cookie}\r\n\r\n"),
    ] {
        let answer = send(&device, &request).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{request} {answer}");
    }
    assert!(pair.requests.try_recv().is_err());
    std::fs::remove_file(pair.devices).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_works_once_and_expired_or_guessed_codes_do_not() {
    let pair = computer().await;
    let first = local_endpoint().await;
    Device::pair(&first, &pair.code).await.unwrap();
    let second = local_endpoint().await;
    assert!(
        Device::pair(&second, &pair.code)
            .await
            .unwrap_err()
            .is_refused()
    );
    let expired = pair.host.invite(Duration::ZERO);
    assert!(
        Device::pair(&second, &expired)
            .await
            .unwrap_err()
            .is_refused()
    );
    let good = pair.host.invite(Duration::from_secs(60));
    for _ in 0..5 {
        let guess = PairingCode {
            secret: random_secret(),
            ..good.clone()
        };
        assert!(Device::pair(&second, &guess).await.is_err());
    }
    assert!(Device::pair(&second, &good).await.is_err());
    assert_eq!(pair.host.devices().len(), 1);
    assert_eq!(pair.host.devices()[0].id, first.id());
    std::fs::remove_file(pair.devices).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forgotten_device_is_cut_off_and_told_why() {
    let pair = computer().await;
    let endpoint = local_endpoint().await;
    let device = open(&endpoint, &pair.code).await;
    let cookie = cookie(&device).await;
    let page = format!(
        "GET / HTTP/1.1\r\nhost: HOST\r\nsec-fetch-dest: document\r\ncookie: {cookie}\r\n\r\n"
    );
    assert!(send(&device, &page).await.starts_with("HTTP/1.1 200"));
    pair.host.forget(&endpoint.id()).unwrap();
    let mut answer = String::new();
    for _ in 0..50 {
        answer = send(&device, &page).await;
        if answer.starts_with("HTTP/1.1 502") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        answer.contains("paired with your computer anymore"),
        "{answer}"
    );
    assert!(device.was_refused());
    assert!(std::fs::read_to_string(&pair.devices).unwrap().trim() == "[]");
    std::fs::remove_file(pair.devices).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_returns_after_the_connection_drops_without_a_new_code() {
    let pair = computer().await;
    let endpoint = local_endpoint().await;
    let device = open(&endpoint, &pair.code).await;
    let cookie = cookie(&device).await;
    let request = format!("GET / HTTP/1.1\r\nhost: HOST\r\ncookie: {cookie}\r\n\r\n");
    assert!(send(&device, &request).await.ends_with("hi"));
    let before = device.connection_id().await;
    device.wake().await;
    assert_eq!(device.connection_id().await, before);
    device.drop_connection().await;
    device.wake().await;
    assert_ne!(device.connection_id().await, before);
    device.drop_connection().await;
    assert!(send(&device, &request).await.ends_with("hi"));
    std::fs::remove_file(pair.devices).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn live_updates_arrive_at_once_and_end_with_the_page() {
    let mut pair = computer().await;
    let device = open(&local_endpoint().await, &pair.code).await;
    let cookie = cookie(&device).await;
    let address = url::Url::parse(&device.address()).unwrap();
    let port = address.port().unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream
        .write_all(
            format!(
                "GET /api/events HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\ncookie: {cookie}\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let mut received = String::new();
    let mut chunk = [0u8; 1024];
    while !received.ends_with("data: 1\n\n") {
        let count = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .unwrap()
            .unwrap();
        received.push_str(std::str::from_utf8(&chunk[..count]).unwrap());
    }
    drop(stream);
    pair.requests.recv().await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), pair.requests.recv())
        .await
        .unwrap();
    assert_eq!(ended.as_deref(), Some("events closed true"));
    std::fs::remove_file(pair.devices).unwrap();
}
