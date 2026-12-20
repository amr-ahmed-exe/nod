use super::apps::hide_links;
use super::browser::decode_base64;
use crate::runtime::outbound::{self, RequestClass, SystemDnsResolver};
use crate::runtime::workspace::WorkspaceQuery;
use crate::server::Live;
use crate::util::{base64_encode, sha256_hex, uuid};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};

pub const UPLOAD_FILE_BYTES: u64 = 15 * 1024 * 1024;
pub const DOWNLOAD_FILE_BYTES: u64 = 25 * 1024 * 1024;
pub const UPLOAD_BODY_BYTES: usize = 21 * 1024 * 1024;
const CALL_BYTES: u64 = 60 * 1024 * 1024;
const MOST_UPLOADS: usize = 10;
const MOST_DOWNLOADS: usize = 4;
const DOWNLOAD_SECONDS: u64 = 30;
const MOST_DEPTH: usize = 12;
const PATH_CHARS: usize = 4096;
const NAME_CHARS: usize = 120;
const REFERENCE_KEYS: [&str; 5] = ["workspaceFile", "mimeType", "name", "size", "sha256"];
const STORAGE_KEY: &str = "s3key";
const FILE_LIMITS: &str =
    "The app files must total between 1 byte and 60 MB, and each file can be at most 15 MB.";

pub trait Workspace {
    fn read(&self, path: &str, most: u64) -> Result<Vec<u8>, String>;
    fn save(&self, name: &str, bytes: &[u8]) -> Result<String, String>;
}

pub struct ThreadWorkspace<'a> {
    pub live: &'a Live,
    pub thread: &'a str,
}

impl Workspace for ThreadWorkspace<'_> {
    fn read(&self, path: &str, most: u64) -> Result<Vec<u8>, String> {
        let runtime = self
            .live
            .runtime()
            .ok_or_else(|| "The private computer is not ready yet.".to_string())?;
        let encoded = runtime.run_workspace(
            self.thread,
            WorkspaceQuery::Export {
                path,
                max_bytes: most,
            },
            Duration::from_secs(60),
        )?;
        decode_base64(encoded.trim())
            .ok_or_else(|| format!("The workspace file {path} could not be read."))
    }

    fn save(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
        let runtime = self
            .live
            .runtime()
            .ok_or_else(|| "The private computer is not ready yet.".to_string())?;
        runtime.store_attachment(self.thread, &uuid(), name, bytes)
    }
}

#[derive(Debug)]
pub struct Reference {
    pub path: String,
    pub name: String,
    pub mime: String,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

pub struct Upload {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

fn valid_mime(mime: &str) -> bool {
    let part = |text: &str| {
        text.chars()
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
            && text.chars().all(|ch| {
                ch.is_ascii_lowercase() || ch.is_ascii_digit() || "!#$&^_.+-".contains(ch)
            })
    };
    mime.len() <= 100
        && mime
            .split_once('/')
            .is_some_and(|(kind, subtype)| part(kind) && part(subtype))
}

fn file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base
        .chars()
        .filter(|ch| !ch.is_control())
        .take(NAME_CHARS)
        .collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() {
        "file".to_string()
    } else {
        clean
    }
}

fn extension_for(mime: &str) -> Option<&'static str> {
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "application/pdf" => Some("pdf"),
        "audio/mpeg" => Some("mp3"),
        "audio/wav" | "audio/x-wav" => Some("wav"),
        "audio/ogg" => Some("ogg"),
        _ => None,
    }
}

fn named_for(raw: &str, mime: &str) -> String {
    let name = file_name(raw);
    match extension_for(mime) {
        Some(extension)
            if !name
                .to_ascii_lowercase()
                .ends_with(&format!(".{extension}")) =>
        {
            if mime == "image/jpeg" && name.to_ascii_lowercase().ends_with(".jpeg") {
                name
            } else {
                format!("{name}.{extension}")
            }
        }
        _ => name,
    }
}

fn reference_of(fields: &Map<String, Value>) -> Result<Reference, String> {
    if let Some(key) = fields
        .keys()
        .find(|key| !REFERENCE_KEYS.contains(&key.as_str()))
    {
        return Err(format!(
            "A file reference takes only workspaceFile, mimeType and name, and {key} is not one of them."
        ));
    }
    let path = fields
        .get("workspaceFile")
        .and_then(Value::as_str)
        .filter(|path| {
            !path.trim().is_empty()
                && path.len() <= PATH_CHARS
                && !path.contains('\0')
                && !path.starts_with('/')
        })
        .ok_or_else(|| {
            "workspaceFile must be a path inside this chat's workspace, without a leading slash."
                .to_string()
        })?;
    let mime = fields
        .get("mimeType")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .filter(|mime| valid_mime(mime))
        .ok_or_else(|| {
            "A file reference needs mimeType, such as application/pdf or image/png.".to_string()
        })?;
    let name = match fields.get("name") {
        None | Some(Value::Null) => file_name(path),
        Some(Value::String(name)) => file_name(name),
        Some(_) => return Err("A file's name must be text.".to_string()),
    };
    let size = match fields.get("size") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_u64().ok_or("A file's size must be a number.")?),
    };
    let sha256 = match fields.get("sha256") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|hash| {
                    hash.len() == 64
                        && hash
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                })
                .ok_or("A file's sha256 must be 64 lowercase hex characters.")?
                .to_string(),
        ),
    };
    Ok(Reference {
        path: path.to_string(),
        name,
        mime,
        size,
        sha256,
    })
}

fn too_deep(value: &Value) -> Result<(), String> {
    if value.to_string().contains("workspaceFile") {
        Err("The app input is nested too deeply to attach a file in it.".to_string())
    } else {
        Ok(())
    }
}

fn find_references(value: &Value, depth: usize, found: &mut Vec<Reference>) -> Result<(), String> {
    if depth > MOST_DEPTH {
        return too_deep(value);
    }
    match value {
        Value::Object(fields) if fields.contains_key("workspaceFile") => {
            found.push(reference_of(fields)?);
            if found.len() > MOST_UPLOADS {
                return Err(format!("Attach at most {MOST_UPLOADS} files to one call."));
            }
        }
        Value::Object(fields) => {
            for child in fields.values() {
                find_references(child, depth + 1, found)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                find_references(child, depth + 1, found)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn references(input: &Value) -> Result<Vec<Reference>, String> {
    let mut found = Vec::new();
    find_references(input, 0, &mut found)?;
    Ok(found)
}

pub fn has_references(input: &Value) -> bool {
    references(input).map_or(true, |found| !found.is_empty())
}

pub fn holds_storage_key(input: &Value) -> bool {
    match input {
        Value::Object(fields) => {
            fields.contains_key(STORAGE_KEY) || fields.values().any(holds_storage_key)
        }
        Value::Array(items) => items.iter().any(holds_storage_key),
        _ => false,
    }
}

type Visitor<'a> = dyn FnMut(&mut Map<String, Value>) -> Result<(), String> + 'a;

fn visit_references(value: &mut Value, depth: usize, each: &mut Visitor) -> Result<(), String> {
    if depth > MOST_DEPTH {
        return too_deep(value);
    }
    match value {
        Value::Object(fields) if fields.contains_key("workspaceFile") => each(fields),
        Value::Object(fields) => fields
            .values_mut()
            .try_for_each(|child| visit_references(child, depth + 1, each)),
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|child| visit_references(child, depth + 1, each)),
        _ => Ok(()),
    }
}

fn read_file(
    workspace: &dyn Workspace,
    reference: &Reference,
    spent: &mut u64,
) -> Result<Vec<u8>, String> {
    let bytes = workspace
        .read(&reference.path, UPLOAD_FILE_BYTES)
        .map_err(|error| format!("{}: {error}", reference.path))?;
    let size = bytes.len() as u64;
    *spent += size;
    if size == 0 || size > UPLOAD_FILE_BYTES || *spent > CALL_BYTES {
        return Err(format!("{}: {FILE_LIMITS}", reference.path));
    }
    super::document_format::check(&[&reference.name, &reference.path], &bytes)?;
    Ok(bytes)
}

pub fn pin(workspace: &dyn Workspace, input: &mut Value) -> Result<(), String> {
    references(input)?;
    let mut spent = 0;
    visit_references(input, 0, &mut |fields| {
        let reference = reference_of(fields)?;
        let bytes = read_file(workspace, &reference, &mut spent)?;
        let size = bytes.len() as u64;
        fields.insert("name".to_string(), json!(reference.name));
        fields.insert("mimeType".to_string(), json!(reference.mime));
        fields.insert("size".to_string(), json!(size));
        fields.insert("sha256".to_string(), json!(sha256_hex(&bytes)));
        Ok(())
    })
}

pub fn attach(
    workspace: &dyn Workspace,
    mut input: Value,
    upload: &mut dyn FnMut(Upload) -> Result<Value, String>,
) -> Result<Value, String> {
    references(&input)?;
    let mut spent = 0;
    visit_references(&mut input, 0, &mut |fields| {
        let reference = reference_of(fields)?;
        let (Some(size), Some(hash)) = (reference.size, reference.sha256.as_deref()) else {
            return Err(format!(
                "{} was not approved with its size and hash, so nothing was sent.",
                reference.path
            ));
        };
        let bytes = read_file(workspace, &reference, &mut spent)?;
        if bytes.len() as u64 != size || sha256_hex(&bytes) != hash {
            return Err(format!(
                "{} changed after this action was approved, so nothing was sent.",
                reference.path
            ));
        }
        let stored = upload(Upload {
            name: reference.name,
            mime: reference.mime,
            bytes,
        })?;
        *fields = stored
            .as_object()
            .cloned()
            .ok_or("The upload answer was not an object.")?;
        Ok(())
    })?;
    Ok(input)
}

pub fn upload_body(session: &str, action: &str, account: &str, file: &Upload) -> Value {
    json!({
        "sessionId": session,
        "action": action,
        "accountId": account,
        "name": file.name,
        "mimeType": file.mime,
        "data": base64_encode(&file.bytes),
    })
}

pub fn stored(answer: &Value, file: &Upload) -> Result<Value, String> {
    let fields = answer
        .as_object()
        .filter(|fields| fields.len() == 3)
        .ok_or("The connection service answered an upload with an unexpected shape.")?;
    let key = fields
        .get(STORAGE_KEY)
        .and_then(Value::as_str)
        .filter(|key| {
            (20..=24_000).contains(&key.len())
                && key.strip_prefix("nod-file.").is_some_and(|rest| {
                    rest.chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || "._-".contains(ch))
                })
        })
        .ok_or("The connection service answered an upload with an invalid storage key.")?;
    let echoed =
        |field: &str, wanted: &str| fields.get(field).and_then(Value::as_str) == Some(wanted);
    if !echoed("name", &file.name) || !echoed("mimetype", &file.mime) {
        return Err(
            "The connection service answered an upload with a different file name or type."
                .to_string(),
        );
    }
    Ok(json!({ "name": file.name, "mimetype": file.mime, "s3key": key }))
}

pub fn offer_workspace_files(schema: &mut Value) {
    match schema {
        Value::Object(fields) => {
            for child in fields.values_mut() {
                offer_workspace_files(child);
            }
            if fields.get("file_uploadable") == Some(&json!(true)) {
                let original = Value::Object(std::mem::take(fields));
                let mut wrapped = Map::new();
                for key in ["title", "description"] {
                    if let Some(text) = original.get(key) {
                        wrapped.insert(key.to_string(), text.clone());
                    }
                }
                wrapped.insert(
                    "anyOf".to_string(),
                    json!([
                        {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["workspaceFile", "mimeType"],
                            "properties": {
                                "workspaceFile": { "type": "string", "description": "Path of a file in this chat's workspace" },
                                "mimeType": { "type": "string", "description": "For example application/pdf or image/png" },
                                "name": { "type": "string" }
                            }
                        },
                        original
                    ]),
                );
                *fields = wrapped;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(offer_workspace_files),
        _ => {}
    }
}

struct Budget {
    files: usize,
    bytes: u64,
    started: Instant,
}

impl Budget {
    fn new() -> Self {
        Self {
            files: 0,
            bytes: 0,
            started: Instant::now(),
        }
    }

    fn refuse(&mut self) -> Option<String> {
        if self.files >= MOST_DOWNLOADS {
            return Some(format!(
                "Only the first {MOST_DOWNLOADS} returned files are saved from one call."
            ));
        }
        if self.started.elapsed() > Duration::from_secs(DOWNLOAD_SECONDS) {
            return Some(format!(
                "The {DOWNLOAD_SECONDS} second limit for downloading files was reached."
            ));
        }
        if self.bytes >= CALL_BYTES {
            return Some("The 60 MB limit for files from one call was reached.".to_string());
        }
        self.files += 1;
        None
    }
}

fn saved(name: &str, mime: &str, path: String, size: usize) -> Value {
    json!({ "workspaceFile": path, "name": name, "mimeType": mime, "size": size })
}

fn unsaved(name: &str, mime: &str, reason: &str) -> Value {
    json!({
        "name": name,
        "mimeType": mime,
        "error": format!("The file could not be downloaded: {}", hide_links(reason))
    })
}

fn download(
    workspace: Option<&dyn Workspace>,
    url: &str,
    raw_name: &str,
    raw_mime: &str,
    budget: &mut Budget,
) -> Value {
    let mime = Some(raw_mime.to_ascii_lowercase())
        .filter(|mime| valid_mime(mime))
        .unwrap_or_else(|| "application/octet-stream".to_string());
    let name = named_for(raw_name, &mime);
    let Some(workspace) = workspace else {
        return unsaved(&name, &mime, "this call has no workspace to save it in.");
    };
    if let Some(reason) = budget.refuse() {
        return unsaved(&name, &mime, &reason);
    }
    let fetched = outbound::get_with_redirects(
        url,
        RequestClass::AppCatalog,
        3,
        DOWNLOAD_FILE_BYTES as usize,
        "*/*",
        cfg!(test),
        &SystemDnsResolver,
    );
    let (status, bytes) = match fetched {
        Ok((_, status, _, bytes)) => (status, bytes),
        Err(error) => return unsaved(&name, &mime, &error.to_string()),
    };
    if status >= 400 {
        return unsaved(
            &name,
            &mime,
            &format!("the file host answered HTTP {status}."),
        );
    }
    if bytes.is_empty() {
        return unsaved(&name, &mime, "the file was empty.");
    }
    budget.bytes += bytes.len() as u64;
    match workspace.save(&name, &bytes) {
        Ok(path) => saved(&name, &mime, path, bytes.len()),
        Err(error) => unsaved(&name, &mime, &format!("saving it failed: {error}")),
    }
}

fn text_field<'a>(fields: &'a Map<String, Value>, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| fields.get(*key).and_then(Value::as_str))
        .unwrap_or_default()
}

fn replace_returned(
    workspace: Option<&dyn Workspace>,
    value: &mut Value,
    depth: usize,
    budget: &mut Budget,
    links: &mut Vec<String>,
) {
    match value {
        Value::Object(fields) => {
            if let Some(url) = fields.get("s3url").and_then(Value::as_str) {
                let url = url.to_string();
                let name = text_field(fields, &["name"]).to_string();
                let mime = text_field(fields, &["mimetype", "mimeType"]).to_string();
                *value = download(workspace, &url, &name, &mime, budget);
                links.push(url);
            } else if depth < MOST_DEPTH {
                for child in fields.values_mut() {
                    replace_returned(workspace, child, depth + 1, budget, links);
                }
            }
        }
        Value::Array(items) if depth < MOST_DEPTH => {
            for child in items {
                replace_returned(workspace, child, depth + 1, budget, links);
            }
        }
        Value::String(text) if text.contains("s3url") => {
            if let Ok(mut inner) = serde_json::from_str::<Value>(text)
                && (inner.is_object() || inner.is_array())
            {
                replace_returned(workspace, &mut inner, depth + 1, budget, links);
                *text = inner.to_string();
            }
        }
        _ => {}
    }
}

fn hide_known_links(value: &mut Value, links: &[String]) {
    match value {
        Value::String(text) => {
            for link in links {
                if text.contains(link.as_str()) {
                    *text = text.replace(link.as_str(), "[file link]");
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|child| hide_known_links(child, links)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|child| hide_known_links(child, links)),
        _ => {}
    }
}

pub fn save_returned(workspace: Option<&dyn Workspace>, result: &mut Value) {
    let mut links = Vec::new();
    replace_returned(workspace, result, 0, &mut Budget::new(), &mut links);
    if !links.is_empty() {
        hide_known_links(result, &links);
    }
}

fn inline_block(
    workspace: Option<&dyn Workspace>,
    block: &mut Value,
    index: usize,
    budget: &mut Budget,
) {
    let kind = text_field(block.as_object().unwrap_or(&Map::new()), &["type"]).to_string();
    let (holder, data_key) = match kind.as_str() {
        "image" | "audio" => (None, "data"),
        "resource" => (Some("resource"), "blob"),
        _ => return,
    };
    let fields = match holder {
        Some(key) => block.get_mut(key),
        None => Some(&mut *block),
    }
    .and_then(Value::as_object_mut);
    let Some(fields) = fields else {
        return;
    };
    let Some(data) = fields.get(data_key).and_then(Value::as_str) else {
        return;
    };
    let mime = text_field(fields, &["mimeType"]).to_ascii_lowercase();
    let mime = if valid_mime(&mime) {
        mime
    } else {
        "application/octet-stream".to_string()
    };
    let name = named_for(&format!("{kind}-{}", index + 1), &mime);
    let outcome = if data.len() as u64 > DOWNLOAD_FILE_BYTES.div_ceil(3) * 4 {
        unsaved(&name, &mime, "the file is larger than 25 MB.")
    } else if let Some(reason) = budget.refuse() {
        unsaved(&name, &mime, &reason)
    } else if let Some(workspace) = workspace {
        match decode_base64(data) {
            Some(bytes) if !bytes.is_empty() => {
                budget.bytes += bytes.len() as u64;
                match workspace.save(&name, &bytes) {
                    Ok(path) => saved(&name, &mime, path, bytes.len()),
                    Err(error) => unsaved(&name, &mime, &format!("saving it failed: {error}")),
                }
            }
            _ => unsaved(&name, &mime, "its data was not valid."),
        }
    } else {
        unsaved(&name, &mime, "this call has no workspace to save it in.")
    };
    let mut replaced = json!({ "type": kind });
    if let (Some(target), Some(source)) = (replaced.as_object_mut(), outcome.as_object()) {
        target.extend(source.clone());
    }
    *block = replaced;
}

pub fn save_inline_files(workspace: Option<&dyn Workspace>, result: &mut Value) {
    let Some(blocks) = result.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    let mut budget = Budget::new();
    for (index, block) in blocks.iter_mut().enumerate() {
        inline_block(workspace, block, index, &mut budget);
    }
}

pub fn size_label(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let size = bytes as f64;
    if size < KIB {
        format!("{bytes} bytes")
    } else if size < KIB * KIB {
        format!("{:.1} KB", size / KIB)
    } else {
        format!("{:.1} MB", size / (KIB * KIB))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    pub struct Files {
        pub held: RefCell<HashMap<String, Vec<u8>>>,
        pub saved: RefCell<Vec<(String, Vec<u8>)>>,
    }

    impl Files {
        pub fn with(files: &[(&str, &[u8])]) -> Self {
            let held = files
                .iter()
                .map(|(path, bytes)| (path.to_string(), bytes.to_vec()))
                .collect();
            Self {
                held: RefCell::new(held),
                saved: RefCell::default(),
            }
        }
    }

    impl Workspace for Files {
        fn read(&self, path: &str, most: u64) -> Result<Vec<u8>, String> {
            let held = self.held.borrow();
            let bytes = held
                .get(path)
                .ok_or_else(|| format!("{path} does not exist in the workspace."))?;
            if bytes.len() as u64 > most {
                return Err(format!(
                    "The file is {} bytes, larger than the limit of {most}.",
                    bytes.len()
                ));
            }
            Ok(bytes.clone())
        }

        fn save(&self, name: &str, bytes: &[u8]) -> Result<String, String> {
            let mut saved = self.saved.borrow_mut();
            let path = format!("attachments/saved-{}-{name}", saved.len());
            saved.push((path.clone(), bytes.to_vec()));
            Ok(path)
        }
    }

    pub struct FileHost {
        pub origin: String,
        stop: Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for FileHost {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    pub type Route = (&'static str, u16, Vec<(&'static str, String)>, Vec<u8>);

    pub fn host_files(routes: Vec<Route>) -> FileHost {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("file host");
        let port = server.server_addr().to_ip().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let halt = Arc::clone(&stop);
        let worker = std::thread::spawn(move || {
            while !halt.load(Ordering::SeqCst) {
                let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(50)) else {
                    continue;
                };
                let path = request
                    .url()
                    .split('?')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let Some((_, status, headers, body)) =
                    routes.iter().find(|(route, _, _, _)| *route == path)
                else {
                    let _ = request.respond(tiny_http::Response::empty(404));
                    continue;
                };
                let mut response =
                    tiny_http::Response::from_data(body.clone()).with_status_code(*status);
                for (name, value) in headers {
                    response = response.with_header(
                        tiny_http::Header::from_bytes(*name, value.as_bytes()).unwrap(),
                    );
                }
                let _ = request.respond(response);
            }
        });
        FileHost {
            origin: format!("http://127.0.0.1:{port}"),
            stop,
            worker: Some(worker),
        }
    }

    fn reference(path: &str) -> Value {
        json!({ "workspaceFile": path, "mimeType": "application/pdf", "name": "q3.pdf" })
    }

    #[test]
    fn only_a_strict_file_reference_is_accepted() {
        let good = json!({ "files": [reference("reports/q3.pdf")], "title": "Q3" });
        let found = references(&good).unwrap();
        assert_eq!(
            (found[0].path.as_str(), found[0].name.as_str()),
            ("reports/q3.pdf", "q3.pdf")
        );
        assert!(has_references(&good));
        assert!(!has_references(&json!({ "title": "no files" })));
        for bad in [
            json!({ "workspaceFile": "/etc/passwd", "mimeType": "text/plain" }),
            json!({ "workspaceFile": "a.txt" }),
            json!({ "workspaceFile": "a.txt", "mimeType": "Text Plain" }),
            json!({ "workspaceFile": "a.txt", "mimeType": "text/plain", "url": "https://x.test" }),
            json!({ "workspaceFile": "a\0.txt", "mimeType": "text/plain" }),
        ] {
            assert!(references(&json!({ "file": bad })).is_err(), "{bad}");
        }
        let many: Vec<Value> = (0..11).map(|n| reference(&format!("f{n}.pdf"))).collect();
        assert!(
            references(&json!({ "files": many }))
                .unwrap_err()
                .contains("at most 10")
        );
        let mut deep = reference("a.pdf");
        for _ in 0..14 {
            deep = json!({ "next": deep });
        }
        assert!(references(&deep).unwrap_err().contains("nested too deeply"));
        assert!(holds_storage_key(
            &json!({ "a": [{ "s3key": "nod-file.x" }] })
        ));
        assert!(!holds_storage_key(&json!({ "a": "s3key" })));
    }

    #[test]
    fn pinning_records_the_size_and_hash_the_owner_approves_and_limits_hold() {
        let files = Files::with(&[
            ("reports/q3.pdf", b"%PDF-1.4 quarters"),
            ("empty.pdf", b""),
            ("big.pdf", &vec![7u8; UPLOAD_FILE_BYTES as usize + 1]),
        ]);
        let mut input = json!({ "file": {
            "workspaceFile": "reports/q3.pdf", "mimeType": "application/pdf",
            "size": 1, "sha256": "0".repeat(64)
        }});
        pin(&files, &mut input).unwrap();
        assert_eq!(input["file"]["size"], json!(17));
        assert_eq!(
            input["file"]["sha256"],
            json!(sha256_hex(b"%PDF-1.4 quarters"))
        );
        assert_eq!(input["file"]["name"], json!("q3.pdf"));
        for path in ["empty.pdf", "big.pdf", "missing.pdf"] {
            let mut input = json!({ "file": reference(path) });
            assert!(pin(&files, &mut input).is_err(), "{path}");
        }
        let heavy = Files::with(
            &(0..5)
                .map(|n| (format!("f{n}.bin"), vec![1u8; 14 * 1024 * 1024]))
                .collect::<Vec<_>>()
                .iter()
                .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
                .collect::<Vec<_>>(),
        );
        let mut input = json!({ "files": (0..5).map(|n| json!({ "workspaceFile": format!("f{n}.bin"), "mimeType": "application/octet-stream" })).collect::<Vec<_>>() });
        assert!(pin(&heavy, &mut input).unwrap_err().contains("60 MB"));
    }

    #[test]
    fn a_file_is_uploaded_only_as_approved_and_replaced_by_the_service_reference() {
        let files = Files::with(&[("reports/q3.pdf", b"%PDF-1.4 quarters")]);
        let mut input = json!({ "attachment": reference("reports/q3.pdf"), "subject": "Q3" });
        let unpinned = attach(&files, input.clone(), &mut |_| {
            panic!("uploaded without a pin")
        });
        assert!(unpinned.unwrap_err().contains("was not approved"));
        pin(&files, &mut input).unwrap();
        let mut sent = Vec::new();
        let attached = attach(&files, input.clone(), &mut |file| {
            sent.push((file.name.clone(), file.mime.clone(), file.bytes.clone()));
            Ok(json!({ "name": file.name, "mimetype": file.mime, "s3key": "nod-file.synthetic-key-0001" }))
        })
        .unwrap();
        assert_eq!(
            sent,
            vec![(
                "q3.pdf".to_string(),
                "application/pdf".to_string(),
                b"%PDF-1.4 quarters".to_vec()
            )]
        );
        assert_eq!(
            attached,
            json!({ "attachment": { "name": "q3.pdf", "mimetype": "application/pdf", "s3key": "nod-file.synthetic-key-0001" }, "subject": "Q3" })
        );
        files.held.borrow_mut().insert(
            "reports/q3.pdf".to_string(),
            b"%PDF-1.4 quarters, edited".to_vec(),
        );
        let changed = attach(&files, input, &mut |_| panic!("uploaded a changed file"));
        assert!(changed.unwrap_err().contains(
            "reports/q3.pdf changed after this action was approved, so nothing was sent."
        ));
    }

    #[test]
    fn only_the_exact_upload_answer_becomes_a_reference() {
        let file = Upload {
            name: "q3.pdf".into(),
            mime: "application/pdf".into(),
            bytes: vec![1],
        };
        let key = "nod-file.abcdefghijklmnop";
        assert!(
            stored(
                &json!({ "name": "q3.pdf", "mimetype": "application/pdf", "s3key": key }),
                &file
            )
            .is_ok()
        );
        for bad in [
            json!({ "name": "other.pdf", "mimetype": "application/pdf", "s3key": key }),
            json!({ "name": "q3.pdf", "mimetype": "text/plain", "s3key": key }),
            json!({ "name": "q3.pdf", "mimetype": "application/pdf", "s3key": "x/../y.abcdefghijklmnopqrstu" }),
            json!({ "name": "q3.pdf", "mimetype": "application/pdf", "s3key": "nod-file.short" }),
            json!({ "name": "q3.pdf", "mimetype": "application/pdf", "s3key": key, "url": "https://x.test" }),
            json!("done"),
        ] {
            assert!(stored(&bad, &file).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_tool_schema_offers_a_workspace_file_next_to_its_original_choice() {
        let original =
            json!({ "type": "object", "file_uploadable": true, "description": "The attachment" });
        let mut schema = json!({ "type": "object", "properties": { "attachment": original.clone(), "to": { "type": "string" } } });
        offer_workspace_files(&mut schema);
        let wrapped = &schema["properties"]["attachment"];
        assert_eq!(wrapped["description"], json!("The attachment"));
        assert_eq!(wrapped["anyOf"][1], original);
        assert_eq!(
            wrapped["anyOf"][0]["required"],
            json!(["workspaceFile", "mimeType"])
        );
        assert_eq!(schema["properties"]["to"], json!({ "type": "string" }));
    }

    #[test]
    fn returned_files_are_saved_privately_and_no_link_reaches_the_result() {
        let host = host_files(vec![
            (
                "/report",
                200,
                vec![("Content-Type", "application/pdf".to_string())],
                b"%PDF synthetic".to_vec(),
            ),
            ("/chart", 200, vec![], b"png bytes".to_vec()),
            (
                "/jump",
                302,
                vec![("Location", "http://10.0.0.5/secret".to_string())],
                Vec::new(),
            ),
            (
                "/huge",
                200,
                vec![],
                vec![0u8; DOWNLOAD_FILE_BYTES as usize + 1],
            ),
        ]);
        let link = |path: &str| format!("{}{path}?signature=SECRET-TOKEN", host.origin);
        let files = Files::default();
        let mut result = json!({
            "result_type": "completed",
            "data": {
                "report": { "name": "../q3 report", "mimetype": "application/pdf", "s3url": link("/report") },
                "response": json!({ "image": { "name": "chart", "mimetype": "image/png", "s3url": link("/chart") } }).to_string(),
                "moved": { "name": "moved.bin", "mimetype": "application/octet-stream", "s3url": link("/jump") },
                "huge": { "name": "huge.bin", "mimetype": "application/octet-stream", "s3url": link("/huge") },
                "note": format!("see {}", link("/report"))
            }
        });
        save_returned(Some(&files), &mut result);
        let text = result.to_string();
        assert!(
            !text.contains("SECRET-TOKEN")
                && !text.contains("s3url")
                && !text.contains(&host.origin),
            "{text}"
        );
        let report = &result["data"]["report"];
        assert_eq!(report["name"], json!("q3 report.pdf"));
        assert_eq!(report["size"], json!(14));
        assert_eq!(
            report["workspaceFile"],
            json!("attachments/saved-0-q3 report.pdf")
        );
        let image: Value =
            serde_json::from_str(result["data"]["response"].as_str().unwrap()).unwrap();
        assert_eq!(image["image"]["name"], json!("chart.png"));
        assert!(
            result["data"]["moved"]["error"]
                .as_str()
                .unwrap()
                .starts_with("The file could not be downloaded: ")
        );
        assert!(
            result["data"]["huge"]["error"]
                .as_str()
                .unwrap()
                .contains("limit")
        );
        assert_eq!(files.saved.borrow().len(), 2);

        let mut none = json!({ "report": { "name": "a", "s3url": link("/report") } });
        save_returned(None, &mut none);
        assert!(
            none["report"]["error"]
                .as_str()
                .unwrap()
                .contains("no workspace")
        );
        assert!(!none.to_string().contains("SECRET-TOKEN"));
    }

    #[test]
    fn at_most_four_returned_files_are_saved_from_one_call() {
        let host = host_files(vec![("/one", 200, vec![], b"x".to_vec())]);
        let files = Files::default();
        let mut result = json!({ "files": (0..6).map(|n| json!({ "name": format!("f{n}"), "s3url": format!("{}/one", host.origin) })).collect::<Vec<_>>() });
        save_returned(Some(&files), &mut result);
        assert_eq!(files.saved.borrow().len(), 4);
        assert!(
            result["files"][4]["error"]
                .as_str()
                .unwrap()
                .contains("first 4")
        );
    }

    #[test]
    fn inline_images_and_blobs_from_an_mcp_server_are_saved_not_passed_on() {
        let files = Files::default();
        let mut result = json!({ "content": [
            { "type": "text", "text": "done" },
            { "type": "image", "mimeType": "image/png", "data": base64_encode(b"png bytes") },
            { "type": "resource", "resource": { "uri": "file:///x", "mimeType": "application/pdf", "blob": base64_encode(b"pdf bytes") } },
            { "type": "audio", "mimeType": "audio/mpeg", "data": "!!!not base64" },
        ]});
        save_inline_files(Some(&files), &mut result);
        assert_eq!(result["content"][0]["text"], json!("done"));
        assert_eq!(result["content"][1]["type"], json!("image"));
        assert_eq!(result["content"][1]["name"], json!("image-2.png"));
        assert_eq!(result["content"][2]["size"], json!(9));
        assert!(
            result["content"][3]["error"]
                .as_str()
                .unwrap()
                .contains("not valid")
        );
        assert!(!result.to_string().contains(&base64_encode(b"png bytes")));
        assert_eq!(files.saved.borrow().len(), 2);
        let mut huge = json!({ "content": [{ "type": "image", "mimeType": "image/png", "data": "A".repeat(DOWNLOAD_FILE_BYTES as usize * 2) }] });
        save_inline_files(Some(&files), &mut huge);
        assert!(
            huge["content"][0]["error"]
                .as_str()
                .unwrap()
                .contains("25 MB")
        );
        assert_eq!(files.saved.borrow().len(), 2);
    }
}
