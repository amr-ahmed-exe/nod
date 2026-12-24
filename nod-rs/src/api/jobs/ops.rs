use super::super::job_openings;
use super::super::job_scan_filters::{scan_places, scan_titles};
use super::*;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::LazyLock;

const LIMIT_FIELDS: [&str; 4] = ["inviteLimits", "noLuck", "waves", "applyLimits"];
const DEFAULT_BOARDS: [(&str, &str); 6] = [
    ("Remotive", "remotive"),
    ("Himalayas", "himalayas"),
    ("Jobicy", "jobicy"),
    ("Remote OK", "remoteok"),
    ("We Work Remotely", "weworkremotely"),
    ("Working Nomads", "workingnomads"),
];
pub(in crate::api) const TAILORING_RULES: &str = "Keep the owner's words, facts, order and length. Change only what fits this person, such as grammatical gender agreement in Arabic, the form of their name, or the spacing around the greeting, and the few words around the job or programme when they don't suit it, such as a track that only repeats the job's name or a job called a programme. Keep the name of the job or programme exactly as written. Never invent facts about the owner or the person, and never add links, claims, flattery or new requests. Keep {greeting} exactly as written: Nod fills it in for the time of day when the message is shown. changes is one or two short sentences on what you changed and why, and empty when nothing changed.";

type Write<'a> = &'a dyn Fn(&str, &[u8]) -> Result<(), String>;
type Read<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;
type Remove<'a> = &'a dyn Fn(&str) -> Result<(), String>;

pub(in crate::api) struct Workspace<'a> {
    pub thread: &'a str,
    pub write: Write<'a>,
    pub read: Read<'a>,
    pub remove: Remove<'a>,
}

pub(in crate::api) fn live_workspace<R>(
    live: &crate::server::Live,
    thread: &str,
    run: impl FnOnce(&Workspace) -> R,
) -> Result<R, String> {
    use crate::runtime::workspace::WorkspaceQuery;
    use std::time::Duration;
    let runtime = live
        .runtime()
        .ok_or_else(|| "The private computer is not ready yet.".to_string())?;
    let write = |path: &str, bytes: &[u8]| {
        runtime
            .run_workspace(
                thread,
                WorkspaceQuery::Copy {
                    path,
                    content: bytes,
                },
                Duration::from_secs(60),
            )
            .map(|_| ())
    };
    let read = |path: &str| {
        let resolved = crate::api::artifacts::resolve_publication(thread, path, None, None)?;
        let encoded = runtime.run_workspace(
            thread,
            WorkspaceQuery::Export {
                path: &resolved.relative_path,
                max_bytes: crate::api::artifacts::PUBLISH_BYTES as u64,
            },
            Duration::from_secs(30),
        )?;
        crate::api::browser::decode_base64(encoded.trim())
            .ok_or_else(|| "The workspace file could not be read.".to_string())
    };
    let remove = |path: &str| {
        runtime
            .run_workspace(
                thread,
                WorkspaceQuery::Remove { path },
                Duration::from_secs(15),
            )
            .map(|_| ())
    };
    Ok(run(&Workspace {
        thread,
        write: &write,
        read: &read,
        remove: &remove,
    }))
}

fn reply_error(reply: Reply) -> String {
    reply.body.get("error").and_then(Value::as_str).map_or_else(
        || format!("Request failed ({}).", reply.status),
        String::from,
    )
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn bullets(items: &[String], empty: &str) -> String {
    if items.is_empty() {
        empty.to_string()
    } else {
        items
            .iter()
            .map(|item| format!("- {item}"))
            .collect::<Vec<String>>()
            .join("\n")
    }
}

fn strings(profile: &Value, key: &str) -> Vec<String> {
    profile
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn or_not_set(value: String) -> String {
    if value.is_empty() {
        "Not set.".to_string()
    } else {
        value
    }
}

fn pretty(value: &Value) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_default()
    )
}

fn career_ops_profile(profile: &Value) -> Value {
    let links = profile
        .get("links")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let link = |pattern: &str| {
        links
            .iter()
            .find(|entry| text(entry, "label").to_lowercase().contains(pattern))
            .map(|entry| text(entry, "url"))
    };
    let portfolio = links
        .iter()
        .find(|entry| {
            let label = text(entry, "label").to_lowercase();
            !label.contains("linkedin") && !label.contains("github")
        })
        .map(|entry| text(entry, "url"));
    let mut candidate = json!({
        "full_name": text(profile, "name"),
        "location": text(profile, "location")
    });
    if let Some(url) = link("linkedin") {
        candidate["linkedin"] = json!(url);
    }
    if let Some(url) = link("github") {
        candidate["github"] = json!(url);
    }
    if let Some(url) = portfolio {
        candidate["portfolio_url"] = json!(url);
    }
    let roles = strings(profile, "targetRoles");
    json!({
        "candidate": candidate,
        "target_roles": {
            "primary": roles,
            "archetypes": roles.iter().map(|name| json!({ "name": name, "fit": "primary" })).collect::<Vec<Value>>()
        },
        "narrative": { "headline": text(profile, "intro") },
        "location": { "visa_status": text(profile, "workAuthorization") },
        "language": { "output": profile.pointer("/languageRule/default").cloned().unwrap_or(json!("en")) }
    })
}

fn programme_lines(profile: &Value) -> Vec<String> {
    profile
        .get("programmes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|entry| {
                    let tracks = strings(entry, "tracks");
                    let mut line = text(entry, "name");
                    let company = text(entry, "company");
                    if !company.is_empty() {
                        line = format!("{line} @ {company}");
                    }
                    if !tracks.is_empty() {
                        line = format!("{line}: {}", tracks.join(", "));
                    }
                    line
                })
                .collect()
        })
        .unwrap_or_default()
}

fn profile_notes(profile: &Value) -> String {
    format!(
        "# Job search profile\n\nNod writes this file from the owner's job profile. Change the profile in Nod; edits here are replaced.\n\n## Introduction\n{}\n\n## Target roles\n{}\n\n## Regions\n{}\n\n## Location\n{}\n\n## Work authorization\n{}\n\n## Languages\n{}\n\n## Programmes and tracks\n{}\n",
        or_not_set(text(profile, "intro")),
        bullets(&strings(profile, "targetRoles"), "Not set."),
        bullets(&strings(profile, "regions"), "Not set."),
        or_not_set(text(profile, "location")),
        or_not_set(text(profile, "workAuthorization")),
        bullets(&strings(profile, "languages"), "Not set."),
        bullets(&programme_lines(profile), "None.")
    )
}

fn experience(cv: &str) -> Vec<String> {
    static DATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?-u:\b)(?:(?:19|20)[0-9]{2}|present|expected|graduat\w*|student|intern(?:ship)?|years?)(?-u:\b)")
            .expect("experience pattern")
    });
    cv.lines()
        .map(|line| {
            line.replace(['#', '*', '_', '`', '>', '|'], " ")
                .split_whitespace()
                .collect::<Vec<&str>>()
                .join(" ")
                .chars()
                .take(160)
                .collect::<String>()
        })
        .filter(|line| DATED.is_match(line))
        .take(12)
        .collect()
}

fn brief(profile: &Value, cv: &str) -> String {
    let identity = [text(profile, "name"), text(profile, "intro")]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<String>>()
        .join(": ");
    let place = text(profile, "location");
    let authorization = text(profile, "workAuthorization");
    format!(
        "# Triage brief\n\nNod writes this file from the owner's job profile for short checks. Full scoring also reads cv.md and modes/_profile.md.\n\n## Identity\n{}\nLocation: {}. Work authorization: {}.\n\n## Target roles\n{}\n\n## Regions\n{}\n\n## Experience, from the CV\n{}\n\n## Quick check\n- A role that matches a target role in a listed region can pass.\n- A role that needs work authorization the profile doesn't show, or clearly more years of experience than the CV shows, fails, however well its title fits. So does one for graduates only while the CV shows a student.\n- Anything else is marginal: say why in one line.\n",
        or_not_set(identity),
        if place.is_empty() { "not set" } else { &place },
        if authorization.is_empty() {
            "not set"
        } else {
            &authorization
        },
        bullets(&strings(profile, "targetRoles"), "Not set."),
        bullets(&strings(profile, "regions"), "Any."),
        bullets(&experience(cv), "Not set.")
    )
}

fn scan_config(profile: &Value, portals: &Value) -> Option<Value> {
    let roles = strings(profile, "targetRoles");
    let extra = portals.as_object().cloned().unwrap_or_default();
    if roles.is_empty() && extra.is_empty() {
        return None;
    }
    let regions = strings(profile, "regions");
    let mut config = Map::new();
    config.insert(
        "title_filter".to_string(),
        json!({ "positive": scan_titles(&roles), "negative": [] }),
    );
    if !regions.is_empty() {
        config.insert(
            "location_filter".to_string(),
            json!({
                "allow": scan_places(&regions, &text(profile, "location")),
                "remote_title_fallback": false
            }),
        );
    }
    config.insert("tracked_companies".to_string(), json!([]));
    config.insert(
        "job_boards".to_string(),
        json!(
            DEFAULT_BOARDS
                .iter()
                .map(|(name, provider)| json!({ "name": name, "provider": provider }))
                .collect::<Vec<Value>>()
        ),
    );
    for (key, value) in extra {
        config.insert(key, value);
    }
    Some(Value::Object(config))
}

pub(in crate::api) fn career_ops_files(
    profile: &Value,
    portals: &Value,
    main: Option<&Value>,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut files = BTreeMap::new();
    let mut skipped = BTreeMap::new();
    files.insert(
        "config/profile.yml".to_string(),
        pretty(&career_ops_profile(profile)),
    );
    files.insert("modes/_profile.md".to_string(), profile_notes(profile));
    let markdown = main.map(|cv| text(cv, "markdown")).unwrap_or_default();
    files.insert("modes/_brief.md".to_string(), brief(profile, &markdown));
    match main {
        Some(cv) if !text(cv, "markdown").is_empty() => {
            files.insert("cv.md".to_string(), format!("{}\n", text(cv, "markdown")));
        }
        Some(_) => {
            skipped.insert(
                "cv.md".to_string(),
                "The main CV has no converted text yet.".to_string(),
            );
        }
        None => {
            skipped.insert("cv.md".to_string(), "There is no main CV yet.".to_string());
        }
    }
    match scan_config(profile, portals) {
        Some(config) => {
            files.insert("portals.yml".to_string(), pretty(&config));
        }
        None => {
            skipped.insert(
                "portals.yml".to_string(),
                "The profile has no target roles or scan sources yet.".to_string(),
            );
        }
    }
    (files, skipped)
}

pub(in crate::api) fn sync(
    store: &Store,
    owner: &str,
    workspace: &Workspace,
    force: bool,
) -> Result<Value, String> {
    let state = profile_state(store);
    let main = cv_rows(store, owner, false, None).into_iter().find(is_main);
    let (files, skipped) = career_ops_files(&state["profile"], &state["portals"], main.as_ref());
    let stored = store
        .setting("job_profile")
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let previous: Map<String, Value> =
        if stored.pointer("/synced/thread").and_then(Value::as_str) == Some(workspace.thread) {
            stored
                .pointer("/synced/files")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default()
        } else {
            Map::new()
        };
    let mut next = previous.clone();
    let (mut written, mut unchanged, mut removed) = (Vec::new(), Vec::new(), Vec::new());
    for (path, content) in &files {
        let hash = digest(content);
        if !force && previous.get(path).and_then(Value::as_str) == Some(hash.as_str()) {
            unchanged.push(path.clone());
            continue;
        }
        (workspace.write)(&format!("{CV_FOLDER}/{path}"), content.as_bytes())
            .map_err(|error| format!("Could not write {path}: {error}"))?;
        next.insert(path.clone(), json!(hash));
        written.push(path.clone());
    }
    for path in skipped.keys() {
        let known = previous.contains_key(path);
        if !force && !known {
            continue;
        }
        (workspace.remove)(&format!("{CV_FOLDER}/{path}"))
            .map_err(|error| format!("Could not remove the outdated {path}: {error}"))?;
        next.remove(path);
        if known {
            removed.push(path.clone());
        }
    }
    let mut saved = stored;
    saved["synced"] = json!({ "thread": workspace.thread, "files": next });
    store
        .try_set_setting("job_profile", &saved)
        .map_err(|error| format!("Could not save the sync state: {error}"))?;
    Ok(json!({
        "folder": format!("/workspace/{}/{CV_FOLDER}", workspace.thread),
        "written": written,
        "unchanged": unchanged,
        "removed": removed,
        "skipped": skipped
    }))
}

fn cv_summary(store: &Store, owner: &str, cv: &Value) -> Value {
    let mut view = cv_view(store, owner, cv);
    let characters = text(&view, "markdown").chars().count();
    if let Some(object) = view.as_object_mut() {
        object.remove("markdown");
        object.insert("markdownCharacters".to_string(), json!(characters));
    }
    view
}

pub(in crate::api) fn cv_save(
    store: &Store,
    owner: &str,
    workspace: Option<&Workspace>,
    args: &Value,
) -> Result<Value, String> {
    let id = parse_uuid(&text(args, "id"), "The CV id").map_err(reply_error)?;
    let revision = args
        .get("revision")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| "cv_save needs the revision it read, as a whole number.".to_string())?;
    let markdown = args.get("markdown");
    let pdf = args.get("pdf").and_then(Value::as_bool) == Some(true);
    if markdown.is_some() == pdf {
        return Err("cv_save takes markdown with the revision it read, or pdf:true with the revision the PDF was made from.".to_string());
    }
    let cv = one_cv(store, owner, &id, false).map_err(reply_error)?;
    if pdf {
        let workspace =
            workspace.ok_or_else(|| "The private computer is not ready yet.".to_string())?;
        return save_cv_pdf(store, owner, workspace, &cv, revision);
    }
    let body = trimmed_text(markdown.unwrap_or(&Value::Null), "markdown", 200_000)?;
    if body.is_empty() {
        return Err("markdown must not be empty.".to_string());
    }
    let saved =
        edit_cv(store, owner, &cv, None, Some(body), Some(revision), "nod").map_err(reply_error)?;
    let mut view = cv_summary(store, owner, &saved);
    if is_main(&saved)
        && int_field(&profile_state(store), "revision").unwrap_or(0) == 0
        && let Some(object) = view.as_object_mut()
    {
        object.insert("next".to_string(), json!("The profile is still empty. Draft it from this CV now with profile_update, then run jobs sync so the CV and scan config reach the workspace."));
    }
    Ok(view)
}

fn pdf_bytes(workspace: &Workspace, path: &str, what: &str) -> Result<Vec<u8>, String> {
    let bytes = (workspace.read)(path).map_err(|error| {
        format!(
            "Nod couldn't read /workspace/{}/{path}: {error} Make the {what} at that path first.",
            workspace.thread
        )
    })?;
    if !bytes.starts_with(b"%PDF-") {
        return Err(format!(
            "/workspace/{}/{path} is not a PDF.",
            workspace.thread
        ));
    }
    Ok(bytes)
}

fn store_pdf(
    store: &Store,
    owner: &str,
    thread: &str,
    name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    if bytes.len() > crate::api::artifacts::PUBLISH_BYTES {
        return Err(format!(
            "The PDF is larger than {} MB.",
            crate::api::artifacts::PUBLISH_BYTES / (1024 * 1024)
        ));
    }
    let blob = store.put_blob(bytes)?;
    store.put(
        "artifacts",
        &blob,
        &json!({
            "id": blob,
            "owner": owner,
            "name": name,
            "mimeType": CV_MIME_PDF,
            "size": bytes.len(),
            "url": format!("/api/artifacts/{blob}"),
            "threadId": thread,
            "createdAt": iso_now()
        }),
    )?;
    Ok(blob)
}

fn save_cv_pdf(
    store: &Store,
    owner: &str,
    workspace: &Workspace,
    cv: &Value,
    revision: i64,
) -> Result<Value, String> {
    if cv_uploaded_pdf(cv_artifact(store, owner, &text(cv, "artifactId")).as_ref()) {
        return Err("This CV was uploaded as a PDF, and that file stays its PDF.".to_string());
    }
    let id = text(cv, "id");
    let bytes = pdf_bytes(workspace, &cv_pdf_path(&id), "PDF")?;
    let current = int_field(cv, "revision").unwrap_or(0);
    if current != revision {
        return Err(format!(
            "This CV's text changed after the PDF was made; it is now at version {current}. Make the PDF again from the current text."
        ));
    }
    let stored = store_pdf(
        store,
        owner,
        workspace.thread,
        &format!("{}.pdf", text(cv, "label")),
        &bytes,
    )?;
    let mut updated = cv.clone();
    updated["pdfArtifactId"] = json!(stored);
    updated["pdfRevision"] = json!(current);
    updated["updatedAt"] = json!(iso_now());
    store.put("cvs", &id, &updated)?;
    expire_artifacts(store, owner, &[string_field(cv, "pdfArtifactId")], &id);
    Ok(cv_summary(store, owner, &updated))
}

fn attached_id(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let head: String = name.chars().take(36).collect();
    (name.chars().nth(36) == Some('-') && is_uuid(&head)).then(|| head.to_ascii_lowercase())
}

fn sent_file(store: &Store, owner: &str, thread: &str, path: &str) -> Result<Value, String> {
    let wrong = || {
        "workspaceFile must be a file the owner sent in this conversation, exactly as workspaceAttachments lists it.".to_string()
    };
    let id = attached_id(path).ok_or_else(wrong)?;
    let sent = store
        .matching_field("messages", "threadId", &[thread.to_string()])
        .iter()
        .any(|message| {
            text(message, "role") == "user"
                && message.get("hiddenAt").is_none_or(Value::is_null)
                && message
                    .get("attachments")
                    .and_then(Value::as_array)
                    .is_some_and(|items| items.iter().any(|item| text(item, "id") == id))
        });
    if !sent {
        return Err(wrong());
    }
    store
        .get("artifacts", &id)
        .filter(|artifact| artifact_visible(artifact, owner))
        .ok_or_else(wrong)
}

pub(in crate::api) fn cv_get_by_file(
    store: &Store,
    owner: &str,
    thread: &str,
    path: &str,
) -> Result<Value, String> {
    let id = text(&sent_file(store, owner, thread, path)?, "id");
    let cv = cv_rows(store, owner, false, None)
        .into_iter()
        .find(|cv| text(cv, "artifactId") == id)
        .ok_or_else(|| {
            "No CV uses that file. Read setup_status for the CVs, or add the file with cv_add."
                .to_string()
        })?;
    Ok(cv_view(store, owner, &cv))
}

pub(in crate::api) fn cv_add(
    store: &Store,
    owner: &str,
    thread: &str,
    args: &Value,
) -> Result<Value, String> {
    let artifact = sent_file(store, owner, thread, &text(args, "workspaceFile"))?;
    let label = match args.get("label") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) if raw.chars().count() <= 1000 => {
            let label = cv_label(raw);
            if label.is_empty() {
                return Err("A CV label needs at least one visible character.".to_string());
            }
            Some(label)
        }
        _ => return Err("The CV label must be a string of at most 1000 characters.".to_string()),
    };
    let cv = new_cv(store, owner, &text(&artifact, "id"), label, "").map_err(reply_error)?;
    let mut view = cv_summary(store, owner, &cv);
    if let Some(object) = view.as_object_mut() {
        object.insert("added".to_string(), json!(true));
        object.insert("next".to_string(), json!("Convert it now: extract its text, save the markdown with cv_save, then draft the profile."));
    }
    Ok(view)
}

fn pick_cv(store: &Store, owner: &str, args: &Value) -> Result<Value, String> {
    match (text(args, "id"), args.get("label")) {
        (id, None | Some(Value::Null)) if !id.is_empty() => {
            one_cv(store, owner, &id, false).map_err(reply_error)
        }
        (id, Some(Value::String(label))) if id.is_empty() && !label.trim().is_empty() => {
            let wanted = cv_label(label).to_lowercase();
            let mut found: Vec<Value> = cv_rows(store, owner, false, None)
                .into_iter()
                .filter(|cv| text(cv, "label").to_lowercase() == wanted)
                .collect();
            match found.len() {
                1 => Ok(found.remove(0)),
                0 => Err(
                    "No CV has that label. Read setup_status for the CVs and their ids."
                        .to_string(),
                ),
                _ => Err(
                    "More than one CV has that label. Use its id from setup_status.".to_string(),
                ),
            }
        }
        _ => Err("cv_main needs id or label, not both.".to_string()),
    }
}

pub(in crate::api) fn cv_main(store: &Store, owner: &str, args: &Value) -> Result<Value, String> {
    let cv = pick_cv(store, owner, args)?;
    make_main(store, owner, &cv)?;
    let fresh = one_cv(store, owner, &text(&cv, "id"), false).map_err(reply_error)?;
    Ok(cv_summary(store, owner, &fresh))
}

fn share_name(label: &str, name: &str) -> String {
    let base = if name.to_lowercase().ends_with(".pdf") {
        name.to_string()
    } else {
        format!("{}.pdf", label.replace(['/', '\\'], "-"))
    };
    let cleaned: String = base
        .chars()
        .map(|character| {
            if character.is_control() || "/\\:*?\"<>|".contains(character) {
                ' '
            } else {
                character
            }
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<&str>>().join(" ");
    let trimmed = joined.trim_start_matches('.');
    if trimmed.is_empty() {
        "CV.pdf".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

pub(in crate::api) fn cv_file(
    store: &Store,
    owner: &str,
    workspace: &Workspace,
    args: &Value,
) -> Result<Value, String> {
    let cv = match text(args, "id") {
        id if !id.is_empty() => one_cv(store, owner, &id, false).map_err(reply_error)?,
        _ => cv_rows(store, owner, false, None)
            .into_iter()
            .find(is_main)
            .ok_or_else(|| {
                "There is no main CV yet. The owner can add one on the Jobs page or send it in chat."
                    .to_string()
            })?,
    };
    let view = cv_view(store, owner, &cv);
    let pdf = view.get("pdf").filter(|pdf| pdf.is_object()).ok_or_else(|| {
        let stale = int_field(&cv, "pdfRevision").is_some_and(|made| Some(made) != int_field(&cv, "revision"));
        if stale {
            "This CV's text changed after its PDF was made. Make the PDF again from the current text, as the job-search guide's cv-pdf reference describes.".to_string()
        } else {
            "This CV has no PDF for its current text yet. Make it as the job-search guide's cv-pdf reference describes.".to_string()
        }
    })?;
    let bytes = store
        .try_blob(&text(pdf, "id"))?
        .ok_or_else(|| "The CV's PDF is no longer stored. Make the PDF again.".to_string())?;
    let name = share_name(&text(&cv, "label"), &text(pdf, "name"));
    let path = format!("{CV_FOLDER}/cv-pdf/{name}");
    (workspace.write)(&path, &bytes)
        .map_err(|error| format!("Could not copy the CV's PDF to {path}: {error}"))?;
    Ok(json!({
        "workspaceFile": format!("/workspace/{}/{path}", workspace.thread),
        "name": name,
        "label": text(&cv, "label"),
        "main": is_main(&cv)
    }))
}

fn merged(base: &Value, patch: &Map<String, Value>) -> Value {
    let mut out = base.as_object().cloned().unwrap_or_default();
    for (key, value) in patch {
        match (out.get_mut(key), value.as_object()) {
            (Some(Value::Object(existing)), Some(change)) => {
                for (name, entry) in change {
                    existing.insert(name.clone(), entry.clone());
                }
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(out)
}

pub(in crate::api) fn limit_change(store: &Store, args: &Value) -> Result<Value, String> {
    let Some(patch) = args.get("profile").and_then(Value::as_object) else {
        return Ok(json!({}));
    };
    let state = profile_state(store);
    let current = &state["profile"];
    let mut change = Map::new();
    for field in LIMIT_FIELDS {
        let Some(asked) = patch.get(field) else {
            continue;
        };
        let asked = asked
            .as_object()
            .ok_or_else(|| format!("{field} must be an object."))?;
        let differing: Map<String, Value> = asked
            .iter()
            .filter(|(name, value)| current[field].get(name.as_str()) != Some(value))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if !differing.is_empty() {
            change.insert(field.to_string(), Value::Object(differing));
        }
    }
    let change = Value::Object(change);
    if let Some(object) = change.as_object().filter(|object| !object.is_empty()) {
        validate_profile(&merged(current, object))?;
    }
    Ok(change)
}

pub(in crate::api) fn limits_before(store: &Store, change: &Value) -> Value {
    let state = profile_state(store);
    let mut before = Map::new();
    for (field, values) in change.as_object().into_iter().flatten() {
        let mut kept = Map::new();
        for name in values
            .as_object()
            .into_iter()
            .flat_map(|values| values.keys())
        {
            kept.insert(name.clone(), state["profile"][field][name].clone());
        }
        before.insert(field.clone(), Value::Object(kept));
    }
    Value::Object(before)
}

pub(in crate::api) fn profile_update(
    store: &Store,
    owner: &str,
    args: &Value,
    with_limits: bool,
) -> Result<Value, String> {
    let patch = match args.get("profile") {
        None | Some(Value::Null) => None,
        Some(Value::Object(patch)) => Some(patch),
        _ => return Err("profile must be an object.".to_string()),
    };
    let portals = match args.get("portals") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let object = value
                .as_object()
                .ok_or_else(|| "portals must be an object.".to_string())?;
            if object
                .keys()
                .any(|key| key.is_empty() || key.chars().count() > 80)
            {
                return Err("Portal keys must be 1 to 80 characters.".to_string());
            }
            Some(value)
        }
    };
    if patch.is_none() && portals.is_none() {
        return Err("profile_update needs profile, portals or both.".to_string());
    }
    let change = limit_change(store, args)?;
    let state = profile_state(store);
    let current = &state["profile"];
    let mut profile = current.clone();
    if let Some(patch) = patch {
        let mut kept = patch.clone();
        for field in LIMIT_FIELDS {
            kept.remove(field);
        }
        if with_limits && let Some(change) = change.as_object() {
            for (field, values) in change {
                kept.insert(field.clone(), values.clone());
            }
        }
        profile = validate_profile(&merged(current, &kept))?;
    }
    let revision =
        save_profile(store, owner, &profile, portals, "nod", None).map_err(reply_error)?;
    Ok(json!({
        "revision": revision,
        "profile": profile
    }))
}

pub(in crate::api) fn limits_approved(store: &Store, action: &Value) -> Result<Value, String> {
    let change = action
        .get("change")
        .and_then(Value::as_object)
        .filter(|change| !change.is_empty())
        .ok_or_else(|| "The approval is missing the limits.".to_string())?;
    let before = action.get("current").cloned().unwrap_or(Value::Null);
    let state = profile_state(store);
    let current = &state["profile"];
    for (field, values) in change {
        for name in values
            .as_object()
            .into_iter()
            .flat_map(|values| values.keys())
        {
            if current[field][name] != before[field][name] {
                return Ok(json!({
                    "ok": false,
                    "error": "The job search limits changed after Nod asked, so nothing was changed. Ask again."
                }));
            }
        }
    }
    let profile = validate_profile(&merged(current, change))?;
    let revision =
        save_profile(store, crate::api::OWNER, &profile, None, "nod", None).map_err(reply_error)?;
    Ok(json!({ "ok": true, "revision": revision }))
}

fn person_in(store: &Store, owner: &str, id: &str) -> Result<Value, String> {
    let id = parse_uuid(id, "personId").map_err(reply_error)?;
    owned_get(store, "job_people", owner, &id).ok_or_else(|| "Person not found.".to_string())
}

fn draft_result(store: &Store, owner: &str, id: &str, extra: Value) -> Result<Value, String> {
    let person = person_in(store, owner, id)?;
    let view = person_view(store, &person);
    let mut result = extra;
    result["person"] = view.clone();
    result["draftRevision"] = json!(int_field(&person, "draftRevision").unwrap_or(0));
    if let Some(info) = view.get("draftInfo").filter(|info| info.is_object()) {
        for key in ["state", "language", "text", "raw"] {
            result[key] = info[key].clone();
        }
        for key in ["reason", "note"] {
            if !text(info, key).is_empty() {
                result[key] = info[key].clone();
            }
        }
    }
    Ok(result)
}

pub(in crate::api) fn draft_prepare(
    store: &Store,
    owner: &str,
    args: &Value,
) -> Result<Value, String> {
    let mut person = person_in(store, owner, &text(args, "personId"))?;
    let id = text(&person, "id");
    let replace = args.get("replace").and_then(Value::as_bool) == Some(true);
    if text(&person, "draftState") == "edited"
        && text(&person, "draftEditedBy") != "nod"
        && !replace
    {
        return Err("The owner edited this message. Replace it only when the owner asks you to, then call draft_prepare again with replace: true.".to_string());
    }
    if let Some(language) = args.get("language").and_then(Value::as_str) {
        if !language.is_empty() && !is_language_tag(language) {
            return Err("language must be a language tag such as en or ar, or empty.".to_string());
        }
        if language != text(&person, "language") {
            person["language"] = json!(language);
            person["revision"] = json!(int_field(&person, "revision").unwrap_or(0) + 1);
            person["updatedAt"] = json!(iso_now());
            store.put("job_people", &id, &person)?;
        }
    }
    let mut extra = Map::new();
    for key in ["postingId", "programme", "track", "role"] {
        match args.get(key) {
            None | Some(Value::Null) => {}
            Some(value) => {
                let value = trimmed_text(value, key, 160)?;
                if key == "postingId" {
                    parse_uuid(&value, "postingId").map_err(reply_error)?;
                }
                extra.insert(key.to_string(), json!(value));
            }
        }
    }
    let (saved, missing, _) =
        make_draft(store, owner, &person, replace, false, extra).map_err(reply_error)?;
    let next = if missing.iter().any(|name| name == "template") {
        Some("The owner has no saved message template. Ask them to save one on the Jobs page, Templates tab.".to_string())
    } else if !missing.is_empty() {
        Some(format!(
            "Nothing was saved. Ask the owner for {}, then call draft_prepare again with them.",
            missing
                .iter()
                .map(|name| format!("{{{name}}}"))
                .collect::<Vec<String>>()
                .join(", ")
        ))
    } else {
        None
    };
    let mut extra = json!({ "saved": saved, "missing": missing, "rules": TAILORING_RULES });
    if let Some(next) = next {
        extra["next"] = json!(next);
    }
    draft_result(store, owner, &id, extra)
}

fn contact_tokens(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|token| {
            token
                .trim_matches(|character: char| {
                    !character.is_alphanumeric() && !"@+/".contains(character)
                })
                .to_string()
        })
        .filter(|token| {
            let lower = token.to_lowercase();
            let digits = token.chars().filter(char::is_ascii_digit).count();
            let domain = token.rsplit_once('.').is_some_and(|(head, tld)| {
                !head.is_empty()
                    && (2..=24).contains(&tld.len())
                    && tld.chars().all(char::is_alphabetic)
            });
            lower.contains("://")
                || lower.starts_with("www.")
                || lower.starts_with("mailto:")
                || lower.starts_with("tel:")
                || token.contains('@')
                || domain
                || digits >= 7
        })
        .collect()
}

fn kept_words(store: &Store, owner: &str, person: &Value) -> Vec<String> {
    let mut words = job_openings::saved_opening(&person["opening"])
        .map(|opening| job_openings::opening_words(&opening))
        .unwrap_or_default();
    if let Some(company) = owned_get(store, "job_companies", owner, &text(person, "companyId")) {
        let name = spoken_company(&text(&company, "name"));
        if !name.is_empty() {
            words.push(name);
        }
    }
    words
}

pub(in crate::api) fn draft_save(
    store: &Store,
    owner: &str,
    args: &Value,
) -> Result<Value, String> {
    let person = person_in(store, owner, &text(args, "personId"))?;
    let id = text(&person, "id");
    let revision = args
        .get("revision")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| "draft_save needs the draftRevision it read.".to_string())?;
    let body = trimmed_text(args.get("text").unwrap_or(&Value::Null), "text", 8000)?;
    let changes = trimmed_text(args.get("changes").unwrap_or(&json!("")), "changes", 400)?
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ");
    let replace = args.get("replace").and_then(Value::as_bool) == Some(true);
    let before = text(&person, "draft");
    if before.is_empty() {
        return Err(
            "This person has no message yet. Make it with draft_prepare first.".to_string(),
        );
    }
    if text(&person, "draftState") == "edited"
        && text(&person, "draftEditedBy") != "nod"
        && !replace
    {
        return Err("The owner edited this message. Change it only when the owner asks you to, then save with replace: true.".to_string());
    }
    let known = contact_tokens(&before);
    if contact_tokens(&body)
        .iter()
        .chain(contact_tokens(&changes).iter())
        .any(|token| !known.contains(token))
    {
        return Err("draft_save doesn't add a link or contact the message didn't have. The owner adds those themselves.".to_string());
    }
    if job_openings::drops(&body, &before, &kept_words(store, owner, &person)) {
        return Err("Your text no longer names the company and the job or programme as the message does. To ask this person about another one, call draft_prepare with postingId, programme or role, so Nod remembers it.".to_string());
    }
    let (now, then) = (body.chars().count(), before.chars().count());
    if now * 10 > then * 13 + 400 {
        return Err("This makes the message much longer than it was. Keep the owner's words and length; change only what fits this person.".to_string());
    }
    if now * 10 < then * 6 {
        return Err("This makes the message much shorter than it was. Keep the owner's words and length; change only what fits this person.".to_string());
    }
    if changes.is_empty() && super::super::job_events::is_early(store, owner, &id) {
        return Err("This is one of the owner's first 10 messages, so draft_save needs changes: one or two short sentences on what you changed and why.".to_string());
    }
    if changes.is_empty() && body.trim() != before.trim() {
        return Err(
            "draft_save needs changes: one or two short sentences on what you changed and why."
                .to_string(),
        );
    }
    store_draft(store, &person, &body, revision, "nod", &changes).map_err(reply_error)?;
    draft_result(store, owner, &id, json!({ "saved": true }))
}

pub(in crate::api) fn cv_tailored(
    store: &Store,
    owner: &str,
    workspace: &Workspace,
    posting_id: &str,
) -> Result<Value, String> {
    let id = parse_uuid(posting_id, "postingId").map_err(reply_error)?;
    let posting = owned_get(store, "job_postings", owner, &id)
        .ok_or_else(|| "Posting not found.".to_string())?;
    let path = format!("{CV_FOLDER}/output/tailored-{id}.pdf");
    let bytes = pdf_bytes(workspace, &path, "tailored PDF")?;
    let plain = |value: &str| {
        let kept: String = value
            .chars()
            .map(|character| {
                if character.is_alphanumeric() || " .,&'()-".contains(character) {
                    character
                } else {
                    ' '
                }
            })
            .collect();
        kept.split_whitespace().collect::<Vec<&str>>().join(" ")
    };
    let holder = plain(&text(&profile_state(store)["profile"], "name"));
    let label = plain(&if text(&posting, "company").is_empty() {
        text(&posting, "title")
    } else {
        text(&posting, "company")
    });
    let file = format!(
        "{}.pdf",
        [
            if holder.is_empty() { "CV" } else { &holder },
            label.as_str()
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<&str>>()
        .join(" - ")
    );
    let stored = store_pdf(store, owner, workspace.thread, &file, &bytes)?;
    let previous = string_field(&posting, "tailoredCvId");
    let mut updated = posting.clone();
    updated["tailoredCvId"] = json!(stored);
    updated["revision"] = json!(int_field(&posting, "revision").unwrap_or(0) + 1);
    updated["updatedAt"] = json!(iso_now());
    store.put("job_postings", &id, &updated)?;
    if let Some(old) = previous.filter(|old| *old != stored) {
        let used = owned_docs(store, "job_postings", owner)
            .iter()
            .any(|other| text(other, "id") != id && text(other, "tailoredCvId") == old);
        if !used {
            expire_artifacts(store, owner, &[Some(old)], "");
        }
    }
    let upload = format!(
        "{CV_FOLDER}/apply/{id}/{}",
        if holder.is_empty() {
            "CV.pdf".to_string()
        } else {
            format!("{holder} CV.pdf")
        }
    );
    (workspace.write)(&upload, &bytes)
        .map_err(|error| format!("Could not copy the tailored CV to {upload}: {error}"))?;
    Ok(json!({
        "posting": posting_view(store, owner, &updated),
        "uploadFile": format!("/workspace/{}/{upload}", workspace.thread)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const THREAD: &str = "10000000-0000-4000-8000-000000000001";

    fn run<R>(
        files: &RefCell<BTreeMap<String, Vec<u8>>>,
        check: impl FnOnce(&Workspace) -> R,
    ) -> R {
        let write = |path: &str, bytes: &[u8]| {
            files.borrow_mut().insert(path.to_string(), bytes.to_vec());
            Ok(())
        };
        let read = |path: &str| {
            files
                .borrow()
                .get(path)
                .cloned()
                .ok_or_else(|| "The file does not exist.".to_string())
        };
        let remove = |path: &str| {
            files.borrow_mut().remove(path);
            Ok(())
        };
        check(&Workspace {
            thread: THREAD,
            write: &write,
            read: &read,
            remove: &remove,
        })
    }

    fn seed_cv(store: &Store, markdown: &str) -> String {
        let id = uuid();
        store
            .put(
                "cvs",
                &id,
                &json!({
                    "id": id, "owner": "owner", "label": "Main", "artifactId": Value::Null,
                    "markdown": markdown, "revision": 1, "isMain": true,
                    "createdAt": iso_now(), "updatedAt": iso_now()
                }),
            )
            .unwrap();
        id
    }

    #[test]
    fn sync_writes_changed_files_once_and_removes_outdated_ones() {
        let store = Store::open_in_memory().expect("store");
        let files = RefCell::new(BTreeMap::new());
        let cv = seed_cv(&store, "# Ada");
        let first =
            run(&files, |workspace| sync(&store, "owner", workspace, false)).expect("first sync");
        assert!(
            first["written"]
                .as_array()
                .unwrap()
                .iter()
                .any(|path| path == "cv.md")
        );
        assert!(files.borrow().contains_key("shared/career-ops/cv.md"));
        let again =
            run(&files, |workspace| sync(&store, "owner", workspace, false)).expect("second sync");
        assert!(again["written"].as_array().unwrap().is_empty());
        let mut stored = store.get("cvs", &cv).unwrap();
        stored["markdown"] = json!("");
        store.put("cvs", &cv, &stored).unwrap();
        let removed =
            run(&files, |workspace| sync(&store, "owner", workspace, false)).expect("third sync");
        assert_eq!(removed["removed"], json!(["cv.md"]));
        assert!(!files.borrow().contains_key("shared/career-ops/cv.md"));

        let (written, _) = career_ops_files(
            &json!({ "targetRoles": ["Cloud Engineer"], "regions": ["Egypt"], "location": "Egypt" }),
            &json!({}),
            None,
        );
        let portals: Value = serde_json::from_str(&written["portals.yml"]).expect("portals");
        assert!(
            portals["location_filter"]["allow"]
                .as_array()
                .unwrap()
                .contains(&json!("Cairo"))
        );
    }

    #[test]
    fn cv_save_needs_the_revision_it_read_and_pdfs_must_match_the_text() {
        let store = Store::open_in_memory().expect("store");
        let files = RefCell::new(BTreeMap::new());
        let id = seed_cv(&store, "old");
        let stale = cv_save(
            &store,
            "owner",
            None,
            &json!({ "id": id, "markdown": "new", "revision": 0 }),
        );
        assert!(
            stale
                .unwrap_err()
                .contains("changed while you were editing")
        );
        let saved = cv_save(
            &store,
            "owner",
            None,
            &json!({ "id": id, "markdown": "new text", "revision": 1 }),
        )
        .expect("saved");
        assert_eq!(saved["revision"], json!(2));
        assert!(saved["next"].as_str().unwrap().contains("profile_update"));
        let path = cv_pdf_path(&id);
        files
            .borrow_mut()
            .insert(path.clone(), b"not a pdf".to_vec());
        let pdf = |revision: i64| {
            run(&files, |workspace| {
                cv_save(
                    &store,
                    "owner",
                    Some(workspace),
                    &json!({ "id": id, "pdf": true, "revision": revision }),
                )
            })
        };
        assert!(pdf(2).unwrap_err().contains("is not a PDF"));
        files.borrow_mut().insert(path, b"%PDF-1.4 body".to_vec());
        assert!(pdf(1).unwrap_err().contains("text changed after the PDF"));
        let stored = pdf(2).expect("pdf saved");
        assert!(!stored["pdf"].is_null());
    }

    #[test]
    fn profile_update_merges_fields_and_holds_back_limit_changes() {
        let store = Store::open_in_memory().expect("store");
        let saved = profile_update(
            &store,
            "owner",
            &json!({ "profile": { "name": "Ada", "targetRoles": ["Engineer"] } }),
            false,
        )
        .expect("saved");
        assert_eq!(saved["profile"]["name"], json!("Ada"));
        assert_eq!(saved["profile"]["followUpDays"], json!(3));
        let asked = json!({ "profile": { "name": "Ada B", "inviteLimits": { "daily": 12, "weekly": 80 } } });
        let change = limit_change(&store, &asked).expect("change");
        assert_eq!(change, json!({ "inviteLimits": { "daily": 12 } }));
        let held = profile_update(&store, "owner", &asked, false).expect("held");
        assert_eq!(held["profile"]["name"], json!("Ada B"));
        assert_eq!(held["profile"]["inviteLimits"]["daily"], json!(15));
        let applied = profile_update(&store, "owner", &asked, true).expect("applied");
        assert_eq!(applied["profile"]["inviteLimits"]["daily"], json!(12));
        assert!(
            limit_change(
                &store,
                &json!({ "profile": { "applyLimits": { "daily": 500 } } })
            )
            .is_err()
        );
        assert!(profile_update(&store, "owner", &json!({}), true).is_err());
        assert!(
            profile_update(&store, "owner", &json!({ "profile": { "bogus": 1 } }), true).is_err()
        );
    }

    #[test]
    fn draft_save_keeps_the_owner_words_and_adds_no_contacts() {
        let store = Store::open_in_memory().expect("store");
        let person = uuid();
        store
            .put(
                "job_people",
                &person,
                &json!({
                    "id": person, "owner": "owner", "name": "Sam", "status": "accepted",
                    "draft": "Hi Sam, I would love to chat about the role at Acme.",
                    "draftState": "filled", "draftRevision": 3
                }),
            )
            .unwrap();
        let args = |text: &str, changes: &str, revision: i64| json!({ "personId": person, "text": text, "changes": changes, "revision": revision });
        let link = draft_save(
            &store,
            "owner",
            &args(
                "Hi Sam, I would love to chat about the role at Acme. See https://example.com",
                "added a link",
                3,
            ),
        );
        assert!(link.unwrap_err().contains("link or contact"));
        let stale = draft_save(
            &store,
            "owner",
            &args(
                "Hi Sam, I would love to chat about the role at Acme!",
                "tone",
                2,
            ),
        );
        assert!(stale.unwrap_err().contains("changed after you read it"));
        let silent = draft_save(
            &store,
            "owner",
            &args(
                "Hi Sam, I would love to talk about the role at Acme.",
                "",
                3,
            ),
        );
        assert!(silent.unwrap_err().contains("needs changes"));
        let saved = draft_save(
            &store,
            "owner",
            &args(
                "Hi Sam, I would love to talk about the role at Acme.",
                "Used talk for chat.",
                3,
            ),
        )
        .expect("saved");
        assert_eq!(saved["draftRevision"], json!(4));
        let kept = store.get("job_people", &person).unwrap();
        assert_eq!(text(&kept, "draftEditedBy"), "nod");
        let mut asked = kept.clone();
        asked["opening"] =
            json!({ "by": "owner", "title": "the role", "programme": "", "track": "" });
        store.put("job_people", &person, &asked).unwrap();
        let renamed = draft_save(
            &store,
            "owner",
            &args("Hi Sam, I would love to talk about Acme.", "Shorter.", 4),
        );
        assert!(renamed.unwrap_err().contains("no longer names"));
        store
            .put(
                "job_people",
                &person,
                &json!({ "id": person, "owner": "owner", "draft": "Hi", "draftState": "edited", "draftEditedBy": "owner", "draftRevision": 0 }),
            )
            .unwrap();
        let owner_edit = draft_prepare(&store, "owner", &json!({ "personId": person }));
        assert!(owner_edit.unwrap_err().contains("The owner edited"));
    }

    #[test]
    fn tailored_cvs_save_a_pdf_for_a_posting() {
        let store = Store::open_in_memory().expect("store");
        let files = RefCell::new(BTreeMap::new());
        let posting = uuid();
        let company = uuid();
        store
            .put(
                "job_postings",
                &posting,
                &json!({ "id": posting, "owner": "owner", "companyId": company, "company": "Acme", "title": "Engineer", "revision": 1 }),
            )
            .unwrap();
        files.borrow_mut().insert(
            format!("{CV_FOLDER}/output/tailored-{posting}.pdf"),
            b"%PDF-1.7 data".to_vec(),
        );
        let saved = run(&files, |workspace| {
            cv_tailored(&store, "owner", workspace, &posting)
        })
        .expect("saved");
        assert!(saved["uploadFile"].as_str().unwrap().contains(&posting));
        assert!(!saved["posting"]["tailoredCv"].is_null());
        assert!(
            files
                .borrow()
                .keys()
                .any(|path| path.starts_with(&format!("{CV_FOLDER}/apply/{posting}/")))
        );
    }
}
