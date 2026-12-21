use super::apps::{self, StartRequest};
use super::locale::Lang;
use super::text;
use crate::db::Store;
use crate::llm::{ToolExecResult, ToolSpec};
use crate::server::Live;
use serde_json::{Value, json};

const MOST_CONNECTS: usize = 3;
const MOST_FOUND: usize = 30;
const NAME_CHARS: usize = 60;
const CATEGORY_CHARS: usize = 30;
const MOST_CATEGORIES: usize = 3;
const NOT_IN_NOD: &str = "Open Nod to connect an app. The sign-in button appears only in a chat inside the Nod app, so tell the owner the app needs connecting there.";
const NONE_FOUND: &str = "No app in the catalog matches. Nod can connect an app only through the connection service or a public MCP server.";

pub struct Turn<'a> {
    pub store: &'a Store,
    pub live: &'a Live,
    pub turn_id: &'a str,
    pub owner_started: bool,
    pub scheduled: bool,
}

pub struct Card {
    pub name: String,
    pub url: String,
}

pub struct Call {
    pub result: ToolExecResult,
    pub outside: bool,
}

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: "manage_apps".to_string(),
        description: "Find and connect the owner's apps. When the owner asks to find, connect, link, add or sign in to an app by name, such as YouTube or Notion, call discover with that name and then connect with the service it returned, both in your first answer: the sign-in button appears under your reply. Never open the app's website and never send the owner to Settings for this. list shows the connected accounts. discover {query} searches the catalog of apps that can be connected (every word must match) and shows each match with its accounts. connect {service} puts a sign-in button for that app under your reply; it returns no link, so never write one, and it works only in a chat inside the Nod app. connect {service, connectionId} reconnects that account and connect {service, newAccount: true} adds another account of an app that already has one. After connect, tell the owner to sign in with the button and wait until they say it is done before using the app.".to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["list", "discover", "connect"] },
                "query": { "type": "string", "description": "For discover: words of the app's name, purpose or category" },
                "service": { "type": "string", "description": "For connect: the service name discover returned" },
                "connectionId": { "type": "string", "description": "For connect: reconnect this connected account" },
                "newAccount": { "type": "boolean", "description": "For connect: add another account of an app that is already connected" }
            },
            "required": ["action"]
        }),
    }
}

pub fn attach(lang: Lang, reply: &str, cards: &[Card]) -> String {
    let missing: Vec<String> = cards
        .iter()
        .filter(|card| !reply.contains(&card.url))
        .map(|card| {
            format!(
                "[{}](<{}>)",
                lang.say("connect.label", &[("name", &card.name)]),
                card.url
            )
        })
        .collect();
    if missing.is_empty() {
        return reply.to_string();
    }
    let mut attached = match reply.trim_end() {
        "" => lang.say("connect.sign_in", &[]),
        body => body.to_string(),
    };
    for line in missing {
        attached.push_str("\n\n");
        attached.push_str(&line);
    }
    attached
}

pub fn run(turn: &Turn, args: &Value, cards: &mut Vec<Card>) -> Call {
    let action = text(args, "action");
    let allowed: &[&str] = match action.as_str() {
        "list" => &["action"],
        "discover" => &["action", "query"],
        "connect" => &["action", "service", "connectionId", "newAccount"],
        _ => return failed("Use manage_apps with action list, discover or connect."),
    };
    if let Some(key) = args
        .as_object()
        .and_then(|fields| fields.keys().find(|key| !allowed.contains(&key.as_str())))
    {
        return failed(format!(
            "manage_apps {action} does not take {key}. It takes: {}.",
            allowed.join(", ")
        ));
    }
    match action.as_str() {
        "list" => list(turn.store),
        "discover" => discover(turn.store, &text(args, "query")),
        _ => connect(turn, args, cards),
    }
}

fn failed(message: impl Into<String>) -> Call {
    Call {
        result: ToolExecResult {
            content: json!({ "ok": false, "error": message.into() }).to_string(),
            is_error: true,
        },
        outside: false,
    }
}

fn done(value: Value) -> Call {
    Call {
        result: ToolExecResult {
            content: value.to_string(),
            is_error: false,
        },
        outside: false,
    }
}

fn plain(text: &str, most: usize) -> Option<String> {
    let text = text.trim();
    let first = text.chars().next()?;
    (first.is_alphanumeric()
        && text.chars().count() <= most
        && text
            .chars()
            .all(|ch| ch.is_alphanumeric() || " .&()+-'/,_".contains(ch)))
    .then(|| text.to_string())
}

fn list(store: &Store) -> Call {
    let accounts: Vec<Value> = apps::owned_accounts(store, super::OWNER)
        .iter()
        .map(apps::account_summary)
        .collect();
    let mut found = json!({ "accounts": accounts });
    if accounts.is_empty() {
        found["note"] = json!("No app is connected yet. Use discover to find one.");
    }
    done(found)
}

fn discover(store: &Store, query: &str) -> Call {
    let words = apps::catalog_words(query);
    if words.is_empty() {
        return failed("Say what to look for: the app's name, what it does or its category.");
    }
    let entries = match apps::catalog_entries(store, super::OWNER, Some(query)) {
        Ok(entries) => entries,
        Err(error) => {
            let mut call = failed(format!("The app catalog could not be loaded: {error}"));
            call.outside = true;
            return call;
        }
    };
    let accounts = apps::owned_accounts(store, super::OWNER);
    let mut matched: Vec<(u8, Value)> = entries
        .iter()
        .filter(|entry| apps::catalog_matches(entry, &words))
        .map(|entry| {
            let slug = text(entry, "slug");
            let name = plain(&text(entry, "name"), NAME_CHARS).unwrap_or_else(|| slug.clone());
            let rank = if name.to_lowercase() == words.join(" ") {
                0
            } else if name.to_lowercase().starts_with(&words[0]) {
                1
            } else {
                2
            };
            let categories: Vec<String> = entry["categories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|category| plain(category, CATEGORY_CHARS))
                .take(MOST_CATEGORIES)
                .collect();
            let mine: Vec<Value> = accounts
                .iter()
                .filter(|app| text(app, "slug") == slug)
                .map(apps::account_summary)
                .collect();
            let mut found = json!({
                "service": slug,
                "name": name,
                "categories": categories,
                "accounts": mine,
            });
            if text(entry, "status") == "unsupported" {
                found["unavailable"] = json!(text(entry, "unsupportedReason"));
            }
            (rank, found)
        })
        .collect();
    matched.sort_by_key(|(rank, _)| *rank);
    let total = matched.len();
    let shown: Vec<Value> = matched
        .into_iter()
        .take(MOST_FOUND)
        .map(|(_, entry)| entry)
        .collect();
    let mut found = json!({ "total": total, "hasMore": total > shown.len(), "apps": shown });
    if total == 0 {
        found["note"] = json!(NONE_FOUND);
    }
    done(found)
}

fn connect(turn: &Turn, args: &Value, cards: &mut Vec<Card>) -> Call {
    if !turn.owner_started || turn.scheduled || channel_turn(turn.store, turn.turn_id) {
        return failed(NOT_IN_NOD);
    }
    let service = text(args, "service");
    if !apps::is_valid_slug(&service) {
        return failed("Pass service as a name discover returned.");
    }
    let connection_id = match args.get("connectionId") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_str().filter(|id| apps::is_uuid(id)) {
            Some(id) => Some(id),
            None => return failed("connectionId must be the id of a connected account."),
        },
    };
    let new_account = match args.get("newAccount") {
        None | Some(Value::Null) => false,
        Some(value) => match value.as_bool() {
            Some(flag) => flag,
            None => return failed("newAccount must be true or false."),
        },
    };
    if connection_id.is_some() && new_account {
        return failed("Reconnect an account or add a new one, not both.");
    }
    if cards.len() >= MOST_CONNECTS {
        return failed(
            "Three sign-in buttons are already waiting in this reply. Finish with them before starting another.",
        );
    }
    match apps::catalog_entries(turn.store, super::OWNER, Some(&service)) {
        Ok(entries) => match entries.iter().find(|entry| text(entry, "slug") == service) {
            Some(entry) if text(entry, "status") == "unsupported" => {
                return failed(format!(
                    "{service} is not available for sign-in yet. {}",
                    text(entry, "unsupportedReason")
                ));
            }
            Some(_) => {}
            None => {
                return failed(format!(
                    "{service} is not in the catalog. Use discover to find the exact service name."
                ));
            }
        },
        Err(error) => return failed(format!("The app catalog could not be loaded: {error}")),
    }
    let mine: Vec<Value> = apps::owned_accounts(turn.store, super::OWNER)
        .into_iter()
        .filter(|app| text(app, "slug") == service)
        .collect();
    if let Some(id) = connection_id {
        let Some(account) = mine.iter().find(|app| text(app, "id") == id) else {
            return failed("That account is not connected. Use list to see the accounts.");
        };
        if apps::account_summary(account)["canReconnect"] != json!(true) {
            return failed(
                "This account cannot be reconnected. Connect the app again with newAccount true instead.",
            );
        }
    } else if !new_account && !mine.is_empty() {
        let summaries: Vec<Value> = mine.iter().map(apps::account_summary).collect();
        let usable = summaries
            .iter()
            .any(|account| account["status"] == json!("connected"));
        return done(if usable {
            json!({
                "status": "already_connected",
                "service": service,
                "accounts": summaries,
                "note": "Use one of these accounts. Pass newAccount true only when the owner wants another account of the same app."
            })
        } else {
            json!({
                "status": "needs_reconnect",
                "service": service,
                "accounts": summaries,
                "note": "These accounts need signing in again. Pass connectionId to reconnect one, or newAccount true to add another."
            })
        });
    }
    let started = apps::start_connect(
        turn.store,
        turn.live.origin(),
        super::OWNER,
        &service,
        &StartRequest {
            return_to: "window",
            connection_id,
            new_account,
            restarting: false,
        },
    );
    match started {
        Ok(started) => {
            let name = plain(&started.name, NAME_CHARS).unwrap_or_else(|| service.clone());
            cards.push(Card {
                name: name.clone(),
                url: started.url,
            });
            done(json!({
                "status": "waiting_for_sign_in",
                "service": service,
                "note": format!("The owner sees a sign-in button for {name} under your reply. Do not write a link. Tell the owner to sign in there, and do not use this app until they say it is done.")
            }))
        }
        Err((status, message)) => failed(format!(
            "Sign-in could not start (HTTP {status}): {message}"
        )),
    }
}

fn channel_turn(store: &Store, turn_id: &str) -> bool {
    store
        .get("turns", turn_id)
        .is_some_and(|turn| !text(&turn, "channel").is_empty())
}
