#![cfg_attr(
    all(not(debug_assertions), feature = "desktop"),
    windows_subsystem = "windows"
)]
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]

mod api;
#[cfg(any(feature = "desktop", test))]
mod backup;
mod chatgpt;
mod claude_cli;
mod database;
mod db;
mod images;
mod llm;
mod model_facts;
mod model_stream;
mod multipart;
mod opencode;
#[cfg(feature = "desktop")]
mod phone;
mod prices;
mod rate_gate;
mod realtime_speech;
#[allow(clippy::result_large_err)]
mod runtime;
mod server;
mod sign_in_page;
mod speech;
mod speech_local;
#[cfg(test)]
mod test_alloc;
#[cfg(feature = "desktop")]
mod tray;
#[cfg(feature = "desktop")]
mod updater;
mod util;

use std::sync::Arc;
use std::time::Duration;

struct CliOptions {
    headless: bool,
    host: String,
    port: u16,
}

fn parse_cli_options() -> Result<CliOptions, String> {
    let mut headless = !cfg!(feature = "desktop") || std::env::var_os("NOD_HEADLESS").is_some();
    let mut host = std::env::var("NOD_HOST")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let port_value = if cfg!(feature = "desktop") {
        std::env::var("NOD_PORT").ok()
    } else {
        std::env::var("PORT")
            .ok()
            .or_else(|| std::env::var("NOD_PORT").ok())
    };
    let mut port: u16 = port_value.and_then(|v| v.trim().parse().ok()).unwrap_or(0);

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--headless" {
            headless = true;
        } else if arg == "--quit" {
            if !quit_running_nod() {
                eprintln!("Nod could not find its running desktop window.");
                std::process::exit(1);
            }
            std::process::exit(0);
        } else if arg == "--uninstall" {
            if let Err(error) = runtime::chrome::remove_host_registration() {
                eprintln!("{error}");
            }
            let live = Arc::new(server::Live::new());
            let runtime = runtime::RuntimeManager::new(live);
            if let Err(error) = runtime.remove_private_computer() {
                eprintln!("{}", error.message);
                std::process::exit(1);
            }
            std::process::exit(0);
        } else if arg == "--rotate-vault-key" {
            match rotate_vault_key() {
                Ok(records) => {
                    println!(
                        "Re-sealed the saved secrets in {records} records with the new key. Set NOD_VAULT_KEY to the new key before the next start."
                    );
                    std::process::exit(0);
                }
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
        } else if arg == "--prepare-database" {
            let url = crate::database::start()?;
            println!("{url}");
            std::process::exit(0);
        } else if arg == "--version" || arg == "-V" {
            println!("nod {}", env!("NOD_DESKTOP_VERSION"));
            std::process::exit(0);
        } else if arg == "--help" || arg == "-h" {
            println!("Usage: nod [--headless] [--host <addr>] [--port <port>]");
            std::process::exit(0);
        } else if let Some(val) = arg.strip_prefix("--host=") {
            host = val.to_string();
        } else if arg == "--host" {
            host = args
                .next()
                .ok_or_else(|| "Missing value after --host".to_string())?;
        } else if let Some(val) = arg.strip_prefix("--port=") {
            port = val
                .parse()
                .map_err(|_| format!("Invalid port value: {val}"))?;
        } else if arg == "--port" {
            let val = args
                .next()
                .ok_or_else(|| "Missing value after --port".to_string())?;
            port = val
                .parse()
                .map_err(|_| format!("Invalid port value: {val}"))?;
        }
    }

    if headless && port == 0 {
        port = 3000;
    }
    #[cfg(target_os = "linux")]
    if !headless
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
    {
        headless = true;
        if port == 0 {
            port = 3000;
        }
    }

    Ok(CliOptions {
        headless,
        host,
        port,
    })
}

fn rotate_vault_key() -> Result<usize, String> {
    let variable = |name: &str, meaning: &str| {
        std::env::var(name).map_err(|_| format!("Set {name} to {meaning}, then run this again."))
    };
    let old = variable(api::vault_key::KEY_VARIABLE, "the key now in use")?;
    let new = variable(api::vault_key::NEW_KEY_VARIABLE, "the new key")?;
    let store =
        db::Store::open().map_err(|error| format!("Could not open local storage: {error}"))?;
    api::vault_key::rotate(&store, &old, &new)
}

fn quit_running_nod() -> bool {
    #[cfg(all(windows, feature = "desktop"))]
    {
        tray::request_quit()
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    {
        false
    }
}

fn run_headless(opts: &CliOptions) -> Result<(), Box<dyn std::error::Error>> {
    let server = server::LocalServer::start_bound(&opts.host, opts.port)?;
    server.runtime.warmup();
    server.start_scheduler();
    println!("Nod listening on {}", server.origin);
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Some(origin) = runtime::chrome::host::origin_argument() {
        std::process::exit(runtime::chrome::host::run(&origin));
    }
    let opts = parse_cli_options().map_err(std::io::Error::other)?;
    rate_gate::start_clock();
    #[cfg(feature = "desktop")]
    if !opts.headless {
        return desktop_app::run_desktop(&opts).inspect_err(|error| {
            desktop_app::show_startup_error(&error.to_string());
        });
    }
    let _ = Arc::strong_count(&Arc::new(opts.port));
    run_headless(&opts)
}

#[cfg(feature = "desktop")]
mod desktop_app {
    use super::{CliOptions, api, backup, db, runtime, server, tray, updater};
    use crate::runtime::windows;
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;
    use tao::{
        dpi::LogicalSize,
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoopBuilder},
        window::{ResizeDirection, WindowBuilder},
    };
    use wry::{PermissionKind, PermissionResponse, WebViewBuilder};

    #[derive(Debug, Clone, Copy)]
    enum WindowCommand {
        Minimize,
        ToggleMaximize,
        Close,
        Drag,
        DragResize(ResizeDirection),
    }

    #[derive(Debug)]
    enum BridgeEvent {
        Reply { id: u64, ok: bool, payload: Value },
        Push { channel: String, payload: Value },
        Navigate(String),
        WindowAction(WindowCommand),
        SetDarkChrome(bool),
        ShowWindow,
        NotifyReply(String),
        TrayCheckUpdates,
        TrayRestartToUpdate,
        QuitApp { apply_update: bool },
    }

    static WINDOW_MAXIMIZED: AtomicBool = AtomicBool::new(false);

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct IpcMessage {
        id: u64,
        channel: String,
        #[serde(default)]
        args: Vec<Value>,
        #[serde(default)]
        key: String,
    }

    #[derive(Serialize)]
    struct ErrorEnvelope<'a> {
        message: &'a str,
    }

    fn keep_awake_wanted(store: &db::Store) -> bool {
        let scheduled = store.all("schedules").iter().any(|item| {
            item.get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        });
        let connected = ["channel_telegram", "channel_whatsapp"].iter().any(|key| {
            store
                .setting(key)
                .and_then(|value| value.get("enabled").and_then(Value::as_bool))
                .unwrap_or(false)
        });
        scheduled || connected
    }

    #[cfg(target_os = "windows")]
    fn attach_window_icon(hwnd: windows_sys::Win32::Foundation::HWND) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ExtractIconExW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            ICON_BIG, ICON_SMALL, ICON_SMALL2, SendMessageW, WM_SETICON,
        };

        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let path: Vec<u16> = exe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut large = std::ptr::null_mut();
        let mut small = std::ptr::null_mut();
        let count = unsafe { ExtractIconExW(path.as_ptr(), 0, &mut large, &mut small, 1) };
        if count == 0 || large.is_null() {
            return;
        }
        let small = if small.is_null() { large } else { small };
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, large as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small as isize);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL2 as usize, small as isize);
        }
    }

    fn desktop_port(host: &str, requested: u16, port_file: &std::path::Path) -> u16 {
        if requested != 0 {
            return requested;
        }
        std::fs::read_to_string(port_file)
            .ok()
            .and_then(|text| text.trim().parse::<u16>().ok())
            .filter(|port| *port != 0 && std::net::TcpListener::bind((host, *port)).is_ok())
            .unwrap_or(0)
    }

    fn remember_desktop_port(port_file: &std::path::Path, port: u16) {
        if let Some(parent) = port_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(port_file, port.to_string());
    }

    fn record_engine_port(data: &std::path::Path, port: u16) -> std::io::Result<()> {
        let folder = data.join("profiles").join("local");
        std::fs::create_dir_all(&folder)?;
        let record = serde_json::json!({
            "port": port,
            "pid": std::process::id(),
            "executable": std::env::current_exe()?.to_string_lossy(),
        });
        let draft = folder.join("engine-port.tmp");
        std::fs::write(&draft, record.to_string())?;
        std::fs::rename(&draft, folder.join("engine-port.json"))
    }

    pub fn show_startup_error(message: &str) {
        eprintln!("Nod could not start: {message}");
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
            };
            let wide = |text: &str| -> Vec<u16> {
                std::ffi::OsStr::new(text)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect()
            };
            let body = wide(&format!(
                "Nod could not start.\n\n{message}\n\nIf this keeps happening, reinstall Nod or report a bug with this message."
            ));
            let title = wide("Nod");
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    body.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
                );
            }
        }
    }

    const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(180);

    static QUITTING: AtomicBool = AtomicBool::new(false);
    const SESSION_END_PATIENCE: Duration = Duration::from_secs(2);

    #[derive(Clone)]
    struct Exit {
        runtime: Arc<runtime::RuntimeManager>,
        tray: Arc<Option<tray::TrayController>>,
        updater: Arc<updater::UpdateManager>,
        store: Arc<db::Store>,
    }

    impl Exit {
        fn can_update(&self) -> bool {
            !self.runtime.updating_images() && !api::reply_running(&self.store)
        }

        fn apply_update(&self, moment: updater::Moment) {
            if let Ok(program) = std::env::current_exe() {
                self.updater.apply_on_exit(&program, moment);
            }
        }

        fn quit(&self, apply_update: bool) {
            if QUITTING.swap(true, Ordering::SeqCst) {
                return;
            }
            thread::spawn(|| {
                thread::sleep(SHUTDOWN_DEADLINE);
                let _replaced = updater::REPLACING.lock();
                crate::database::stop();
                std::process::exit(0);
            });
            let exit = self.clone();
            thread::spawn(move || {
                let apply_update = apply_update && exit.can_update();
                if let Err(error) = exit.runtime.stop() {
                    eprintln!(
                        "Nod quit without stopping its private computer: {}",
                        error.message
                    );
                }
                if apply_update {
                    exit.apply_update(updater::Moment::Quit);
                }
                crate::database::stop();
                if let Some(t) = exit.tray.as_ref() {
                    t.shutdown();
                }
                std::process::exit(0);
            });
        }

        fn session_ending(&self) {
            if !QUITTING.swap(true, Ordering::SeqCst) {
                let (answer, idle) = std::sync::mpsc::channel();
                let exit = self.clone();
                thread::spawn(move || answer.send(exit.can_update()));
                if idle.recv_timeout(SESSION_END_PATIENCE) == Ok(true) {
                    self.apply_update(updater::Moment::Shutdown);
                }
            }
            drop(updater::REPLACING.lock());
        }
    }

    fn origin_of(url: &str) -> Option<(String, String)> {
        let (scheme, rest) = url.split_once("://")?;
        let authority = rest.split(['/', '?', '#', '\\']).next()?;
        if authority.is_empty() || authority.contains('@') {
            return None;
        }
        Some((scheme.to_ascii_lowercase(), authority.to_ascii_lowercase()))
    }

    fn same_origin(url: &str, origin: &str) -> bool {
        matches!((origin_of(url), origin_of(origin)), (Some(a), Some(b)) if a == b)
    }

    fn download_allowed(uri: &str, origin: &str) -> bool {
        same_origin(uri, origin)
            || uri
                .strip_prefix("blob:")
                .is_some_and(|inner| same_origin(inner, origin))
    }

    fn removable_data_directory(path: &std::path::Path) -> Result<std::path::PathBuf, String> {
        let refuse = || {
            format!(
                "Nod will not delete {} because it does not look like a Nod data folder.",
                path.display()
            )
        };
        if !path.is_absolute() || path.parent().and_then(|p| p.parent()).is_none() {
            return Err(refuse());
        }
        if !path.join("database").join("state.json").is_file() {
            return Err(refuse());
        }
        Ok(path.to_path_buf())
    }

    fn claim_desktop_instance(
        lock_file: &std::path::Path,
    ) -> Result<Option<std::fs::File>, String> {
        if let Some(parent) = lock_file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create the Nod data folder: {error}"))?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_file)
            .map_err(|error| format!("Could not open the Nod instance lock: {error}"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => {
                Err(format!("Could not take the Nod instance lock: {error}"))
            }
        }
    }

    fn protect_data(
        source: backup::Source,
        store: &Arc<db::Store>,
        updater: &updater::UpdateManager,
        proxy: tao::event_loop::EventLoopProxy<BridgeEvent>,
    ) {
        backup::install(
            source.clone(),
            Box::new(move || {
                let Ok(exe) = std::env::current_exe() else {
                    return;
                };
                match updater::run_after_exit(
                    "Start-Process -FilePath $env:NOD_RESTART_EXE",
                    "exec \"$NOD_RESTART_EXE\"",
                    &[("NOD_RESTART_EXE", &exe)],
                ) {
                    Ok(()) => {
                        let _ = proxy.send_event(BridgeEvent::QuitApp {
                            apply_update: false,
                        });
                    }
                    Err(error) => eprintln!("Nod could not restart to restore: {error}"),
                }
            }),
        );
        let before_update = source.clone();
        updater.set_before_apply(Box::new(move |moment| {
            let folder = before_update.folder();
            if !backup::enabled(&folder) {
                return;
            }
            if moment != updater::Moment::Shutdown {
                let _ = backup::run(&before_update, "update");
            } else if let Err(error) = backup::defer_update_backup(&folder) {
                eprintln!("Nod could not plan the backup for its next start: {error}");
            }
        }));
        let store = Arc::clone(store);
        backup::start_nightly(source, move || {
            api::computer_in_use(&store)
                || !store
                    .matching_field("schedule-runs", "status", &["running".to_string()])
                    .is_empty()
        });
    }

    fn original_nod_refusal(data: &std::path::Path) -> Option<String> {
        runtime::storage::belongs_to_original_nod(data, windows::registered_distributions).then(
            || {
                format!(
                    "The original Nod by n8n has data in {}. This Nod would use the same folder and private computer, so it has not started and nothing was changed. To use this Nod: in the original, open Settings, Privacy & data, and select Remove all data (skip this to keep its data); turn it off and uninstall it; then delete that folder, or rename it to keep what is in it. Then start Nod again.",
                    data.display()
                )
            },
        )
    }

    pub fn run_desktop(opts: &CliOptions) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(refusal) = original_nod_refusal(&db::data_directory()) {
            return Err(std::io::Error::other(refusal).into());
        }
        let Some(_instance) = claim_desktop_instance(&db::data_directory().join("desktop.lock"))
            .map_err(std::io::Error::other)?
        else {
            tray::request_show();
            return Ok(());
        };
        let mut backups = None;
        if std::env::var("DATABASE_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .is_none()
        {
            let url = crate::database::start().map_err(std::io::Error::other)?;
            if cfg!(windows) {
                let source = backup::Source::new(url.clone());
                backup::run_deferred(&source);
                backup::apply_pending(&source);
                backups = Some(source);
            }
            unsafe { std::env::set_var("DATABASE_URL", url) };
        }
        let port_file = db::data_directory().join("desktop-port");
        let server = server::LocalServer::start_bound(
            &opts.host,
            desktop_port(&opts.host, opts.port, &port_file),
        )?;
        if opts.port == 0 {
            remember_desktop_port(&port_file, server.port);
        }
        if let Err(error) = record_engine_port(&db::data_directory(), server.port) {
            eprintln!("Could not record Nod's address for a browser helper: {error}");
        }

        let event_loop = EventLoopBuilder::<BridgeEvent>::with_user_event().build();
        let proxy = event_loop.create_proxy();

        let notifier_proxy = proxy.clone();
        server
            .runtime
            .set_bridge_notifier(Box::new(move |channel, payload| {
                let _ = notifier_proxy.send_event(BridgeEvent::Push {
                    channel: channel.to_string(),
                    payload,
                });
            }));

        server.runtime.warmup();
        server.start_scheduler();

        let updater = updater::UpdateManager::new();
        let tray_proxy = proxy.clone();
        let tray = Arc::new(tray::TrayController::start(move |action| {
            let ev = match action {
                tray::TrayAction::ShowWindow => BridgeEvent::ShowWindow,
                tray::TrayAction::CheckForUpdates => BridgeEvent::TrayCheckUpdates,
                tray::TrayAction::RestartToUpdate => BridgeEvent::TrayRestartToUpdate,
                tray::TrayAction::Quit => BridgeEvent::QuitApp { apply_update: true },
                tray::TrayAction::Close => BridgeEvent::QuitApp {
                    apply_update: false,
                },
            };
            let _ = tray_proxy.send_event(ev);
        }));

        let upd_proxy = proxy.clone();
        let upd_tray = Arc::clone(&tray);
        let upd_rt = Arc::clone(&server.runtime);
        let notified_ver = Mutex::new(None::<String>);
        updater.set_listener(Box::new(move |payload| {
            let phase = payload
                .get("phase")
                .and_then(Value::as_str)
                .unwrap_or("idle");
            let ready_ver = payload.get("readyVersion").and_then(Value::as_str);
            if let Some(t) = upd_tray.as_ref() {
                if phase == "ready"
                    && let Some(ver) = ready_ver
                {
                    t.set_update_state(&format!("Restart to update to {ver}…"), true);
                    let mut should_notify = false;
                    if let Ok(mut guard) = notified_ver.lock()
                        && guard.as_deref() != Some(ver)
                    {
                        *guard = Some(ver.to_string());
                        should_notify = true;
                    }
                    if should_notify {
                        let preferences = upd_rt.get_preferences();
                        if preferences
                            .get("notifications")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            t.show_notification(
                                "Nod update ready",
                                &format!(
                                    "Nod {ver} has been downloaded and will apply on restart."
                                ),
                                preferences
                                    .get("notificationSound")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            );
                        }
                    }
                } else if phase == "downloading" {
                    t.set_update_state("Downloading update...", false);
                } else if phase == "checking" || phase == "preparing" {
                    t.set_update_state("Checking for updates...", false);
                } else {
                    t.set_update_state("Check for updates...", false);
                }
            }
            let _ = upd_proxy.send_event(BridgeEvent::Push {
                channel: "nod:update-status".to_string(),
                payload,
            });
        }));
        if let Some(source) = backups {
            protect_data(source, &server.store, &updater, proxy.clone());
        }
        updater.start_background_checks();

        let awake_store = Arc::clone(&server.store);
        let awake_runtime = Arc::clone(&server.runtime);
        thread::spawn(move || {
            loop {
                let keep = awake_runtime
                    .get_preferences()
                    .get("keepAwake")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                windows::set_keep_awake(keep && keep_awake_wanted(awake_store.as_ref()));
                thread::sleep(Duration::from_secs(30));
            }
        });

        let prefs = server.runtime.get_preferences();
        let initial_theme = prefs
            .get("resolvedTheme")
            .and_then(Value::as_str)
            .unwrap_or("dark");
        let initial_bg: (u8, u8, u8, u8) = match initial_theme {
            "light" => (253, 253, 253, 255),
            "amoled" => (0, 0, 0, 255),
            "semi-amoled" => (11, 12, 14, 255),
            "cmlk" | "catppuccin-mocha" => (30, 30, 46, 255),
            _ => (25, 25, 25, 255),
        };

        let window_builder = WindowBuilder::new()
            .with_title("Nod")
            .with_decorations(false)
            .with_inner_size(LogicalSize::new(1280.0, 820.0))
            .with_min_inner_size(LogicalSize::new(800.0, 600.0));
        #[cfg(target_os = "windows")]
        let window_builder = {
            use tao::platform::windows::WindowBuilderExtWindows;
            window_builder.with_undecorated_shadow(true)
        };
        let window = window_builder.build(&event_loop)?;

        #[cfg(target_os = "windows")]
        {
            use tao::platform::windows::WindowExtWindows;
            use windows_sys::Win32::Foundation::HWND;
            use windows_sys::Win32::Graphics::Dwm::{
                DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
            };
            let hwnd = window.hwnd() as HWND;
            let dark: i32 = if initial_theme != "light" { 1 } else { 0 };
            let round: i32 = 2; // DWMWCP_ROUND
            unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    &dark as *const _ as _,
                    std::mem::size_of::<i32>() as u32,
                );
                DwmSetWindowAttribute(
                    hwnd,
                    33u32, // DWMWA_WINDOW_CORNER_PREFERENCE
                    &round as *const _ as _,
                    std::mem::size_of::<i32>() as u32,
                );
            }
            attach_window_icon(hwnd);
        }

        let first_run = !api::onboarding_completed(&server.store);
        let welcomed = first_run
            && server
                .runtime
                .get_settings()
                .pointer("/welcome/continued")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let initial_path = if std::env::var_os("NOD_START_ON_MAIN").is_some() {
            "/"
        } else if welcomed {
            "/onboarding?welcome=complete"
        } else if first_run {
            "/setup.html?firstSetup=true"
        } else if server.runtime.is_ready() || server.runtime.set_up_before() {
            "/"
        } else {
            "/setup.html"
        };
        let in_setup_view = Arc::new(AtomicBool::new(initial_path.starts_with("/setup.html")));
        let behind_page = Arc::new(AtomicBool::new(
            !server.runtime.is_ready()
                && (initial_path == "/onboarding?welcome=complete"
                    || (initial_path == "/" && server.runtime.set_up_before())),
        ));
        let initial_url = server.bootstrap_url(initial_path);

        let init_script = build_init_script(&server.origin, &server.auth_token)?;

        let ipc_runtime = Arc::clone(&server.runtime);
        let ipc_store = Arc::clone(&server.store);
        let ipc_live = Arc::clone(&server.live);
        let ipc_updater = Arc::clone(&updater);
        let ipc_owner = server.owner_id.clone();
        let ipc_setup_flag = Arc::clone(&in_setup_view);
        let ipc_behind_flag = Arc::clone(&behind_page);
        let ipc_proxy = proxy.clone();
        let ipc_origin = server.origin.clone();

        let nav_origin = server.origin.clone();
        let popup_origin = server.origin.clone();
        let ipc_page_origin = server.origin.clone();
        let ipc_key = server.auth_token.clone();
        let download_origin = server.origin.clone();
        let download_proxy = proxy.clone();
        let finished_proxy = proxy.clone();
        let devtools = cfg!(debug_assertions) || std::env::var_os("NOD_DEVTOOLS").is_some();

        #[cfg(target_os = "linux")]
        let mut web_context = wry::WebContext::new(Some(db::data_directory().join("webview")));
        #[cfg(target_os = "linux")]
        let builder = WebViewBuilder::new_with_web_context(&mut web_context);
        #[cfg(not(target_os = "linux"))]
        let builder = WebViewBuilder::new();
        let webview = builder
            .with_url(&initial_url)
            .with_background_color(initial_bg)
            .with_devtools(devtools)
            .with_initialization_script(&init_script)
            .with_navigation_handler(move |uri| same_origin(&uri, &nav_origin))
            .with_new_window_req_handler(move |uri, _| {
                if !same_origin(&uri, &popup_origin)
                    && (uri.starts_with("https://") || uri.starts_with("http://"))
                {
                    let _ = windows::open_url(&uri);
                }
                wry::NewWindowResponse::Deny
            })
            .with_permission_handler(|kind| match kind {
                PermissionKind::Microphone
                | PermissionKind::Notifications
                | PermissionKind::ClipboardRead => PermissionResponse::Allow,
                _ => PermissionResponse::Default,
            })
            .with_download_started_handler(move |uri, path| {
                if !download_allowed(&uri, &download_origin) {
                    return false;
                }
                let started = api::file_save::downloads_dir()
                    .and_then(|dir| api::file_save::start_download(&uri, path.as_path(), &dir));
                match started {
                    Ok(chosen) => {
                        *path = chosen;
                        true
                    }
                    Err(message) => {
                        let _ = download_proxy.send_event(BridgeEvent::Push {
                            channel: "nod:file-saved".to_string(),
                            payload: json!({ "ok": false, "message": message }),
                        });
                        false
                    }
                }
            })
            .with_download_completed_handler(move |uri, path, success| {
                if let Some(payload) = api::file_save::finish_download(&uri, path, success) {
                    let _ = finished_proxy.send_event(BridgeEvent::Push {
                        channel: "nod:file-saved".to_string(),
                        payload,
                    });
                }
            })
            .with_ipc_handler(move |req| {
                if !same_origin(&req.uri().to_string(), &ipc_page_origin) {
                    return;
                }
                let Ok(msg) = serde_json::from_str::<IpcMessage>(req.body()) else {
                    return;
                };
                if msg.key != ipc_key {
                    return;
                }
                let runtime = Arc::clone(&ipc_runtime);
                let store = Arc::clone(&ipc_store);
                let live = Arc::clone(&ipc_live);
                let upd = Arc::clone(&ipc_updater);
                let owner = ipc_owner.clone();
                let setup_flag = Arc::clone(&ipc_setup_flag);
                let behind_flag = Arc::clone(&ipc_behind_flag);
                let proxy = ipc_proxy.clone();
                let origin = ipc_origin.clone();

                thread::spawn(move || {
                    let res = handle_ipc(
                        &msg.channel,
                        &msg.args,
                        &runtime,
                        &store,
                        &live,
                        &upd,
                        &owner,
                        &setup_flag,
                        &behind_flag,
                        &proxy,
                        &origin,
                    );
                    match res {
                        Ok(payload) => {
                            let _ = proxy.send_event(BridgeEvent::Reply {
                                id: msg.id,
                                ok: true,
                                payload,
                            });
                        }
                        Err(message) => {
                            let _ = proxy.send_event(BridgeEvent::Reply {
                                id: msg.id,
                                ok: false,
                                payload: json!(ErrorEnvelope { message: &message }),
                            });
                        }
                    }
                });
            })
            .build(&window)?;

        let shutdown_runtime = Arc::clone(&server.runtime);
        let loop_tray = Arc::clone(&tray);
        let loop_updater = Arc::clone(&updater);
        let exit = Exit {
            runtime: Arc::clone(&server.runtime),
            tray: Arc::clone(&tray),
            updater: Arc::clone(&updater),
            store: Arc::clone(&server.store),
        };
        let loop_proxy = proxy.clone();
        let main_origin = server.origin.clone();
        let loop_setup_flag = Arc::clone(&in_setup_view);
        let loop_behind_flag = Arc::clone(&behind_page);

        event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                window.set_visible(false);
                if loop_tray.is_none() {
                    exit.quit(true);
                }
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => {
                let maximized = window.is_maximized();
                let prev = WINDOW_MAXIMIZED.swap(maximized, Ordering::SeqCst);
                if prev != maximized {
                    let js = format!(
                        "window.__nodIpcEvent && window.__nodIpcEvent('nod:window-state', {{ maximized: {maximized} }});"
                    );
                    let _ = webview.evaluate_script(&js);
                }
            }
            Event::UserEvent(BridgeEvent::WindowAction(cmd)) => match cmd {
                WindowCommand::Minimize => window.set_minimized(true),
                WindowCommand::ToggleMaximize => {
                    let next = !window.is_maximized();
                    window.set_maximized(next);
                    WINDOW_MAXIMIZED.store(next, Ordering::SeqCst);
                    let js = format!(
                        "window.__nodIpcEvent && window.__nodIpcEvent('nod:window-state', {{ maximized: {next} }});"
                    );
                    let _ = webview.evaluate_script(&js);
                }
                WindowCommand::Close => {
                    window.set_visible(false);
                    if loop_tray.is_none() {
                        exit.quit(true);
                    }
                }
                WindowCommand::Drag => {
                    let _ = window.drag_window();
                }
                WindowCommand::DragResize(dir) => {
                    let _ = window.drag_resize_window(dir);
                }
            },
            Event::UserEvent(BridgeEvent::ShowWindow) => {
                window.set_minimized(false);
                window.set_visible(true);
                window.set_focus();
            }
            Event::UserEvent(BridgeEvent::NotifyReply(body)) => {
                let preferences = shutdown_runtime.get_preferences();
                let on = |key: &str| preferences.get(key).and_then(Value::as_bool).unwrap_or(false);
                if let Some(tray) = loop_tray.as_ref()
                    && (!window.is_focused() || window.is_minimized() || !window.is_visible())
                    && on("notifications")
                {
                    tray.show_notification("Nod", &body, on("notificationSound"));
                }
            }
            Event::UserEvent(BridgeEvent::TrayCheckUpdates) => {
                loop_updater.trigger_check(true);
            }
            Event::UserEvent(BridgeEvent::TrayRestartToUpdate) => {
                let updater = Arc::clone(&loop_updater);
                let proxy = loop_proxy.clone();
                thread::spawn(move || {
                    let next = if updater.restart_and_apply().is_ok() {
                        BridgeEvent::QuitApp {
                            apply_update: false,
                        }
                    } else {
                        BridgeEvent::ShowWindow
                    };
                    let _ = proxy.send_event(next);
                });
            }
            Event::UserEvent(BridgeEvent::QuitApp { apply_update }) => {
                window.set_visible(false);
                exit.quit(apply_update);
            }
            Event::LoopDestroyed => exit.session_ending(),
            Event::UserEvent(BridgeEvent::SetDarkChrome(is_dark)) => {
                #[cfg(target_os = "windows")]
                {
                    use tao::platform::windows::WindowExtWindows;
                    use windows_sys::Win32::Foundation::HWND;
                    use windows_sys::Win32::Graphics::Dwm::{
                        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
                    };
                    let hwnd = window.hwnd() as HWND;
                    let dark_flag: i32 = if is_dark { 1 } else { 0 };
                    unsafe {
                        DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                            &dark_flag as *const _ as _,
                            std::mem::size_of::<i32>() as u32,
                        );
                    }
                }
                let _ = is_dark;
            }
            Event::UserEvent(BridgeEvent::Reply { id, ok, payload }) => {
                if let Ok(payload_json) = serde_json::to_string(&payload) {
                    let js = format!(
                        "window.__nodIpcReply && window.__nodIpcReply({id}, {ok}, {payload_json});"
                    );
                    let _ = webview.evaluate_script(&js);
                }
            }
            Event::UserEvent(BridgeEvent::Push { channel, payload }) => {
                let ready_now = payload
                    .get("engineReady")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let (Ok(ch_json), Ok(payload_json)) = (
                    serde_json::to_string(&channel),
                    serde_json::to_string(&payload),
                ) {
                    let js = format!(
                        "window.__nodIpcEvent && window.__nodIpcEvent({ch_json}, {payload_json});"
                    );
                    let _ = webview.evaluate_script(&js);
                }
                if channel == "nod:status"
                    && ready_now
                    && loop_setup_flag.swap(false, Ordering::SeqCst)
                {
                    let _ = webview.load_url(&format!("{main_origin}/"));
                }
                if channel == "nod:status" && loop_behind_flag.load(Ordering::SeqCst) {
                    let failed = payload.get("phase").and_then(Value::as_str) == Some("error");
                    loop_behind_flag.store(!ready_now && !failed, Ordering::SeqCst);
                    if failed {
                        loop_setup_flag.store(true, Ordering::SeqCst);
                        let _ = webview.load_url(&format!("{main_origin}/setup.html"));
                    }
                }
            }
            Event::UserEvent(BridgeEvent::Navigate(url)) if url.starts_with(&main_origin) => {
                let _ = webview.load_url(&url);
            }
            _ => {}
        }
    });
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_ipc(
        channel: &str,
        args: &[Value],
        runtime: &Arc<runtime::RuntimeManager>,
        store: &Arc<db::Store>,
        live: &Arc<server::Live>,
        updater: &Arc<updater::UpdateManager>,
        owner: &str,
        in_setup_view: &Arc<AtomicBool>,
        behind_page: &Arc<AtomicBool>,
        proxy: &tao::event_loop::EventLoopProxy<BridgeEvent>,
        origin: &str,
    ) -> Result<Value, String> {
        match channel {
            "desktop:ready" => {
                let status = runtime.status_json();
                let ready_now = status
                    .get("engineReady")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if ready_now && in_setup_view.swap(false, Ordering::SeqCst) {
                    let _ = proxy.send_event(BridgeEvent::Navigate(format!("{origin}/")));
                }
                Ok(json!({ "ok": true }))
            }
            "desktop:status" => Ok(runtime.status_json()),
            "desktop:warmup" => {
                let rt = Arc::clone(runtime);
                rt.warmup();
                Ok(runtime.status_json())
            }
            "desktop:begin-onboarding" => {
                let mut choice = runtime
                    .get_settings()
                    .get("welcome")
                    .cloned()
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({}));
                choice["continued"] = json!(true);
                runtime.save_settings(json!({ "welcome": choice }))?;
                Arc::clone(runtime).warmup();
                let status = runtime.status_json();
                let failed = status.get("phase").and_then(Value::as_str) == Some("error");
                if !failed {
                    let ready = status
                        .get("engineReady")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    in_setup_view.store(false, Ordering::SeqCst);
                    behind_page.store(!ready, Ordering::SeqCst);
                    let _ = proxy.send_event(BridgeEvent::Navigate(format!(
                        "{origin}/onboarding?welcome=complete"
                    )));
                }
                Ok(status)
            }
            "desktop:prepare" => {
                let retry = args
                    .first()
                    .and_then(|v| v.get("retry"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Ok(runtime.prepare(retry).to_json())
            }
            "desktop:install-wsl" => Ok(runtime.install_wsl().to_json()),
            "desktop:import-runtime" => Ok(runtime.import_runtime(None).to_json()),
            "desktop:dismiss-runtime-notice" => runtime.dismiss_runtime_notice(),
            "desktop:check-image-update" => Ok(runtime.check_image_update()),
            "desktop:update-images" => Ok(runtime
                .preload_update_images(|| api::computer_in_use(store))
                .to_json()),
            "desktop:cancel-image-update" => {
                runtime.cancel_image_update();
                Ok(runtime.status_json())
            }
            "desktop:reset-computer" => {
                if !windows::confirm(
                    "Reset private computer",
                    "This permanently deletes the private computer's workspace files, installed tools and signed-in browser profiles. Nod then sets up a fresh one.\n\nReset it?",
                ) {
                    return Ok(runtime.status_json());
                }
                Ok(runtime.reset_computer().to_json())
            }
            "desktop:choose-computer-directory" => {
                Ok(runtime.choose_computer_directory(None).to_json())
            }
            "desktop:show-startup-log" => {
                let path = runtime.startup_log_path();
                if path.is_file() {
                    windows::open_text_file(&path)?;
                } else if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                    windows::open_path(parent)?;
                }
                Ok(json!({ "ok": true }))
            }
            "desktop:get-settings" => Ok(runtime.get_settings()),
            "desktop:save-settings" => {
                let patch = args.first().cloned().unwrap_or_else(|| json!({}));
                runtime.save_settings(patch)
            }
            "desktop:get-preferences" => Ok(runtime.get_preferences()),
            "desktop:save-preferences" => {
                let patch = args.first().cloned().unwrap_or_else(|| json!({}));
                let res = runtime.save_preferences(patch)?;
                let is_dark = res.get("resolvedTheme").and_then(Value::as_str) != Some("light");
                let _ = proxy.send_event(BridgeEvent::SetDarkChrome(is_dark));
                Ok(res)
            }
            "desktop:set-theme" => {
                let theme = args.first().and_then(Value::as_str).unwrap_or("system");
                let res = runtime.save_preferences(json!({ "theme": theme }))?;
                let is_dark = res.get("resolvedTheme").and_then(Value::as_str) != Some("light");
                let _ = proxy.send_event(BridgeEvent::SetDarkChrome(is_dark));
                Ok(res)
            }
            "desktop:open-external" => {
                let url = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| "Missing external URL.".to_string())?;
                windows::open_url(url)?;
                Ok(json!({ "ok": true }))
            }
            "desktop:open-settings" => {
                let section = args.first().and_then(Value::as_str).unwrap_or("general");
                let _ = proxy.send_event(BridgeEvent::Push {
                    channel: "nod:open-settings".to_string(),
                    payload: json!({ "section": section }),
                });
                Ok(json!({ "ok": true }))
            }
            "desktop:remove-all-data" => {
                let data = removable_data_directory(&db::data_directory())?;
                let exe = std::env::current_exe()
                    .map_err(|error| format!("Could not find Nod's program file: {error}"))?;
                let webview = exe.with_extension("exe.WebView2");
                runtime
                    .remove_private_computer()
                    .map_err(|err| err.message)?;
                runtime::chrome::stop()?;
                updater::run_after_exit(
                    "Remove-Item -LiteralPath $env:NOD_RESET_DATA -Recurse -Force -ErrorAction SilentlyContinue; \
                    Remove-Item -LiteralPath $env:NOD_RESET_WEBVIEW -Recurse -Force -ErrorAction SilentlyContinue; \
                    Start-Process -FilePath $env:NOD_RESET_EXE",
                    "rm -rf -- \"$NOD_RESET_DATA\"; exec \"$NOD_RESET_EXE\"",
                    &[
                        ("NOD_RESET_DATA", &data),
                        ("NOD_RESET_WEBVIEW", &webview),
                        ("NOD_RESET_EXE", &exe),
                    ],
                )?;
                let _ = proxy.send_event(BridgeEvent::QuitApp {
                    apply_update: false,
                });
                Ok(json!({ "ok": true }))
            }
            "desktop:get-chat-cursor" => {
                let owner_id = args.first().and_then(Value::as_str).unwrap_or(owner);
                let thread_id = args.get(1).and_then(Value::as_str).unwrap_or("");
                Ok(runtime.get_chat_read_cursor(owner_id, thread_id))
            }
            "desktop:set-chat-cursor" => {
                let owner_id = args.first().and_then(Value::as_str).unwrap_or(owner);
                let thread_id = args.get(1).and_then(Value::as_str).unwrap_or("");
                let cursor = args.get(2).cloned().unwrap_or(Value::Null);
                runtime.set_chat_read_cursor(owner_id, thread_id, cursor)?;
                Ok(json!({ "ok": true }))
            }
            "desktop:feedback-context" => Ok(json!({
                "platform": "win32",
                "mode": "local",
                "status": runtime.status_json(),
                "appVersion": env!("NOD_DESKTOP_VERSION"),
                "appRelease": env!("NOD_DESKTOP_SOURCE"),
                "appModified": false,
                "development": cfg!(debug_assertions),
                "source": "desktop",
            })),
            "desktop:local-setup" => {
                let settings = runtime.get_settings();
                let step = settings
                    .get("onboardingPreferenceStep")
                    .and_then(|v| {
                        v.as_str().or_else(|| {
                            v.as_bool()
                                .map(|b| if b { "complete" } else { "launchAtLogin" })
                        })
                    })
                    .unwrap_or("launchAtLogin");
                Ok(json!({ "preferenceStep": step }))
            }
            "desktop:complete-preferences" => {
                let _ = runtime.save_settings(json!({ "onboardingPreferenceStep": "complete" }))?;
                Ok(json!({ "preferenceStep": "complete" }))
            }
            "desktop:reconcile-setup" => {
                let settings = runtime.get_settings();
                let done = settings
                    .get("onboardingPreferenceStep")
                    .map(|v| v.as_str() == Some("complete") || v.as_bool() == Some(true))
                    .unwrap_or(false);
                if done {
                    let mut session = api::session_state(store);
                    if let Some(obj) = session.as_object_mut() {
                        obj.insert("onboardingCompleted".to_string(), json!(true));
                    }
                    store.set_setting("session", &session);
                    live.notify("session");
                }
                Ok(json!({ "ok": true }))
            }
            "desktop:get-connection" => Ok(json!({ "mode": "local", "url": Value::Null })),
            "desktop:save-connection" => Err(
                "Remote server connections are disabled in Nod Windows native local mode.".into(),
            ),
            "desktop:window-state" => {
                Ok(json!({ "maximized": WINDOW_MAXIMIZED.load(Ordering::SeqCst) }))
            }
            "desktop:window-minimize" => {
                let _ = proxy.send_event(BridgeEvent::WindowAction(WindowCommand::Minimize));
                Ok(json!({ "ok": true }))
            }
            "desktop:window-toggle-maximize" => {
                let _ = proxy.send_event(BridgeEvent::WindowAction(WindowCommand::ToggleMaximize));
                Ok(json!({ "ok": true }))
            }
            "desktop:window-close" => {
                let _ = proxy.send_event(BridgeEvent::WindowAction(WindowCommand::Close));
                Ok(json!({ "ok": true }))
            }
            "desktop:notify-reply" => {
                let body: String = args
                    .first()
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(200)
                    .collect();
                if !body.is_empty() {
                    let _ = proxy.send_event(BridgeEvent::NotifyReply(body));
                }
                Ok(json!({ "ok": true }))
            }
            "desktop:window-drag" => {
                let _ = proxy.send_event(BridgeEvent::WindowAction(WindowCommand::Drag));
                Ok(json!({ "ok": true }))
            }
            "desktop:window-resize" => {
                let raw = args.first().and_then(Value::as_str).unwrap_or("");
                let dir = match raw {
                    "n" => Some(ResizeDirection::North),
                    "ne" => Some(ResizeDirection::NorthEast),
                    "e" => Some(ResizeDirection::East),
                    "se" => Some(ResizeDirection::SouthEast),
                    "s" => Some(ResizeDirection::South),
                    "sw" => Some(ResizeDirection::SouthWest),
                    "w" => Some(ResizeDirection::West),
                    "nw" => Some(ResizeDirection::NorthWest),
                    _ => None,
                };
                if let Some(d) = dir {
                    let _ =
                        proxy.send_event(BridgeEvent::WindowAction(WindowCommand::DragResize(d)));
                }
                Ok(json!({ "ok": true }))
            }
            "desktop:update-status" => Ok(updater.status_json()),
            "desktop:check-updates" => {
                updater.trigger_check(true);
                Ok(updater.status_json())
            }
            "desktop:update-dismiss" => {
                let key = args
                    .first()
                    .and_then(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .or_else(|| v.as_u64().map(|n| n.to_string()))
                    })
                    .unwrap_or_default();
                Ok(updater.dismiss(&key))
            }
            "desktop:update-retry" => {
                let id = args.first().and_then(Value::as_u64).unwrap_or(0);
                if updater.is_restart_failure(id) {
                    updater.restart_and_apply()?;
                    let _ = proxy.send_event(BridgeEvent::QuitApp {
                        apply_update: false,
                    });
                    Ok(updater.status_json())
                } else {
                    Ok(updater.retry(id))
                }
            }
            "desktop:update-download" => {
                windows::open_url(&updater::release_page_url())?;
                Ok(json!(true))
            }
            "desktop:update-restart" => {
                updater.restart_and_apply()?;
                let _ = proxy.send_event(BridgeEvent::QuitApp {
                    apply_update: false,
                });
                Ok(json!({ "ok": true }))
            }
            "desktop:file" => {
                let id = args.first().and_then(Value::as_str).unwrap_or_default();
                let action = args.get(1).and_then(Value::as_str).unwrap_or_default();
                api::file_save::act(store, owner, id, action)
            }
            "desktop:noop" => Ok(json!({ "ok": true })),
            _ => Err(format!("Unknown desktop IPC channel: {channel}")),
        }
    }

    fn build_init_script(origin: &str, token: &str) -> Result<String, serde_json::Error> {
        let origin_json = serde_json::to_string(origin)?;
        let token_json = serde_json::to_string(token)?;
        Ok(format!(
            r#"(function() {{
  const EXPECTED_ORIGIN = {origin_json};
  const DESKTOP_TOKEN = {token_json};
  if (window.location.origin !== EXPECTED_ORIGIN) {{
    return;
  }}

  const originalFetch = window.fetch ? window.fetch.bind(window) : null;
  if (originalFetch) {{
    window.fetch = function(input, init) {{
      const urlStr = typeof input === 'string'
        ? input
        : (input && typeof input.url === 'string' ? input.url : '');
      const isSameOriginApi = urlStr.startsWith('/api/') || urlStr.startsWith(EXPECTED_ORIGIN + '/api/');
      if (!isSameOriginApi) {{
        return originalFetch(input, init);
      }}
      const nextInit = Object.assign({{}}, init || {{}});
      const headers = new Headers(nextInit.headers || (typeof input === 'object' && input ? input.headers : undefined) || {{}});
      if (!headers.has('x-nod-desktop-token')) {{
        headers.set('x-nod-desktop-token', DESKTOP_TOKEN);
      }}
      nextInit.headers = headers;
      nextInit.credentials = 'same-origin';
      return originalFetch(input, nextInit);
    }};
  }}

  const sendFrontendLog = function(payload) {{
    try {{
      if (!originalFetch) return;
      originalFetch('/api/log-error', {{
        method: 'POST',
        credentials: 'same-origin',
        headers: {{
          'Content-Type': 'application/json',
          'x-nod-desktop-token': DESKTOP_TOKEN
        }},
        body: JSON.stringify(payload)
      }}).catch(function() {{}});
    }} catch (_) {{}}
  }};

  window.addEventListener('error', function(event) {{
    sendFrontendLog({{
      message: event.message,
      filename: event.filename,
      lineno: event.lineno,
      colno: event.colno,
      stack: event.error ? event.error.stack : ''
    }});
  }});
  window.addEventListener('unhandledrejection', function(event) {{
    sendFrontendLog({{
      reason: String(event.reason),
      stack: event.reason && event.reason.stack ? event.reason.stack : ''
    }});
  }});

  const origConsoleError = console.error ? console.error.bind(console) : null;
  if (origConsoleError) {{
    let inConsoleError = false;
    console.error = function() {{
      try {{
        origConsoleError.apply(console, arguments);
        if (!inConsoleError) {{
          inConsoleError = true;
          try {{
            const parts = Array.prototype.map.call(arguments, function(arg) {{
              if (arg instanceof Error) return arg.stack || arg.message || String(arg);
              if (arg && typeof arg === 'object') {{
                try {{ return JSON.stringify(arg); }} catch (_) {{ return String(arg); }}
              }}
              return String(arg);
            }});
            sendFrontendLog({{ consoleError: parts.join(' ') }});
          }} finally {{
            inConsoleError = false;
          }}
        }}
      }} catch (_) {{}}
    }};
  }}

  let nextId = 1;
  const pending = new Map();
  const listeners = {{
    'nod:status': new Set(),
    'nod:update-status': new Set(),
    'nod:preferences': new Set(),
    'nod:open-settings': new Set(),
    'nod:navigate': new Set(),
    'nod:focus-message': new Set(),
    'nod:startup-feedback': new Set(),
    'nod:window-state': new Set(),
    'nod:file-saved': new Set()
  }};

  window.__nodIpcReply = function(id, ok, payload) {{
    const entry = pending.get(id);
    if (!entry) return;
    pending.delete(id);
    if (ok) {{
      entry.resolve(payload);
    }} else {{
      const msg = payload && payload.message ? payload.message : 'Desktop bridge error';
      entry.reject(new Error(msg));
    }}
  }};

  window.__nodIpcEvent = function(channel, payload) {{
    const set = listeners[channel];
    if (!set) return;
    set.forEach(function(fn) {{
      try {{ fn(payload); }} catch (_) {{}}
    }});
  }};

  const invoke = function(channel, args) {{
    return new Promise(function(resolve, reject) {{
      if (!window.ipc || typeof window.ipc.postMessage !== 'function') {{
        reject(new Error('Desktop IPC unavailable'));
        return;
      }}
      const id = nextId++;
      pending.set(id, {{ resolve: resolve, reject: reject }});
      try {{
        window.ipc.postMessage(JSON.stringify({{ id: id, channel: channel, args: args || [], key: DESKTOP_TOKEN }}));
      }} catch (err) {{
        pending.delete(id);
        reject(err);
      }}
    }});
  }};

  const subscribe = function(channel, listener) {{
    if (typeof listener !== 'function') return function() {{}};
    const set = listeners[channel] || (listeners[channel] = new Set());
    set.add(listener);
    return function() {{ set.delete(listener); }};
  }};

  const localRuntime = Object.freeze({{
    status: function() {{ return invoke('desktop:status', []); }},
    subscribeStatus: function(fn) {{ return subscribe('nod:status', fn); }},
    prepare: function(options) {{ return invoke('desktop:prepare', [options || {{}}]); }},
    setup: function() {{ return invoke('desktop:local-setup', []); }},
    completePreferences: function() {{ return invoke('desktop:complete-preferences', []); }},
    reconcileSetup: function() {{ return invoke('desktop:reconcile-setup', []); }}
  }});

  const bridge = Object.freeze({{
    protocolVersion: 1,
    mode: 'local',
    remote: false,
    localRuntime: localRuntime,
    ready: function() {{ return invoke('desktop:ready', []); }},
    status: function() {{ return invoke('desktop:status', []); }},
    updateStatus: function() {{ return invoke('desktop:update-status', []); }},
    checkForUpdates: function() {{ return invoke('desktop:check-updates', []); }},
    dismissUpdate: function(versionOrId) {{ return invoke('desktop:update-dismiss', [versionOrId]); }},
    retryUpdate: function(id) {{ return invoke('desktop:update-retry', [id]); }},
    downloadUpdate: function() {{ return invoke('desktop:update-download', []); }},
    restartUpdate: function() {{ return invoke('desktop:update-restart', []); }},
    prepare: function(options) {{ return invoke('desktop:prepare', [options || {{}}]); }},
    warmup: function() {{ return invoke('desktop:warmup', []); }},
    beginOnboarding: function() {{ return invoke('desktop:begin-onboarding', []); }},
    installWsl: function() {{ return invoke('desktop:install-wsl', []); }},
    importRuntime: function() {{ return invoke('desktop:import-runtime', []); }},
    chooseComputerDirectory: function() {{ return invoke('desktop:choose-computer-directory', []); }},
    resetComputer: function() {{ return invoke('desktop:reset-computer', []); }},
    dismissRuntimeNotice: function() {{ return invoke('desktop:dismiss-runtime-notice', []); }},
    checkImageUpdate: function() {{ return invoke('desktop:check-image-update', []); }},
    updateImages: function() {{ return invoke('desktop:update-images', []); }},
    cancelImageUpdate: function() {{ return invoke('desktop:cancel-image-update', []); }},
    showStartupLog: function() {{ return invoke('desktop:show-startup-log', []); }},
    getSettings: function() {{ return invoke('desktop:get-settings', []); }},
    saveSettings: function(input) {{ return invoke('desktop:save-settings', [input || {{}}]); }},
    getPreferences: function() {{ return invoke('desktop:get-preferences', []); }},
    savePreferences: function(input) {{ return invoke('desktop:save-preferences', [input || {{}}]); }},
    setTheme: function(theme) {{ return invoke('desktop:set-theme', [theme]); }},
    openExternal: function(url) {{ return invoke('desktop:open-external', [url]); }},
    openSettings: function(section) {{ return invoke('desktop:open-settings', [section || 'general']); }},
    removeAllData: function() {{ return invoke('desktop:remove-all-data', []); }},
    fileAction: function(id, action) {{ return invoke('desktop:file', [id, action]); }},
    onFileSaved: function(fn) {{ return subscribe('nod:file-saved', fn); }},
    getChatReadCursor: function(ownerId, threadId) {{ return invoke('desktop:get-chat-cursor', [ownerId, threadId]); }},
    setChatReadCursor: function(ownerId, threadId, cursor) {{ return invoke('desktop:set-chat-cursor', [ownerId, threadId, cursor]); }},
    getFeedbackContext: function() {{ return invoke('desktop:feedback-context', []); }},
    getConnection: function() {{ return invoke('desktop:get-connection', []); }},
    saveConnection: function(input) {{ return invoke('desktop:save-connection', [input || {{}}]); }},
    openConnectionSettings: function() {{ return invoke('desktop:noop', []); }},
    closeConnectionSettings: function() {{ return invoke('desktop:noop', []); }},
    openStartupFeedback: function() {{ return invoke('desktop:noop', []); }},
    closeStartupFeedback: function() {{ return invoke('desktop:noop', []); }},
    startupFeedback: function(input) {{ return invoke('desktop:noop', [input || {{}}]); }},
    windowControlsAvailable: true,
    minimizeWindow: function() {{ return invoke('desktop:window-minimize', []); }},
    toggleMaximizeWindow: function() {{ return invoke('desktop:window-toggle-maximize', []); }},
    closeWindow: function() {{ return invoke('desktop:window-close', []); }},
    dragWindow: function() {{ return invoke('desktop:window-drag', []); }},
    notifyReply: function(body) {{ return invoke('desktop:notify-reply', [body]); }},
    dragResizeWindow: function(direction) {{ return invoke('desktop:window-resize', [direction || '']); }},
    getWindowState: function() {{ return invoke('desktop:window-state', []); }},
    onWindowState: function(fn) {{ return subscribe('nod:window-state', fn); }},
    onStatus: function(fn) {{ return subscribe('nod:status', fn); }},
    onUpdateStatus: function(fn) {{ return subscribe('nod:update-status', fn); }},
    onPreferences: function(fn) {{ return subscribe('nod:preferences', fn); }},
    onOpenSettings: function(fn) {{ return subscribe('nod:open-settings', fn); }},
    onNavigate: function(fn) {{ return subscribe('nod:navigate', fn); }},
    onFocusMessage: function(fn) {{ return subscribe('nod:focus-message', fn); }},
    onStartupFeedback: function(fn) {{ return subscribe('nod:startup-feedback', fn); }}
  }});

  if (!window.nodDesktop) {{
    Object.defineProperty(window, 'nodDesktop', {{
      value: bridge,
      configurable: false,
      enumerable: true,
      writable: false
    }});
  }}
}})();
"#
        ))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn init_script_exposes_desktop_local_contract() {
            let script = build_init_script("http://127.0.0.1:4321", "tok123").unwrap();
            assert!(script.contains("protocolVersion: 1"));
            assert!(script.contains("mode: 'local'"));
            assert!(script.contains("localRuntime"));
            assert!(script.contains("window.nodDesktop"));
            assert!(script.contains("x-nod-desktop-token"));
            assert!(script.contains("window.location.origin !== EXPECTED_ORIGIN"));
            assert!(script.contains("/api/log-error"));
            assert!(script.contains("console.error = function()"));
            assert!(script.contains("updateStatus"));
            assert!(script.contains("onUpdateStatus"));
            assert!(script.contains("restartUpdate"));
            assert!(script.contains("fileAction"));
            assert!(script.contains("key: DESKTOP_TOKEN"));
        }

        #[test]
        fn only_the_apps_own_pages_and_blobs_may_start_a_download() {
            let app = "http://127.0.0.1:4321";
            assert!(download_allowed(
                "http://127.0.0.1:4321/api/artifacts/a1",
                app
            ));
            assert!(download_allowed(
                "blob:http://127.0.0.1:4321/6f1c1c0e-0000-4000-8000-000000000000",
                app
            ));
            assert!(!download_allowed("blob:null/6f1c1c0e", app));
            assert!(!download_allowed("blob:https://evil.example/6f1c1c0e", app));
            assert!(!download_allowed("https://evil.example/file.exe", app));
            assert!(!download_allowed("data:text/plain;base64,aGk=", app));
            assert!(!download_allowed("about:srcdoc", app));
        }

        #[test]
        fn desktop_port_reuses_the_saved_port_and_falls_back_when_taken() {
            let dir = std::env::temp_dir().join(format!("nod-port-{}", std::process::id()));
            let file = dir.join("desktop-port");
            assert_eq!(desktop_port("127.0.0.1", 0, &file), 0);
            let free = std::net::TcpListener::bind(("127.0.0.1", 0))
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            remember_desktop_port(&file, free);
            assert_eq!(desktop_port("127.0.0.1", 0, &file), free);
            let held = std::net::TcpListener::bind(("127.0.0.1", free)).unwrap();
            assert_eq!(desktop_port("127.0.0.1", 0, &file), 0);
            drop(held);
            assert_eq!(desktop_port("127.0.0.1", 4999, &file), 4999);
            std::fs::write(&file, "not a port").unwrap();
            assert_eq!(desktop_port("127.0.0.1", 0, &file), 0);
            record_engine_port(&dir, 4321).unwrap();
            record_engine_port(&dir, free).unwrap();
            let record: serde_json::Value = serde_json::from_slice(
                &std::fs::read(dir.join("profiles/local/engine-port.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(record["port"], free);
            assert_eq!(record["pid"], std::process::id());
            assert_eq!(
                record["executable"].as_str().map(std::path::Path::new),
                std::env::current_exe().ok().as_deref()
            );
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn only_the_exact_app_origin_may_navigate_or_call_ipc() {
            let app = "http://127.0.0.1:4321";
            assert!(same_origin("http://127.0.0.1:4321/", app));
            assert!(same_origin(
                "http://127.0.0.1:4321/__nod_boot?t=x&next=/",
                app
            ));
            assert!(same_origin("http://127.0.0.1:4321", app));
            assert!(!same_origin("http://127.0.0.1:4321@evil.example/", app));
            assert!(!same_origin("http://127.0.0.1:43210/", app));
            assert!(!same_origin("https://127.0.0.1:4321/", app));
            assert!(!same_origin("http://127.0.0.1:4321.evil.example/", app));
            assert!(same_origin("http://127.0.0.1:4321\\@evil.example/", app));
            assert!(!same_origin("http://evil.example\\@127.0.0.1:4321/", app));
            assert!(!same_origin("about:blank", app));
            assert!(!same_origin("data:text/html,x", app));
        }

        #[test]
        fn remove_all_data_only_deletes_a_nod_data_folder() {
            let root = std::env::temp_dir().join(format!("nod-reset-{}", std::process::id()));
            let data = root.join("Nod");
            std::fs::create_dir_all(data.join("database")).unwrap();
            assert!(removable_data_directory(&data).is_err());
            std::fs::write(data.join("database").join("state.json"), "{}").unwrap();
            assert_eq!(removable_data_directory(&data).unwrap(), data);
            assert!(removable_data_directory(std::path::Path::new("nod-data")).is_err());
            let drive_root = std::path::Path::new(if cfg!(windows) { "C:\\" } else { "/" });
            assert!(removable_data_directory(drive_root).is_err());
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn second_desktop_instance_is_refused_until_the_first_exits() {
            let dir = std::env::temp_dir().join(format!("nod-lock-{}", std::process::id()));
            let file = dir.join("desktop.lock");
            let first = claim_desktop_instance(&file).unwrap();
            assert!(first.is_some());
            assert!(claim_desktop_instance(&file).unwrap().is_none());
            drop(first);
            assert!(claim_desktop_instance(&file).unwrap().is_some());
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn keep_awake_follows_schedules_and_channels() {
            let store = db::Store::open_in_memory().unwrap();
            assert!(!keep_awake_wanted(&store));
            store
                .put("schedules", "s1", &json!({ "enabled": true }))
                .unwrap();
            assert!(keep_awake_wanted(&store));
            store
                .put("schedules", "s1", &json!({ "enabled": false }))
                .unwrap();
            assert!(!keep_awake_wanted(&store));
            store.set_setting("channel_whatsapp", &json!({ "enabled": true }));
            assert!(keep_awake_wanted(&store));
        }
    }
}
