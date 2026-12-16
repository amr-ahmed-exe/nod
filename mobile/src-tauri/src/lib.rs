use nod_link::{Computer, Connection, Device, Endpoint, PairingCode};
use std::{path::PathBuf, sync::Arc};
use tauri::{
    AppHandle, Manager, RunEvent, State, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::{Mutex, OnceCell};

#[cfg(any(windows, target_os = "android"))]
const HOME: &str = "http://tauri.localhost/index.html?settings";
#[cfg(not(any(windows, target_os = "android")))]
const HOME: &str = "tauri://localhost/index.html?settings";

#[derive(Default)]
struct Link {
    endpoint: OnceCell<Endpoint>,
    device: Mutex<Option<Arc<Device>>>,
}

impl Link {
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

#[tauri::command]
fn saved(app: AppHandle) -> Result<bool, String> {
    Computer::load(&computer_file(&app)?)
        .map(|computer| computer.is_some())
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn pair(app: AppHandle, link: State<'_, Link>, code: String) -> Result<String, String> {
    let code = PairingCode::parse(&code).map_err(|error| error.to_string())?;
    let mut current = link.device.lock().await;
    let endpoint = link.endpoint(&app).await?;
    let (computer, connection) = Device::pair(&endpoint, &code)
        .await
        .map_err(|error| error.to_string())?;
    computer
        .save(&computer_file(&app)?)
        .map_err(|error| error.to_string())?;
    if let Some(previous) = current.take() {
        previous.close().await;
    }
    let device = show(&app, endpoint, computer, Some(connection)).await?;
    let address = device.address();
    *current = Some(device);
    Ok(address)
}

#[tauri::command]
async fn open(app: AppHandle, link: State<'_, Link>) -> Result<String, String> {
    let mut current = link.device.lock().await;
    if let Some(device) = current.as_ref() {
        return Ok(device.address());
    }
    let computer = Computer::load(&computer_file(&app)?)
        .map_err(|error| error.to_string())?
        .ok_or("Pair this device with your computer first.")?;
    let endpoint = link.endpoint(&app).await?;
    let device = show(&app, endpoint, computer, None).await?;
    let address = device.address();
    *current = Some(device);
    Ok(address)
}

#[tauri::command]
async fn forget(app: AppHandle, link: State<'_, Link>) -> Result<(), String> {
    let mut current = link.device.lock().await;
    match std::fs::remove_file(computer_file(&app)?) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("Could not remove the saved computer: {error}"));
        }
        _ => {}
    }
    if let Some(device) = current.take() {
        device.close().await;
    }
    Ok(())
}

fn may_open(app: &AppHandle, url: &Url) -> bool {
    let app_page = url.scheme() == "tauri"
        || (matches!(url.scheme(), "http" | "https")
            && url.host_str() == Some("tauri.localhost")
            && url.port().is_none());
    let nod_page = url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
    if app_page || nod_page || url.as_str() == "about:srcdoc" || url.as_str() == "about:blank" {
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
        .invoke_handler(tauri::generate_handler![saved, pair, open, forget])
        .setup(|app| {
            let handle = app.handle().clone();
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .initialization_script(include_str!("links.js"))
                .on_navigation(move |url| may_open(&handle, url));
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
