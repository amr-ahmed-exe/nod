use crate::LinkError;
use iroh::{EndpointAddr, EndpointId, RelayUrl};
use std::str::FromStr;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingCode {
    pub computer: EndpointAddr,
    pub secret: String,
}

impl PairingCode {
    pub fn parse(text: &str) -> Result<Self, LinkError> {
        let invalid =
            || LinkError::plain("That isn't a Nod pairing code. Make a new one on your computer.");
        let url = Url::parse(text.trim()).map_err(|_| invalid())?;
        if url.scheme() != "nod" || url.host_str() != Some("pair") {
            return Err(invalid());
        }
        let field = |name: &str| {
            let mut values = url.query_pairs().filter(|(key, _)| key == name);
            match (values.next(), values.next()) {
                (Some((_, value)), None) => Some(value.into_owned()),
                _ => None,
            }
        };
        let id = field("id")
            .and_then(|value| EndpointId::from_str(&value).ok())
            .ok_or_else(invalid)?;
        let secret = field("code")
            .filter(|value| value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .ok_or_else(invalid)?;
        let mut computer = EndpointAddr::new(id);
        if let Some(relay) = field("relay") {
            let relay = RelayUrl::from_str(&relay).map_err(|_| invalid())?;
            if relay.scheme() != "https" {
                return Err(invalid());
            }
            computer = computer.with_relay_url(relay);
        }
        Ok(Self { computer, secret })
    }
}

impl std::fmt::Display for PairingCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("id", &self.computer.id.to_string())
            .append_pair("code", &self.secret);
        if let Some(relay) = self.computer.relay_urls().next() {
            query.append_pair("relay", relay.as_str());
        }
        write!(formatter, "nod://pair?{}", query.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn a_code_survives_its_text_form_and_damaged_ones_are_refused() {
        let computer = EndpointAddr::new(SecretKey::generate().public())
            .with_relay_url(RelayUrl::from_str("https://relay.example.com./").unwrap());
        let code = PairingCode {
            computer,
            secret: "0123456789abcdef0123456789abcdef".to_string(),
        };
        let text = code.to_string();
        assert_eq!(PairingCode::parse(&format!("  {text}\n")).unwrap(), code);
        for bad in [
            String::new(),
            "https://example.com".to_string(),
            text.replace("nod://pair", "nod://other"),
            text.replace("code=0123", "code=01"),
            text.replace("https", "http"),
            format!("{text}&code=0123456789abcdef0123456789abcdef"),
        ] {
            assert!(PairingCode::parse(&bad).is_err(), "{bad}");
        }
    }
}
