use crate::llm::{ModelChoiceMeta, chatgpt_choices, stream_agent_for};
use crate::sign_in_page::sign_in_page;
use crate::util::{base64url_decode, base64url_encode, secure_random_bytes};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

pub const RECONNECT_CHATGPT: &str = "Reconnect your ChatGPT account in Settings > Models.";
pub const RESOURCE: &str = "https://api.openai.com/v1";
const ISSUER: &str = "https://auth.openai.com";
const REGISTRATION: &str = "dynamic_agent_client";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const AGENT_NAME: &str = "Nod";
const CALLBACK_PORT: u16 = 1455;
const CALLBACK_PATH: &str = "/auth/callback";
const SIGN_IN_LIFETIME: Duration = Duration::from_secs(600);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(2);
const CALLBACK_HEAD_BYTES: usize = 16 * 1024;
const ERROR_BODY_BYTES: u64 = 16_384;
const BODY_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone)]
pub struct Service {
    pub auth: String,
    pub resource: String,
    pub port: u16,
    pub nonce: Option<String>,
}

impl Default for Service {
    fn default() -> Self {
        let (auth, resource) = if cfg!(test) {
            ("http://127.0.0.1:9", "http://127.0.0.1:9/v1")
        } else {
            (ISSUER, RESOURCE)
        };
        Self {
            auth: auth.to_string(),
            resource: resource.to_string(),
            port: CALLBACK_PORT,
            nonce: None,
        }
    }
}

#[cfg(test)]
thread_local! {
    static SERVICE: std::cell::RefCell<Option<Service>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn use_service(service: Service) {
    SERVICE.with(|held| *held.borrow_mut() = Some(service));
}

pub fn service() -> Service {
    #[cfg(test)]
    if let Some(service) = SERVICE.with(|held| held.borrow().clone()) {
        return service;
    }
    Service::default()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelAuthError {
    pub message: String,
    pub requires_reconnect: bool,
    pub reason: Option<String>,
}

impl ModelAuthError {
    pub fn new(message: impl Into<String>, requires_reconnect: bool) -> Self {
        Self {
            message: message.into(),
            requires_reconnect,
            reason: None,
        }
    }

    fn because(mut self, reason: &str) -> Self {
        self.reason = Some(reason.to_string());
        self
    }
}

struct TokenRejected {
    status_code: u16,
    code: Option<String>,
}

#[derive(Clone, PartialEq)]
pub struct ChatGptCredential {
    pub access: String,
    pub refresh: String,
    pub expires: u64,
    pub account_id: String,
    pub client_id: String,
    pub id_token: String,
    pub email: Option<String>,
}

impl std::fmt::Debug for ChatGptCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ChatGptCredential(..)")
    }
}

fn bounded<'a>(value: &'a Value, field: &str, limit: usize) -> Option<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty() && text.chars().count() <= limit)
}

fn email_of(value: &Value) -> Option<String> {
    let email = value.get("email").and_then(Value::as_str)?.trim();
    let (local, domain) = email.split_once('@')?;
    let plain = !email.chars().any(|c| c.is_whitespace() || c.is_control());
    (plain
        && email.len() <= 320
        && !local.is_empty()
        && !domain.contains('@')
        && domain.split('.').count() > 1
        && domain.split('.').all(|part| !part.is_empty()))
    .then(|| email.to_string())
}

impl ChatGptCredential {
    pub fn parse(value: &Value) -> Option<Self> {
        if value.get("type").and_then(Value::as_str) != Some("oauth") {
            return None;
        }
        let expires = value
            .get("expires")
            .and_then(Value::as_f64)
            .filter(|expires| expires.is_finite() && *expires > 0.0)?;
        Some(Self {
            access: bounded(value, "access", 32_000)?.to_string(),
            refresh: bounded(value, "refresh", 32_000)?.to_string(),
            expires: expires as u64,
            account_id: bounded(value, "accountId", 1_000)?.to_string(),
            client_id: bounded(value, "clientId", 1_000)?.to_string(),
            id_token: bounded(value, "idToken", 32_000)?.to_string(),
            email: email_of(value),
        })
    }

    pub fn to_json(&self) -> Value {
        let mut value = json!({
            "type": "oauth",
            "access": self.access,
            "refresh": self.refresh,
            "expires": self.expires,
            "accountId": self.account_id,
            "clientId": self.client_id,
            "idToken": self.id_token,
        });
        if let Some(email) = &self.email {
            value["email"] = json!(email);
        }
        value
    }

    pub fn remember(&self) {
        for secret in [&self.access, &self.refresh, &self.id_token] {
            crate::runtime::errors::remember_key(secret);
        }
    }
}

fn redact(text: &str, secrets: &[&str]) -> String {
    secrets
        .iter()
        .filter(|secret| !secret.is_empty())
        .fold(text.to_string(), |text, secret| {
            text.replace(*secret, "[redacted]")
        })
}

pub fn chatgpt_credential(value: &Value) -> Result<ChatGptCredential, ModelAuthError> {
    ChatGptCredential::parse(value).ok_or_else(|| ModelAuthError::new(RECONNECT_CHATGPT, true))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn random() -> Result<String, ModelAuthError> {
    secure_random_bytes::<32>()
        .map(|bytes| base64url_encode(&bytes))
        .map_err(|_| {
            ModelAuthError::new("ChatGPT sign-in couldn’t start. Try again.", false)
                .because("random_failed")
        })
}

fn read_capped(response: ureq::Response, limit: u64) -> Option<String> {
    let mut text = String::new();
    response
        .into_reader()
        .take(limit)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

fn json_body(response: ureq::Response) -> Option<Value> {
    serde_json::from_str(&read_capped(response, BODY_BYTES)?).ok()
}

struct Token {
    access_token: String,
    refresh_token: String,
    id_token: Option<String>,
    expires_in: u64,
}

enum TokenFailure {
    Rejected(TokenRejected),
    Auth(ModelAuthError),
    Other(&'static str),
}

fn tokens(service: &Service, body: &[(&str, &str)]) -> Result<Token, TokenFailure> {
    let url = format!("{}/api/accounts/oauth/token", service.auth);
    let agent = stream_agent_for(&url).map_err(|_| TokenFailure::Other("unreachable"))?;
    let mut form = body.to_vec();
    form.push(("resource", RESOURCE));
    let response = agent
        .post(&url)
        .timeout(REQUEST_TIMEOUT)
        .set("Accept", "application/json")
        .send_form(&form);
    let response = match response {
        Ok(response) if response.status() < 300 => response,
        Ok(response) => {
            return Err(TokenFailure::Rejected(TokenRejected {
                status_code: response.status(),
                code: None,
            }));
        }
        Err(ureq::Error::Status(status_code, response)) => {
            let code = read_capped(response, ERROR_BODY_BYTES)
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|body| body.get("error")?.as_str().map(str::to_string))
                .filter(|code| {
                    (1..=64).contains(&code.len())
                        && code.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                });
            return Err(TokenFailure::Rejected(TokenRejected { status_code, code }));
        }
        Err(ureq::Error::Transport(_)) => return Err(TokenFailure::Other("unreachable")),
    };
    let token = json_body(response).ok_or(TokenFailure::Other("invalid_response"))?;
    let invalid = || TokenFailure::Other("invalid_response");
    let scope = token
        .get("scope")
        .and_then(Value::as_str)
        .filter(|scope| scope.chars().count() <= 2_000)
        .ok_or_else(invalid)?;
    let parsed = Token {
        access_token: bounded(&token, "access_token", 32_000)
            .ok_or_else(invalid)?
            .to_string(),
        refresh_token: bounded(&token, "refresh_token", 32_000)
            .ok_or_else(invalid)?
            .to_string(),
        id_token: match token.get("id_token") {
            None => None,
            Some(_) => Some(
                bounded(&token, "id_token", 32_000)
                    .ok_or_else(invalid)?
                    .to_string(),
            ),
        },
        expires_in: token
            .get("expires_in")
            .and_then(Value::as_f64)
            .filter(|seconds| *seconds > 0.0 && *seconds <= 31_536_000.0)
            .ok_or_else(invalid)? as u64,
    };
    if !scope
        .split_whitespace()
        .any(|granted| granted == PLAN_SCOPE)
    {
        return Err(TokenFailure::Auth(ModelAuthError::new(
            "Allow Nod to use your ChatGPT plan, then try again.",
            true,
        )));
    }
    Ok(parsed)
}

fn verify_id_token(
    token: &str,
    keys: &Value,
    audience: &str,
    nonce: &str,
) -> Result<Value, &'static str> {
    let parts: Vec<&str> = token.split('.').collect();
    let [header, payload, signature] = parts.as_slice() else {
        return Err("id_token_format");
    };
    let decode = |part: &str| base64url_decode(part).ok_or("id_token_format");
    let header: Value = serde_json::from_slice(&decode(header)?).map_err(|_| "id_token_format")?;
    if header.get("alg").and_then(Value::as_str) != Some("RS256") {
        return Err("id_token_algorithm");
    }
    let kid = header.get("kid").and_then(Value::as_str);
    let key = keys
        .get("keys")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|key| {
            key.get("kty").and_then(Value::as_str) == Some("RSA")
                && (kid.is_none() || key.get("kid").and_then(Value::as_str) == kid)
        })
        .ok_or("id_token_key")?;
    let number = |name: &str| {
        key.get(name)
            .and_then(Value::as_str)
            .and_then(base64url_decode)
            .ok_or("id_token_key")
    };
    let signed_length = token.len() - parts[2].len() - 1;
    ring::signature::RsaPublicKeyComponents {
        n: number("n")?,
        e: number("e")?,
    }
    .verify(
        &ring::signature::RSA_PKCS1_2048_8192_SHA256,
        &token.as_bytes()[..signed_length],
        &decode(signature)?,
    )
    .map_err(|_| "id_token_signature")?;
    let claims: Value = serde_json::from_slice(&decode(payload)?).map_err(|_| "id_token_format")?;
    let now = now_ms() / 1000;
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    let for_audience = match claims.get("aud") {
        Some(Value::String(one)) => one == audience,
        Some(Value::Array(many)) => many.iter().any(|one| one.as_str() == Some(audience)),
        _ => false,
    };
    let current = claims
        .get("exp")
        .and_then(Value::as_u64)
        .is_some_and(|expires| expires > now)
        && claims
            .get("nbf")
            .is_none_or(|from| from.as_u64().is_some_and(|from| from <= now));
    if text("iss") != Some(ISSUER)
        || !for_audience
        || !current
        || text("nonce") != Some(nonce)
        || text("sub").is_none_or(str::is_empty)
    {
        return Err("id_token_claims");
    }
    Ok(claims)
}

fn refused(message: &str, reason: &str) -> ModelAuthError {
    ModelAuthError::new(message, false).because(reason)
}

fn canceled(reason: &str) -> ModelAuthError {
    refused("ChatGPT sign-in was canceled.", reason)
}

struct Grant {
    code: String,
    client_id: String,
}

#[derive(Default)]
struct GateState {
    settled: bool,
    claimed: bool,
    grant: Option<Result<Grant, ModelAuthError>>,
}

struct Gate {
    expected: Url,
    state: String,
    saved_client_id: Option<String>,
    cancel: Arc<AtomicBool>,
    held: Mutex<GateState>,
}

impl Gate {
    fn held(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.held
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn complete(&self, callback: &Url) -> Result<(), ModelAuthError> {
        let mut held = self.held();
        if held.settled || held.claimed || self.cancel.load(Ordering::SeqCst) {
            return Err(refused(
                "This sign-in request has expired. Start a new connection.",
                "expired",
            ));
        }
        let values = |name: &str| -> Vec<String> {
            callback
                .query_pairs()
                .filter(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
                .collect()
        };
        if callback.origin() != self.expected.origin()
            || callback.path() != self.expected.path()
            || !callback.username().is_empty()
            || callback.password().is_some()
            || callback.fragment().is_some()
            || values("state") != [self.state.as_str()]
        {
            return Err(refused(
                "This sign-in callback is invalid or was declined.",
                "callback_mismatch",
            ));
        }
        let errors = values("error");
        let codes = values("code");
        if !errors.is_empty() {
            if errors.len() != 1 || errors[0].is_empty() || !codes.is_empty() {
                return Err(refused(
                    "This sign-in callback is invalid.",
                    "invalid_callback",
                ));
            }
            let declined = canceled("declined");
            held.claimed = true;
            held.grant = Some(Err(declined.clone()));
            return Err(declined);
        }
        let issued = values("client_id");
        let client_id = match &self.saved_client_id {
            Some(saved) => (issued.is_empty() || issued == [saved.as_str()]).then(|| saved.clone()),
            None => match issued.as_slice() {
                [one] if !one.is_empty() && one != REGISTRATION => Some(one.clone()),
                _ => None,
            },
        };
        match (codes.as_slice(), client_id) {
            ([code], Some(client_id)) if !code.is_empty() => {
                held.claimed = true;
                held.grant = Some(Ok(Grant {
                    code: code.clone(),
                    client_id,
                }));
                Ok(())
            }
            _ => Err(refused(
                "This sign-in callback is invalid.",
                "invalid_callback",
            )),
        }
    }
}

pub struct SignIn {
    pub url: String,
    pub state: String,
    gate: Arc<Gate>,
    pub result: Receiver<Result<ChatGptCredential, ModelAuthError>>,
}

impl SignIn {
    pub fn completer(&self) -> impl Fn(&Url) -> Result<(), ModelAuthError> + Send + use<> {
        let gate = Arc::clone(&self.gate);
        move |callback| gate.complete(callback)
    }
}

struct Exchange {
    service: Service,
    verifier: String,
    nonce: String,
    redirect_uri: String,
    saved_account_id: Option<String>,
}

impl Exchange {
    fn run(&self, grant: Grant) -> Result<ChatGptCredential, ModelAuthError> {
        let unfinished =
            |reason: &str| refused("ChatGPT sign-in didn’t finish. Try again.", reason);
        let token = tokens(
            &self.service,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &grant.client_id),
                ("code", &grant.code),
                ("code_verifier", &self.verifier),
                ("redirect_uri", &self.redirect_uri),
            ],
        )
        .map_err(|failure| match failure {
            TokenFailure::Auth(error) => error,
            TokenFailure::Rejected(rejected)
                if rejected.code.as_deref() == Some("invalid_grant") =>
            {
                refused(
                    "OpenAI didn’t approve this connection. Use a ChatGPT Plus or Pro plan, or add an API key.",
                    "invalid_grant",
                )
            }
            TokenFailure::Rejected(rejected) => {
                unfinished(&format!("http_{}", rejected.status_code))
            }
            TokenFailure::Other(reason) => unfinished(reason),
        })?;
        let id_token = token
            .id_token
            .clone()
            .ok_or_else(|| unfinished("missing_id_token"))?;
        let url = format!("{}/.well-known/jwks.json", self.service.auth);
        let keys = stream_agent_for(&url)
            .ok()
            .and_then(|agent| agent.get(&url).timeout(REQUEST_TIMEOUT).call().ok())
            .and_then(json_body)
            .ok_or_else(|| unfinished("keys_unavailable"))?;
        let claims =
            verify_id_token(&id_token, &keys, &grant.client_id, &self.nonce).map_err(unfinished)?;
        let account_id = claims
            .get("sub")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if self
            .saved_account_id
            .as_ref()
            .is_some_and(|saved| *saved != account_id)
        {
            return Err(refused(
                "That’s a different ChatGPT account. Add it as a new connection instead.",
                "different_account",
            ));
        }
        Ok(ChatGptCredential {
            access: token.access_token,
            refresh: token.refresh_token,
            expires: now_ms() + token.expires_in * 1000,
            account_id,
            client_id: grant.client_id,
            id_token,
            email: email_of(&claims),
        })
    }
}

fn send_page(stream: &mut TcpStream, status: u16) {
    let Ok(nonce) = random() else {
        return;
    };
    let page = sign_in_page(status == 200, &nonce, Some("ChatGPT"));
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        _ => "Bad Request",
    };
    let mut response = format!("HTTP/1.1 {status} {reason}\r\n");
    for (name, value) in &page.headers {
        response.push_str(&format!("{name}: {value}\r\n"));
    }
    response.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{}",
        page.html.len(),
        page.html
    ));
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Write);
}

fn request_line(stream: &mut TcpStream) -> Option<(String, String)> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(CALLBACK_READ_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(CALLBACK_READ_TIMEOUT)).ok()?;
    let began = Instant::now();
    let mut head = Vec::new();
    let mut buffer = [0u8; 2048];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        if head.len() > CALLBACK_HEAD_BYTES || began.elapsed() > CALLBACK_READ_TIMEOUT {
            return None;
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(read) => head.extend_from_slice(&buffer[..read]),
        }
    }
    let text = String::from_utf8_lossy(&head);
    let mut words = text.lines().next()?.split_whitespace();
    Some((words.next()?.to_string(), words.next()?.to_string()))
}

fn serve(mut stream: TcpStream, gate: &Gate, waiting: &mut Vec<TcpStream>) {
    let Some((method, target)) = request_line(&mut stream) else {
        return;
    };
    let Ok(callback) = gate.expected.join(&target) else {
        send_page(&mut stream, 400);
        return;
    };
    if method != "GET" || callback.path() != gate.expected.path() {
        send_page(&mut stream, 404);
        return;
    }
    match gate.complete(&callback) {
        Ok(()) => waiting.push(stream),
        Err(_) => send_page(&mut stream, 400),
    }
}

fn listen(
    listener: TcpListener,
    gate: &Gate,
    exchange: Exchange,
    deadline: Instant,
) -> Result<ChatGptCredential, ModelAuthError> {
    let exchange = Arc::new(exchange);
    let mut exchanging: Option<Receiver<Result<ChatGptCredential, ModelAuthError>>> = None;
    let mut waiting = Vec::new();
    let outcome = loop {
        if gate.cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
            break Err(canceled("aborted"));
        }
        if let Some(finished) = &exchanging {
            match finished.try_recv() {
                Ok(outcome) => break outcome,
                Err(TryRecvError::Disconnected) => {
                    break Err(refused(
                        "ChatGPT sign-in didn’t finish. Try again.",
                        "exchange_stopped",
                    ));
                }
                Err(TryRecvError::Empty) => {}
            }
        } else {
            let grant = gate.held().grant.take();
            match grant {
                Some(Err(error)) => break Err(error),
                Some(Ok(grant)) => {
                    let (sender, finished) = channel();
                    let exchange = Arc::clone(&exchange);
                    std::thread::spawn(move || {
                        let _ = sender.send(exchange.run(grant));
                    });
                    exchanging = Some(finished);
                }
                None => {}
            }
        }
        match listener.accept() {
            Ok((stream, _)) => serve(stream, gate, &mut waiting),
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    gate.held().settled = true;
    drop(listener);
    for mut stream in waiting {
        send_page(&mut stream, if outcome.is_ok() { 200 } else { 400 });
    }
    outcome
}

pub fn sign_in(
    service: Service,
    cancel: Arc<AtomicBool>,
    host_id: &str,
    previous: Option<&ChatGptCredential>,
) -> Result<SignIn, ModelAuthError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(canceled("aborted"));
    }
    let state = random()?;
    let nonce = match &service.nonce {
        Some(nonce) => nonce.clone(),
        None => random()?,
    };
    let verifier = random()?;
    let unstarted = || {
        refused(
            "ChatGPT sign-in couldn’t start. Try again.",
            "callback_server_failed",
        )
    };
    let listener = TcpListener::bind(("127.0.0.1", service.port))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
        .map_err(|_| unstarted())?;
    listener.set_nonblocking(true).map_err(|_| unstarted())?;
    let port = listener.local_addr().map_err(|_| unstarted())?.port();
    let expected =
        Url::parse(&format!("http://127.0.0.1:{port}{CALLBACK_PATH}")).map_err(|_| unstarted())?;
    let mut url =
        Url::parse(&format!("{ISSUER}/api/accounts/authorize")).map_err(|_| unstarted())?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair(
            "client_id",
            previous.map_or(REGISTRATION, |saved| saved.client_id.as_str()),
        );
        match previous {
            Some(saved) => {
                query.append_pair("id_token_hint", &saved.id_token);
                if let Some(email) = &saved.email {
                    query.append_pair("login_hint", email);
                }
            }
            None => {
                query.append_pair("agent_name_hint", AGENT_NAME);
            }
        }
        query
            .append_pair("ext_agent_host_id", &format!("urn:uuid:{host_id}"))
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", expected.as_str())
            .append_pair(
                "scope",
                &format!("openid profile email offline_access resource.invoke {PLAN_SCOPE}"),
            )
            .append_pair("resource", RESOURCE)
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair(
                "code_challenge",
                &base64url_encode(&Sha256::digest(verifier.as_bytes())),
            )
            .append_pair("code_challenge_method", "S256");
    }
    let exchange = Exchange {
        service,
        verifier,
        nonce,
        redirect_uri: expected.to_string(),
        saved_account_id: previous.map(|saved| saved.account_id.clone()),
    };
    let gate = Arc::new(Gate {
        expected,
        state: state.clone(),
        saved_client_id: previous.map(|saved| saved.client_id.clone()),
        cancel,
        held: Mutex::new(GateState::default()),
    });
    let (sender, result) = channel();
    let listening = Arc::clone(&gate);
    let deadline = Instant::now() + SIGN_IN_LIFETIME;
    std::thread::spawn(move || {
        let _ = sender.send(listen(listener, &listening, exchange, deadline));
    });
    Ok(SignIn {
        url: url.to_string(),
        state,
        gate,
        result,
    })
}

pub fn refresh(
    service: &Service,
    current: &ChatGptCredential,
) -> Result<ChatGptCredential, ModelAuthError> {
    let token = tokens(
        service,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &current.client_id),
            ("refresh_token", &current.refresh),
        ],
    )
    .map_err(|failure| match failure {
        TokenFailure::Auth(error) => error,
        TokenFailure::Rejected(rejected) if [400, 401, 403].contains(&rejected.status_code) => {
            ModelAuthError::new(RECONNECT_CHATGPT, true).because("refresh_rejected")
        }
        TokenFailure::Rejected(rejected) => refused(
            "ChatGPT is temporarily unavailable. Try again.",
            &format!("http_{}", rejected.status_code),
        ),
        TokenFailure::Other(reason) => {
            refused("ChatGPT is temporarily unavailable. Try again.", reason)
        }
    })?;
    Ok(ChatGptCredential {
        access: token.access_token,
        refresh: token.refresh_token,
        expires: now_ms() + token.expires_in * 1000,
        ..current.clone()
    })
}

fn model_service_error(status: u16, body: &str, secrets: &[&str]) -> String {
    let body: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let error = body.get("error").unwrap_or(&body);
    let mut fields: Vec<String> = Vec::new();
    if let Some(reason) = error.as_str() {
        fields.push(reason.to_string());
    }
    for name in ["message", "type", "code", "status", "param"] {
        let value = match error.get(name) {
            None if name == "message" => error.get("detail"),
            value => value,
        };
        match value {
            Some(Value::String(text)) => fields.push(format!("{name}: {text}")),
            Some(Value::Number(number)) => fields.push(format!("{name}: {number}")),
            _ => {}
        }
    }
    let reason: String = redact(&fields.join("; "), secrets)
        .chars()
        .take(2_000)
        .collect();
    let reason = crate::runtime::errors::Redactor::default().redact(&reason, 2_000);
    if reason.is_empty() {
        format!("OpenAI model discovery failed (HTTP {status}).")
    } else {
        format!("OpenAI model discovery failed (HTTP {status}): {reason}")
    }
}

pub fn catalog(
    service: &Service,
    credential: &ChatGptCredential,
) -> Result<Vec<ModelChoiceMeta>, ModelAuthError> {
    let url = format!("{}/models", service.resource);
    let unreachable = || {
        refused(
            "OpenAI model discovery failed: the service could not be reached. Try again.",
            "unreachable",
        )
    };
    let agent = stream_agent_for(&url).map_err(|_| unreachable())?;
    let response = agent
        .get(&url)
        .timeout(REQUEST_TIMEOUT)
        .set("Authorization", &format!("Bearer {}", credential.access))
        .call();
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(401, _)) => {
            return Err(ModelAuthError::new(RECONNECT_CHATGPT, true));
        }
        Err(ureq::Error::Status(status, response)) => {
            let body = read_capped(response, ERROR_BODY_BYTES).unwrap_or_default();
            return Err(ModelAuthError::new(
                model_service_error(
                    status,
                    &body,
                    &[
                        &credential.access,
                        &credential.refresh,
                        &credential.id_token,
                    ],
                ),
                false,
            ));
        }
        Err(ureq::Error::Transport(_)) => return Err(unreachable()),
    };
    let data = json_body(response).ok_or_else(|| {
        ModelAuthError::new(
            "OpenAI model discovery returned an unreadable response.",
            false,
        )
    })?;
    Ok(chatgpt_choices(&data))
}

#[cfg(test)]
pub(crate) mod fake {
    use super::Service;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    use tiny_http::{Response, Server, StatusCode};

    pub(crate) fn fixtures() -> Value {
        serde_json::from_str(include_str!("chatgpt/sign_in_fixtures.json")).unwrap()
    }

    pub(crate) fn token(access: &str, refresh: &str, id_token: Option<&str>) -> String {
        let mut body = json!({
            "access_token": access,
            "refresh_token": refresh,
            "expires_in": 3600,
            "scope": "openid chatgpt.tokens.use.direct"
        });
        if let Some(name) = id_token {
            body["id_token"] = fixtures()[name].clone();
        }
        body.to_string()
    }

    #[derive(Clone)]
    pub(crate) struct Request {
        pub path: String,
        pub authorization: String,
        pub body: String,
    }

    impl Request {
        pub fn form(&self, name: &str) -> String {
            url::form_urlencoded::parse(self.body.as_bytes())
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
                .unwrap_or_default()
        }
    }

    pub(crate) struct OpenAi {
        server: Arc<Server>,
        seen: Arc<Mutex<Vec<Request>>>,
        pub service: Service,
    }

    impl OpenAi {
        pub fn start(answer: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Self {
            let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
            let port = server.server_addr().to_ip().unwrap().port();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (listening, log) = (Arc::clone(&server), Arc::clone(&seen));
            std::thread::spawn(move || {
                for mut request in listening.incoming_requests() {
                    let mut body = String::new();
                    let _ = request.as_reader().read_to_string(&mut body);
                    let held = Request {
                        path: request.url().to_string(),
                        authorization: request
                            .headers()
                            .iter()
                            .find(|header| header.field.equiv("Authorization"))
                            .map(|header| header.value.to_string())
                            .unwrap_or_default(),
                        body,
                    };
                    log.lock().unwrap().push(held.clone());
                    let (status, reply) = if held.path == "/.well-known/jwks.json" {
                        (200, fixtures()["jwks"].to_string())
                    } else {
                        answer(&held)
                    };
                    let _ = request
                        .respond(Response::from_string(reply).with_status_code(StatusCode(status)));
                }
            });
            let base = format!("http://127.0.0.1:{port}");
            Self {
                server,
                seen,
                service: Service {
                    auth: base.clone(),
                    resource: format!("{base}/v1"),
                    port: 0,
                    nonce: Some("fixture-nonce".to_string()),
                },
            }
        }

        pub fn requests(&self, path: &str) -> Vec<Request> {
            self.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|request| request.path == path)
                .cloned()
                .collect()
        }
    }

    impl Drop for OpenAi {
        fn drop(&mut self) {
            self.server.unblock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{OpenAi, token};
    use super::*;
    use std::collections::HashMap;

    const TOKEN_PATH: &str = "/api/accounts/oauth/token";

    fn saved() -> ChatGptCredential {
        ChatGptCredential {
            access: "fixture-access-token".to_string(),
            refresh: "fixture-refresh".to_string(),
            expires: 1,
            account_id: "fixture-owner".to_string(),
            client_id: "fixture-client".to_string(),
            id_token: "fixture-id-token".to_string(),
            email: Some("owner@example.test".to_string()),
        }
    }

    struct Started {
        flow: SignIn,
        cancel: Arc<AtomicBool>,
        query: HashMap<String, String>,
    }

    impl Started {
        fn new(service: &Service, previous: Option<&ChatGptCredential>) -> Self {
            let cancel = Arc::new(AtomicBool::new(false));
            let flow = sign_in(
                service.clone(),
                Arc::clone(&cancel),
                "6f1c2f4e-3b8a-4d2e-9c51-0a7e2b9d4f10",
                previous,
            )
            .unwrap();
            let url = Url::parse(&flow.url).unwrap();
            assert_eq!(url.host_str(), Some("auth.openai.com"));
            assert_eq!(url.path(), "/api/accounts/authorize");
            let query = url.query_pairs().into_owned().collect();
            Self {
                flow,
                cancel,
                query,
            }
        }

        fn callback(&self, extra: &str) -> String {
            format!(
                "{}?state={}{extra}",
                self.query["redirect_uri"], self.query["state"]
            )
        }

        fn outcome(&self) -> Result<ChatGptCredential, ModelAuthError> {
            self.flow
                .result
                .recv_timeout(Duration::from_secs(20))
                .unwrap()
        }

        fn closed(&self) -> bool {
            let url = Url::parse(&self.query["redirect_uri"]).unwrap();
            TcpStream::connect(("127.0.0.1", url.port().unwrap())).is_err()
        }
    }

    fn status_of(address: &str) -> u16 {
        match ureq::get(address).call() {
            Ok(response) => response.status(),
            Err(ureq::Error::Status(status, _)) => status,
            Err(error) => panic!("{error}"),
        }
    }

    #[test]
    fn a_sign_in_refuses_other_callbacks_then_finishes_once_and_closes() {
        let openai =
            OpenAi::start(|_| (200, token("fresh-access", "fresh-refresh", Some("valid"))));
        let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = occupied.local_addr().unwrap().port();
        let started = Started::new(
            &Service {
                port: taken,
                ..openai.service.clone()
            },
            None,
        );
        assert_eq!(started.query["client_id"], "dynamic_agent_client");
        assert_eq!(started.query["agent_name_hint"], "Nod");
        assert_eq!(started.query["code_challenge_method"], "S256");
        assert_eq!(started.query["resource"], RESOURCE);
        assert!(started.query["scope"].contains(PLAN_SCOPE));
        let redirect = Url::parse(&started.query["redirect_uri"]).unwrap();
        assert_eq!(redirect.host_str(), Some("127.0.0.1"));
        assert_ne!(redirect.port(), Some(taken));

        let wrong_state = format!("{redirect}?state=wrong&code=c&client_id=fixture-client");
        assert_eq!(status_of(&wrong_state), 400);
        let complete = started.flow.completer();
        let good = started.callback("&code=fixture-code&client_id=fixture-client");
        for bad in [
            wrong_state,
            good.replace("127.0.0.1", "localhost"),
            good.replace("/auth/callback", "/other"),
            format!("{good}&state=second"),
            format!("{good}#fragment"),
            format!("{good}&code=second"),
            started.callback("&code=fixture-code"),
            started.callback("&code=fixture-code&client_id=dynamic_agent_client"),
            started.callback("&error=access_denied&code=fixture-code"),
        ] {
            assert!(complete(&Url::parse(&bad).unwrap()).is_err(), "{bad}");
        }
        assert!(openai.requests(TOKEN_PATH).is_empty());

        assert_eq!(status_of(&good), 200);
        let credential = started.outcome().unwrap();
        assert_eq!(credential.access, "fresh-access");
        assert_eq!(credential.account_id, "fixture-owner");
        assert_eq!(credential.client_id, "fixture-client");
        assert_eq!(credential.email.as_deref(), Some("owner@example.test"));
        assert!(complete(&Url::parse(&good).unwrap()).is_err());
        assert!(started.closed());

        let exchanges = openai.requests(TOKEN_PATH);
        assert_eq!(exchanges.len(), 1);
        assert_eq!(exchanges[0].form("grant_type"), "authorization_code");
        assert_eq!(exchanges[0].form("resource"), RESOURCE);
        assert_eq!(exchanges[0].form("redirect_uri"), redirect.as_str());
        assert_eq!(
            base64url_encode(&Sha256::digest(
                exchanges[0].form("code_verifier").as_bytes()
            )),
            started.query["code_challenge"]
        );
    }

    #[test]
    fn a_pasted_callback_reconnects_only_the_same_account() {
        for (id_token, expected) in [("valid", None), ("otherAccount", Some("different ChatGPT"))] {
            let openai = OpenAi::start(move |_| (200, token("a", "r", Some(id_token))));
            let started = Started::new(&openai.service, Some(&saved()));
            assert_eq!(started.query["client_id"], "fixture-client");
            assert_eq!(started.query["id_token_hint"], "fixture-id-token");
            assert_eq!(started.query["login_hint"], "owner@example.test");
            assert!(!started.query.contains_key("agent_name_hint"));
            let complete = started.flow.completer();
            let other = started.callback("&code=c&client_id=another-client");
            assert!(complete(&Url::parse(&other).unwrap()).is_err());
            complete(&Url::parse(&started.callback("&code=c")).unwrap()).unwrap();
            match (started.outcome(), expected) {
                (Ok(credential), None) => assert_eq!(credential.client_id, "fixture-client"),
                (Err(error), Some(reason)) => assert!(error.message.contains(reason)),
                (outcome, _) => panic!("{outcome:?}"),
            }
        }
    }

    #[test]
    fn a_rejected_exchange_keeps_its_reason_and_no_token() {
        let scopeless = json!({
            "access_token": "scopeless-access",
            "refresh_token": "scopeless-refresh",
            "expires_in": 3600,
            "scope": "openid"
        })
        .to_string();
        let with = |name: &str| token("a", "r", Some(name));
        for (status, body, reason) in [
            (200, scopeless, "Allow Nod to use your ChatGPT plan"),
            (
                400,
                r#"{"error":"invalid_grant"}"#.to_string(),
                "Plus or Pro",
            ),
            (429, String::new(), "didn’t finish"),
            (200, with("wrongNonce"), "didn’t finish"),
            (200, with("wrongAudience"), "didn’t finish"),
            (200, with("expired"), "didn’t finish"),
            (200, token("a", "r", None), "didn’t finish"),
        ] {
            let openai = OpenAi::start(move |_| (status, body.clone()));
            let started = Started::new(&openai.service, None);
            let good = started.callback("&code=c&client_id=fixture-client");
            assert_eq!(status_of(&good), 400);
            let error = started.outcome().unwrap_err();
            assert!(error.message.contains(reason), "{}", error.message);
            assert!(!error.message.contains("scopeless"));
            assert!(started.closed());
        }
    }

    #[test]
    fn canceling_or_declining_closes_the_listener() {
        let openai = OpenAi::start(|_| (500, String::new()));
        let canceled = Started::new(&openai.service, None);
        canceled.cancel.store(true, Ordering::SeqCst);
        assert!(canceled.outcome().unwrap_err().message.contains("canceled"));
        assert!(canceled.closed());

        let declined = Started::new(&openai.service, None);
        assert_eq!(status_of(&declined.callback("&error=access_denied")), 400);
        assert!(declined.outcome().unwrap_err().message.contains("canceled"));
        assert!(declined.closed());
        assert!(openai.requests(TOKEN_PATH).is_empty());
    }

    #[test]
    fn refresh_rotates_tokens_and_asks_to_reconnect_only_when_refused() {
        let openai = OpenAi::start(|_| (200, token("next-access", "next-refresh", None)));
        let next = refresh(&openai.service, &saved()).unwrap();
        assert_eq!(next.access, "next-access");
        assert_eq!(next.refresh, "next-refresh");
        assert_eq!(next.client_id, "fixture-client");
        assert_eq!(next.id_token, "fixture-id-token");
        assert!(next.expires > now_ms());
        let sent = &openai.requests(TOKEN_PATH)[0];
        assert_eq!(sent.form("grant_type"), "refresh_token");
        assert_eq!(sent.form("refresh_token"), "fixture-refresh");
        assert_eq!(sent.form("client_id"), "fixture-client");

        for (status, reconnect) in [
            (400, true),
            (401, true),
            (403, true),
            (429, false),
            (500, false),
            (503, false),
        ] {
            let openai =
                OpenAi::start(move |_| (status, r#"{"error":"invalid_grant"}"#.to_string()));
            let error = refresh(&openai.service, &saved()).unwrap_err();
            assert_eq!(error.requires_reconnect, reconnect, "{status}");
        }
        let offline = Service {
            auth: "http://127.0.0.1:9".to_string(),
            ..openai.service.clone()
        };
        assert!(!refresh(&offline, &saved()).unwrap_err().requires_reconnect);
        let mut unnamed = saved().to_json();
        unnamed.as_object_mut().unwrap().remove("clientId");
        assert!(chatgpt_credential(&unnamed).unwrap_err().requires_reconnect);
    }

    #[test]
    fn the_model_list_keeps_listed_models_and_shows_why_it_was_refused() {
        let openai = OpenAi::start(|_| {
            let models = json!({ "models": [
                { "slug": "gpt-6.1-sol", "display_name": "GPT Sol", "visibility": "list" },
                { "slug": "gpt-6.1-hidden", "visibility": "hide" },
                { "slug": "text-embedding-3-large", "visibility": "list" }
            ] });
            (200, models.to_string())
        });
        let models = catalog(&openai.service, &saved()).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-6.1-sol");
        assert_eq!(models[0].name, "GPT Sol");
        assert_eq!(models[0].efforts, ["low", "medium", "high"]);
        assert_eq!(
            openai.requests("/v1/models")[0].authorization,
            "Bearer fixture-access-token"
        );

        let refusing = OpenAi::start(|_| {
            let error = json!({ "error": {
                "message": "This account cannot share its plan. fixture-access-token",
                "code": "subscription_sharing_user_not_eligible"
            } });
            (403, error.to_string())
        });
        let error = catalog(&refusing.service, &saved()).unwrap_err();
        assert!(error.message.contains("HTTP 403"));
        assert!(
            error
                .message
                .contains("subscription_sharing_user_not_eligible")
        );
        assert!(
            error
                .message
                .contains("This account cannot share its plan.")
        );
        assert!(!error.message.contains("fixture-access-token"));
        assert!(!error.requires_reconnect);

        let expired = OpenAi::start(|_| (401, String::new()));
        assert!(
            catalog(&expired.service, &saved())
                .unwrap_err()
                .requires_reconnect
        );
    }
}
