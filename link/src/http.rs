use crate::LinkError;
use tokio::io::{AsyncRead, AsyncReadExt};

const HEAD_LIMIT: usize = 32 * 1024;
const BODY_LIMIT: u64 = 64 * 1024 * 1024;
const VAULT_HISTORY: &str = "/api/vault/activity";
const COMPUTER_ONLY: [&str; 16] = [
    "/__nod_boot",
    "/api/access",
    "/api/apps/callback",
    "/api/apps/connect",
    "/api/backups",
    "/api/channel-settings/whatsapp/pairing",
    "/api/computer-use",
    "/api/devices",
    "/api/helper",
    "/api/helper-pairing",
    "/api/jobs/helper",
    "/api/local-files",
    "/api/memory/added-skills",
    "/api/models/oauth",
    "/api/vault",
    "/api/webhooks",
];
const CHANGED_ONLY_ON_THE_COMPUTER: [&str; 12] = [
    "/api/apps",
    "/api/browser-handoff/save-login",
    "/api/channel-settings",
    "/api/chrome-browser",
    "/api/cli-tools",
    "/api/credential-requests",
    "/api/ego-browser",
    "/api/models/connections",
    "/api/models/endpoints",
    "/api/models/keys",
    "/api/models/opencode",
    "/api/payment-requests",
];

#[derive(Debug)]
pub struct Head {
    pub method: String,
    pub target: String,
    headers: Vec<(String, String)>,
    pub body: u64,
}

impl Head {
    pub async fn read(
        reader: &mut (impl AsyncRead + Unpin),
    ) -> Result<Option<(Self, Vec<u8>)>, LinkError> {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                let rest = buffer.split_off(end + 4);
                let head = Self::parse(&buffer[..end])?;
                if rest.len() as u64 > head.body {
                    return Err(LinkError::plain("The request is longer than it says."));
                }
                return Ok(Some((head, rest)));
            }
            if buffer.len() > HEAD_LIMIT {
                return Err(LinkError::plain("The request header is too large."));
            }
            let count = reader
                .read(&mut chunk)
                .await
                .map_err(|error| LinkError::new("Could not read the request", error))?;
            if count == 0 {
                return if buffer.is_empty() {
                    Ok(None)
                } else {
                    Err(LinkError::plain("The request ended early."))
                };
            }
            buffer.extend_from_slice(&chunk[..count]);
        }
    }

    fn parse(bytes: &[u8]) -> Result<Self, LinkError> {
        let malformed = || LinkError::plain("The request is malformed.");
        let text = std::str::from_utf8(bytes).map_err(|_| malformed())?;
        let mut lines = text.split("\r\n");
        let first = lines.next().ok_or_else(malformed)?;
        let [method, target, "HTTP/1.1"] = first.split(' ').collect::<Vec<_>>()[..] else {
            return Err(malformed());
        };
        let visible = |text: &str| text.bytes().all(|byte| byte.is_ascii_graphic());
        if method.is_empty()
            || !method.bytes().all(|byte| byte.is_ascii_uppercase())
            || !target.starts_with('/')
            || !visible(target)
        {
            return Err(malformed());
        }
        let mut headers = Vec::new();
        for line in lines {
            let (name, value) = line.split_once(':').ok_or_else(malformed)?;
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
                || value
                    .chars()
                    .any(|character| character.is_control() && character != '\t')
            {
                return Err(malformed());
            }
            headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
        }
        let mut head = Self {
            method: method.to_string(),
            target: target.to_string(),
            headers,
            body: 0,
        };
        if head.all("transfer-encoding").next().is_some() {
            return Err(LinkError::plain("The request must say how long it is."));
        }
        let lengths: Vec<&str> = head.all("content-length").collect();
        head.body = match lengths[..] {
            [] => 0,
            [length] if length.bytes().all(|byte| byte.is_ascii_digit()) => {
                length.parse().map_err(|_| malformed())?
            }
            _ => return Err(malformed()),
        };
        if head.body > BODY_LIMIT {
            return Err(LinkError::plain("The request is too large."));
        }
        Ok(head)
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.all("cookie")
            .flat_map(|header| header.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find_map(|(known, value)| (known == name).then_some(value))
    }

    pub fn path(&self) -> &str {
        self.target.split(['?', '#']).next().unwrap_or("/")
    }

    pub fn only_on_the_computer(&self) -> bool {
        let Some(path) = decoded(self.path()) else {
            return true;
        };
        let path = path.to_ascii_lowercase();
        let hidden = path.contains("//") || path.contains('\\') || path.contains("/.");
        let under = |only: &&str| {
            path.strip_prefix(only)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']))
        };
        let changes = !matches!(self.method.as_str(), "GET" | "HEAD");
        if !hidden && !changes && path == VAULT_HISTORY {
            return false;
        }
        hidden
            || COMPUTER_ONLY.iter().any(under)
            || (changes && CHANGED_ONLY_ON_THE_COMPUTER.iter().any(under))
    }

    pub fn render(&self, drop: &[&str], set: &[(&str, &str)]) -> Vec<u8> {
        let mut output = format!("{} {} HTTP/1.1\r\n", self.method, self.target);
        let hop = [
            "connection",
            "keep-alive",
            "proxy-connection",
            "te",
            "upgrade",
        ];
        for (name, value) in &self.headers {
            let name = name.as_str();
            if hop.contains(&name)
                || drop.contains(&name)
                || set.iter().any(|(known, _)| *known == name)
            {
                continue;
            }
            output.push_str(&format!("{name}: {value}\r\n"));
        }
        for (name, value) in set {
            output.push_str(&format!("{name}: {value}\r\n"));
        }
        output.push_str("connection: close\r\n\r\n");
        output.into_bytes()
    }
}

fn decoded(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = path.get(at + 1..at + 3)?;
            output.push(u8::from_str_radix(pair, 16).ok()?);
            at += 3;
        } else {
            output.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(output).ok()
}

pub fn answer(status: &str, kind: &str, extra: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\ncache-control: no-store\r\nx-content-type-options: nosniff\r\n{extra}connection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

pub fn failure(status: &str, message: &str) -> Vec<u8> {
    answer(
        status,
        "application/json",
        "",
        &serde_json::json!({ "error": message }).to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(text: &str) -> Result<Option<(Head, Vec<u8>)>, LinkError> {
        Head::read(&mut text.as_bytes()).await
    }

    #[tokio::test]
    async fn a_request_cannot_carry_a_second_one_or_an_extra_header() {
        for bad in [
            "GET / HTTP/1.1\r\n\r\nGET /api/vault HTTP/1.1\r\n\r\n",
            "POST /a HTTP/1.1\r\ncontent-length: 1\r\n\r\nab",
            "POST /a HTTP/1.1\r\ncontent-length: 1\r\ncontent-length: 2\r\n\r\n",
            "POST /a HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n",
            "POST /a HTTP/1.1\r\ncontent-length: +1\r\n\r\n",
            "GET /a HTTP/1.1\r\nx: 1\ny: 2\r\n\r\n",
            "GET /a HTTP/1.1\r\n folded: 1\r\n\r\n",
            "GET http://other/ HTTP/1.1\r\n\r\n",
            "GET /a b HTTP/1.1\r\n\r\n",
            "GET /a HTTP/1.1\r\nhost",
        ] {
            assert!(read(bad).await.is_err(), "{bad:?}");
        }
        assert!(read("").await.unwrap().is_none());
        let (head, rest) = read("POST /a HTTP/1.1\r\nContent-Length: 4\r\n\r\nab")
            .await
            .unwrap()
            .unwrap();
        assert_eq!((head.body, rest.as_slice()), (4, b"ab".as_slice()));
    }

    #[tokio::test]
    async fn computer_only_pages_are_recognized_however_they_are_written() {
        for (target, only) in [
            ("/api/vault", true),
            ("/api/vault/entries?x=1", true),
            ("/API/Vault", true),
            ("/api/%76ault", true),
            ("/api//vault", true),
            ("/api/x/../vault", true),
            ("/api/x/%2e%2e/vault", true),
            ("/api/%zz", true),
            ("/api/local-files/list", true),
            ("/__nod_boot?t=1", true),
            ("/api/vaulted", false),
            ("/api/messages?text=/api/vault", false),
            ("/", false),
        ] {
            let (head, _) = read(&format!("GET {target} HTTP/1.1\r\n\r\n"))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(head.only_on_the_computer(), only, "{target}");
        }
        for (method, target, only) in [
            ("GET", "/api/vault/activity?item=a", false),
            ("GET", "/api/vault/activity/x", true),
            ("POST", "/api/vault/activity", true),
            ("GET", "/api/vault", true),
            ("POST", "/api/devices/pairing", true),
            ("GET", "/api/devices", true),
            ("POST", "/api/jobs/helper/pairing", true),
            ("POST", "/api/helper-pairing/start", true),
            ("POST", "/api/models/keys", true),
            ("POST", "/api/models/endpoints", true),
            ("DELETE", "/api/models/connections/a", true),
            ("POST", "/api/apps/mcp", true),
            ("PATCH", "/api/ego-browser", true),
            ("PATCH", "/api/cli-tools", true),
            ("PATCH", "/api/chrome-browser", true),
            ("POST", "/api/channel-settings/telegram/pairing", true),
            ("GET", "/api/channel-settings/whatsapp/pairing", true),
            ("POST", "/api/credential-requests/a", true),
            ("GET", "/api/models", false),
            ("GET", "/api/apps", false),
            ("GET", "/api/channel-settings", false),
            ("PUT", "/api/models/selection", false),
            ("POST", "/api/messages", false),
            ("POST", "/api/approvals/a/decision", false),
            ("POST", "/api/thread/stop", false),
            ("PATCH", "/api/preferences", false),
        ] {
            let (head, _) = read(&format!("{method} {target} HTTP/1.1\r\n\r\n"))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(head.only_on_the_computer(), only, "{method} {target}");
        }
    }

    #[tokio::test]
    async fn the_sent_header_drops_what_the_phone_claims() {
        let (head, _) = read(
            "GET /a HTTP/1.1\r\nHost: phone\r\nCookie: a=1; nod_link=x\r\nX-Nod-Desktop-Token: forged\r\nConnection: keep-alive\r\nAccept: */*\r\n\r\n",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(head.cookie("nod_link"), Some("x"));
        let sent = String::from_utf8(head.render(
            &["cookie"],
            &[("host", "127.0.0.1:1"), ("x-nod-desktop-token", "real")],
        ))
        .unwrap();
        assert_eq!(
            sent,
            "GET /a HTTP/1.1\r\naccept: */*\r\nhost: 127.0.0.1:1\r\nx-nod-desktop-token: real\r\nconnection: close\r\n\r\n"
        );
    }
}
