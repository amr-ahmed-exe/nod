pub struct Part {
    pub name: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

pub fn parse(body: &[u8], content_type: &str, limit: usize) -> Result<Vec<Part>, String> {
    if body.is_empty() || body.len() > limit {
        return Err("The voice message is too large.".to_string());
    }
    let Some(boundary) = boundary(content_type) else {
        return Err("Choose a voice message.".to_string());
    };
    let marker = format!("--{boundary}");
    let mut parts = Vec::new();
    let mut cursor = 0usize;
    while let Some(start) = find(body, marker.as_bytes(), cursor) {
        let after = start + marker.len();
        if body.get(after..after + 2) == Some(b"--") {
            break;
        }
        let Some(header_end) = find(body, b"\r\n\r\n", after) else {
            return Err("Choose a voice message.".to_string());
        };
        let headers = String::from_utf8_lossy(&body[after..header_end]);
        let content_start = header_end + 4;
        let Some(next) = find(body, format!("\r\n{marker}").as_bytes(), content_start) else {
            return Err("Choose a voice message.".to_string());
        };
        let mut name = String::new();
        let mut filename = None;
        let mut part_type = None;
        for line in headers.split("\r\n") {
            let lower = line.to_ascii_lowercase();
            if let Some(value) = lower.strip_prefix("content-disposition:") {
                for piece in value.split(';') {
                    let piece = piece.trim();
                    if let Some(value) = piece.strip_prefix("name=\"") {
                        name = value.trim_end_matches('"').to_string();
                    }
                    if let Some(value) = piece.strip_prefix("filename=\"") {
                        filename = Some(value.trim_end_matches('"').to_string());
                    }
                }
            } else if let Some(value) = lower.strip_prefix("content-type:") {
                part_type = Some(value.trim().to_string());
            }
        }
        if name.is_empty() || parts.len() >= 2 {
            return Err("Choose a voice message.".to_string());
        }
        parts.push(Part {
            name,
            filename,
            content_type: part_type,
            body: body[content_start..next].to_vec(),
        });
        cursor = next + 2;
    }
    if parts.is_empty() {
        return Err("Choose a voice message.".to_string());
    }
    Ok(parts)
}

fn boundary(content_type: &str) -> Option<String> {
    if !content_type
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        return None;
    }
    for piece in content_type.split(';') {
        let piece = piece.trim();
        if let Some(value) = piece.strip_prefix("boundary=") {
            let value = value.trim_matches('"');
            if !value.is_empty()
                && value.len() <= 200
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"'()+_,-./:=?".contains(&byte))
            {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > haystack.len() || needle.is_empty() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at + from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &[u8] = b"--x\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.webm\"\r\nContent-Type: audio/webm\r\n\r\nAUDIO\r\n--x\r\nContent-Disposition: form-data; name=\"message\"\r\n\r\n{\"text\":\"\"}\r\n--x--\r\n";

    #[test]
    fn parses_the_recording_and_message_parts() {
        let parts = parse(BODY, "multipart/form-data; boundary=x", 4096).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name, "file");
        assert_eq!(parts[0].filename.as_deref(), Some("a.webm"));
        assert_eq!(parts[0].content_type.as_deref(), Some("audio/webm"));
        assert_eq!(parts[0].body, b"AUDIO");
        assert_eq!(parts[1].name, "message");
        assert_eq!(parts[1].body, b"{\"text\":\"\"}");
    }

    #[test]
    fn rejects_a_missing_boundary_and_an_oversized_body() {
        assert!(parse(BODY, "application/json", 4096).is_err());
        assert!(parse(BODY, "multipart/form-data; boundary=x", 8).is_err());
        assert!(parse(b"", "multipart/form-data; boundary=x", 8).is_err());
    }
}
