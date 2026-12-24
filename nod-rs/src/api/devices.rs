use super::{Ctx, Reply};
use serde_json::{Value, json};

const PATH: &str = "/api/devices";
const UNAVAILABLE: &str = "Phones can be connected only from the Nod desktop app on your computer.";

pub fn widens_computer_access(path: &str, body: &Value) -> bool {
    path == "/api/preferences"
        && ["localFilesEnabled", "commandsWithoutAsking"]
            .iter()
            .any(|switch| body[*switch] == Value::Bool(true))
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    let rest = ctx.path.strip_prefix(PATH)?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    if ctx.owner != super::OWNER {
        return Some(Reply::error(403, "Only the owner can manage phones."));
    }
    #[cfg(feature = "desktop")]
    if let Some(phone) = ctx.live.phone() {
        return host::route(ctx, phone, rest.strip_prefix('/').unwrap_or_default());
    }
    Some(match (ctx.method, rest) {
        ("GET", "") => Reply::ok(json!({ "available": false })),
        _ => Reply::error(409, UNAVAILABLE),
    })
}

#[cfg(feature = "desktop")]
pub use host::attach;

#[cfg(feature = "desktop")]
mod host {
    use super::{Ctx, PATH, Reply};
    use crate::api::vault;
    use crate::db::Store;
    use crate::phone::Phone;
    use crate::server::Live;
    use crate::util::{iso, iso_now, now};
    use nod_link::{EndpointId, SecretKey};
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;

    const COLLECTION: &str = "devices";
    const SETTING: &str = "phone";
    const DEVICES_FILE: &str = "phone-devices.json";
    const CODE_LASTS: Duration = Duration::from_secs(5 * 60);
    const NAME_CHARS: usize = 60;
    const DEFAULT_NAME: &str = "Phone";

    pub fn attach(store: &Arc<Store>, live: &Live, port: u16, token: &str) {
        let phone = Arc::new(Phone::new(
            port,
            token.to_string(),
            crate::db::data_directory().join(DEVICES_FILE),
        ));
        live.set_phone(Arc::clone(&phone));
        if !enabled(store) {
            return;
        }
        let store = Arc::clone(store);
        std::thread::spawn(move || {
            let _change = phone.records();
            if enabled(&store)
                && let Err(error) = turn_on(&store, &phone)
            {
                eprintln!("Phone access could not start: {error}");
                phone.set_problem(error);
            }
        });
    }

    fn enabled(store: &Store) -> bool {
        store
            .setting(SETTING)
            .is_some_and(|saved| saved["enabled"] == Value::Bool(true))
    }

    fn secret_place() -> String {
        vault::place("settings/phone", "", "keyEnc")
    }

    fn identity(store: &Store) -> Result<SecretKey, String> {
        let saved = store.try_setting(SETTING)?.unwrap_or_else(|| json!({}));
        if let Some(sealed) = saved["keyEnc"].as_str() {
            let hex = vault::decrypt_secret(&secret_place(), sealed)?;
            crate::runtime::errors::remember_key(&hex);
            let mut bytes = [0u8; 32];
            let damaged = || "The saved phone connection key is damaged.".to_string();
            if hex.len() != 64 {
                return Err(damaged());
            }
            for (index, byte) in bytes.iter_mut().enumerate() {
                *byte = hex
                    .get(index * 2..index * 2 + 2)
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    .ok_or_else(damaged)?;
            }
            return Ok(SecretKey::from_bytes(&bytes));
        }
        let key = SecretKey::generate();
        let hex: String = key
            .to_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        crate::runtime::errors::remember_key(&hex);
        let sealed = vault::encrypt_secret(&secret_place(), &hex)?;
        store.try_set_setting(SETTING, &json!({ "enabled": false, "keyEnc": sealed }))?;
        Ok(key)
    }

    fn turn_on(store: &Arc<Store>, phone: &Arc<Phone>) -> Result<(), String> {
        let key = identity(store)?;
        let (ticking, watched) = (Arc::clone(store), Arc::downgrade(phone));
        phone.turn_on(key, move || {
            if let Some(phone) = watched.upgrade()
                && let Err(error) = sync(&ticking, &phone)
            {
                eprintln!("Could not note when a phone was last seen: {error}");
            }
        })
    }

    fn sync(store: &Store, phone: &Phone) -> Result<Vec<Value>, String> {
        let _change = phone.records();
        listed(store, phone)
    }

    fn listed(store: &Store, phone: &Phone) -> Result<Vec<Value>, String> {
        let paired = phone.paired()?;
        let routes: HashMap<EndpointId, String> = phone.routes().into_iter().collect();
        let mut known: HashMap<String, Value> = store
            .all(COLLECTION)
            .into_iter()
            .filter(|record| record["owner"] == json!(crate::api::OWNER))
            .filter_map(|record| Some((record["id"].as_str()?.to_string(), record)))
            .collect();
        let mut views = Vec::new();
        for device in paired {
            let id = device.id.to_string();
            let saved = known
                .remove(&id)
                .filter(|record| record["pairedAt"] == json!(device.paired_at));
            let mut changed = saved.is_none();
            let mut record = saved.unwrap_or_else(|| {
                let name = phone.used_invitation(device.paired_at);
                let created = i64::try_from(device.paired_at)
                    .ok()
                    .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
                    .unwrap_or_else(now);
                json!({
                    "id": id,
                    "owner": crate::api::OWNER,
                    "name": name.unwrap_or_else(|| DEFAULT_NAME.to_string()),
                    "pairedAt": device.paired_at,
                    "createdAt": iso(created),
                    "lastSeenAt": Value::Null,
                    "route": Value::Null,
                })
            });
            let route = routes.get(&device.id);
            if let Some(route) = route {
                record["lastSeenAt"] = json!(iso_now());
                record["route"] = json!(route.split(',').next().unwrap_or_default());
                changed = true;
            }
            if changed {
                store.put(COLLECTION, &id, &record)?;
            }
            views.push(json!({
                "id": id,
                "name": record["name"],
                "createdAt": record["createdAt"],
                "lastSeenAt": record["lastSeenAt"],
                "route": record["route"],
                "connected": route.is_some(),
            }));
        }
        for gone in known.keys() {
            store.try_delete(COLLECTION, gone)?;
        }
        views.sort_by(|left, right| left["createdAt"].as_str().cmp(&right["createdAt"].as_str()));
        Ok(views)
    }

    fn status(ctx: &Ctx, phone: &Phone) -> Reply {
        let devices = match sync(ctx.store, phone) {
            Ok(devices) => devices,
            Err(error) => return Reply::error(500, error),
        };
        Reply::ok(json!({
            "available": true,
            "enabled": enabled(ctx.store),
            "running": phone.is_on(),
            "problem": phone.problem(),
            "codeExpiresAt": phone.invitation().map(|invitation| iso(invitation.until)),
            "devices": devices,
        }))
        .with_header("Cache-Control", "no-store")
    }

    fn switch(ctx: &Ctx, phone: &Arc<Phone>, on: bool) -> Result<(), String> {
        let _change = phone.records();
        if on {
            turn_on(ctx.store, phone)?;
        }
        let mut saved = ctx.store.try_setting(SETTING)?.unwrap_or_else(|| json!({}));
        saved["enabled"] = json!(on);
        ctx.store.try_set_setting(SETTING, &saved)?;
        if !on {
            phone.turn_off();
        }
        Ok(())
    }

    fn device_name(body: &Value) -> String {
        let name: String = body["name"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .chars()
            .filter(|character| !crate::api::hidden_character(*character))
            .take(NAME_CHARS)
            .collect();
        if name.is_empty() {
            DEFAULT_NAME.to_string()
        } else {
            name
        }
    }

    fn pair(ctx: &Ctx, phone: &Phone) -> Reply {
        match phone.invite(device_name(&ctx.body), CODE_LASTS) {
            Ok((code, invitation)) => Reply::ok(json!({
                "code": code,
                "expiresAt": iso(invitation.until),
            }))
            .with_header("Cache-Control", "no-store"),
            Err(error) => Reply::error(409, error),
        }
    }

    fn remove(ctx: &Ctx, phone: &Phone, id: &str) -> Reply {
        let _change = phone.records();
        let missing = || Reply::error(404, "That phone is not paired with this computer.");
        let Ok(device) = id.parse::<EndpointId>() else {
            return missing();
        };
        let paired = match phone.paired() {
            Ok(paired) => paired,
            Err(error) => return Reply::error(500, error),
        };
        if !paired.iter().any(|known| known.id == device) {
            return missing();
        }
        if let Err(error) = phone.forget(&device) {
            return Reply::error(500, error);
        }
        if let Err(error) = ctx.store.try_delete(COLLECTION, &device.to_string()) {
            return Reply::error(500, error);
        }
        ctx.refresh();
        Reply::ok(json!({ "ok": true }))
    }

    pub(super) fn route(ctx: &Ctx, phone: &Arc<Phone>, rest: &str) -> Option<Reply> {
        Some(match (ctx.method, rest) {
            ("GET", "") => status(ctx, phone),
            ("PATCH", "") => match ctx.body["enabled"].as_bool() {
                Some(on) => match switch(ctx, phone, on) {
                    Ok(()) => {
                        ctx.refresh();
                        status(ctx, phone)
                    }
                    Err(error) => Reply::error(502, error),
                },
                None => Reply::error(400, "Choose on or off."),
            },
            ("POST", "pairing") => pair(ctx, phone),
            ("DELETE", "pairing") => {
                phone.cancel_invite();
                status(ctx, phone)
            }
            ("DELETE", id) if !id.is_empty() && !id.contains('/') => remove(ctx, phone, id),
            _ => Reply::error(404, format!("Unknown request under {PATH}.")),
        })
    }
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use crate::db::Store;
    use crate::server::LocalServer;
    use nod_link::{Computer, Device, PairingCode, SecretKey};
    use serde_json::{Value, json};
    use std::sync::Arc;
    use std::time::Duration;

    fn call(method: &str, url: &str, header: (&str, &str), body: Option<Value>) -> (u16, String) {
        let request = ureq::request(method, url).set(header.0, header.1);
        let sent = match body {
            Some(body) => request
                .set("content-type", "application/json")
                .send_string(&body.to_string()),
            None => request.call(),
        };
        match sent {
            Ok(response) => (response.status(), response.into_string().unwrap()),
            Err(ureq::Error::Status(status, response)) => (status, response.into_string().unwrap()),
            Err(error) => panic!("{method} {url}: {error}"),
        }
    }

    const REFUSED_TO_PHONES: [(&str, &str); 29] = [
        ("GET", "/api/devices"),
        ("GET", "/api/backups"),
        ("POST", "/api/backups"),
        ("POST", "/api/backups/restore"),
        ("PATCH", "/api/devices"),
        ("POST", "/api/devices/pairing"),
        ("POST", "/api/helper-pairing/start"),
        ("GET", "/api/helper/profile"),
        ("POST", "/api/jobs/helper/pairing"),
        ("POST", "/api/channel-settings/telegram/pairing"),
        ("GET", "/api/channel-settings/whatsapp/pairing"),
        ("POST", "/api/models/keys"),
        ("POST", "/api/models/endpoints"),
        ("POST", "/api/models/opencode"),
        ("POST", "/api/models/oauth"),
        ("DELETE", "/api/models/connections/one"),
        ("POST", "/api/apps/connect"),
        ("POST", "/api/apps/mcp"),
        ("POST", "/api/memory/added-skills"),
        ("GET", "/api/vault"),
        ("POST", "/api/browser-handoff/save-login"),
        ("POST", "/api/credential-requests/one"),
        ("POST", "/api/payment-requests/one"),
        ("GET", "/api/local-files"),
        ("GET", "/api/computer-use"),
        ("PATCH", "/api/chrome-browser"),
        ("POST", "/api/chrome-browser/connect"),
        ("PATCH", "/api/ego-browser"),
        ("PATCH", "/api/cli-tools"),
    ];

    struct PhoneBrowser {
        device: Arc<Device>,
        base: String,
        cookie: String,
    }

    impl PhoneBrowser {
        fn enter(device: Arc<Device>) -> Self {
            let entry = ureq::get(&device.address()).call().unwrap();
            let cookie = entry
                .header("set-cookie")
                .and_then(|header| header.split(';').next())
                .unwrap()
                .to_string();
            Self {
                base: format!("http://127.0.0.1:{}", device.port()),
                device,
                cookie,
            }
        }

        fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, String) {
            call(
                method,
                &format!("{}{path}", self.base),
                ("cookie", &self.cookie),
                body,
            )
        }

        fn answers(&self) -> bool {
            ureq::get(&format!("{}/api/session", self.base))
                .set("cookie", &self.cookie)
                .timeout(Duration::from_secs(5))
                .call()
                .is_ok()
        }
    }

    #[test]
    fn a_phone_pairs_once_reaches_nod_within_limits_and_is_cut_off_when_removed() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let server = LocalServer::start_with_store(Arc::clone(&store)).unwrap();
        let phone = Arc::clone(server.live.phone().unwrap());
        assert!(!phone.is_on());
        assert!(store.setting("phone").is_none());
        let owner = ("x-nod-desktop-token", server.auth_token.as_str());
        let computer = |method: &str, path: &str, body: Option<Value>| {
            call(method, &format!("{}{path}", server.origin), owner, body)
        };
        assert_eq!(
            computer("POST", "/api/devices/pairing", Some(json!({}))).0,
            409
        );
        assert!(!phone.is_on());

        let switch = |on: bool| {
            let (status, body) = computer("PATCH", "/api/devices", Some(json!({ "enabled": on })));
            assert_eq!(status, 200, "{body}");
            assert_eq!(phone.is_on(), on);
        };
        switch(true);
        let (status, body) = computer(
            "POST",
            "/api/devices/pairing",
            Some(json!({ "name": "Test phone" })),
        );
        assert_eq!(status, 200, "{body}");
        let made: Value = serde_json::from_str(&body).unwrap();
        let code = PairingCode {
            computer: phone.address().unwrap(),
            ..PairingCode::parse(made["code"].as_str().unwrap()).unwrap()
        };

        let folder = std::env::temp_dir().join(format!("nod-phone-{}", crate::util::uuid()));
        let key_file = folder.join("device.key");
        let computer_file = folder.join("computer.json");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let start_app = |connection| {
            runtime.block_on(async {
                let key = nod_link::load_key(&key_file).unwrap();
                let endpoint = nod_link::local_endpoint(key).await.unwrap();
                let saved = Computer::load(&computer_file).unwrap().unwrap();
                Device::open(endpoint, saved, connection, "app://home".to_string(), None)
                    .await
                    .unwrap()
            })
        };
        let (connection, second) = runtime.block_on(async {
            let key = nod_link::load_key(&key_file).unwrap();
            let endpoint = nod_link::local_endpoint(key).await.unwrap();
            let (_, connection) = Device::pair(&endpoint, &code).await.unwrap();
            let other = nod_link::local_endpoint(SecretKey::generate())
                .await
                .unwrap();
            (connection, Device::pair(&other, &code).await)
        });
        assert!(second.unwrap_err().is_refused());
        let save = || {
            let address = phone.address().unwrap();
            Computer { address }.save(&computer_file).unwrap();
        };
        save();
        let first = PhoneBrowser::enter(start_app(Some(connection)));
        let (status, session) = first.call("GET", "/api/session", None);
        assert_eq!(status, 200, "{session}");
        assert!(!session.contains(&server.auth_token));
        assert_eq!(first.call("GET", "/api/vault/activity", None).0, 200);
        for (method, path) in REFUSED_TO_PHONES {
            let body = matches!(method, "POST" | "PATCH").then(|| json!({}));
            let (status, answer) = first.call(method, path, body);
            assert_eq!(status, 403, "{method} {path}: {answer}");
        }
        for switched in ["localFilesEnabled", "commandsWithoutAsking"] {
            let body = json!({ switched: true });
            let (status, answer) = first.call("PATCH", "/api/preferences", Some(body));
            assert_eq!(status, 403, "{switched}: {answer}");
        }
        assert_eq!(computer("GET", "/api/vault", None).0, 200);
        assert!(phone.is_on());
        let off = json!({ "localFilesEnabled": false });
        assert_eq!(first.call("PATCH", "/api/preferences", Some(off)).0, 200);

        runtime.block_on(first.device.close());
        let reloaded = PhoneBrowser::enter(start_app(None));
        assert_eq!(reloaded.call("GET", "/api/session", None).0, 200);
        let listed: Value = serde_json::from_str(&computer("GET", "/api/devices", None).1).unwrap();
        assert_eq!(listed["devices"].as_array().unwrap().len(), 1);
        assert_eq!(listed["devices"][0]["name"], json!("Test phone"));
        assert_eq!(listed["devices"][0]["connected"], json!(true));
        assert_eq!(listed["devices"][0]["route"], json!("direct"));
        assert!(listed["codeExpiresAt"].is_null());
        let id = listed["devices"][0]["id"].as_str().unwrap().to_string();

        switch(false);
        assert!(!reloaded.answers());
        switch(true);
        save();
        let back = PhoneBrowser::enter(start_app(None));
        assert_eq!(back.call("GET", "/api/session", None).0, 200);

        let removed = computer("DELETE", &format!("/api/devices/{id}"), None);
        assert_eq!(removed.0, 200, "{}", removed.1);
        let mut status = 200;
        for _ in 0..100 {
            status = back.call("GET", "/api/session", None).0;
            if status == 502 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(status, 502);
        assert!(back.device.was_refused());
        let listed: Value = serde_json::from_str(&computer("GET", "/api/devices", None).1).unwrap();
        assert_eq!(listed["devices"], json!([]));

        switch(false);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
