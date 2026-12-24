use nod_link::{Computer, Connection, Device, Endpoint, PairingCode, Problem};
use serde::Serialize;
use std::{
    error::Error,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};
use tauri::{
    AppHandle, Manager, RunEvent, State, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    webview::PageLoadEvent,
};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::{Mutex, OnceCell};

#[cfg(any(windows, target_os = "android"))]
const HOME: &str = "http://tauri.localhost/index.html?settings";
#[cfg(not(any(windows, target_os = "android")))]
const HOME: &str = "tauri://localhost/index.html?settings";

const ANSWER_PATIENCE: Duration = Duration::from_secs(10);
const ANSWER_LIMIT: usize = 4096;
const RELEASE_PATIENCE: Duration = Duration::from_secs(4);

#[derive(Default)]
struct Link {
    endpoint: OnceCell<Endpoint>,
    device: Mutex<Option<Arc<Device>>>,
    server: StdMutex<Option<Url>>,
}

#[derive(Serialize)]
struct Saved {
    kind: &'static str,
    address: Option<String>,
}

#[derive(Serialize)]
struct Failure {
    code: &'static str,
    detail: String,
}

impl Failure {
    fn computer(detail: impl ToString) -> Self {
        Self {
            code: "computer",
            detail: detail.to_string(),
        }
    }

    fn app(detail: impl ToString) -> Self {
        Self {
            code: "",
            detail: detail.to_string(),
        }
    }
}

impl From<Problem> for Failure {
    fn from(problem: Problem) -> Self {
        Self {
            code: problem.code(),
            detail: String::new(),
        }
    }
}

impl Link {
    fn server(&self) -> Option<Url> {
        self.server
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    fn set_server(&self, server: Option<Url>) {
        *self
            .server
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = server;
    }

    async fn endpoint(&self, app: &AppHandle) -> Result<Endpoint, String> {
        self.endpoint
            .get_or_try_init(|| async {
                let key = nod_link::load_key(&folder(app)?.join("device.key"))
                    .map_err(|error| error.to_string())?;
                nod_link::endpoint(key)
                    .await
                    .map_err(|error| error.to_string())
            })
            .await
            .cloned()
    }
}

fn folder(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|error| format!("Could not find this app's storage: {error}"))
}

fn computer_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(folder(app)?.join("computer.json"))
}

async fn show(
    app: &AppHandle,
    endpoint: Endpoint,
    computer: Computer,
    connection: Option<Connection>,
) -> Result<Arc<Device>, String> {
    let file = folder(app)?.join("port");
    let usual = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| text.trim().parse().ok());
    let device = Device::open(endpoint, computer, connection, HOME.to_string(), usual)
        .await
        .map_err(|error| error.to_string())?;
    if usual != Some(device.port()) {
        let _ = std::fs::write(&file, device.port().to_string());
    }
    Ok(device)
}

fn server_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(folder(app)?.join("server"))
}

fn remove(file: &Path, what: &str) -> Result<(), Failure> {
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::app(format!(
            "Could not remove the saved {what}: {error}"
        ))),
        _ => Ok(()),
    }
}

fn saved_server(app: &AppHandle) -> Option<Url> {
    let text = std::fs::read_to_string(server_file(app).ok()?).ok()?;
    nod_link::server_address(&text).ok()
}

#[allow(deprecated)]
fn trusted_certificates() -> Result<rustls::ClientConfig, rustls::Error> {
    Ok(rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    })
    .with_no_client_auth())
}

fn unanswered(error: reqwest::Error) -> Failure {
    let error = error.without_url();
    let mut detail = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        detail = format!("{detail}: {next}");
        cause = next.source();
    }
    let code = if detail.contains("certificate") {
        "server.certificate"
    } else {
        "server.unreachable"
    };
    Failure { code, detail }
}

fn client(patience: Duration) -> Result<reqwest::Client, Failure> {
    reqwest::Client::builder()
        .tls_backend_preconfigured(trusted_certificates().map_err(Failure::app)?)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(patience)
        .build()
        .map_err(unanswered)
}

async fn check(server: &Url) -> Result<(), Failure> {
    let client = client(ANSWER_PATIENCE)?;
    let health = server.join("api/health").map_err(Failure::app)?;
    let mut answer = client.get(health).send().await.map_err(unanswered)?;
    let status = answer.status().as_u16();
    let mut body = Vec::new();
    while body.len() <= ANSWER_LIMIT
        && let Some(chunk) = answer.chunk().await.map_err(unanswered)?
    {
        body.extend_from_slice(&chunk);
    }
    nod_link::answers_as_nod(status, &String::from_utf8_lossy(&body)).map_err(|problem| Failure {
        code: problem.code(),
        detail: format!("HTTP {status}"),
    })
}

async fn redirected(client: &reqwest::Client, address: &str) -> Result<Option<String>, Failure> {
    let answer = client.head(address).send().await.map_err(unanswered)?;
    let status = answer.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    answer
        .headers()
        .get(reqwest::header::LOCATION)
        .filter(|_| status.is_redirection())
        .and_then(|value| value.to_str().ok())
        .map(|value| Some(value.to_string()))
        .ok_or_else(|| Failure::app(format!("GitHub answered HTTP {status}.")))
}

#[cfg(target_os = "android")]
fn drop_site_data(env: &mut jni::JNIEnv) -> jni::errors::Result<()> {
    use jni::objects::{JObject, JValue};

    let cookies = env
        .call_static_method(
            "android/webkit/CookieManager",
            "getInstance",
            "()Landroid/webkit/CookieManager;",
            &[],
        )?
        .l()?;
    env.call_method(
        &cookies,
        "removeAllCookies",
        "(Landroid/webkit/ValueCallback;)V",
        &[JValue::Object(&JObject::null())],
    )?;
    env.call_method(&cookies, "flush", "()V", &[])?;
    let storage = env
        .call_static_method(
            "android/webkit/WebStorage",
            "getInstance",
            "()Landroid/webkit/WebStorage;",
            &[],
        )?
        .l()?;
    env.call_method(&storage, "deleteAllData", "()V", &[])?;
    Ok(())
}

async fn sign_out(window: &WebviewWindow) -> Result<(), Failure> {
    let failed =
        |error: String| Failure::app(format!("Could not clear the saved sign-in: {error}"));
    window
        .clear_all_browsing_data()
        .map_err(|error| failed(error.to_string()))?;
    #[cfg(target_os = "android")]
    {
        let (done, cleared) = tokio::sync::oneshot::channel();
        window
            .with_webview(move |webview| {
                webview.jni_handle().exec(move |env, _, _| {
                    let result = drop_site_data(env);
                    if result.is_err() {
                        let _ = env.exception_clear();
                    }
                    let _ = done.send(result.map_err(|error| error.to_string()));
                });
            })
            .map_err(|error| failed(error.to_string()))?;
        cleared
            .await
            .map_err(|error| failed(error.to_string()))?
            .map_err(failed)?;
    }
    Ok(())
}

fn leave_if_unanswered(window: WebviewWindow, shown: &Url) {
    let Some(server) = window.state::<Link>().server() else {
        return;
    };
    if shown.origin() != server.origin() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        if check(&server).await.is_ok() {
            return;
        }
        let still_there = window
            .url()
            .is_ok_and(|url| url.origin() == server.origin());
        if let Ok(mut start) = HOME.parse::<Url>()
            && still_there
        {
            start.set_query(None);
            let _ = window.navigate(start);
        }
    });
}

#[derive(Serialize)]
struct Update {
    version: String,
    page: String,
}

#[tauri::command]
async fn newer(app: AppHandle) -> Result<Option<Update>, Failure> {
    if app.config().identifier.ends_with(".preview") {
        return Ok(None);
    }
    let client = client(RELEASE_PATIENCE)?;
    let installed = app.package_info().version.to_string();
    let Some(found) = redirected(&client, nod_link::LATEST_APP)
        .await?
        .and_then(|latest| nod_link::newer_app(&latest, &installed))
    else {
        return Ok(None);
    };
    Ok(redirected(&client, &found.file).await?.map(|_| Update {
        version: found.version,
        page: found.page,
    }))
}

#[tauri::command]
fn saved(app: AppHandle, link: State<'_, Link>) -> Result<Option<Saved>, Failure> {
    if let Some(server) = link.server() {
        return Ok(Some(Saved {
            kind: "server",
            address: Some(server.origin().ascii_serialization()),
        }));
    }
    let computer =
        Computer::load(&computer_file(&app).map_err(Failure::app)?).map_err(Failure::computer)?;
    Ok(computer.map(|_| Saved {
        kind: "computer",
        address: None,
    }))
}

#[tauri::command]
async fn connect(
    app: AppHandle,
    window: WebviewWindow,
    link: State<'_, Link>,
    address: String,
) -> Result<String, Failure> {
    let server = nod_link::server_address(&address)?;
    check(&server).await?;
    let mut current = link.device.lock().await;
    if link
        .server()
        .is_some_and(|previous| previous.origin() != server.origin())
    {
        sign_out(&window).await?;
    }
    let file = server_file(&app).map_err(Failure::app)?;
    std::fs::create_dir_all(folder(&app).map_err(Failure::app)?)
        .and_then(|()| std::fs::write(&file, server.as_str()))
        .map_err(|error| Failure::app(format!("Could not save the server address: {error}")))?;
    remove(&computer_file(&app).map_err(Failure::app)?, "computer")?;
    if let Some(previous) = current.take() {
        previous.close().await;
    }
    link.set_server(Some(server.clone()));
    Ok(server.to_string())
}

#[tauri::command]
async fn pair(app: AppHandle, link: State<'_, Link>, code: String) -> Result<String, Failure> {
    let code = PairingCode::parse(&code).map_err(Failure::computer)?;
    let mut current = link.device.lock().await;
    let endpoint = link.endpoint(&app).await.map_err(Failure::computer)?;
    let (computer, connection) = Device::pair(&endpoint, &code)
        .await
        .map_err(Failure::computer)?;
    computer
        .save(&computer_file(&app).map_err(Failure::app)?)
        .map_err(Failure::computer)?;
    remove(&server_file(&app).map_err(Failure::app)?, "server")?;
    link.set_server(None);
    if let Some(previous) = current.take() {
        previous.close().await;
    }
    let device = show(&app, endpoint, computer, Some(connection))
        .await
        .map_err(Failure::computer)?;
    let address = device.address();
    *current = Some(device);
    Ok(address)
}

#[tauri::command]
async fn open(app: AppHandle, link: State<'_, Link>) -> Result<String, Failure> {
    if let Some(server) = link.server() {
        check(&server).await?;
        return Ok(server.to_string());
    }
    let mut current = link.device.lock().await;
    if let Some(device) = current.as_ref() {
        return Ok(device.address());
    }
    let computer = Computer::load(&computer_file(&app).map_err(Failure::app)?)
        .map_err(Failure::computer)?
        .ok_or_else(|| Failure::app("Pair this device with your computer first."))?;
    let endpoint = link.endpoint(&app).await.map_err(Failure::computer)?;
    let device = show(&app, endpoint, computer, None)
        .await
        .map_err(Failure::computer)?;
    let address = device.address();
    *current = Some(device);
    Ok(address)
}

#[tauri::command]
async fn forget(
    app: AppHandle,
    window: WebviewWindow,
    link: State<'_, Link>,
) -> Result<(), Failure> {
    let mut current = link.device.lock().await;
    remove(&computer_file(&app).map_err(Failure::app)?, "computer")?;
    remove(&server_file(&app).map_err(Failure::app)?, "server")?;
    link.set_server(None);
    if let Some(device) = current.take() {
        device.close().await;
    }
    sign_out(&window).await
}

fn may_open(app: &AppHandle, url: &Url) -> bool {
    if nod_link::stays_in_app(url, app.state::<Link>().server().as_ref()) {
        return true;
    }
    if matches!(url.scheme(), "https" | "http" | "mailto" | "tel") {
        let app = app.clone();
        let url = url.to_string();
        std::thread::spawn(move || {
            let _ = app.opener().open_url(url, None::<&str>);
        });
    }
    false
}

#[cfg(mobile)]
fn returned(event: &RunEvent) -> bool {
    matches!(
        event,
        RunEvent::WindowEvent {
            event: tauri::WindowEvent::Resumed,
            ..
        }
    )
}

#[cfg(not(mobile))]
fn returned(event: &RunEvent) -> bool {
    matches!(event, RunEvent::Resumed)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_opener::init());
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_barcode_scanner::init());
    builder
        .manage(Link::default())
        .invoke_handler(tauri::generate_handler![
            saved, connect, pair, open, forget, newer
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            app.state::<Link>().set_server(saved_server(&handle));
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .initialization_script(include_str!("links.js"))
                .on_navigation(move |url| may_open(&handle, url))
                .on_page_load(|window, page| {
                    if matches!(page.event(), PageLoadEvent::Finished) {
                        leave_if_unanswered(window, page.url());
                    }
                });
            #[cfg(desktop)]
            let window = window.title("Nod").inner_size(412.0, 860.0);
            window.build()?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("could not start Nod")
        .run(|app, event| {
            if returned(&event) {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let device = app.state::<Link>().device.lock().await.clone();
                    if let Some(device) = device {
                        device.wake().await;
                    }
                });
            }
        });
}
