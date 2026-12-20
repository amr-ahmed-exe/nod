use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestClass {
    ModelProvider,
    AppCatalog,
    OAuthCallback,
    ChannelTransport,
    UpdateDownload,
    Feedback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboundErrorClass {
    InvalidUrl,
    DisallowedScheme,
    UserinfoRejected,
    PrivateIpRejected,
    DnsFailed,
    RedirectLimit,
    ResponseTooLarge,
    TransportFailed,
}

impl OutboundErrorClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidUrl => "invalid_url",
            Self::DisallowedScheme => "disallowed_scheme",
            Self::UserinfoRejected => "userinfo_rejected",
            Self::PrivateIpRejected => "private_ip_rejected",
            Self::DnsFailed => "dns_failed",
            Self::RedirectLimit => "redirect_limit",
            Self::ResponseTooLarge => "response_too_large",
            Self::TransportFailed => "transport_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundError {
    pub class: OutboundErrorClass,
    pub message: String,
}

impl OutboundError {
    pub fn new(class: OutboundErrorClass, message: impl Into<String>) -> Self {
        Self {
            class,
            message: message.into(),
        }
    }
}

impl fmt::Display for OutboundError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.class.as_str(), self.message)
    }
}

impl std::error::Error for OutboundError {}

pub trait DnsResolver: Send + Sync {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, String>;
}

pub struct SystemDnsResolver;

impl DnsResolver for SystemDnsResolver {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, String> {
        let addrs = (host, port)
            .to_socket_addrs()
            .map_err(|_| "dns_resolution_error".to_string())?;
        Ok(addrs.map(|addr| addr.ip()).collect())
    }
}

#[derive(Clone)]
struct PinnedResolver {
    addrs: Arc<Vec<SocketAddr>>,
}

impl ureq::Resolver for PinnedResolver {
    fn resolve(&self, _netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
        if self.addrs.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no pinned socket addresses",
            ));
        }
        Ok((*self.addrs).clone())
    }
}

#[derive(Debug, Clone)]
pub struct OutboundTarget {
    #[allow(dead_code)]
    pub scheme: String,
    pub host: String,
    #[allow(dead_code)]
    pub port: u16,
    pub resolved_ips: Vec<SocketAddr>,
    #[allow(dead_code)]
    pub class: RequestClass,
    #[allow(dead_code)]
    pub path: String,
    #[allow(dead_code)]
    pub has_query: bool,
    pub origin: String,
    pub normalized_url: String,
}

impl OutboundTarget {
    pub fn pinned_agent(&self, connect_timeout: Duration, read_timeout: Duration) -> ureq::Agent {
        self.pinned_agent_within(
            connect_timeout,
            read_timeout,
            connect_timeout + read_timeout,
        )
    }

    pub fn pinned_agent_within(
        &self,
        connect_timeout: Duration,
        read_timeout: Duration,
        total: Duration,
    ) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .resolver(PinnedResolver {
                addrs: Arc::new(self.resolved_ips.clone()),
            })
            .redirects(0)
            .timeout_connect(connect_timeout)
            .timeout_read(read_timeout)
            .timeout(total)
            .user_agent("nod")
            .build()
    }

    pub fn pinned_streaming_agent(
        &self,
        connect_timeout: Duration,
        read_timeout: Duration,
    ) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .resolver(PinnedResolver {
                addrs: Arc::new(self.resolved_ips.clone()),
            })
            .redirects(0)
            .timeout_connect(connect_timeout)
            .timeout_read(read_timeout)
            .user_agent("nod")
            .build()
    }

    pub fn pinned_stream(
        &self,
        connect_timeout: Duration,
        deadline: Instant,
    ) -> Result<DeadlineStream, OutboundError> {
        let failed = |error: &dyn fmt::Display| {
            OutboundError::new(
                OutboundErrorClass::TransportFailed,
                format!("Could not connect to {}: {error}", self.host),
            )
        };
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no pinned socket addresses");
        for address in &self.resolved_ips {
            let attempt = remaining(deadline)
                .and_then(|left| TcpStream::connect_timeout(address, left.min(connect_timeout)));
            match attempt {
                Ok(tcp) => {
                    let socket = DeadlineSocket { tcp, deadline };
                    if self.scheme != "https" {
                        return Ok(DeadlineStream::Plain(socket));
                    }
                    let name = rustls::pki_types::ServerName::try_from(self.host.clone())
                        .map_err(|error| failed(&error))?;
                    let session = rustls::ClientConnection::new(tls_config()?, name)
                        .map_err(|error| failed(&error))?;
                    return Ok(DeadlineStream::Tls(Box::new(rustls::StreamOwned::new(
                        session, socket,
                    ))));
                }
                Err(error) => last = error,
            }
        }
        Err(failed(&last))
    }
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>, OutboundError> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| {
        OutboundError::new(
            OutboundErrorClass::TransportFailed,
            format!("Could not prepare a secure connection: {error}"),
        )
    })?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

fn timeout_kind(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::WouldBlock {
        io::ErrorKind::TimedOut.into()
    } else {
        error
    }
}

pub struct DeadlineSocket {
    tcp: TcpStream,
    deadline: Instant,
}

impl Read for DeadlineSocket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(Some(remaining(self.deadline)?))?;
        self.tcp.read(buffer).map_err(timeout_kind)
    }
}

impl Write for DeadlineSocket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.tcp
            .set_write_timeout(Some(remaining(self.deadline)?))?;
        self.tcp.write(buffer).map_err(timeout_kind)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush().map_err(timeout_kind)
    }
}

pub enum DeadlineStream {
    Plain(DeadlineSocket),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, DeadlineSocket>>),
}

impl Read for DeadlineStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(buffer),
            Self::Tls(stream) => stream.read(buffer),
        }
    }
}

impl Write for DeadlineStream {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.write(buffer),
            Self::Tls(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(stream) => stream.flush(),
            Self::Tls(stream) => stream.flush(),
        }
    }
}

#[cfg(test)]
pub fn loopback_test_agent(connect_timeout: Duration, read_timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(connect_timeout)
        .timeout_read(read_timeout)
        .build()
}

pub fn is_disallowed_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || (o[0] == 0)
        || o[0] >= 240
}

pub fn is_disallowed_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_disallowed_ipv4(v4);
    }
    if let Some(v4) = ip.to_ipv4() {
        return is_disallowed_ipv4(v4);
    }
    let seg = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00
        || (seg[0] & 0xffc0) == 0xfe80
        || (seg[0] == 0x2001 && seg[1] == 0x0db8)
        || seg[0] == 0x2002
        || (seg[0] == 0x0064
            && seg[1] == 0xff9b
            && seg[2] == 0
            && seg[3] == 0
            && seg[4] == 0
            && seg[5] == 0)
}

pub fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_disallowed_ipv4(v4),
        IpAddr::V6(v6) => is_disallowed_ipv6(v6),
    }
}

pub fn is_loopback_hostname(host: &str) -> bool {
    let bare = host
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.');
    if bare.eq_ignore_ascii_case("localhost") || bare.to_ascii_lowercase().ends_with(".localhost") {
        return true;
    }
    bare.parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

pub fn is_reserved_hostname(host: &str) -> bool {
    let clean = host.trim_end_matches('.').to_ascii_lowercase();
    clean == "localhost"
        || clean == "local"
        || clean == "internal"
        || clean == "invalid"
        || clean == "test"
        || clean == "example.com"
        || clean == "example.org"
        || clean == "example.net"
        || clean.ends_with(".localhost")
        || clean.ends_with(".local")
        || clean.ends_with(".internal")
        || clean.ends_with(".invalid")
        || clean.ends_with(".test")
        || clean.ends_with(".example.com")
        || clean.ends_with(".example.org")
        || clean.ends_with(".example.net")
}

struct RawParsedUrl {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: String,
    has_query: bool,
    has_fragment: bool,
    has_userinfo: bool,
    origin: String,
    normalized: String,
}

fn parse_raw_url(raw: &str) -> Result<RawParsedUrl, OutboundError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.chars().any(char::is_whitespace) {
        return Err(OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Enter a valid server address.",
        ));
    }
    let (scheme_raw, rest) = trimmed.split_once("://").ok_or_else(|| {
        OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Server address must include scheme.",
        )
    })?;
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(OutboundError::new(
            OutboundErrorClass::DisallowedScheme,
            "Only HTTPS endpoints are permitted.",
        ));
    }
    let (before_frag, has_fragment) = match rest.split_once('#') {
        Some((before, _)) => (before, true),
        None => (rest, false),
    };
    let path_idx = before_frag.find(['/', '?']);
    let authority = match path_idx {
        Some(idx) => &before_frag[..idx],
        None => before_frag,
    };
    let tail = match path_idx {
        Some(idx) => &before_frag[idx..],
        None => "/",
    };
    let (authority_clean, has_userinfo) = match authority.rsplit_once('@') {
        Some((_, h)) => (h, true),
        None => (authority, false),
    };
    if authority_clean.is_empty() {
        return Err(OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Enter a valid server hostname.",
        ));
    }
    let (host, port) = if let Some(inner) = authority_clean.strip_prefix('[') {
        let end = inner.find(']').ok_or_else(|| {
            OutboundError::new(OutboundErrorClass::InvalidUrl, "Invalid IPv6 host.")
        })?;
        let ip_part = &inner[..end];
        let after = &inner[end + 1..];
        let port = if let Some(p) = after.strip_prefix(':') {
            let parsed_port = p.parse::<u16>().map_err(|_| {
                OutboundError::new(OutboundErrorClass::InvalidUrl, "Invalid URL port.")
            })?;
            if parsed_port == 0 {
                return Err(OutboundError::new(
                    OutboundErrorClass::InvalidUrl,
                    "Invalid URL port.",
                ));
            }
            Some(parsed_port)
        } else if after.is_empty() {
            None
        } else {
            return Err(OutboundError::new(
                OutboundErrorClass::InvalidUrl,
                "Invalid URL authority.",
            ));
        };
        (format!("[{ip_part}]"), port)
    } else if let Some((h, p)) = authority_clean.rsplit_once(':') {
        let port_num = p
            .parse::<u16>()
            .map_err(|_| OutboundError::new(OutboundErrorClass::InvalidUrl, "Invalid URL port."))?;
        if port_num == 0 {
            return Err(OutboundError::new(
                OutboundErrorClass::InvalidUrl,
                "Invalid URL port.",
            ));
        }
        (h.to_ascii_lowercase(), Some(port_num))
    } else {
        (authority_clean.to_ascii_lowercase(), None)
    };
    if host.is_empty() || host.contains('\\') {
        return Err(OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Enter a valid server hostname.",
        ));
    }
    let (path, has_query) = match tail.split_once('?') {
        Some((p, _)) => (if p.is_empty() { "/" } else { p }, true),
        None => (tail, false),
    };
    let path_and_query = if tail.starts_with('/') {
        tail.to_string()
    } else {
        format!("/{tail}")
    };
    let authority_norm = match port {
        Some(p) if !((scheme == "https" && p == 443) || (scheme == "http" && p == 80)) => {
            format!("{host}:{p}")
        }
        _ => host.clone(),
    };
    let origin = format!("{scheme}://{authority_norm}");
    let normalized = format!("{origin}{path_and_query}");
    Ok(RawParsedUrl {
        scheme,
        host,
        port,
        path: path.to_string(),
        has_query,
        has_fragment,
        has_userinfo,
        origin,
        normalized,
    })
}

pub fn resolve_and_validate(
    raw_url: &str,
    class: RequestClass,
    allow_local_loopback: bool,
    allow_query: bool,
) -> Result<OutboundTarget, OutboundError> {
    resolve_and_validate_with(
        raw_url,
        class,
        allow_local_loopback,
        allow_query,
        &SystemDnsResolver,
    )
}

pub fn resolve_and_validate_with(
    raw_url: &str,
    class: RequestClass,
    allow_local_loopback: bool,
    allow_query: bool,
    resolver: &dyn DnsResolver,
) -> Result<OutboundTarget, OutboundError> {
    let parsed = parse_raw_url(raw_url)?;
    if parsed.has_userinfo {
        return Err(OutboundError::new(
            OutboundErrorClass::UserinfoRejected,
            "Credentials in URL are not permitted.",
        ));
    }
    if parsed.has_fragment {
        return Err(OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Fragments in URL are not permitted.",
        ));
    }
    if !allow_query && parsed.has_query {
        return Err(OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Query strings are not permitted for this endpoint.",
        ));
    }
    let loopback = is_loopback_hostname(&parsed.host);
    let port = parsed
        .port
        .unwrap_or(if parsed.scheme == "https" { 443 } else { 80 });
    let bare_host = parsed
        .host
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_string();

    if loopback && allow_local_loopback {
        let resolved_ips = if let Ok(ip) = bare_host.parse::<IpAddr>() {
            vec![SocketAddr::new(ip, port)]
        } else {
            let ips = resolver.resolve(&bare_host, port).map_err(|_| {
                OutboundError::new(
                    OutboundErrorClass::DnsFailed,
                    "Outbound host resolution failed.",
                )
            })?;
            if ips.is_empty() || !ips.iter().all(|ip| ip.is_loopback()) {
                return Err(OutboundError::new(
                    OutboundErrorClass::PrivateIpRejected,
                    "Local endpoint did not resolve to loopback.",
                ));
            }
            ips.into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect()
        };
        return Ok(OutboundTarget {
            scheme: parsed.scheme,
            host: bare_host,
            port,
            resolved_ips,
            class,
            path: parsed.path,
            has_query: parsed.has_query,
            origin: parsed.origin,
            normalized_url: parsed.normalized,
        });
    }

    if parsed.scheme != "https" {
        return Err(OutboundError::new(
            OutboundErrorClass::DisallowedScheme,
            "Use a public HTTPS server address.",
        ));
    }
    if port != 443 && !matches!(class, RequestClass::ModelProvider) {
        return Err(OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Public HTTPS endpoints must use port 443.",
        ));
    }
    if let Ok(literal_ip) = bare_host.parse::<IpAddr>() {
        if is_disallowed_ip(literal_ip) {
            return Err(OutboundError::new(
                OutboundErrorClass::PrivateIpRejected,
                "Private or local network destinations are blocked.",
            ));
        }
        return Err(OutboundError::new(
            OutboundErrorClass::InvalidUrl,
            "Use a public HTTPS hostname rather than a literal IP address.",
        ));
    }
    if is_reserved_hostname(&bare_host) {
        return Err(OutboundError::new(
            OutboundErrorClass::PrivateIpRejected,
            "Reserved or local hostnames are blocked.",
        ));
    }

    let ips = resolver.resolve(&bare_host, port).map_err(|_| {
        OutboundError::new(
            OutboundErrorClass::DnsFailed,
            "Outbound host resolution failed.",
        )
    })?;
    if ips.is_empty() {
        return Err(OutboundError::new(
            OutboundErrorClass::DnsFailed,
            "Outbound host resolution returned no addresses.",
        ));
    }
    for ip in &ips {
        if is_disallowed_ip(*ip) {
            return Err(OutboundError::new(
                OutboundErrorClass::PrivateIpRejected,
                "Private or local network destinations are blocked.",
            ));
        }
    }
    let mut ips = ips;
    ips.sort_by_key(|ip| ip.is_ipv6());
    let resolved_ips = ips
        .into_iter()
        .map(|ip| SocketAddr::new(ip, port))
        .collect();
    Ok(OutboundTarget {
        scheme: parsed.scheme,
        host: bare_host,
        port,
        resolved_ips,
        class,
        path: parsed.path,
        has_query: parsed.has_query,
        origin: parsed.origin,
        normalized_url: parsed.normalized,
    })
}

pub fn read_bounded_bytes(
    resp: ureq::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, OutboundError> {
    let mut buf = Vec::new();
    let mut limited = resp.into_reader().take((max_bytes + 1) as u64);
    limited.read_to_end(&mut buf).map_err(|_| {
        OutboundError::new(
            OutboundErrorClass::TransportFailed,
            "Could not read remote response.",
        )
    })?;
    if buf.len() > max_bytes {
        return Err(OutboundError::new(
            OutboundErrorClass::ResponseTooLarge,
            format!("Response exceeds {max_bytes} byte limit."),
        ));
    }
    Ok(buf)
}

pub fn read_bounded_string(
    resp: ureq::Response,
    max_bytes: usize,
) -> Result<String, OutboundError> {
    let bytes = read_bounded_bytes(resp, max_bytes)?;
    String::from_utf8(bytes).map_err(|_| {
        OutboundError::new(
            OutboundErrorClass::TransportFailed,
            "Remote response was not valid UTF-8.",
        )
    })
}

pub fn open_get_with_redirects(
    raw_url: &str,
    class: RequestClass,
    max_redirects: usize,
    timeouts: (Duration, Duration),
    headers: &[(&str, &str)],
    allow_local_loopback: bool,
    resolver: &dyn DnsResolver,
) -> Result<(OutboundTarget, ureq::Response), OutboundError> {
    let (connect_timeout, read_timeout) = timeouts;
    let hops = max_redirects.min(3);
    let mut current =
        resolve_and_validate_with(raw_url, class, allow_local_loopback, true, resolver)?;
    for _ in 0..=hops {
        let agent = current.pinned_streaming_agent(connect_timeout, read_timeout);
        let mut req = agent.get(&current.normalized_url);
        for (name, value) in headers {
            req = req.set(name, value);
        }
        match req.call() {
            Ok(r) => {
                if (300..400).contains(&r.status())
                    && let Some(loc) = r.header("Location")
                {
                    let candidate = if loc.starts_with("https://") || loc.starts_with("http://") {
                        loc.to_string()
                    } else if loc.starts_with('/') {
                        format!("{}{}", current.origin, loc)
                    } else {
                        return Err(OutboundError::new(
                            OutboundErrorClass::InvalidUrl,
                            "Unsupported relative redirect from remote host.",
                        ));
                    };
                    current = resolve_and_validate_with(
                        &candidate,
                        class,
                        allow_local_loopback,
                        true,
                        resolver,
                    )?;
                    continue;
                }
                return Ok((current, r));
            }
            Err(ureq::Error::Status(code, _)) => {
                return Err(OutboundError::new(
                    OutboundErrorClass::TransportFailed,
                    format!("Remote host returned HTTP {code}."),
                ));
            }
            Err(ureq::Error::Transport(_)) => {
                return Err(OutboundError::new(
                    OutboundErrorClass::TransportFailed,
                    "Could not reach remote host.",
                ));
            }
        }
    }
    Err(OutboundError::new(
        OutboundErrorClass::RedirectLimit,
        "Too many redirects while fetching URL.",
    ))
}

fn transport_cause(failure: &ureq::Transport) -> String {
    let timed_out = std::error::Error::source(failure)
        .and_then(|source| source.downcast_ref::<io::Error>())
        .is_some_and(|error| {
            matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            )
        });
    let kind = failure.kind().to_string().to_lowercase();
    match (timed_out, failure.message()) {
        (true, _) => format!("{kind}, timed out"),
        (false, Some(message)) => format!("{kind}, {message}"),
        (false, None) => kind,
    }
}

pub fn get_with_redirects(
    raw_url: &str,
    class: RequestClass,
    max_redirects: usize,
    max_bytes: usize,
    accept: &str,
    allow_local_loopback: bool,
    resolver: &dyn DnsResolver,
) -> Result<(OutboundTarget, u16, String, Vec<u8>), OutboundError> {
    get_with_redirects_within(
        raw_url,
        class,
        max_redirects,
        max_bytes,
        accept,
        allow_local_loopback,
        resolver,
        Duration::from_secs(92),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn get_with_redirects_within(
    raw_url: &str,
    class: RequestClass,
    max_redirects: usize,
    max_bytes: usize,
    accept: &str,
    allow_local_loopback: bool,
    resolver: &dyn DnsResolver,
    total: Duration,
) -> Result<(OutboundTarget, u16, String, Vec<u8>), OutboundError> {
    let hops = max_redirects.min(3);
    let deadline = Instant::now() + total;
    let mut current =
        resolve_and_validate_with(raw_url, class, allow_local_loopback, true, resolver)?;
    for _ in 0..=hops {
        let left = remaining(deadline).map_err(|_| {
            OutboundError::new(
                OutboundErrorClass::TransportFailed,
                format!(
                    "{} did not finish within {} seconds.",
                    current.host,
                    total.as_secs()
                ),
            )
        })?;
        let agent = current.pinned_agent_within(
            Duration::from_secs(8).min(left),
            Duration::from_secs(15).min(left),
            left,
        );
        let resp = agent
            .get(&current.normalized_url)
            .set("Accept", accept)
            .call();
        match resp {
            Ok(r) => {
                if (300..400).contains(&r.status())
                    && let Some(loc) = r.header("Location")
                {
                    let candidate = if loc.starts_with("https://") || loc.starts_with("http://") {
                        loc.to_string()
                    } else if loc.starts_with('/') {
                        format!("{}{}", current.origin, loc)
                    } else {
                        return Err(OutboundError::new(
                            OutboundErrorClass::InvalidUrl,
                            "Unsupported relative redirect from remote host.",
                        ));
                    };
                    current = resolve_and_validate_with(
                        &candidate,
                        class,
                        allow_local_loopback,
                        true,
                        resolver,
                    )?;
                    continue;
                }
                let status = r.status();
                let ctype = r.content_type().to_ascii_lowercase();
                let body = read_bounded_bytes(r, max_bytes)?;
                return Ok((current, status, ctype, body));
            }
            Err(ureq::Error::Status(code, r)) => {
                let ctype = r.content_type().to_ascii_lowercase();
                let body = read_bounded_bytes(r, max_bytes.min(64 * 1024))?;
                return Ok((current, code, ctype, body));
            }
            Err(ureq::Error::Transport(failure)) => {
                return Err(OutboundError::new(
                    OutboundErrorClass::TransportFailed,
                    format!(
                        "Could not reach {}: {}.",
                        current.host,
                        transport_cause(&failure)
                    ),
                ));
            }
        }
    }
    Err(OutboundError::new(
        OutboundErrorClass::RedirectLimit,
        "Too many redirects while fetching URL.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FlippingResolver {
        calls: AtomicUsize,
        first: Vec<IpAddr>,
        second: Vec<IpAddr>,
    }

    impl DnsResolver for FlippingResolver {
        fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Ok(self.first.clone())
            } else {
                Ok(self.second.clone())
            }
        }
    }

    struct FailingResolver;

    impl DnsResolver for FailingResolver {
        fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
            Err("nxdomain internal.secret.corp".to_string())
        }
    }

    #[test]
    fn public_answers_pin_ipv4_first_and_a_private_answer_still_blocks() {
        let resolver = FlippingResolver {
            calls: AtomicUsize::new(0),
            first: vec![
                "2606:2800:220:1:248:1893:25c8:1946".parse().unwrap(),
                "93.184.216.34".parse().unwrap(),
            ],
            second: vec![],
        };
        let target = resolve_and_validate_with(
            "https://api.example.io/v1",
            RequestClass::AppCatalog,
            false,
            false,
            &resolver,
        )
        .unwrap();
        assert!(target.resolved_ips[0].is_ipv4());
        assert!(target.resolved_ips[1].is_ipv6());
        let mixed = FlippingResolver {
            calls: AtomicUsize::new(0),
            first: vec![
                "2606:2800:220:1::1".parse().unwrap(),
                "10.0.0.5".parse().unwrap(),
            ],
            second: vec![],
        };
        let blocked = resolve_and_validate_with(
            "https://api.example.io/v1",
            RequestClass::AppCatalog,
            false,
            false,
            &mixed,
        )
        .unwrap_err();
        assert_eq!(blocked.class, OutboundErrorClass::PrivateIpRejected);
    }

    #[test]
    fn nat64_6to4_and_reserved_ipv4_are_disallowed() {
        for blocked in [
            "64:ff9b::808:808",
            "64:ff9b::7f00:1",
            "2002:7f00:1::1",
            "2002:0808:0808::1",
            "240.0.0.1",
            "255.255.254.1",
        ] {
            assert!(is_disallowed_ip(blocked.parse().unwrap()), "{blocked}");
        }
        for allowed in [
            "8.8.8.8",
            "223.255.255.1",
            "2606:4700:4700::1111",
            "64:ff9c::1",
        ] {
            assert!(!is_disallowed_ip(allowed.parse().unwrap()), "{allowed}");
        }
    }

    #[test]
    fn rejects_userinfo_ipv6_loopback_mapped_and_mixed_answers() {
        let resolver = FlippingResolver {
            calls: AtomicUsize::new(0),
            first: vec![
                "93.184.216.34".parse().unwrap(),
                "10.0.0.5".parse().unwrap(),
            ],
            second: vec![],
        };
        let userinfo = resolve_and_validate_with(
            "https://admin:secret@api.public.test/v1",
            RequestClass::AppCatalog,
            false,
            false,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(userinfo.class, OutboundErrorClass::UserinfoRejected);

        let v6_loop = resolve_and_validate_with(
            "https://[::1]/",
            RequestClass::AppCatalog,
            false,
            false,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(v6_loop.class, OutboundErrorClass::PrivateIpRejected);

        let v4_mapped = resolve_and_validate_with(
            "https://[::ffff:127.0.0.1]/",
            RequestClass::AppCatalog,
            false,
            false,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(v4_mapped.class, OutboundErrorClass::PrivateIpRejected);

        let mixed = resolve_and_validate_with(
            "https://api.example.io/v1",
            RequestClass::AppCatalog,
            false,
            false,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(mixed.class, OutboundErrorClass::PrivateIpRejected);
    }

    #[test]
    fn custom_port_to_private_ip_and_dns_failure_redaction() {
        let private_resolver = FlippingResolver {
            calls: AtomicUsize::new(0),
            first: vec!["192.168.1.50".parse().unwrap()],
            second: vec![],
        };
        let custom_port = resolve_and_validate_with(
            "https://model.example.io:8443/v1",
            RequestClass::ModelProvider,
            false,
            false,
            &private_resolver,
        )
        .unwrap_err();
        assert_eq!(custom_port.class, OutboundErrorClass::PrivateIpRejected);

        let dns_err = resolve_and_validate_with(
            "https://secret-internal.corp.net/hook",
            RequestClass::AppCatalog,
            false,
            false,
            &FailingResolver,
        )
        .unwrap_err();
        assert_eq!(dns_err.class, OutboundErrorClass::DnsFailed);
        assert!(!dns_err.to_string().contains("secret-internal.corp.net"));
    }

    #[test]
    fn dns_rebinding_does_not_reconnect_to_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&hits);
        listener.set_nonblocking(true).unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..20 {
                if let Ok((mut stream, _)) = listener.accept() {
                    hits_bg.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });

        let resolver = FlippingResolver {
            calls: AtomicUsize::new(0),
            first: vec!["192.0.2.1".parse().unwrap()],
            second: vec!["127.0.0.1".parse().unwrap()],
        };
        let err = resolve_and_validate_with(
            &format!("https://rebind.example.io:{}/", addr.port()),
            RequestClass::ModelProvider,
            false,
            false,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(err.class, OutboundErrorClass::PrivateIpRejected);

        let rebind_resolver = FlippingResolver {
            calls: AtomicUsize::new(0),
            first: vec!["93.184.216.34".parse().unwrap()],
            second: vec!["127.0.0.1".parse().unwrap()],
        };
        let target = resolve_and_validate_with(
            &format!("https://rebind.example.io:{}/", addr.port()),
            RequestClass::ModelProvider,
            false,
            false,
            &rebind_resolver,
        )
        .unwrap();
        assert_eq!(rebind_resolver.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            target.resolved_ips,
            vec![SocketAddr::new(
                "93.184.216.34".parse().unwrap(),
                addr.port()
            )]
        );
        let _ = target
            .pinned_agent(Duration::from_millis(80), Duration::from_millis(80))
            .get(&target.normalized_url)
            .call();
        assert_eq!(rebind_resolver.calls.load(Ordering::SeqCst), 1);
        handle.join().unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn redirect_to_private_ip_is_rejected_and_response_cap_is_enforced() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf);
                let resp = "HTTP/1.1 302 Found\r\nLocation: https://10.0.0.1/secret\r\nContent-Length: 0\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let resolver = SystemDnsResolver;
        let err = get_with_redirects(
            &format!("http://127.0.0.1:{port}/start"),
            RequestClass::AppCatalog,
            3,
            1024,
            "*/*",
            true,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(err.class, OutboundErrorClass::PrivateIpRejected);
        server.join().unwrap();

        let big_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let big_port = big_listener.local_addr().unwrap().port();
        let big_server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = big_listener.accept() {
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf);
                let body = "a".repeat(2048);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        let big_err = get_with_redirects(
            &format!("http://127.0.0.1:{big_port}/big"),
            RequestClass::AppCatalog,
            3,
            512,
            "*/*",
            true,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(big_err.class, OutboundErrorClass::ResponseTooLarge);
        big_server.join().unwrap();
    }

    #[test]
    fn one_total_deadline_cuts_a_silent_page_and_names_the_cause() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let silent = std::thread::spawn(move || {
            let held = listener.accept().map(|(stream, _)| stream);
            std::thread::sleep(Duration::from_secs(3));
            drop(held);
        });
        let began = Instant::now();
        let error = get_with_redirects_within(
            &format!("http://127.0.0.1:{port}/slow"),
            RequestClass::AppCatalog,
            3,
            1024,
            "*/*",
            true,
            &SystemDnsResolver,
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(error.class, OutboundErrorClass::TransportFailed);
        assert!(error.message.contains("timed out"), "{}", error.message);
        silent.join().unwrap();
    }

    #[test]
    fn open_get_with_redirects_blocks_private_redirect_and_enforces_hop_limit() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 512];
                let _ = stream.read(&mut req_buf);
                let resp = "HTTP/1.1 302 Found\r\nLocation: https://169.254.169.254/latest\r\nContent-Length: 0\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        let resolver = SystemDnsResolver;
        let err = open_get_with_redirects(
            &format!("http://127.0.0.1:{port}/dl"),
            RequestClass::UpdateDownload,
            3,
            (Duration::from_secs(2), Duration::from_secs(2)),
            &[],
            true,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(err.class, OutboundErrorClass::PrivateIpRejected);
        server.join().unwrap();

        let loop_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let loop_port = loop_listener.local_addr().unwrap().port();
        let loop_server = std::thread::spawn(move || {
            for _ in 0..4 {
                if let Ok((mut stream, _)) = loop_listener.accept() {
                    let mut req_buf = [0u8; 512];
                    let _ = stream.read(&mut req_buf);
                    let resp = "HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                }
            }
        });
        let loop_err = open_get_with_redirects(
            &format!("http://127.0.0.1:{loop_port}/next"),
            RequestClass::UpdateDownload,
            5,
            (Duration::from_secs(2), Duration::from_secs(2)),
            &[],
            true,
            &resolver,
        )
        .unwrap_err();
        assert_eq!(loop_err.class, OutboundErrorClass::RedirectLimit);
        loop_server.join().unwrap();
    }
}
