use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Empty,
    Invalid,
    NotHttps,
    Login,
    Path,
    OtherAddress,
    NotNod,
}

impl Problem {
    pub fn code(self) -> &'static str {
        match self {
            Self::Empty => "address.empty",
            Self::Invalid => "address.invalid",
            Self::NotHttps => "address.https",
            Self::Login => "address.login",
            Self::Path => "address.path",
            Self::OtherAddress => "server.address",
            Self::NotNod => "server.not_nod",
        }
    }
}

pub fn server_address(typed: &str) -> Result<Url, Problem> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(Problem::Empty);
    }
    let full = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    let url = Url::parse(&full).map_err(|_| Problem::Invalid)?;
    if url.scheme() != "https" {
        return Err(Problem::NotHttps);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Problem::Login);
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err(Problem::Path);
    }
    match url.host_str() {
        Some(host) if host != "localhost" && !host.ends_with(".localhost") => Ok(url),
        _ => Err(Problem::Invalid),
    }
}

pub fn answers_as_nod(status: u16, body: &str) -> Result<(), Problem> {
    let said = serde_json::from_str::<serde_json::Value>(body).unwrap_or_default();
    match (status, said["error"].as_str()) {
        (401, Some("Desktop authentication required.")) => Ok(()),
        (403, Some("Request origin is not permitted.")) => Err(Problem::OtherAddress),
        _ => Err(Problem::NotNod),
    }
}

pub fn stays_in_app(url: &Url, server: Option<&Url>) -> bool {
    let app_page = url.scheme() == "tauri"
        || (matches!(url.scheme(), "http" | "https")
            && url.host_str() == Some("tauri.localhost")
            && url.port().is_none());
    let linked_computer = url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
    let own_server = server.is_some_and(|server| url.origin() == server.origin());
    app_page
        || linked_computer
        || own_server
        || matches!(url.as_str(), "about:srcdoc" | "about:blank")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bare_https_origin_is_accepted_as_a_server() {
        for (typed, origin) in [
            ("nod.example.com", "https://nod.example.com/"),
            ("  HTTPS://Nod.Example.com/ ", "https://nod.example.com/"),
            ("nod.example.com:8443", "https://nod.example.com:8443/"),
            ("https://203.0.113.7", "https://203.0.113.7/"),
        ] {
            assert_eq!(server_address(typed).unwrap().as_str(), origin, "{typed}");
        }
        for (typed, problem) in [
            ("  ", Problem::Empty),
            ("http://nod.example.com", Problem::NotHttps),
            ("ftp://nod.example.com", Problem::NotHttps),
            ("https://me@nod.example.com", Problem::Login),
            ("me:secret@nod.example.com", Problem::Login),
            ("https://nod.example.com@evil.example", Problem::Login),
            ("nod.example.com/chat", Problem::Path),
            ("https://nod.example.com\\@evil.example", Problem::Path),
            ("https://nod.example.com/?key=1", Problem::Path),
            ("https://nod.example.com/#x", Problem::Path),
            ("https://", Problem::Invalid),
            ("nod example", Problem::Invalid),
            ("https://tauri.localhost", Problem::Invalid),
            ("localhost:4310", Problem::Invalid),
        ] {
            assert_eq!(server_address(typed), Err(problem), "{typed}");
        }
    }

    #[test]
    fn only_the_saved_origin_opens_inside_the_app() {
        let server = server_address("nod.example.com").unwrap();
        for (target, inside) in [
            ("https://nod.example.com/chat?x=1", true),
            ("https://nod.example.com:443/", true),
            ("http://nod.example.com/", false),
            ("https://nod.example.com:8443/", false),
            ("https://sub.nod.example.com/", false),
            ("https://nod.example.com.evil.example/", false),
            ("https://evil.example/https://nod.example.com/", false),
            ("data:text/html,x", false),
            ("http://tauri.localhost/index.html?settings", true),
            ("http://tauri.localhost:81/", false),
            ("http://127.0.0.1:5000/", true),
            ("https://127.0.0.1:5000/", false),
            ("about:srcdoc", true),
        ] {
            let url = Url::parse(target).unwrap();
            assert_eq!(stays_in_app(&url, Some(&server)), inside, "{target}");
        }
        let url = Url::parse("https://nod.example.com/").unwrap();
        assert!(!stays_in_app(&url, None));
    }

    #[test]
    fn a_server_is_recognized_only_by_nods_own_refusal() {
        assert_eq!(
            answers_as_nod(401, r#"{"error":"Desktop authentication required."}"#),
            Ok(())
        );
        assert_eq!(
            answers_as_nod(403, r#"{"error":"Request origin is not permitted."}"#),
            Err(Problem::OtherAddress)
        );
        for (status, body) in [
            (200, "<html></html>"),
            (401, "Unauthorized"),
            (401, r#"{"error":"Missing token."}"#),
            (404, r#"{"error":"Desktop authentication required."}"#),
        ] {
            assert_eq!(answers_as_nod(status, body), Err(Problem::NotNod), "{body}");
        }
    }
}
