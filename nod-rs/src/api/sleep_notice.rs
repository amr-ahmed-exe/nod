use super::{Ctx, Reply, text};
use crate::db::Store;
use serde_json::{Value, json};

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.method == "POST" && ctx.path == "/api/sleep-notice" {
        let mut preferences = super::preferences_state(ctx.store);
        preferences["sleepNoticeSeen"] = json!(true);
        ctx.store.set_setting("preferences", &preferences);
        ctx.refresh();
        return Some(Reply::ok(json!({ "ok": true })));
    }
    None
}

pub fn pending(store: &Store) -> bool {
    pending_in(store, std::env::var("NOD_DESKTOP").as_deref() == Ok("true"))
}

fn pending_in(store: &Store, desktop: bool) -> bool {
    if !desktop {
        return false;
    }
    let seen = store
        .setting("preferences")
        .and_then(|preferences| preferences.get("sleepNoticeSeen").and_then(Value::as_bool))
        .unwrap_or(false);
    !seen
        && store.all("schedules").iter().any(|schedule| {
            schedule.get("enabled").and_then(Value::as_bool) == Some(true)
                && schedule.get("nextRun").is_some_and(|next| !next.is_null())
                && text(schedule, "defaultKey") != super::schedule_runner::FIRST_BRIEF_KEY
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schedule(store: &Store, id: &str, key: &str) {
        store
            .put(
                "schedules",
                id,
                &json!({ "id": id, "enabled": true, "nextRun": "2030-01-01T08:00:00.000Z", "defaultKey": key }),
            )
            .unwrap();
    }

    #[test]
    fn shows_once_for_a_real_schedule_on_the_desktop_only() {
        let store = Store::open_in_memory().unwrap();
        assert!(!pending_in(&store, true));
        schedule(&store, "brief", "first-brief");
        assert!(!pending_in(&store, true));
        schedule(&store, "daily", "");
        assert!(pending_in(&store, true));
        assert!(!pending_in(&store, false));
        store.update_setting("preferences", &json!({ "sleepNoticeSeen": true }));
        assert!(!pending_in(&store, true));
    }
}
