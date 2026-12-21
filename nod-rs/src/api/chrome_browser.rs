use super::{Ctx, Reply, text};
use crate::db::Store;
use crate::runtime::chrome::{self, bridge::BridgeEvent};
use crate::server::Live;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const PATH: &str = "/api/chrome-browser";

static START_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn setting_key(owner: &str) -> String {
    format!("chrome_browser:{owner}")
}

fn start_error() -> Option<String> {
    START_ERROR
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

fn set_start_error(error: Option<String>) {
    *START_ERROR
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = error;
}

pub fn available() -> bool {
    cfg!(all(windows, feature = "desktop")) && crate::runtime::mode::server_runtime().is_none()
}

pub fn enabled(store: &Store) -> bool {
    store
        .setting(&setting_key(super::OWNER))
        .and_then(|saved| saved.get("enabled").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn connected() -> bool {
    chrome::current().is_some_and(|bridge| bridge.status().connected)
}

fn stop_all_turns(store: &Store, live: &Live) {
    let open = ["queued".to_string(), "running".to_string()];
    let mut threads: Vec<String> = store
        .matching_field("turns", "status", &open)
        .iter()
        .map(|turn| text(turn, "threadId"))
        .filter(|thread| !thread.is_empty())
        .collect();
    threads.sort();
    threads.dedup();
    for thread in threads {
        super::chat::cancel_thread_turns(store, &thread);
    }
    live.broadcast(&json!({ "type": "refresh" }));
}

fn start(store: &Arc<Store>, live: &Arc<Live>) -> Result<(), String> {
    if chrome::current().is_some() {
        return Ok(());
    }
    let store = Arc::clone(store);
    let live = Arc::clone(live);
    let result = chrome::start(move |event| match event {
        BridgeEvent::Changed => live.broadcast(&json!({ "type": "refresh" })),
        BridgeEvent::Stopped => stop_all_turns(&store, &live),
    });
    match result {
        Ok(()) => {
            set_start_error(None);
            Ok(())
        }
        Err(error) => {
            set_start_error(Some(error.clone()));
            Err(error)
        }
    }
}

pub fn start_if_enabled(store: &Arc<Store>, live: &Arc<Live>) {
    if available()
        && enabled(store)
        && let Err(error) = start(store, live)
    {
        eprintln!("{error}");
    }
}

fn status(store: &Store) -> Value {
    let bridge = chrome::current().map(|bridge| bridge.status());
    let on = enabled(store);
    let data = crate::db::data_directory();
    json!({
        "available": available(),
        "enabled": on,
        "running": bridge.is_some(),
        "browsers": chrome::installed_browsers(),
        "registered": chrome::registered_browsers(),
        "connected": bridge.as_ref().is_some_and(|status| status.connected),
        "disconnectedByOwner": bridge.as_ref().is_some_and(|status| status.disconnected_by_owner),
        "extensionSeen": bridge.as_ref().is_some_and(|status| status.extension_seen),
        "extensionVersion": bridge.as_ref().and_then(|status| status.extension_version.clone()),
        "profileName": bridge.as_ref().and_then(|status| status.profile_name.clone()),
        "activeHost": bridge
            .as_ref()
            .and_then(|status| status.active_tab.as_ref())
            .map(|tab| tab.host.clone()),
        "extensionFolder": on.then(|| chrome::extension_dir(&data).display().to_string()),
        "error": start_error(),
    })
}

fn set_enabled(ctx: &Ctx, on: bool) -> Reply {
    if !available() {
        return Reply::error(
            409,
            "Your Chrome browser can be used only from the Nod desktop app on Windows.",
        );
    }
    let key = setting_key(ctx.owner);
    let mut saved = ctx
        .store
        .setting(&key)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    if on {
        if let Err(error) = start(ctx.store, ctx.live) {
            return Reply::error(500, error);
        }
    } else {
        super::chrome_tool::forget_everything();
        set_start_error(None);
        if let Err(error) = chrome::stop() {
            saved.insert("enabled".to_string(), json!(false));
            ctx.store.set_setting(&key, &Value::Object(saved));
            ctx.refresh();
            return Reply::error(500, error);
        }
    }
    saved.insert("enabled".to_string(), json!(on));
    ctx.store.set_setting(&key, &Value::Object(saved));
    ctx.refresh();
    Reply::ok(status(ctx.store))
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let rest = ctx.path.strip_prefix(PATH)?;
    Some(match (ctx.method, rest) {
        ("GET", "") => Reply::ok(status(ctx.store)),
        ("PATCH", "") => match ctx.body.get("enabled").and_then(Value::as_bool) {
            Some(on) => set_enabled(ctx, on),
            None => Reply::error(400, "Choose on or off."),
        },
        ("POST", "/connect") | ("POST", "/disconnect") => {
            let Some(bridge) = chrome::current() else {
                return Some(Reply::error(
                    409,
                    "Turn on your Chrome browser in Settings first.",
                ));
            };
            if rest == "/connect" {
                bridge.connect();
            } else if let Err(error) = bridge.disconnect() {
                return Some(Reply::error(500, error));
            }
            ctx.refresh();
            Reply::ok(status(ctx.store))
        }
        ("POST", "/open-folder") => {
            if !enabled(ctx.store) {
                return Some(Reply::error(
                    409,
                    "Turn on your Chrome browser in Settings first.",
                ));
            }
            match crate::runtime::windows::open_path(&chrome::extension_dir(
                &crate::db::data_directory(),
            )) {
                Ok(()) => Reply::ok(json!({ "ok": true })),
                Err(error) => Reply::error(500, error),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{OWNER, dispatch};
    use crate::runtime::RuntimeManager;
    use std::collections::HashMap;

    fn send(store: &Arc<Store>, method: &str, path: &str, body: Value) -> Reply {
        let live = Arc::new(Live::default());
        let runtime = RuntimeManager::new(live.clone());
        dispatch(&Ctx {
            method,
            path,
            query: &HashMap::new(),
            body,
            body_bytes: &[],
            content_type: "application/json",
            store,
            live: &live,
            runtime: &runtime,
            owner: OWNER,
        })
    }

    #[test]
    fn the_switch_is_off_by_default_and_a_status_has_the_fields_the_page_reads() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        assert!(!enabled(&store));
        let reply = send(&store, "GET", "/api/chrome-browser", Value::Null);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body["enabled"], false);
        assert_eq!(reply.body["connected"], false);
        assert_eq!(reply.body["running"], false);
        assert!(reply.body["extensionFolder"].is_null());
        assert!(reply.body["browsers"].is_array() && reply.body["registered"].is_array());
        assert_eq!(reply.body["extensionSeen"], false);
        assert_eq!(reply.body["available"], available());
    }

    #[test]
    fn a_bad_switch_value_and_a_connection_change_without_the_bridge_are_refused() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        for body in [json!({}), json!({ "enabled": "yes" })] {
            assert_eq!(
                send(&store, "PATCH", "/api/chrome-browser", body).status,
                400
            );
        }
        for path in [
            "/api/chrome-browser/connect",
            "/api/chrome-browser/disconnect",
        ] {
            assert_eq!(send(&store, "POST", path, json!({})).status, 409);
        }
        assert_eq!(
            send(&store, "POST", "/api/chrome-browser/open-folder", json!({})).status,
            409
        );
        assert!(!enabled(&store));
    }

    #[test]
    fn the_setting_belongs_to_the_owner_only() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        store.set_setting(&setting_key("someone-else"), &json!({ "enabled": true }));
        assert!(!enabled(&store));
        store.set_setting(&setting_key(OWNER), &json!({ "enabled": true }));
        assert!(enabled(&store));
    }
}
