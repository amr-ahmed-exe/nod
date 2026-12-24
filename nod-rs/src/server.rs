use crate::api::{self, Ctx, Reply};
use crate::db::Store;
use crate::runtime::RuntimeManager;
use crate::runtime::mode;
use crate::runtime::storage;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread;
use std::time::Duration;
use tiny_http::{Header, Method, Response, Server, StatusCode};

include!(concat!(env!("OUT_DIR"), "/embedded_web.rs"));

const JSON_BODY_BYTES: usize = 1024 * 1024;
const FEEDBACK_BODY_BYTES: usize = 4 * 1024 * 1024;
const UPLOAD_BODY_BYTES: usize = 16 * 1024 * 1024;
const REQUEST_QUEUE: usize = 64;
const HEALTH_QUEUE: usize = 8;
const HEALTH_WORKERS: usize = 1;
const SSE_SUBSCRIBERS: usize = 16;
const STREAM_RESPONSES: usize = 8;

static ACTIVE_STREAMS: AtomicUsize = AtomicUsize::new(0);

struct StreamSlot;

impl StreamSlot {
    fn acquire() -> Option<Self> {
        ACTIVE_STREAMS
            .try_update(Ordering::SeqCst, Ordering::Relaxed, |n| {
                (n < STREAM_RESPONSES).then_some(n + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        ACTIVE_STREAMS.fetch_sub(1, Ordering::Relaxed);
    }
}
const PAGE_CONTENT_POLICY: &str = "img-src 'self' data: blob: https://logos.composio.dev/api/ https://assets.composio.dev/logos/; media-src 'self' data: blob:";
const AUTH_COOKIE_NAME: &str = "nod_desktop";
const AUTH_HEADER_NAME: &str = "x-nod-desktop-token";

pub struct LocalServer {
    pub origin: String,
    #[allow(dead_code)]
    pub port: u16,
    pub auth_token: String,
    pub owner_id: String,
    bootstrap_nonce: String,
    pub store: Arc<Store>,
    pub live: Arc<Live>,
    pub runtime: Arc<RuntimeManager>,
}

const BROWSERS_REMEMBERED: usize = 100;

pub struct Live {
    subscribers: Mutex<Vec<(u64, Sender<String>)>>,
    active_sse: AtomicUsize,
    next_id: AtomicU64,
    origin: OnceLock<String>,
    runtime: OnceLock<Weak<RuntimeManager>>,
    browsers: Mutex<Vec<Value>>,
    revision: Mutex<Option<String>>,
    job_texts: OnceLock<Arc<dyn api::job_text::JobTexts>>,
    #[cfg(feature = "desktop")]
    phone: OnceLock<Arc<crate::phone::Phone>>,
}

impl Default for Live {
    fn default() -> Self {
        Self::new()
    }
}

impl Live {
    pub fn new() -> Self {
        Self {
            subscribers: Mutex::new(Vec::new()),
            active_sse: AtomicUsize::new(0),
            next_id: AtomicU64::new(1),
            origin: OnceLock::new(),
            runtime: OnceLock::new(),
            browsers: Mutex::new(Vec::new()),
            revision: Mutex::new(None),
            job_texts: OnceLock::new(),
            #[cfg(feature = "desktop")]
            phone: OnceLock::new(),
        }
    }

    #[cfg(feature = "desktop")]
    pub fn set_phone(&self, phone: Arc<crate::phone::Phone>) {
        let _ = self.phone.set(phone);
    }

    #[cfg(feature = "desktop")]
    pub fn phone(&self) -> Option<&Arc<crate::phone::Phone>> {
        self.phone.get()
    }

    pub fn set_job_texts(&self, texts: Arc<dyn api::job_text::JobTexts>) {
        let _ = self.job_texts.set(texts);
    }

    pub fn job_texts(&self) -> Option<&dyn api::job_text::JobTexts> {
        self.job_texts.get().map(|texts| &**texts)
    }

    pub fn set_runtime(&self, runtime: Weak<RuntimeManager>) {
        let _ = self.runtime.set(runtime);
    }

    pub fn runtime(&self) -> Option<Arc<RuntimeManager>> {
        self.runtime.get()?.upgrade()
    }

    pub fn set_browser_thread(&self, thread: &str) {
        self.set_browser_state(thread, None);
    }

    pub fn set_browser_state(&self, thread: &str, title: Option<&str>) {
        let thread = thread.trim();
        if thread.is_empty() {
            return;
        }
        let thread: String = thread.chars().take(100).collect();
        let Ok(mut browsers) = self.browsers.lock() else {
            return;
        };
        let previous = browsers
            .iter()
            .position(|state| state["browserId"] == json!(thread))
            .map(|at| browsers.remove(at));
        let title = title
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.chars().take(100).collect::<String>())
            .unwrap_or_else(|| {
                previous
                    .as_ref()
                    .and_then(|state| state["title"].as_str())
                    .unwrap_or_default()
                    .to_string()
            });
        browsers.push(json!({
            "browserId": thread,
            "title": title,
            "status": "running",
            "lastActivityAt": storage::now_iso(),
        }));
        if browsers.len() > BROWSERS_REMEMBERED {
            browsers.remove(0);
        }
    }

    pub fn close_browser_state(&self, thread: &str) {
        if let Ok(mut browsers) = self.browsers.lock()
            && let Some(state) = browsers
                .iter_mut()
                .find(|state| state["browserId"] == json!(thread))
        {
            state["status"] = json!("closed");
        }
    }

    pub fn browser_states(&self) -> Vec<Value> {
        self.browsers
            .lock()
            .map(|browsers| browsers.iter().rev().cloned().collect())
            .unwrap_or_default()
    }

    pub fn browser_state(&self) -> Option<Value> {
        self.browser_states().into_iter().next()
    }

    pub fn browser_thread(&self) -> Option<String> {
        self.browser_state().and_then(|state| {
            state
                .get("browserId")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
    }

    pub fn set_origin(&self, value: String) {
        let _ = self.origin.set(value);
    }

    pub fn origin(&self) -> &str {
        self.origin
            .get()
            .map(String::as_str)
            .unwrap_or("http://127.0.0.1:3000")
    }

    pub fn event_revision(&self) -> String {
        self.revision
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(crate::util::uuid)
            .clone()
    }

    pub fn broadcast(&self, value: &Value) {
        if value.get("type").and_then(Value::as_str) != Some("trace") {
            *self
                .revision
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        }
        let payload = format!("data: {value}\n\n");
        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.retain(|(_, sender)| sender.send(payload.clone()).is_ok());
        }
    }

    pub fn notify(&self, topic: &str) {
        self.broadcast(&json!({ "type": "refresh", "topic": topic }));
    }
}

struct ServerContext {
    port: u16,
    auth_token: String,
    owner_id: String,
    bootstrap_nonce: String,
    bootstrap_used: AtomicBool,
    store: Arc<Store>,
    live: Arc<Live>,
    runtime: Arc<RuntimeManager>,
    web_root: Option<PathBuf>,
    public_origin: Option<String>,
    queue_depth: AtomicUsize,
    is_server: bool,
}

impl LocalServer {
    pub fn start_bound(host: &str, port: u16) -> Result<Self, Box<dyn std::error::Error>> {
        let store = Arc::new(
            Store::open().map_err(|error| format!("Could not open local storage: {error}"))?,
        );
        Self::start_with_store_bound(store, host, port)
    }

    #[cfg(test)]
    pub fn start_with_store(store: Arc<Store>) -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with_store_bound(store, "127.0.0.1", 0)
    }

    pub fn start_with_store_bound(
        store: Arc<Store>,
        bind_host: &str,
        bind_port: u16,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        crate::api::settle_onboarding(&store);
        let public_origin = configured_public_origin();
        let is_server = mode::server_runtime().is_some();
        let auth_env = std::env::var("NOD_AUTH_TOKEN").ok();
        let remote_opt_in = std::env::var("NOD_REMOTE_ACCESS").ok();
        validate_bind_policy(
            is_server,
            bind_host,
            remote_opt_in.as_deref(),
            public_origin.as_deref(),
            auth_env.as_deref(),
        )
        .map_err(std::io::Error::other)?;
        let auth_token = configured_auth_token(auth_env).map_err(std::io::Error::other)?;
        let bootstrap_nonce = storage::try_random_hex(32).map_err(|error| {
            std::io::Error::other(format!("Could not generate bootstrap token: {error}"))
        })?;

        let web_root = find_web_root();
        let addr = format!("{bind_host}:{bind_port}");
        let server =
            Server::http(&addr).map_err(|error| format!("Failed to bind local server: {error}"))?;
        let port = server
            .server_addr()
            .to_ip()
            .ok_or("No bound server address")?
            .port();
        let origin_host = if bind_host == "0.0.0.0" {
            "127.0.0.1"
        } else {
            bind_host
        };
        let origin = public_origin
            .clone()
            .unwrap_or_else(|| format!("http://{origin_host}:{port}"));

        api::vault_key::install(&store)?;
        api::seed(store.as_ref());
        api::job_postings::setup(&store, api::OWNER);
        api::job_openings::adopt(&store, api::OWNER);
        let live = Arc::new(Live::new());
        live.set_origin(origin.clone());
        api::chrome_browser::start_if_enabled(&store, &live);
        #[cfg(feature = "desktop")]
        if !is_server {
            api::devices::attach(&store, &live, port, &auth_token);
        }
        let runtime = RuntimeManager::new(Arc::clone(&live));
        api::channels::ensure_background_listeners(Arc::clone(&store), Arc::clone(&live));
        let owner_id = api::OWNER.to_string();

        let shared = Arc::new(ServerContext {
            port,
            auth_token: auth_token.clone(),
            owner_id: owner_id.clone(),
            bootstrap_nonce: bootstrap_nonce.clone(),
            bootstrap_used: AtomicBool::new(false),
            store: Arc::clone(&store),
            live: Arc::clone(&live),
            runtime: Arc::clone(&runtime),
            web_root,
            public_origin,
            queue_depth: AtomicUsize::new(0),
            is_server,
        });

        let (req_tx, req_rx) = mpsc::sync_channel::<tiny_http::Request>(REQUEST_QUEUE);
        let (health_tx, health_rx) = mpsc::sync_channel::<tiny_http::Request>(HEALTH_QUEUE);
        let req_rx = Arc::new(Mutex::new(req_rx));
        let health_rx = Arc::new(Mutex::new(health_rx));
        let worker_count = request_worker_count();
        for _ in 0..worker_count {
            spawn_worker(Arc::clone(&req_rx), Arc::clone(&shared));
        }
        for _ in 0..HEALTH_WORKERS {
            spawn_worker(Arc::clone(&health_rx), Arc::clone(&shared));
        }

        thread::spawn(move || {
            for request in server.incoming_requests() {
                let path = request.url().split('?').next().unwrap_or("/");
                if path == "/api/events" {
                    if !try_acquire_sse_slot(&shared.live) {
                        send_json_error(request, 503, "SSE subscriber capacity exhausted", None);
                        continue;
                    }
                    let ctx = Arc::clone(&shared);
                    thread::spawn(move || handle_live_events(request, &ctx));
                } else {
                    let health = route_class_for(path) == "health";
                    let sender = if health { &health_tx } else { &req_tx };
                    shared.queue_depth.fetch_add(1, Ordering::Relaxed);
                    match sender.try_send(request) {
                        Ok(()) => {}
                        Err(TrySendError::Full(req)) | Err(TrySendError::Disconnected(req)) => {
                            shared.queue_depth.fetch_sub(1, Ordering::Relaxed);
                            send_json_error(req, 503, "request capacity exhausted", None);
                        }
                    }
                }
            }
        });

        Ok(Self {
            origin,
            port,
            auth_token,
            owner_id,
            bootstrap_nonce,
            store,
            live,
            runtime,
        })
    }

    pub fn start_scheduler(&self) {
        self.live
            .set_job_texts(Arc::new(api::job_text::create_job_texts(None)));
        api::job_postings::watch(Arc::clone(&self.store), Arc::clone(&self.live));
        crate::api::schedules::start_scheduler(Arc::clone(&self.store), Arc::clone(&self.live));
        crate::api::account::start_catalog_refresh(Arc::clone(&self.store), Arc::clone(&self.live));
    }

    pub fn bootstrap_url(&self, next_path: &str) -> String {
        let safe_next = safe_boot_target(next_path);
        format!(
            "{}/__nod_boot?t={}&next={}",
            self.origin,
            self.bootstrap_nonce,
            crate::util::url_encode_component(safe_next)
        )
    }
}

const BOOT_TARGETS: [&str; 4] = [
    "/",
    "/setup.html",
    "/setup.html?firstSetup=true",
    "/onboarding?welcome=complete",
];

fn safe_boot_target(next: &str) -> &'static str {
    BOOT_TARGETS
        .iter()
        .find(|target| **target == next)
        .copied()
        .unwrap_or("/")
}

fn spawn_worker(rx: Arc<Mutex<Receiver<tiny_http::Request>>>, ctx: Arc<ServerContext>) {
    thread::spawn(move || {
        loop {
            let next = {
                let Ok(guard) = rx.lock() else {
                    break;
                };
                guard.recv()
            };
            let Ok(request) = next else {
                break;
            };
            ctx.queue_depth.fetch_sub(1, Ordering::Relaxed);
            handle_request(request, &ctx);
        }
    });
}

fn handle_request(mut request: tiny_http::Request, ctx: &ServerContext) {
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    let mut query = url
        .split_once('?')
        .map(|(_, q)| parse_query(q))
        .unwrap_or_default();
    query.remove("__x_nod_bridge");
    query.remove("__req_origin");
    query.remove(api::account::INITIAL_STATE_QUERY);
    if let Some(bridge_hdr) = request_header(&request, "X-Nod-Bridge") {
        query.insert("__x_nod_bridge".to_string(), bridge_hdr.to_string());
    }
    if request_header(&request, "X-Nod-Initial-State") == Some("chat") {
        query.insert(
            api::account::INITIAL_STATE_QUERY.to_string(),
            "chat".to_string(),
        );
    }

    if api::job_helper::is_route(&path) {
        handle_helper(request, ctx, &url, &path);
        return;
    }

    let host_ok = host_allowed_with_public(
        request_header(&request, "Host"),
        ctx.port,
        ctx.public_origin.as_deref(),
    );
    let req_origin = request_header(&request, "Origin").map(str::to_string);
    if let Some(origin_hdr) = req_origin.as_deref() {
        query.insert("__req_origin".to_string(), origin_hdr.to_string());
    }
    let origin_ok = origin_allowed_with_public(
        req_origin.as_deref(),
        ctx.port,
        ctx.public_origin.as_deref(),
    );

    if !host_ok || !origin_ok {
        send_json_error(request, 403, "Request origin is not permitted.", None);
        return;
    }

    if path == "/__nod_boot" {
        handle_bootstrap(request, &query, ctx);
        return;
    }

    let cors_origin = req_origin.as_deref().filter(|value| {
        origin_allowed_with_public(Some(value), ctx.port, ctx.public_origin.as_deref())
    });

    if request.method() == &Method::Options {
        let mut response = Response::empty(StatusCode(204));
        add_security_headers(&mut response, cors_origin);
        let _ = request.respond(response);
        return;
    }

    if path == api::apps::CLIENT_METADATA_PATH && request.method() == &Method::Get {
        let reply = match api::apps::client_metadata_document(ctx.live.origin()) {
            Some(document) => Reply::ok(document),
            None => Reply::error(404, "Not found."),
        };
        send_reply(request, reply, None);
        return;
    }

    if path == "/api/access" && request.method() == &Method::Post {
        handle_access(request, ctx, cors_origin);
        return;
    }

    if !path.starts_with("/api/") {
        let page = PageRequest {
            is_server: ctx.is_server,
            authorized: is_request_authorized(&request, &ctx.auth_token),
            get: request.method() == &Method::Get,
            navigation: request_header(&request, "Sec-Fetch-Mode") == Some("navigate")
                && request_header(&request, "Sec-Fetch-Dest") == Some("document"),
        };
        let path = entry_page(&page, &url).unwrap_or(path.as_str());
        serve_static(request, path, ctx.web_root.as_deref(), cors_origin);
        return;
    }

    let oauth_callback = request.method() == &Method::Get
        && matches!(
            path.as_str(),
            "/api/apps/callback" | "/api/models/oauth/callback"
        )
        && query
            .get("state")
            .map(|s| {
                !s.is_empty()
                    && s.len() <= 128
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
            .unwrap_or(false);

    let app_connect_bridge = matches!(request.method(), &Method::Get | &Method::Post)
        && path
            .strip_prefix("/api/apps/connect/")
            .map(|cap| {
                cap.len() == 43
                    && cap
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .unwrap_or(false);
    let whatsapp_webhook = path == "/api/webhooks/whatsapp";
    let telegram_webhook = path == "/api/webhooks/telegram";
    let content_type = request_header(&request, "Content-Type")
        .unwrap_or_default()
        .to_string();
    let body_limit = body_limit_for(&path, &content_type);

    if !oauth_callback
        && !app_connect_bridge
        && !whatsapp_webhook
        && !telegram_webhook
        && !is_request_authorized(&request, &ctx.auth_token)
    {
        send_json_error(
            request,
            401,
            "Desktop authentication required.",
            cors_origin,
        );
        return;
    }

    if let Some(declared_len) = request.body_length()
        && declared_len > body_limit
    {
        send_json_error(request, 413, "Request payload exceeds limit.", cors_origin);
        return;
    }

    let deadline = std::time::Instant::now() + Duration::from_secs(BODY_READ_SECONDS);
    let body_bytes = match read_bounded_body(request.as_reader(), body_limit, deadline) {
        Ok(bytes) => bytes,
        Err(BodyFailure::TooLarge) => {
            send_json_error(
                request,
                413,
                &format!("Request payload exceeds the {body_limit} byte limit for this route."),
                cors_origin,
            );
            return;
        }
        Err(BodyFailure::TooSlow(seconds)) => {
            send_json_error(
                request,
                408,
                &format!("The request body did not arrive within {seconds} seconds."),
                cors_origin,
            );
            return;
        }
        Err(BodyFailure::Unreadable(error)) => {
            send_json_error(
                request,
                400,
                &format!("Could not read the request body: {error}"),
                cors_origin,
            );
            return;
        }
    };

    if path == "/api/webhooks/whatsapp" && request.method() == &Method::Post {
        let signature = request_header(&request, "X-Hub-Signature-256").map(str::to_string);
        if !api::channels::whatsapp_signature_matches(
            ctx.store.as_ref(),
            signature.as_deref(),
            &body_bytes,
        ) {
            send_json_error(request, 403, "Invalid WhatsApp webhook signature.", None);
            return;
        }
    }

    if telegram_webhook && request.method() == &Method::Post {
        let secret =
            request_header(&request, "X-Telegram-Bot-Api-Secret-Token").map(str::to_string);
        if !api::channels::telegram_secret_matches(ctx.store.as_ref(), secret.as_deref()) {
            send_json_error(request, 401, "Invalid Telegram webhook secret.", None);
            return;
        }
        if let Some(secret) = secret {
            query.insert("secret".to_string(), secret);
        }
    }

    let body = if body_bytes.is_empty() {
        Value::Null
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(body) => body,
            Err(error) if content_type.starts_with("application/json") => {
                send_json_error(
                    request,
                    400,
                    &format!("The request body is not valid JSON: {error}"),
                    cors_origin,
                );
                return;
            }
            Err(_) => Value::Null,
        }
    };
    if contains_nul(&body)
        || path.contains('\0')
        || query
            .iter()
            .any(|(k, v)| k.contains('\0') || v.contains('\0'))
    {
        send_json_error(
            request,
            400,
            "Text cannot contain a null character (U+0000). Remove it and try again.",
            cors_origin,
        );
        return;
    }
    if request_header(&request, "X-Nod-Phone").is_some()
        && api::devices::widens_computer_access(&path, &body)
    {
        send_json_error(
            request,
            403,
            "This can be turned on only on your computer.",
            cors_origin,
        );
        return;
    }
    let method = request.method().as_str().to_string();
    let _route_class = route_class_for(&path);
    let _payload_bucket = payload_size_bucket(body_bytes.len());
    let _queue_depth = ctx.queue_depth.load(Ordering::Relaxed);
    let api_ctx = Ctx {
        method: &method,
        path: &path,
        query: &query,
        body,
        body_bytes: &body_bytes,
        content_type: &content_type,
        store: &ctx.store,
        live: &ctx.live,
        runtime: &ctx.runtime,
        owner: &ctx.owner_id,
    };
    send_reply(request, api::dispatch(&api_ctx), cors_origin);
}

fn handle_helper(mut request: tiny_http::Request, ctx: &ServerContext, url: &str, path: &str) {
    let limit = api::job_helper::body_limit(path);
    if request.body_length().is_some_and(|length| length > limit) {
        send_json_error(request, 413, "Request payload exceeds limit.", None);
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(BODY_READ_SECONDS);
    let body = match read_bounded_body(request.as_reader(), limit, deadline) {
        Ok(body) => body,
        Err(BodyFailure::TooLarge) => {
            send_json_error(request, 413, "Request payload exceeds limit.", None);
            return;
        }
        Err(BodyFailure::TooSlow(seconds)) => {
            send_json_error(
                request,
                408,
                &format!("The request body did not arrive within {seconds} seconds."),
                None,
            );
            return;
        }
        Err(BodyFailure::Unreadable(error)) => {
            send_json_error(
                request,
                400,
                &format!("Could not read the request body: {error}"),
                None,
            );
            return;
        }
    };
    let peer = request.remote_addr().map(|address| address.ip());
    let peer_text = peer.map(|ip| ip.to_string()).unwrap_or_default();
    let method = request.method().as_str().to_string();
    let reply = {
        let incoming = api::job_helper::Incoming {
            method: &method,
            url,
            host: request_header(&request, "Host"),
            origin: request_header(&request, "Origin"),
            fetch_site: request_header(&request, "Sec-Fetch-Site"),
            helper: request_header(&request, "X-Nod-Helper"),
            time: request_header(&request, "X-Nod-Time"),
            signature: request_header(&request, "X-Nod-Signature"),
            peer: &peer_text,
            peer_is_loopback: peer.is_some_and(|ip| ip.is_loopback()),
            port: ctx.port,
            body: &body,
        };
        api::job_helper::handle_helper(
            &ctx.store,
            &ctx.live,
            &ctx.runtime,
            &ctx.owner_id,
            &incoming,
        )
    };
    send_reply(request, reply, None);
}

fn handle_bootstrap(
    request: tiny_http::Request,
    query: &HashMap<String, String>,
    ctx: &ServerContext,
) {
    let token_matches = query
        .get("t")
        .map(|v| constant_time_eq(v, &ctx.bootstrap_nonce))
        .unwrap_or(false);
    if !token_matches {
        send_json_error(request, 403, "Invalid desktop bootstrap token.", None);
        return;
    }
    if ctx
        .bootstrap_used
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        send_json_error(request, 403, "Desktop bootstrap token already used.", None);
        return;
    }
    let next = safe_boot_target(query.get("next").map(String::as_str).unwrap_or("/"));
    let cookie = format!(
        "{AUTH_COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/",
        auth_cookie_value(&ctx.auth_token)
    );
    let mut headers = Vec::new();
    push_header(&mut headers, "Location", next);
    push_header(&mut headers, "Set-Cookie", &cookie);
    push_header(&mut headers, "Cache-Control", "no-store");
    let mut response = Response::empty(StatusCode(302));
    for hdr in headers {
        response.add_header(hdr);
    }
    add_security_headers(&mut response, None);
    let _ = request.respond(response);
}

fn handle_access(mut request: tiny_http::Request, ctx: &ServerContext, cors_origin: Option<&str>) {
    let mut body = Vec::new();
    let mut limited = request.as_reader().take(8_193);
    if limited.read_to_end(&mut body).is_err() || body.len() > 8_192 {
        send_json_error(
            request,
            413,
            "The access request is too large.",
            cors_origin,
        );
        return;
    }
    let key = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|value| {
            value
                .get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .map(str::to_string)
        });
    let Some(key) = key.filter(|value| !value.is_empty()) else {
        send_json_error(request, 400, "Enter the server token.", cors_origin);
        return;
    };
    if !constant_time_eq(&key, &ctx.auth_token) {
        send_json_error(
            request,
            401,
            "That server token is not correct.",
            cors_origin,
        );
        return;
    }
    let secure = ctx
        .public_origin
        .as_deref()
        .is_some_and(|origin| origin.trim().to_ascii_lowercase().starts_with("https://"));
    let cookie = format!(
        "{AUTH_COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000{}",
        auth_cookie_value(&ctx.auth_token),
        if secure { "; Secure" } else { "" }
    );
    let mut response = Response::empty(StatusCode(204));
    let mut headers = Vec::new();
    push_header(&mut headers, "Set-Cookie", &cookie);
    push_header(&mut headers, "Cache-Control", "no-store");
    for hdr in headers {
        response.add_header(hdr);
    }
    add_security_headers(&mut response, cors_origin);
    let _ = request.respond(response);
}

struct SseSlotGuard {
    live: Arc<Live>,
}

impl Drop for SseSlotGuard {
    fn drop(&mut self) {
        self.live.active_sse.fetch_sub(1, Ordering::Relaxed);
    }
}

fn try_acquire_sse_slot(live: &Live) -> bool {
    let mut current = live.active_sse.load(Ordering::Relaxed);
    loop {
        if current >= SSE_SUBSCRIBERS {
            return false;
        }
        match live.active_sse.compare_exchange_weak(
            current,
            current + 1,
            Ordering::SeqCst,
            Ordering::Relaxed,
        ) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
}

fn request_worker_count() -> usize {
    thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(2)
        .saturating_mul(2)
        .clamp(4, 16)
}

fn body_limit_for(path: &str, content_type: &str) -> usize {
    let ct_lower = content_type.to_ascii_lowercase();
    if ct_lower.starts_with("multipart/form-data")
        || path.starts_with("/api/uploads")
        || path == "/api/messages"
        || path.starts_with("/api/audio")
        || path.starts_with("/api/speech")
        || path.starts_with("/api/jobs/cvs")
        || path.starts_with("/api/memory/import")
        || path.starts_with("/api/local-files")
        || path.starts_with("/api/pages")
    {
        UPLOAD_BODY_BYTES
    } else if path.starts_with("/api/feedback") {
        FEEDBACK_BODY_BYTES
    } else {
        JSON_BODY_BYTES
    }
}

fn route_class_for(path: &str) -> &'static str {
    if path == "/api/events" {
        "sse"
    } else if path == "/api/desktop/status" || path == "/api/health" {
        "health"
    } else if path.starts_with("/api/webhooks/") {
        "webhook"
    } else if path.starts_with("/api/approvals") || path.starts_with("/api/computer-use") {
        "trust"
    } else if path.starts_with("/api/feedback") {
        "feedback"
    } else {
        "api"
    }
}

fn payload_size_bucket(len: usize) -> &'static str {
    if len == 0 {
        "0"
    } else if len <= 16 * 1024 {
        "<=16KiB"
    } else if len <= 256 * 1024 {
        "<=256KiB"
    } else if len <= JSON_BODY_BYTES {
        "<=1MiB"
    } else if len <= FEEDBACK_BODY_BYTES {
        "<=4MiB"
    } else {
        ">4MiB"
    }
}

fn handle_live_events(request: tiny_http::Request, ctx: &ServerContext) {
    let _slot_guard = SseSlotGuard {
        live: Arc::clone(&ctx.live),
    };
    let host_ok = host_allowed_with_public(
        request_header(&request, "Host"),
        ctx.port,
        ctx.public_origin.as_deref(),
    );
    let req_origin = request_header(&request, "Origin").map(str::to_string);
    let origin_ok = origin_allowed_with_public(
        req_origin.as_deref(),
        ctx.port,
        ctx.public_origin.as_deref(),
    );
    let cors_origin = req_origin.as_deref().filter(|value| {
        origin_allowed_with_public(Some(value), ctx.port, ctx.public_origin.as_deref())
    });

    if !host_ok || !origin_ok {
        send_json_error(request, 403, "Event stream origin not allowed.", None);
        return;
    }
    if !is_request_authorized(&request, &ctx.auth_token) {
        send_json_error(
            request,
            401,
            "Desktop authentication required.",
            cors_origin,
        );
        return;
    }

    let id = ctx.live.next_id.fetch_add(1, Ordering::Relaxed);
    let (sender, receiver) = mpsc::channel();
    if let Ok(mut subscribers) = ctx.live.subscribers.lock() {
        subscribers.push((id, sender));
    }
    let joined = json!({ "type": "refresh", "eventRevision": ctx.live.event_revision() });
    let mut headers = Vec::new();
    push_header(
        &mut headers,
        "Content-Type",
        "text/event-stream; charset=utf-8",
    );
    push_header(&mut headers, "Cache-Control", "no-store, no-transform");
    push_header(&mut headers, "Connection", "keep-alive");
    push_header(&mut headers, "X-Accel-Buffering", "no");

    let mut response = Response::new(
        StatusCode(200),
        headers,
        EventStream {
            receiver,
            buffer: sse_frame(&format!("data: {joined}\n\n")),
            offset: 0,
        },
        None,
        None,
    );
    add_security_headers(&mut response, cors_origin);
    let _ = request.respond(response);
    if let Ok(mut subscribers) = ctx.live.subscribers.lock() {
        subscribers.retain(|(subscriber, _)| *subscriber != id);
    }
}

fn send_reply(request: tiny_http::Request, reply: Reply, cors_origin: Option<&str>) {
    let Reply {
        status,
        body,
        raw,
        stream,
        location,
        extra_headers,
    } = reply;
    let mut headers = Vec::new();
    if let Some(location) = location.as_deref() {
        push_header(&mut headers, "Location", location);
    }
    if let Some((reader, content_type)) = stream {
        let Some(slot) = StreamSlot::acquire() else {
            send_json_error(request, 503, "stream capacity exhausted", cors_origin);
            return;
        };
        push_header(&mut headers, "Content-Type", &content_type);
        push_header(&mut headers, "Cache-Control", "no-store, no-transform");
        for (name, val) in &extra_headers {
            push_header(&mut headers, name, val);
        }
        let mut response = Response::new(StatusCode(status), headers, reader, None, None);
        add_security_headers(&mut response, cors_origin);
        thread::spawn(move || {
            let _slot = slot;
            let _ = request.respond(response);
        });
        return;
    }
    let (bytes, content_type) = raw.unwrap_or_else(|| {
        (
            body.to_string().into_bytes(),
            "application/json; charset=utf-8".to_string(),
        )
    });
    let accepts_gzip = request_header(&request, "Accept-Encoding").is_some_and(accepts_gzip);
    let is_download = extra_headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("Content-Disposition"));
    let (bytes, compressed) = if accepts_gzip && !is_download && is_compressible(&content_type) {
        compress_body(bytes)
    } else {
        (bytes, false)
    };
    let length = bytes.len();
    push_header(&mut headers, "Content-Type", &content_type);
    push_header(&mut headers, "Cache-Control", "no-store");
    if compressed {
        push_header(&mut headers, "Content-Encoding", "gzip");
    }
    push_header(&mut headers, "Vary", "Accept-Encoding");
    for (name, val) in &extra_headers {
        push_header(&mut headers, name, val);
    }
    let mut response = Response::new(
        StatusCode(status),
        headers,
        std::io::Cursor::new(bytes),
        Some(length),
        None,
    );
    add_security_headers(&mut response, cors_origin);
    let _ = request.respond(response);
}

const COMPRESS_MIN_BYTES: usize = 1024;
const COMPRESS_MAX_BYTES: usize = 16 * 1024 * 1024;
const BODY_READ_SECONDS: u64 = 300;
const BODY_CHUNK_BYTES: usize = 64 * 1024;

fn is_compressible(content_type: &str) -> bool {
    let kind = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    kind == "application/json"
        || kind == "application/javascript"
        || kind == "image/svg+xml"
        || (kind.starts_with("text/") && kind != "text/event-stream")
}

enum BodyFailure {
    TooLarge,
    TooSlow(u64),
    Unreadable(String),
}

fn read_bounded_body(
    reader: &mut dyn Read,
    limit: usize,
    deadline: std::time::Instant,
) -> Result<Vec<u8>, BodyFailure> {
    let mut body = Vec::new();
    let mut chunk = vec![0u8; BODY_CHUNK_BYTES.min(limit + 1)];
    loop {
        if std::time::Instant::now() >= deadline {
            return Err(BodyFailure::TooSlow(BODY_READ_SECONDS));
        }
        let wanted = chunk.len().min(limit + 1 - body.len());
        let count = reader
            .read(&mut chunk[..wanted])
            .map_err(|error| BodyFailure::Unreadable(error.to_string()))?;
        if count == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&chunk[..count]);
        if body.len() > limit {
            return Err(BodyFailure::TooLarge);
        }
    }
}

fn accepts_gzip(value: &str) -> bool {
    accepts_encoding(value, "gzip")
}

fn accepts_encoding(value: &str, encoding: &str) -> bool {
    value.split(',').any(|part| {
        let mut pieces = part.split(';');
        let coding = pieces.next().unwrap_or_default().trim();
        if !coding.eq_ignore_ascii_case(encoding) {
            return false;
        }
        pieces
            .filter_map(|parameter| parameter.trim().strip_prefix("q="))
            .all(|quality| quality.trim().parse::<f32>().is_ok_and(|q| q > 0.0))
    })
}

fn compress_body(bytes: Vec<u8>) -> (Vec<u8>, bool) {
    if bytes.len() < COMPRESS_MIN_BYTES || bytes.len() > COMPRESS_MAX_BYTES {
        return (bytes, false);
    }
    let mut encoder = flate2::write::GzEncoder::new(
        Vec::with_capacity(bytes.len() / 4),
        flate2::Compression::fast(),
    );
    if encoder.write_all(&bytes).is_err() {
        return (bytes, false);
    }
    match encoder.finish() {
        Ok(packed) if packed.len() < bytes.len() => (packed, true),
        _ => (bytes, false),
    }
}

fn send_json_error(
    request: tiny_http::Request,
    status: u16,
    message: &str,
    cors_origin: Option<&str>,
) {
    send_reply(request, Reply::error(status, message), cors_origin);
}

fn request_header<'a>(request: &'a tiny_http::Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

fn auth_cookie_value(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_request_authorized(request: &tiny_http::Request, expected_token: &str) -> bool {
    if let Some(value) = request_header(request, AUTH_HEADER_NAME)
        && constant_time_eq(value.trim(), expected_token)
    {
        return true;
    }
    if let Some(auth) = request_header(request, "Authorization")
        && let Some(bearer) = auth
            .strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
        && constant_time_eq(bearer.trim(), expected_token)
    {
        return true;
    }
    let session = auth_cookie_value(expected_token);
    if let Some(cookie_header) = request_header(request, "Cookie") {
        for part in cookie_header.split(';') {
            if let Some((name, val)) = part.trim().split_once('=')
                && name.trim() == AUTH_COOKIE_NAME
                && (constant_time_eq(val.trim(), expected_token)
                    || constant_time_eq(val.trim(), &session))
            {
                return true;
            }
        }
    }
    false
}

fn is_loopback_bind(bind_host: &str) -> bool {
    matches!(
        bind_host.trim().to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

fn is_loopback_origin(origin: &str) -> bool {
    let lower = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("http://") else {
        return false;
    };
    let host = if let Some(after) = rest.strip_prefix("[::1]") {
        if after.is_empty() {
            return true;
        }
        let Some(port) = after.strip_prefix(':') else {
            return false;
        };
        return !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
    } else if let Some((h, port)) = rest.split_once(':') {
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        h
    } else {
        rest
    };
    matches!(host, "127.0.0.1" | "localhost")
}

fn validate_bind_policy(
    is_server: bool,
    bind_host: &str,
    remote_opt_in: Option<&str>,
    public_origin: Option<&str>,
    auth_token_env: Option<&str>,
) -> Result<(), String> {
    if is_loopback_bind(bind_host) {
        return Ok(());
    }
    if !is_server {
        return Err(
            "Desktop mode only permits loopback bindings (127.0.0.1 or localhost).".to_string(),
        );
    }
    if remote_opt_in.map(str::trim) != Some("1") {
        return Err("Headless remote binding requires NOD_REMOTE_ACCESS=1.".to_string());
    }
    let Some(origin) = public_origin else {
        return Err("Headless remote binding requires NOD_PUBLIC_ORIGIN=https://...".to_string());
    };
    if !origin.to_ascii_lowercase().starts_with("https://") && !is_loopback_origin(origin) {
        return Err(
            "Headless remote binding requires an https:// or loopback NOD_PUBLIC_ORIGIN."
                .to_string(),
        );
    }
    let Some(token) = auth_token_env else {
        return Err("Headless remote binding requires a strong NOD_AUTH_TOKEN.".to_string());
    };
    configured_auth_token(Some(token.to_string())).map(|_| ())
}

fn authority_matches_origin(host: &str, origin: &str) -> bool {
    origin
        .split_once("://")
        .is_some_and(|(_, authority)| host.trim().eq_ignore_ascii_case(authority))
}

fn host_allowed_with_public(host: Option<&str>, port: u16, public_origin: Option<&str>) -> bool {
    let Some(host) = host else {
        return true;
    };
    host_allowed(Some(host), port)
        || public_origin.is_some_and(|origin| authority_matches_origin(host, origin))
}

fn origin_allowed_with_public(
    origin: Option<&str>,
    port: u16,
    public_origin: Option<&str>,
) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    origin_allowed(Some(origin), port)
        || public_origin.is_some_and(|allowed| {
            origin
                .trim()
                .trim_end_matches('/')
                .eq_ignore_ascii_case(allowed.trim_end_matches('/'))
        })
}

fn host_allowed(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else {
        return true;
    };
    let lower = host.trim().to_ascii_lowercase();
    lower == format!("127.0.0.1:{port}") || lower == format!("localhost:{port}")
}

fn origin_allowed(origin: Option<&str>, port: u16) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    let lower = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    lower == format!("http://127.0.0.1:{port}") || lower == format!("http://localhost:{port}")
}

fn contains_nul(value: &Value) -> bool {
    let mut stack = vec![value];
    while let Some(item) = stack.pop() {
        match item {
            Value::String(s) if s.contains('\0') => return true,
            Value::Array(items) => stack.extend(items.iter()),
            Value::Object(map) => {
                for (k, v) in map {
                    if k.contains('\0') {
                        return true;
                    }
                    stack.push(v);
                }
            }
            _ => {}
        }
    }
    false
}

pub(crate) fn constant_time_eq(left: &str, right: &str) -> bool {
    let lb = left.as_bytes();
    let rb = right.as_bytes();
    if lb.len() != rb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in lb.iter().zip(rb.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            if key.is_empty() {
                None
            } else {
                Some((
                    crate::util::percent_decode(&key.replace('+', " ")),
                    crate::util::percent_decode(&value.replace('+', " ")),
                ))
            }
        })
        .collect()
}

struct PageRequest {
    is_server: bool,
    authorized: bool,
    get: bool,
    navigation: bool,
}

fn entry_page(page: &PageRequest, url: &str) -> Option<&'static str> {
    let path = url.split('?').next().unwrap_or(url);
    if !page.is_server
        || !page.get
        || !page.navigation
        || matches!(path, "/privacy" | "/privacy/" | "/connected.html")
    {
        return None;
    }
    if !page.authorized {
        return Some("/src/web/access.html");
    }
    (url == "/").then_some("/src/web/chat.html")
}

fn is_valid_web_root(path: &Path) -> bool {
    path.join("index.html").is_file() && path.join("setup.html").is_file()
}

fn find_web_root() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("NOD_WEB_ROOT") {
        let path = PathBuf::from(custom);
        if is_valid_web_root(&path) {
            return Some(path);
        }
    }

    let candidates = [
        PathBuf::from("web"),
        PathBuf::from("../web"),
        PathBuf::from("../../web"),
    ];

    if let Ok(exe) = std::env::current_exe()
        && let Some(directory) = exe.parent()
    {
        for candidate in &candidates {
            let path = directory.join(candidate);
            if is_valid_web_root(&path) {
                return Some(path.canonicalize().unwrap_or(path));
            }
        }
    }

    if let Ok(directory) = std::env::current_dir() {
        for candidate in &candidates {
            let path = directory.join(candidate);
            if is_valid_web_root(&path) {
                return Some(path.canonicalize().unwrap_or(path));
            }
        }
    }

    None
}

fn is_web_path(relative: &str) -> bool {
    !relative.contains(['\\', ':'])
        && Path::new(relative)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

fn serve_static(
    request: tiny_http::Request,
    path: &str,
    web_root: Option<&Path>,
    cors_origin: Option<&str>,
) {
    let relative = path.trim_start_matches('/');
    if !is_web_path(relative) {
        send_json_error(request, 404, "Not Found", cors_origin);
        return;
    }
    let candidate = if relative.is_empty() {
        "index.html"
    } else {
        relative
    };

    let brotli = request_header(&request, "Accept-Encoding")
        .is_some_and(|value| accepts_encoding(value, "br"));
    if let Some(root) = web_root {
        let file = root.join(candidate);
        if file.is_file() {
            let packed = root.join(format!("{candidate}.br"));
            if brotli && packed.is_file() {
                match fs::read(&packed) {
                    Ok(data) => serve_brotli(request, candidate, &data, cors_origin),
                    Err(_) => serve_file(request, &file, candidate, cors_origin),
                }
                return;
            }
            serve_file(request, &file, candidate, cors_origin);
            return;
        }
        let index = root.join("index.html");
        if index.is_file() {
            serve_file(request, &index, "index.html", cors_origin);
            return;
        }
    }

    if let Some(bytes) = embedded(candidate) {
        match embedded(&format!("{candidate}.br")).filter(|_| brotli) {
            Some(packed) => serve_brotli(request, candidate, packed, cors_origin),
            None => serve_bytes(request, candidate, bytes, true, cors_origin),
        }
        return;
    }
    if let Some(bytes) = embedded("index.html") {
        serve_bytes(request, "index.html", bytes, true, cors_origin);
        return;
    }

    let mut response = Response::from_string("Not Found").with_status_code(StatusCode(404));
    add_security_headers(&mut response, cors_origin);
    let _ = request.respond(response);
}

fn serve_file(request: tiny_http::Request, path: &Path, name: &str, cors_origin: Option<&str>) {
    match fs::read(path) {
        Ok(data) => serve_bytes(request, name, &data, false, cors_origin),
        Err(_) => {
            let mut response =
                Response::from_string("Error reading file").with_status_code(StatusCode(500));
            add_security_headers(&mut response, cors_origin);
            let _ = request.respond(response);
        }
    }
}

type GzipCache = Mutex<HashMap<String, Option<Arc<Vec<u8>>>>>;

fn embedded_gzip(name: &str, data: &[u8]) -> Option<Arc<Vec<u8>>> {
    static CACHE: OnceLock<GzipCache> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entry) = cache.get(name) {
        return entry.clone();
    }
    let (packed, compressed) = compress_body(data.to_vec());
    let entry = compressed.then(|| Arc::new(packed));
    cache.insert(name.to_string(), entry.clone());
    entry
}

fn serve_brotli(request: tiny_http::Request, name: &str, data: &[u8], cors_origin: Option<&str>) {
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    let mut headers = Vec::new();
    push_content_type(&mut headers, mime.as_ref());
    push_header(&mut headers, "Content-Encoding", "br");
    push_header(&mut headers, "Vary", "Accept-Encoding");
    push_header(&mut headers, "Cache-Control", cache_control(name));
    let mut response = Response::new(StatusCode(200), headers, data, Some(data.len()), None);
    add_security_headers(&mut response, cors_origin);
    let _ = request.respond(response);
}

fn push_content_type(headers: &mut Vec<Header>, mime: &str) {
    push_header(headers, "Content-Type", mime);
    if mime == "text/html" {
        push_header(headers, "Content-Security-Policy", PAGE_CONTENT_POLICY);
    }
}

fn cache_control(name: &str) -> &'static str {
    if name.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    }
}

fn serve_bytes(
    request: tiny_http::Request,
    name: &str,
    data: &[u8],
    embedded: bool,
    cors_origin: Option<&str>,
) {
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    let mut headers = Vec::new();
    push_content_type(&mut headers, mime.as_ref());
    let accepts = request_header(&request, "Accept-Encoding").is_some_and(accepts_gzip);
    let packed = if !accepts || !is_compressible(mime.as_ref()) {
        None
    } else if embedded {
        embedded_gzip(name, data)
    } else {
        match compress_body(data.to_vec()) {
            (packed, true) => Some(Arc::new(packed)),
            _ => None,
        }
    };
    let data: &[u8] = packed.as_deref().map_or(data, |packed| packed.as_slice());
    if packed.is_some() {
        push_header(&mut headers, "Content-Encoding", "gzip");
    }
    push_header(&mut headers, "Vary", "Accept-Encoding");
    push_header(&mut headers, "Cache-Control", cache_control(name));
    let mut response = Response::new(StatusCode(200), headers, data, Some(data.len()), None);
    add_security_headers(&mut response, cors_origin);
    let _ = request.respond(response);
}

struct EventStream {
    receiver: Receiver<String>,
    buffer: Vec<u8>,
    offset: usize,
}

impl Read for EventStream {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        if self.offset >= self.buffer.len() {
            self.offset = 0;
            self.buffer = match self.receiver.recv_timeout(Duration::from_secs(15)) {
                Ok(message) => sse_frame(&message),
                Err(RecvTimeoutError::Timeout) => sse_frame(": keepalive\n\n"),
                Err(RecvTimeoutError::Disconnected) => return Ok(0),
            };
        }
        let count = (self.buffer.len() - self.offset).min(output.len());
        output[..count].copy_from_slice(&self.buffer[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}

fn sse_frame(payload: &str) -> Vec<u8> {
    const FRAME: usize = 8 * 1024 + 1;
    let mut frame = Vec::with_capacity(FRAME.max(payload.len()));
    frame.extend_from_slice(payload.as_bytes());
    if frame.len() < FRAME {
        frame.resize(FRAME, b'\n');
    }
    frame
}

fn push_header(headers: &mut Vec<Header>, name: &str, value: &str) {
    if let Ok(header) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
        headers.push(header);
    }
}

fn add_security_headers<R: Read>(response: &mut Response<R>, cors_origin: Option<&str>) {
    if let Ok(hdr) = Header::from_bytes("X-Content-Type-Options", "nosniff") {
        response.add_header(hdr);
    }
    if let Ok(hdr) = Header::from_bytes("X-Frame-Options", "DENY") {
        response.add_header(hdr);
    }
    if let Some(origin) = cors_origin {
        if let Ok(hdr) = Header::from_bytes("Access-Control-Allow-Origin", origin.as_bytes()) {
            response.add_header(hdr);
        }
        if let Ok(hdr) = Header::from_bytes("Access-Control-Allow-Credentials", "true") {
            response.add_header(hdr);
        }
        if let Ok(hdr) = Header::from_bytes("Vary", "Origin") {
            response.add_header(hdr);
        }
        if let Ok(hdr) = Header::from_bytes(
            "Access-Control-Allow-Methods",
            "GET, POST, PUT, PATCH, DELETE, OPTIONS",
        ) {
            response.add_header(hdr);
        }
        if let Ok(hdr) = Header::from_bytes(
            "Access-Control-Allow-Headers",
            "Content-Type, Authorization, X-Nod-Desktop-Token",
        ) {
            response.add_header(hdr);
        }
    }
}

fn configured_auth_token(value: Option<String>) -> Result<String, String> {
    let Some(value) = value else {
        return storage::try_random_hex(32)
            .map_err(|error| format!("Could not generate authentication token: {error}"));
    };
    let token = value.trim();
    if token.len() < 32 {
        return Err("NOD_AUTH_TOKEN must be at least 32 characters long.".to_string());
    }
    if token.len() > 256 || !token.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(
            "NOD_AUTH_TOKEN must be 32 to 256 printable ASCII characters without spaces."
                .to_string(),
        );
    }
    Ok(token.to_string())
}

fn configured_public_origin() -> Option<String> {
    let value = std::env::var("NOD_PUBLIC_ORIGIN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("NOD_PUBLIC_URL").ok())?;
    valid_public_origin(&value)
}

fn valid_public_origin(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches('/');
    let (scheme, rest) = value.split_once("://")?;
    if !matches!(scheme, "https" | "http") {
        return None;
    }
    if rest.is_empty()
        || rest.contains('/')
        || rest.contains('?')
        || rest.contains('#')
        || rest.contains('@')
        || rest
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || !byte.is_ascii_graphic())
        || rest.bytes().any(|byte| {
            !(byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':' | b'[' | b']'))
        })
    {
        return None;
    }
    let default_port = if scheme == "https" { ":443" } else { ":80" };
    let rest = rest.strip_suffix(default_port).unwrap_or(rest);
    if rest.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{rest}"))
}

fn embedded(path: &str) -> Option<&'static [u8]> {
    static FILES: OnceLock<HashMap<&'static str, &'static [u8]>> = OnceLock::new();
    FILES
        .get_or_init(|| EMBEDDED_WEB.iter().copied().collect())
        .get(path)
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_json_is_gzipped_only_when_the_client_accepts_it() {
        assert!(is_compressible("application/json; charset=utf-8"));
        assert!(is_compressible("text/javascript"));
        assert!(is_compressible("image/svg+xml"));
        assert!(!is_compressible("text/event-stream"));
        assert!(!is_compressible("image/png"));
        assert!(accepts_gzip("br, gzip;q=0.5"));
        assert!(!accepts_gzip("gzip;q=0, identity"));
        assert!(!accepts_gzip("identity"));
        let body = vec![b'a'; 20_000];
        let (packed, compressed) = compress_body(body.clone());
        assert!(compressed && packed.len() < body.len());
        let mut restored = Vec::new();
        flate2::read::GzDecoder::new(packed.as_slice())
            .read_to_end(&mut restored)
            .expect("gunzip");
        assert_eq!(restored, body);
        let (small, small_compressed) = compress_body(b"{}".to_vec());
        assert!(!small_compressed && small == b"{}");
        assert!(accepts_encoding("gzip, br", "br"));
        assert!(!accepts_encoding("br;q=0, gzip", "br"));
    }

    #[test]
    fn signed_out_server_navigations_get_only_the_access_page() {
        let page = |is_server, authorized, get, navigation| PageRequest {
            is_server,
            authorized,
            get,
            navigation,
        };
        for url in ["/", "/settings", "/vault?add=1", "/src/web/chat.html"] {
            assert_eq!(
                entry_page(&page(true, false, true, true), url),
                Some("/src/web/access.html")
            );
        }
        for url in ["/privacy", "/privacy/", "/connected.html"] {
            assert_eq!(entry_page(&page(true, false, true, true), url), None);
        }
        assert_eq!(
            entry_page(&page(true, true, true, true), "/"),
            Some("/src/web/chat.html")
        );
        assert_eq!(entry_page(&page(true, true, true, true), "/?next=1"), None);
        assert_eq!(entry_page(&page(true, true, true, true), "/settings"), None);
        assert_eq!(entry_page(&page(false, false, true, true), "/"), None);
        assert_eq!(entry_page(&page(true, false, false, true), "/"), None);
        assert_eq!(entry_page(&page(true, false, true, false), "/"), None);
    }

    #[test]
    fn event_revision_changes_with_every_client_visible_event() {
        let live = Live::new();
        let joined = live.event_revision();
        assert_eq!(live.event_revision(), joined);
        live.broadcast(&json!({ "type": "trace", "turnId": "t" }));
        assert_eq!(live.event_revision(), joined);
        live.notify("chat");
        let after_refresh = live.event_revision();
        assert_ne!(after_refresh, joined);
        live.broadcast(&json!({ "type": "delta", "text": "x" }));
        assert_ne!(live.event_revision(), after_refresh);
    }

    struct Trickle(usize);

    impl Read for Trickle {
        fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(Duration::from_millis(5));
            let count = output.len().min(self.0).min(3);
            output[..count].fill(b'x');
            Ok(count)
        }
    }

    #[test]
    fn a_request_body_is_bounded_in_size_and_in_time() {
        let far = std::time::Instant::now() + Duration::from_secs(30);
        let body = read_bounded_body(&mut std::io::Cursor::new(b"hello".to_vec()), 10, far);
        assert!(matches!(body, Ok(bytes) if bytes == b"hello"));
        let big = read_bounded_body(&mut std::io::Cursor::new(vec![b'a'; 11]), 10, far);
        assert!(matches!(big, Err(BodyFailure::TooLarge)));
        let soon = std::time::Instant::now() + Duration::from_millis(40);
        let slow = read_bounded_body(&mut Trickle(usize::MAX), usize::MAX / 2, soon);
        assert!(matches!(slow, Err(BodyFailure::TooSlow(_))));
    }

    #[test]
    fn the_desktop_opens_only_its_own_first_run_pages() {
        assert_eq!(
            safe_boot_target("/onboarding?welcome=complete"),
            "/onboarding?welcome=complete"
        );
        assert_eq!(
            safe_boot_target("/setup.html?firstSetup=true"),
            "/setup.html?firstSetup=true"
        );
        assert_eq!(safe_boot_target("https://evil.example/"), "/");
        assert_eq!(safe_boot_target("/onboarding?welcome=complete&x=1"), "/");
        let query = parse_query(&format!(
            "next={}",
            crate::util::url_encode_component("/setup.html?firstSetup=true")
        ));
        assert_eq!(
            query.get("next").map(String::as_str),
            Some("/setup.html?firstSetup=true")
        );
    }

    #[test]
    fn query_values_decode_percent_escapes_and_plus() {
        let decoded =
            parse_query("path=C%3A%5CUsers%5CSara+Kim%5CDocuments%5Cinvoice.csv&plain=a%2Bb");
        assert_eq!(
            decoded.get("path").map(String::as_str),
            Some(r"C:\Users\Sara Kim\Documents\invoice.csv")
        );
        assert_eq!(decoded.get("plain").map(String::as_str), Some("a+b"));
        assert_eq!(
            parse_query("bad=%zz").get("bad").map(String::as_str),
            Some("%zz")
        );
    }

    #[test]
    fn server_token_comes_from_the_environment_and_rejects_weak_values() {
        let token = "a".repeat(64);
        assert_eq!(
            configured_auth_token(Some(token.clone())).expect("valid token"),
            token
        );
        assert_eq!(
            configured_auth_token(Some(format!(" {token} "))).expect("trimmed token"),
            token
        );
        assert!(configured_auth_token(Some("short".into())).is_err());
        assert!(configured_auth_token(Some(format!("{} with-space", "a".repeat(32)))).is_err());

        let generated = configured_auth_token(None).expect("generated token");
        assert_eq!(generated.len(), 64);
        assert!(generated.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn public_origin_accepts_origins_and_rejects_paths() {
        assert_eq!(
            valid_public_origin("https://nod.example.com/").as_deref(),
            Some("https://nod.example.com")
        );
        assert_eq!(
            valid_public_origin(" http://localhost:4310 ").as_deref(),
            Some("http://localhost:4310")
        );
        assert_eq!(
            valid_public_origin("https://nod.example.com:8443").as_deref(),
            Some("https://nod.example.com:8443")
        );
        assert_eq!(
            valid_public_origin("https://nod.example.com:443/").as_deref(),
            Some("https://nod.example.com")
        );
        assert_eq!(
            valid_public_origin("http://localhost:80/").as_deref(),
            Some("http://localhost")
        );
        assert!(valid_public_origin("ftp://nod.example.com").is_none());
        assert!(valid_public_origin("https://nod.example.com/path").is_none());
        assert!(valid_public_origin("https://nod.example.com?x=1").is_none());
        assert!(valid_public_origin("https://user@nod.example.com").is_none());
        assert!(valid_public_origin("https://nod.example.com/${PORT}").is_none());
        assert!(valid_public_origin("https://nod example.com").is_none());
        assert!(valid_public_origin("https://").is_none());
    }

    #[test]
    fn host_and_origin_reject_non_loopback() {
        assert!(host_allowed(Some("127.0.0.1:4567"), 4567));
        assert!(host_allowed(Some("localhost:4567"), 4567));
        assert!(!host_allowed(Some("evil.example:4567"), 4567));
        assert!(!host_allowed(Some("127.0.0.1:9999"), 4567));

        assert!(origin_allowed(Some("http://127.0.0.1:4567"), 4567));
        assert!(origin_allowed(Some("http://localhost:4567/"), 4567));
        assert!(!origin_allowed(Some("https://evil.example"), 4567));
        assert!(!origin_allowed(Some("http://127.0.0.1:1234"), 4567));
    }

    #[test]
    fn public_origin_extends_loopback_hosts_without_opening_others() {
        let public = Some("https://nod.example.com:8443");
        assert!(host_allowed_with_public(
            Some("nod.example.com:8443"),
            4567,
            public
        ));
        assert!(host_allowed_with_public(
            Some("NOD.EXAMPLE.COM:8443"),
            4567,
            public
        ));
        assert!(!host_allowed_with_public(
            Some("evil.example.com:8443"),
            4567,
            public
        ));
        assert!(!host_allowed_with_public(
            Some("nod.example.com"),
            4567,
            public
        ));

        assert!(origin_allowed_with_public(
            Some("https://nod.example.com:8443/"),
            4567,
            public
        ));
        assert!(!origin_allowed_with_public(
            Some("https://evil.example.com"),
            4567,
            public
        ));

        assert!(host_allowed_with_public(
            Some("127.0.0.1:4567"),
            4567,
            public
        ));
        assert!(host_allowed_with_public(None, 4567, public));
    }

    #[test]
    fn bind_policy_rejects_desktop_remote_and_headless_without_opt_in() {
        let strong = "a".repeat(32);
        assert!(validate_bind_policy(false, "127.0.0.1", None, None, None).is_ok());
        assert!(validate_bind_policy(false, "localhost", None, None, None).is_ok());
        assert!(
            validate_bind_policy(
                false,
                "0.0.0.0",
                Some("1"),
                Some("https://nod.example.com"),
                Some(&strong)
            )
            .is_err()
        );

        assert!(
            validate_bind_policy(
                true,
                "0.0.0.0",
                None,
                Some("https://nod.example.com"),
                Some(&strong)
            )
            .is_err()
        );
        assert!(validate_bind_policy(true, "0.0.0.0", Some("1"), None, Some(&strong)).is_err());
        assert!(
            validate_bind_policy(
                true,
                "0.0.0.0",
                Some("1"),
                Some("http://nod.example.com"),
                Some(&strong)
            )
            .is_err()
        );
        assert!(
            validate_bind_policy(
                true,
                "0.0.0.0",
                Some("1"),
                Some("https://nod.example.com"),
                None
            )
            .is_err()
        );
        assert!(
            validate_bind_policy(
                true,
                "0.0.0.0",
                Some("1"),
                Some("https://nod.example.com"),
                Some(&strong)
            )
            .is_ok()
        );
        assert!(
            validate_bind_policy(
                true,
                "0.0.0.0",
                Some("1"),
                Some("http://localhost:4310"),
                Some(&strong)
            )
            .is_ok()
        );
        assert!(
            validate_bind_policy(
                true,
                "0.0.0.0",
                Some("1"),
                Some("http://127.0.0.1:4310"),
                Some(&strong)
            )
            .is_ok()
        );
    }

    #[test]
    fn body_limits_and_worker_counts_are_bounded() {
        let workers = request_worker_count();
        assert!((4..=16).contains(&workers));
        assert_eq!(
            body_limit_for("/api/session", "application/json"),
            1024 * 1024
        );
        assert_eq!(
            body_limit_for("/api/feedback", "application/json"),
            4 * 1024 * 1024
        );
        assert_eq!(
            body_limit_for("/api/messages", "application/json"),
            16 * 1024 * 1024
        );
        assert_eq!(
            body_limit_for("/api/any", "multipart/form-data; boundary=x"),
            16 * 1024 * 1024
        );
        assert_eq!(route_class_for("/api/events"), "sse");
        assert_eq!(payload_size_bucket(512), "<=16KiB");
    }

    #[test]
    fn sse_slot_limit_enforces_cap_and_releases_on_drop() {
        let live = Arc::new(Live::new());
        for _ in 0..SSE_SUBSCRIBERS {
            assert!(try_acquire_sse_slot(&live));
        }
        assert!(!try_acquire_sse_slot(&live));
        {
            let _guard = SseSlotGuard {
                live: Arc::clone(&live),
            };
        }
        assert!(try_acquire_sse_slot(&live));
    }

    #[test]
    fn entropy_failure_blocks_token_generation() {
        let _guard = crate::util::fail_entropy_for_test();
        assert!(configured_auth_token(None).is_err());
    }

    #[test]
    fn slow_request_bodies_do_not_block_health_checks() {
        use std::io::Write;
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let mut sockets = Vec::new();
        for _ in 0..request_worker_count() {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            write!(
                stream,
                "POST /api/uploads HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: multipart/form-data; boundary=x\r\nContent-Length: 16000000\r\n\r\n"
            )
            .unwrap();
            stream.flush().unwrap();
            sockets.push(stream);
        }
        thread::sleep(Duration::from_millis(250));
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(3))
            .build();
        let resp = agent
            .get(&format!("http://127.0.0.1:{port}/api/health"))
            .set(AUTH_HEADER_NAME, &server.auth_token)
            .call()
            .unwrap();
        assert_eq!(resp.status(), 200);
        drop(sockets);
    }

    #[test]
    fn oversized_json_body_returns_413() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let agent = ureq::AgentBuilder::new().redirects(0).build();
        let oversized = format!(r#"{{"text":"{}"}}"#, "x".repeat(JSON_BODY_BYTES + 1024));
        let resp = agent
            .post(&format!("http://127.0.0.1:{port}/api/memory/notes"))
            .set(AUTH_HEADER_NAME, &server.auth_token)
            .set("Content-Type", "application/json")
            .send_string(&oversized)
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(resp.status(), 413);
    }

    #[test]
    fn browser_state_reports_the_thread_and_keeps_its_title() {
        let live = Live::new();
        live.set_browser_state("thread-a", Some("Find a quote"));
        let state = live.browser_state().expect("browser state");
        assert_eq!(state["browserId"], json!("thread-a"));
        assert_eq!(state["title"], json!("Find a quote"));
        assert_eq!(state["status"], json!("running"));
        assert!(
            !state["lastActivityAt"]
                .as_str()
                .unwrap_or_default()
                .is_empty()
        );
        assert_eq!(live.browser_thread().as_deref(), Some("thread-a"));

        live.set_browser_state("thread-a", None);
        assert_eq!(
            live.browser_state().unwrap()["title"],
            json!("Find a quote")
        );
        live.set_browser_state("thread-b", None);
        assert_eq!(
            live.browser_state().unwrap()["browserId"],
            json!("thread-b")
        );
        assert_eq!(live.browser_state().unwrap()["title"], json!(""));
    }

    #[test]
    fn whatsapp_webhook_bypasses_the_owner_token_only_with_a_signature() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let agent = ureq::AgentBuilder::new().redirects(0).build();

        let post = agent
            .post(&format!("http://127.0.0.1:{port}/api/webhooks/whatsapp"))
            .set("Content-Type", "application/json")
            .send_string("{}");
        assert_eq!(post.unwrap_err().into_response().unwrap().status(), 403);

        let get = agent
            .get(&format!(
                "http://127.0.0.1:{port}/api/webhooks/whatsapp?hub.mode=subscribe"
            ))
            .call();
        assert_eq!(get.unwrap_err().into_response().unwrap().status(), 403);
    }

    #[test]
    fn telegram_webhook_bypasses_the_owner_token_only_with_its_secret() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let secret = "telegram-test-secret";
        store.set_setting(
            "channel_telegram",
            &json!({
                "enabled": true,
                "tokenEnc": crate::api::vault::encrypt_secret(&crate::api::vault::place("settings/channel_telegram", "", "tokenEnc"), "123:token").unwrap(),
                "webhookSecretEnc": crate::api::vault::encrypt_secret(&crate::api::vault::place("settings/channel_telegram", "", "webhookSecretEnc"), secret).unwrap(),
                "allowedUserId": "42"
            }),
        );
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let agent = ureq::AgentBuilder::new().redirects(0).build();

        let unsigned = agent
            .post(&format!("http://127.0.0.1:{port}/api/webhooks/telegram"))
            .set("Content-Type", "application/json")
            .send_string("{\"update_id\":1}");
        assert_eq!(unsigned.unwrap_err().into_response().unwrap().status(), 401);

        let wrong = agent
            .post(&format!("http://127.0.0.1:{port}/api/webhooks/telegram"))
            .set("Content-Type", "application/json")
            .set("X-Telegram-Bot-Api-Secret-Token", "wrong")
            .send_string("{\"update_id\":1}");
        assert_eq!(wrong.unwrap_err().into_response().unwrap().status(), 401);

        let signed = agent
            .post(&format!("http://127.0.0.1:{port}/api/webhooks/telegram"))
            .set("Content-Type", "application/json")
            .set("X-Telegram-Bot-Api-Secret-Token", secret)
            .send_string("{\"update_id\":1}")
            .unwrap();
        assert_eq!(signed.status(), 200);
    }

    #[test]
    fn api_requires_valid_desktop_token_or_cookie() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let agent = ureq::AgentBuilder::new().redirects(0).build();

        let err = agent
            .get(&format!("http://127.0.0.1:{port}/api/session"))
            .call();
        assert_eq!(err.unwrap_err().into_response().unwrap().status(), 401);

        let wrong_origin = agent
            .get(&format!("http://127.0.0.1:{port}/api/session"))
            .set("Origin", "https://attacker.example")
            .set(AUTH_HEADER_NAME, &server.auth_token)
            .call();
        assert_eq!(
            wrong_origin.unwrap_err().into_response().unwrap().status(),
            403
        );

        let ok = agent
            .get(&format!("http://127.0.0.1:{port}/api/session"))
            .set(AUTH_HEADER_NAME, &server.auth_token)
            .call()
            .unwrap();
        assert_eq!(ok.status(), 200);
        assert!(ok.header("Access-Control-Allow-Origin").is_none());

        let with_cookie = agent
            .get(&format!("http://127.0.0.1:{port}/api/desktop/status"))
            .set(
                "Cookie",
                &format!("{AUTH_COOKIE_NAME}={}", server.auth_token),
            )
            .call()
            .unwrap();
        assert_eq!(with_cookie.status(), 200);
    }

    #[test]
    fn bootstrap_nonce_is_single_use_and_sets_cookie() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let boot = server.bootstrap_url("/");
        let agent = ureq::AgentBuilder::new().redirects(0).build();

        let first = agent.get(&boot).call().unwrap();
        assert_eq!(first.status(), 302);
        let set_cookie = first.header("Set-Cookie").unwrap_or_default();
        assert!(set_cookie.contains(AUTH_COOKIE_NAME));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));

        let second = agent.get(&boot).call();
        assert_eq!(second.unwrap_err().into_response().unwrap().status(), 403);
    }

    #[test]
    fn access_login_sets_a_hashed_session_cookie() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let agent = ureq::AgentBuilder::new().redirects(0).build();
        let origin = format!("http://127.0.0.1:{port}");

        let rejected = agent
            .post(&format!("{origin}/api/access"))
            .set("Origin", &origin)
            .set("Content-Type", "application/json")
            .send_string(r#"{"key":"synthetic-invalid-token"}"#);
        assert_eq!(rejected.unwrap_err().into_response().unwrap().status(), 401);

        let login = agent
            .post(&format!("{origin}/api/access"))
            .set("Origin", &origin)
            .set("Content-Type", "application/json")
            .send_string(&json!({ "key": &server.auth_token }).to_string())
            .unwrap();
        assert_eq!(login.status(), 204);
        let set_cookie = login.header("Set-Cookie").unwrap_or_default().to_string();
        assert!(set_cookie.contains(AUTH_COOKIE_NAME));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        let pair = set_cookie.split(';').next().unwrap_or_default().to_string();
        assert!(!pair.contains(&server.auth_token));
        let session = agent
            .get(&format!("{origin}/api/session"))
            .set("Cookie", &pair)
            .call()
            .unwrap();
        assert_eq!(session.status(), 200);
    }

    #[test]
    fn unready_runtime_returns_truthful_setup_required_and_blocks_events_without_auth() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let tok = &server.auth_token;
        let agent = ureq::AgentBuilder::new().redirects(0).build();

        let browser = agent
            .get(&format!("http://127.0.0.1:{port}/api/browser"))
            .set(AUTH_HEADER_NAME, tok)
            .call()
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(browser.status(), 503);
        let body: Value = serde_json::from_str(&browser.into_string().unwrap()).unwrap();
        assert_eq!(body["ready"], json!(false));
        assert_eq!(body["connected"], json!(false));
        assert_eq!(body["status"], json!("setup_required"));

        for path in ["/api/apps", "/api/channels", "/api/vault", "/api/trust"] {
            let resp = agent
                .get(&format!("http://127.0.0.1:{port}{path}"))
                .set(AUTH_HEADER_NAME, tok)
                .call()
                .unwrap();
            assert_eq!(resp.status(), 200);
        }

        let cu_get = agent
            .get(&format!("http://127.0.0.1:{port}/api/computer-use"))
            .set(AUTH_HEADER_NAME, tok)
            .call()
            .unwrap();
        assert_eq!(cu_get.status(), 200);
        let cu_body: Value = serde_json::from_str(&cu_get.into_string().unwrap()).unwrap();
        assert_eq!(cu_body["status"], json!("unavailable"));
        assert_eq!(cu_body["available"], json!(false));
        assert_eq!(cu_body["ready"], json!(false));
        assert_eq!(cu_body["allowAutomaticRetry"], json!(false));

        let cu_patch = agent
            .request(
                "PATCH",
                &format!("http://127.0.0.1:{port}/api/computer-use"),
            )
            .set(AUTH_HEADER_NAME, tok)
            .set("Content-Type", "application/json")
            .send_string(&json!({ "enabled": true }).to_string())
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(cu_patch.status(), 409);
        let cu_patch_body: Value = serde_json::from_str(&cu_patch.into_string().unwrap()).unwrap();
        assert!(cu_patch_body["error"].as_str().unwrap().contains("0.5.0"));
        assert_eq!(cu_patch_body["state"]["enabled"], json!(false));

        let events_unauth = agent
            .get(&format!("http://127.0.0.1:{port}/api/events"))
            .call()
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(events_unauth.status(), 401);

        let events_bad_origin = agent
            .get(&format!("http://127.0.0.1:{port}/api/events"))
            .set("Origin", "https://evil.example")
            .set(AUTH_HEADER_NAME, tok)
            .call()
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(events_bad_origin.status(), 403);
    }

    #[test]
    fn api_contract_shapes_prevent_react_ui_crashes() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let mut session = crate::api::session_state(&store);
        if let Some(obj) = session.as_object_mut() {
            obj.insert("onboardingCompleted".to_string(), json!(true));
        }
        store.set_setting("session", &session);
        store.set_setting("models", &json!({}));
        let server = LocalServer::start_with_store(store).unwrap();
        server.runtime.force_ready_for_test();
        let port = server.port;
        let tok = &server.auth_token;
        let agent = ureq::AgentBuilder::new().redirects(0).build();
        let post = agent
            .post(&format!("http://127.0.0.1:{port}/api/messages"))
            .set(AUTH_HEADER_NAME, tok)
            .set("Content-Type", "application/json")
            .send_string(&json!({ "text": "hello nod", "attachments": [] }).to_string())
            .unwrap();
        assert_eq!(post.status(), 200);

        let get_json = |path: &str| -> (u16, Value) {
            let resp = match agent
                .get(&format!("http://127.0.0.1:{port}{path}"))
                .set(AUTH_HEADER_NAME, tok)
                .call()
            {
                Ok(r) => r,
                Err(ureq::Error::Status(_, r)) => r,
                Err(err) => panic!("request failed for {path}: {err}"),
            };
            let status = resp.status();
            let body: Value = serde_json::from_str(&resp.into_string().unwrap()).unwrap();
            (status, body)
        };

        let (speech_status, speech) = get_json("/api/speech");
        assert_eq!(speech_status, 200);
        assert!(
            speech["voices"].is_array(),
            "VoiceSettings requires voices array: {speech}"
        );
        assert!(speech["speechReply"].is_string());

        let (mem_status, memory) = get_json("/api/memory");
        assert_eq!(mem_status, 200);
        assert!(
            memory["notes"].is_array(),
            "Memory requires notes array: {memory}"
        );
        assert!(
            memory["archive"].is_array(),
            "Memory requires archive array: {memory}"
        );
        assert!(
            memory["skills"].is_array(),
            "Memory requires skills array: {memory}"
        );

        let (cu_status, cu) = get_json("/api/computer-use");
        assert_eq!(cu_status, 200);
        assert!(cu["keptOut"].is_array());
        assert!(cu["platform"].is_string());
        assert!(
            cu["permissions"]["accessibility"].is_string(),
            "ComputerUseSettings requires permissions.accessibility: {cu}"
        );
        assert!(cu["permissions"]["screen"].is_string());

        let (keep_status, keep_out) = get_json("/api/local-files/keep-out");
        assert_eq!(keep_status, 200);
        assert!(keep_out["paths"].is_array());

        let (usage_status, usage) = get_json("/api/usage/work");
        assert_eq!(usage_status, 200);
        assert!(usage["lanes"]["chat"].is_object());

        let (models_status, models) = get_json("/api/models");
        assert_eq!(models_status, 200);
        assert!(models["connections"].is_array());
        assert!(models["routes"].is_object());

        let (state_status, state) = get_json("/api/state");
        assert_eq!(state_status, 200);
        assert!(state["messages"].is_array());
        assert!(state["turns"].is_array());
        assert!(state["tasks"].is_array());

        let (ideas_status, ideas) = get_json("/api/schedules/ideas");
        assert_eq!(ideas_status, 200);
        assert!(ideas["ideas"].is_array());

        let (jobs_status, jobs) = get_json("/api/jobs/setup");
        assert_eq!(jobs_status, 200);
        assert!(jobs.is_object());

        let (bots_status, bots) = get_json("/api/bots");
        assert_eq!(bots_status, 200);
        assert_eq!(bots["mainBotId"], json!("main"));
        assert!(bots["bots"].is_array());

        let (apps_status, apps_list) = get_json("/api/apps");
        assert_eq!(apps_status, 200);
        assert!(apps_list.is_array());

        let (catalog_status, catalog) = get_json("/api/apps/catalog");
        assert_eq!(catalog_status, 200);
        assert!(catalog.is_array());

        let (vault_status, vault_items) = get_json("/api/vault");
        assert_eq!(vault_status, 200);
        assert!(vault_items.is_array());

        let (channels_status, channels) = get_json("/api/channels");
        assert_eq!(channels_status, 200);
        assert!(channels["channels"].is_array());

        let (ch_settings_status, ch_settings) = get_json("/api/channel-settings");
        assert_eq!(ch_settings_status, 200);
        assert_eq!(ch_settings["ready"], json!(true));
        assert!(ch_settings["channels"].is_array());

        let (trust_status, trust) = get_json("/api/trust");
        assert_eq!(trust_status, 200);
        assert!(trust["entries"].is_array());
        assert!(trust["week"].is_object());
        assert!(trust["month"].is_object());

        if let Some(root) = find_web_root() {
            assert!(root.join("setup.html").is_file());
            assert!(root.join("index.html").is_file());
            assert!(root.join("logos/models/hostinger.svg").is_file());
        }
    }

    #[test]
    fn nul_characters_are_rejected_with_bad_request() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let port = server.port;
        let tok = &server.auth_token;
        let agent = ureq::AgentBuilder::new().redirects(0).build();

        let err = agent
            .post(&format!("http://127.0.0.1:{port}/api/memory/notes"))
            .set(AUTH_HEADER_NAME, tok)
            .set("Content-Type", "application/json")
            .send_string(&json!({ "text": "bad\u{0000}note" }).to_string())
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(err.status(), 400);

        let callback_err = agent
            .get(&format!(
                "http://127.0.0.1:{port}/api/apps/callback?state=invalid-state&code=abc"
            ))
            .call()
            .unwrap();
        assert_eq!(callback_err.status(), 302);
        let loc = callback_err.header("Location").unwrap_or("");
        assert!(
            loc.contains("/connected.html?connection=expired"),
            "unexpected Location: {loc}"
        );

        let callback_no_state = agent
            .get(&format!("http://127.0.0.1:{port}/api/apps/callback"))
            .call()
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(callback_no_state.status(), 401);
    }

    #[test]
    fn app_pages_are_sent_with_a_policy_against_remote_images_and_media() {
        let http = Server::http("127.0.0.1:0").unwrap();
        let port = http.server_addr().to_ip().unwrap().port();
        let serving = thread::spawn(move || {
            let page = b"<!doctype html>";
            serve_bytes(http.recv().unwrap(), "index.html", page, false, None);
            serve_brotli(http.recv().unwrap(), "src/web/chat.html", page, None);
        });
        for _ in 0..2 {
            let response = ureq::get(&format!("http://127.0.0.1:{port}/"))
                .call()
                .unwrap();
            let policy = response.header("Content-Security-Policy").unwrap();
            for directive in ["img-src 'self'", "media-src 'self'"] {
                assert!(policy.contains(directive), "{policy}");
            }
            assert!(
                !policy
                    .split([' ', ';'])
                    .any(|source| ["*", "https:", "http:"].contains(&source)),
                "{policy}"
            );
        }
        serving.join().unwrap();
    }

    #[test]
    fn static_paths_stay_under_the_web_root() {
        for path in ["index.html", "assets/app.js", "src/web/chat.html"] {
            assert!(is_web_path(path), "{path}");
        }
        for path in [
            "C:/Windows/win.ini",
            "C:secret.txt",
            "../secret",
            "assets/../../secret",
            "assets\\..\\secret",
            "index.html::$DATA",
        ] {
            assert!(!is_web_path(path), "{path}");
        }
    }

    #[test]
    fn a_malformed_json_body_is_refused_before_the_route_runs() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(store).unwrap();
        let agent = ureq::AgentBuilder::new().redirects(0).build();
        let response = agent
            .request(
                "PATCH",
                &format!("http://127.0.0.1:{}/api/computer-use", server.port),
            )
            .set(AUTH_HEADER_NAME, &server.auth_token)
            .set("Content-Type", "application/json")
            .send_string("{\"enabled\":")
            .unwrap_err()
            .into_response()
            .unwrap();
        assert_eq!(response.status(), 400);
        assert!(response.into_string().unwrap().contains("not valid JSON"));
    }
}
