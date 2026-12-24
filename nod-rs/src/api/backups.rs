use super::{Ctx, Reply};
use crate::backup;
use crate::runtime::windows;
use serde_json::{Value, json};

const PATH: &str = "/api/backups";

fn view(installed: Option<&backup::Installed>) -> Value {
    let Some(installed) = installed else {
        return json!({ "available": false });
    };
    let folder = installed.source.folder();
    let state = backup::state(&folder);
    json!({
        "available": true,
        "folder": folder,
        "enabled": backup::enabled(&folder),
        "running": backup::running(),
        "backups": backup::list(&folder),
        "failure": explained(state["failure"].clone()),
        "restore": explained(state["restore"].clone()),
    })
}

fn explained(mut note: Value) -> Value {
    if let Some((code, values)) = note["message"].as_str().map(backup::explain) {
        note["code"] = json!(code);
        note["values"] = json!(values);
    }
    note
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let rest = ctx.path.strip_prefix(PATH)?;
    let installed = backup::installed();
    if ctx.method == "GET" && rest.is_empty() {
        return Some(Reply::ok(view(installed)));
    }
    let Some(installed) = installed else {
        return Some(Reply::error(404, "Backups work in the Windows app only."));
    };
    let source = &installed.source;
    let folder = source.folder();
    let done = match (ctx.method, rest) {
        ("POST", "") => backup::run(source, "manual").map(drop),
        ("PATCH", "") => {
            let state = backup::state(&folder);
            let enabled = ctx.body["enabled"]
                .as_bool()
                .map(|on| ("enabled", json!(on)));
            let dismissed = ["failure", "restore"]
                .into_iter()
                .filter(|field| ctx.body["dismiss"] == json!(true) && state[*field].is_object())
                .map(|field| {
                    let mut note = state[field].clone();
                    note["dismissed"] = json!(true);
                    (field, note)
                });
            enabled
                .into_iter()
                .chain(dismissed)
                .try_for_each(|(field, value)| backup::set_state(&folder, field, value))
        }
        ("POST", "/open") => std::fs::create_dir_all(&folder)
            .map_err(|error| format!("Could not create the backup folder: {error}"))
            .and_then(|()| windows::open_path(&folder)),
        ("POST", "/restore") => {
            let id = ctx.body["id"].as_str().unwrap_or_default();
            backup::request_restore(&folder, id).map(|()| (installed.restart)())
        }
        _ => return None,
    };
    Some(match done {
        Ok(()) => Reply::ok(view(Some(installed))),
        Err(message) => {
            let mut body = explained(json!({ "message": message }));
            body["error"] = json!(message);
            Reply::json(500, body)
        }
    })
}
