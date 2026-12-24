use super::*;
use crate::api::locale::Lang;
use crate::api::{Reply, task_handoff};
use crate::runtime::RuntimeManager;

struct Rig {
    store: Arc<Store>,
    live: Arc<Live>,
    runtime: Arc<RuntimeManager>,
}

fn rig(replies: Vec<String>) -> (Rig, std::thread::JoinHandle<Vec<String>>) {
    let (store, live, handle) = scripted_model(replies);
    let runtime = RuntimeManager::new(live.clone());
    (
        Rig {
            store,
            live,
            runtime,
        },
        handle,
    )
}

impl Rig {
    fn call(&self, method: &str, path: &str, query: &[(&str, &str)], body: Value) -> Reply {
        let query: std::collections::HashMap<String, String> = query
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        crate::api::dispatch(&Ctx {
            method,
            path,
            query: &query,
            body,
            body_bytes: &[],
            content_type: "application/json",
            store: &self.store,
            live: &self.live,
            runtime: &self.runtime,
            owner: crate::api::OWNER,
        })
    }

    fn bot(&self, name: &str) -> Value {
        let id = bots::create_record(
            &self.store,
            crate::api::OWNER,
            &json!({ "name": name, "job": "Checks things" }),
        )
        .map_err(|reply| reply.body.to_string())
        .unwrap();
        self.store.get("bots", &id).unwrap()
    }

    fn main_thread(&self) -> String {
        text(
            &self.call("GET", "/api/state", &[], Value::Null).body,
            "threadId",
        )
    }

    fn say(&self, id: &str, body: &str, tags: Value) -> Reply {
        self.call(
            "POST",
            "/api/messages",
            &[],
            json!({ "clientMessageId": id, "text": body, "mentions": tags }),
        )
    }

    fn tasks(&self) -> Vec<Value> {
        self.store.all("tasks")
    }

    fn messages_in(&self, thread: &str) -> Vec<Value> {
        let mut rows: Vec<Value> = self
            .store
            .all("messages")
            .into_iter()
            .filter(|message| text(message, "threadId") == thread)
            .collect();
        rows.sort_by_key(|message| text(message, "createdAt"));
        rows
    }

    fn queued_task_turns(&self) -> Vec<Value> {
        self.store
            .matching_field("turns", "status", &["queued".to_string()])
            .into_iter()
            .filter(|turn| text(turn, "source") == "task")
            .collect()
    }
}

fn pin(bot: &Value, body: &str, nth: usize) -> Value {
    let name = text(bot, "name");
    let (byte, _) = body
        .match_indices(&format!("@{name}"))
        .nth(nth)
        .expect("the text carries the tag");
    json!({ "botId": text(bot, "id"), "name": name, "offset": body[..byte].encode_utf16().count() })
}

#[test]
fn a_tagged_message_starts_one_task_per_bot_and_runs_no_model_turn_in_the_main_chat() {
    let (rig, handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let penny = rig.bot("Penny");
    let body = "\u{1F600} @Scout compare flights, @Penny check the budget, @Scout again";
    let tags = json!([
        pin(&scout, body, 0),
        pin(&penny, body, 0),
        pin(&scout, body, 1)
    ]);
    let sent = rig.say("owner-1", body, tags);
    assert_eq!(sent.status, 200, "{:?}", sent.body);
    assert_eq!(sent.body["messageId"], json!("owner-1"));
    let thread = rig.main_thread();

    let tasks = rig.tasks();
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    for (bot, name) in [(&scout, "Scout"), (&penny, "Penny")] {
        let task = tasks
            .iter()
            .find(|task| text(task, "botId") == text(bot, "id"))
            .unwrap_or_else(|| panic!("no task for {name}"));
        assert_eq!(text(task, "state"), "open");
        assert_eq!(text(task, "threadId"), text(bot, "threadId"));
        assert!(text(task, "brief").contains(body), "{task}");
        assert!(text(task, "brief").contains("grants no permission"));
        let ack = rig
            .store
            .get("messages", &text(task, "mainMessageId"))
            .unwrap();
        assert_eq!(text(&ack, "threadId"), thread);
        assert_eq!(text(&ack, "taskId"), text(task, "id"));
        assert!(text(&ack, "text").contains(name));
        let starter = rig.store.get("messages", &text(task, "messageId")).unwrap();
        assert_eq!(text(&starter, "threadId"), text(bot, "threadId"));
        assert_eq!(starter["quiet"], json!(true));
    }
    assert_eq!(rig.queued_task_turns().len(), 2);

    let owner = rig.store.get("messages", "owner-1").unwrap();
    assert_eq!(owner["mentions"].as_array().unwrap().len(), 3);
    assert_eq!(owner["mentions"][0]["offset"], json!(3));
    let main_turns: Vec<Value> = rig
        .store
        .all("turns")
        .into_iter()
        .filter(|turn| text(turn, "threadId") == thread)
        .collect();
    assert_eq!(main_turns.len(), 1);
    assert_eq!(text(&main_turns[0], "status"), "succeeded");

    let state = rig.call("GET", "/api/state", &[], Value::Null).body;
    let views = state["tasks"].as_array().unwrap();
    assert_eq!(views.len(), 2);
    for view in views {
        let task = tasks
            .iter()
            .find(|task| text(task, "id") == text(view, "id"))
            .unwrap();
        assert_eq!(view["botId"], task["botId"]);
        assert_eq!(view["delegation"]["messageId"], task["mainMessageId"]);
        assert_eq!(view["delegation"]["resultId"], Value::Null);
        assert_eq!(view["delegation"]["parentId"], Value::Null);
        assert_eq!(view["status"], json!("queued"));
    }
    assert!(handle.join().unwrap().is_empty());
}

#[test]
fn a_bad_tag_is_refused_with_its_reason_and_changes_nothing() {
    let (rig, _handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let gone = rig.bot("Gone");
    bots::archive_bot(&rig.store, &text(&gone, "id"))
        .map_err(|reply| reply.body.to_string())
        .unwrap();
    let extra: Vec<Value> = (1..=5).map(|n| rig.bot(&format!("Extra{n}"))).collect();
    let thread = rig.main_thread();
    let before = (
        rig.store.all("messages").len(),
        rig.store.all("turns").len(),
    );
    let body = "@Scout please look";
    let good = pin(&scout, body, 0);
    let with = |change: &dyn Fn(&mut Value)| {
        let mut tag = good.clone();
        change(&mut tag);
        json!([tag])
    };
    let everyone: String = std::iter::once(&scout)
        .chain(extra.iter())
        .map(|bot| format!("@{} ", text(bot, "name")))
        .collect();
    let everyone_tags: Vec<Value> = std::iter::once(&scout)
        .chain(extra.iter())
        .map(|bot| pin(bot, &everyone, 0))
        .collect();
    let cases: Vec<(&str, Value, u16, &str)> = vec![
        (
            "unknown bot",
            with(&|tag| tag["botId"] = json!("no-such-bot")),
            409,
            "is not available",
        ),
        (
            "archived bot",
            json!([pin(&gone, "@Gone hi", 0)]),
            409,
            "is not available",
        ),
        (
            "renamed bot",
            with(&|tag| tag["name"] = json!("Scouty")),
            409,
            "no longer matches",
        ),
        (
            "offset past the text",
            with(&|tag| tag["offset"] = json!(500)),
            400,
            "not an @",
        ),
        (
            "offset not on an @",
            with(&|tag| tag["offset"] = json!(3)),
            400,
            "not an @",
        ),
        (
            "negative offset",
            with(&|tag| tag["offset"] = json!(-1)),
            400,
            "whole number",
        ),
        (
            "missing offset",
            with(&|tag| {
                tag.as_object_mut().unwrap().remove("offset");
            }),
            400,
            "needs an offset",
        ),
        (
            "no name",
            with(&|tag| tag["name"] = json!("")),
            400,
            "needs a botId and a name",
        ),
        ("not a list", json!("Scout"), 400, "must be a list"),
        (
            "same place twice",
            json!([good.clone(), good.clone()]),
            400,
            "same @",
        ),
        (
            "too many tags",
            json!(vec![json!({}); 101]),
            400,
            "at most 100",
        ),
        (
            "too many bots",
            json!(everyone_tags),
            400,
            "at most 5 different",
        ),
    ];
    for (label, tags, status, reason) in cases {
        let text_body = if label == "too many bots" {
            everyone.as_str()
        } else if label == "archived bot" {
            "@Gone hi"
        } else {
            body
        };
        let reply = rig.say(&format!("bad-{label}"), text_body, tags);
        assert_eq!(reply.status, status, "{label}: {:?}", reply.body);
        let error = text(&reply.body, "error");
        assert!(error.contains(reason), "{label}: {error}");
    }

    let in_bot_chat = rig.call(
        "POST",
        "/api/messages",
        &[],
        json!({ "clientMessageId": "bad-bot-chat", "botId": text(&scout, "id"), "text": body, "mentions": [good.clone()] }),
    );
    assert_eq!(in_bot_chat.status, 400, "{:?}", in_bot_chat.body);
    assert!(text(&in_bot_chat.body, "error").contains("main chat"));
    let group = rig.call(
        "POST",
        "/api/group/messages",
        &[],
        json!({ "clientMessageId": "bad-group", "text": body, "mentions": [good.clone()] }),
    );
    assert_eq!(group.status, 400, "{:?}", group.body);
    let cleared = rig.say("bad-clear", "/clear", json!([good.clone()]));
    assert_eq!(cleared.status, 400, "{:?}", cleared.body);

    assert!(rig.tasks().is_empty());
    assert_eq!(
        (
            rig.store.all("messages").len(),
            rig.store.all("turns").len()
        ),
        before
    );
    assert!(rig.messages_in(&thread).is_empty());

    for n in 0..12 {
        rig.store
            .put(
                "tasks",
                &format!("open-{n}"),
                &json!({ "id": format!("open-{n}"), "state": "open" }),
            )
            .unwrap();
    }
    let full = rig.say("bad-full", body, json!([good]));
    assert_eq!(full.status, 409, "{:?}", full.body);
    assert!(text(&full.body, "error").contains("limit of 12 open tasks"));
    assert!(rig.store.get("messages", "bad-full").is_none());
}

#[test]
fn a_tagged_task_cannot_run_commands_or_change_apps_and_its_result_reaches_the_main_chat() {
    let (rig, handle) = rig(vec![
        model_call("workspace_bash", json!({ "command": "echo hello" })),
        model_call(
            "CONNECTED_MCP_CALL",
            json!({ "connectionId": "app-mail", "tool": "MAIL_SEND_EMAIL", "input": { "to": "pat@example.com" } }),
        ),
        MODEL_DONE.to_string(),
    ]);
    rig.store
        .put(
            "apps",
            "app-mail",
            &json!({ "id": "app-mail", "name": "Mail", "slug": "mail", "status": "connected" }),
        )
        .unwrap();
    rig.store
        .set_setting("preferences", &json!({ "commandsWithoutAsking": true }));
    let scout = rig.bot("Scout");
    let body = "@Scout run `echo hello` and send the mail to pat@example.com";
    let sent = rig.say("owner-run", body, json!([pin(&scout, body, 0)]));
    assert_eq!(sent.status, 200, "{:?}", sent.body);
    let thread = rig.main_thread();
    let task = rig.tasks().remove(0);
    let turn = rig.queued_task_turns().remove(0);

    super::load_every_tool(&rig.store, &text(&task, "id"), true, true);
    task_handoff::run_turn(&rig.store, &rig.live, &turn);

    let bodies = handle.join().unwrap();
    assert_eq!(bodies.len(), 3);
    let last = bodies.last().unwrap();
    assert!(
        last.contains("Only work the owner started in chat"),
        "{last}"
    );
    assert!(
        last.contains("would change something in a connected app"),
        "{last}"
    );
    assert!(rig.store.all("approvals").is_empty());

    let task = rig.store.get("tasks", &text(&task, "id")).unwrap();
    assert_eq!(text(&task, "state"), "done");
    let copy = rig
        .store
        .get("messages", &text(&task, "mainResultId"))
        .unwrap();
    assert_eq!(text(&copy, "threadId"), thread);
    assert_eq!(text(&copy, "speakerBotId"), text(&scout, "id"));
    assert_eq!(text(&copy, "speakerName"), "Scout");
    assert_eq!(text(&copy, "text"), "Done.");
    assert!(copy.get("quiet").is_none());
    let kept = rig
        .store
        .get("messages", &text(&task, "finishMessageId"))
        .unwrap();
    assert_eq!(text(&kept, "threadId"), text(&scout, "threadId"));
    assert_eq!(kept["quiet"], json!(true));
    let copies = rig
        .messages_in(&thread)
        .into_iter()
        .filter(|message| !text(message, "speakerBotId").is_empty())
        .count();
    assert_eq!(copies, 1);

    let views = rig.call("GET", "/api/state", &[], Value::Null).body;
    assert_eq!(views["tasks"][0]["status"], json!("done"));
    assert_eq!(
        views["tasks"][0]["delegation"]["resultId"],
        json!(text(&copy, "id"))
    );
    let summary = crate::api::bot_view::summaries(&rig.store)
        .into_iter()
        .find(|row| text(row, "id") == text(&scout, "id"))
        .unwrap();
    assert!(
        !text(&summary["lastMessage"], "text").contains("Done."),
        "{summary}"
    );

    let history = rig.call(
        "GET",
        &format!("/api/bots/{}/messages", text(&scout, "id")),
        &[],
        Value::Null,
    );
    let shown: Vec<String> = history.body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| text(message, "text"))
        .collect();
    assert!(
        shown.iter().any(|line| line.starts_with("From Nod: ")),
        "{shown:?}"
    );
    assert!(shown.iter().any(|line| line == "Done."), "{shown:?}");

    let spoken = spoken_messages(&rig.store, &thread);
    let said = spoken
        .iter()
        .find(|message| text(message, "id") == text(&copy, "id"))
        .unwrap();
    assert!(
        text(said, "text").starts_with("[Message from a bot the owner tagged"),
        "{said}"
    );
}

#[test]
fn a_task_notice_reaches_the_main_chat_under_the_bots_name() {
    let (rig, _handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let body = "@Scout look into it";
    assert_eq!(
        rig.say("owner-notice", body, json!([pin(&scout, body, 0)]))
            .status,
        200
    );
    let thread = rig.main_thread();
    let task = rig.tasks().remove(0);
    task_handoff::post_task_message(&rig.store, &task, "Scout paused and needs your answer.");
    let heard: Vec<Value> = rig
        .messages_in(&thread)
        .into_iter()
        .filter(|message| text(message, "speakerBotId") == text(&scout, "id"))
        .collect();
    assert_eq!(heard.len(), 1);
    assert_eq!(
        text(&heard[0], "text"),
        "Scout paused and needs your answer."
    );
    let kept: Vec<Value> = rig
        .messages_in(&text(&scout, "threadId"))
        .into_iter()
        .filter(|message| text(message, "text") == "Scout paused and needs your answer.")
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["quiet"], json!(true));
}

#[test]
fn stop_stops_a_tagged_task_alone_or_by_bot_and_a_stopped_task_makes_no_model_call() {
    let (rig, handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let penny = rig.bot("Penny");
    let body = "@Scout and @Penny both look";
    let tags = json!([pin(&scout, body, 0), pin(&penny, body, 0)]);
    assert_eq!(rig.say("owner-stop", body, tags).status, 200);
    let of = |bot: &Value| {
        rig.tasks()
            .into_iter()
            .find(|task| text(task, "botId") == text(bot, "id"))
            .unwrap()
    };
    let scout_task = of(&scout);
    let stopped = rig.call(
        "POST",
        &format!("/api/tasks/{}/stop", text(&scout_task, "id")),
        &[],
        json!({}),
    );
    assert_eq!(stopped.status, 200, "{:?}", stopped.body);
    assert_eq!(text(&of(&scout), "state"), "cancelled");
    assert_eq!(text(&of(&penny), "state"), "open");
    let cancelled = rig
        .store
        .matching_field("turns", "taskId", &[text(&scout_task, "id")])
        .remove(0);
    assert_eq!(text(&cancelled, "status"), "cancelled");
    task_handoff::run_turn(&rig.store, &rig.live, &cancelled);

    let live = rig.live.clone();
    let stop_by = |bot_id: &str, who: &str| {
        task_handoff::call(&task_handoff::Call {
            store: &rig.store,
            live: &live,
            thread: "chat-thread",
            turn_id: "chat-turn",
            bot_id,
            owner_prompt: "stop it",
            limited: false,
            args: &json!({ "action": "stop", "botId": who }),
        })
    };
    assert!(stop_by(&text(&scout, "id"), "penny").is_error);
    assert!(stop_by(bots::MAIN_BOT_ID, "nobody").is_error);
    assert_eq!(text(&of(&penny), "state"), "open");
    let by_name = stop_by(bots::MAIN_BOT_ID, "@Penny");
    assert!(!by_name.is_error, "{}", by_name.content);
    assert!(by_name.content.contains("\"stopped\":1"));
    assert_eq!(text(&of(&penny), "state"), "cancelled");
    assert!(rig.queued_task_turns().is_empty());
    assert!(handle.join().unwrap().is_empty());
}

#[test]
fn around_returns_one_message_and_checks_the_bot_chat() {
    let (rig, _handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let penny = rig.bot("Penny");
    let thread = text(&scout, "threadId");
    for n in 0..5 {
        rig.store
            .put(
                "messages",
                &format!("note-{n}"),
                &json!({ "id": format!("note-{n}"), "threadId": thread, "role": "assistant", "text": format!("Note {n}"), "createdAt": format!("2026-01-01T00:00:0{n}.000Z") }),
            )
            .unwrap();
    }
    let around =
        |query: &[(&str, &str)]| rig.call("GET", "/api/messages/around/note-2", query, Value::Null);
    let one = around(&[("limit", "1"), ("botId", &text(&scout, "id"))]);
    assert_eq!(one.status, 200, "{:?}", one.body);
    assert_eq!(one.body.as_array().unwrap().len(), 1);
    assert_eq!(one.body[0]["id"], json!("note-2"));
    assert_eq!(around(&[("limit", "3")]).body.as_array().unwrap().len(), 3);
    assert!(around(&[]).body.as_array().unwrap().len() >= 5);
    assert_eq!(
        around(&[("limit", "1"), ("botId", &text(&penny, "id"))]).status,
        404
    );
    assert_eq!(around(&[("botId", "no-such-bot")]).status, 404);
    for bad in ["0", "61", "many"] {
        let refused = around(&[("limit", bad)]);
        assert_eq!(refused.status, 400, "{bad}");
        assert!(text(&refused.body, "error").contains("from 1 to 60"));
    }
}

fn owner_said(rig: &Rig, id: &str, thread: &str, body: &str) {
    rig.store
        .put(
            "messages",
            id,
            &json!({
                "id": id, "threadId": thread, "role": "user", "text": body,
                "createdAt": iso_now(), "attachments": []
            }),
        )
        .unwrap();
}

fn assistant_texts(rig: &Rig, thread: &str) -> Vec<String> {
    rig.messages_in(thread)
        .iter()
        .filter(|message| text(message, "role") == "assistant")
        .map(|message| text(message, "text"))
        .collect()
}

#[test]
fn clearing_the_chat_answers_in_the_language_the_owner_writes() {
    let (rig, _handle) = rig(vec![]);
    let thread = rig.main_thread();
    owner_said(
        &rig,
        "ar-1",
        &thread,
        "ابعتلي ملخص الاجتماع النهاردة لو سمحت",
    );
    assert_eq!(rig.say("clear-ar", "/clear", json!([])).status, 200);
    assert_eq!(
        assistant_texts(&rig, &thread),
        vec![Lang::Arabic.say("chat.cleared", &[])]
    );
    assert!(assistant_texts(&rig, &thread)[0].starts_with("بدأنا محادثة جديدة"));

    let (english, _handle) = self::rig(vec![]);
    let thread = english.main_thread();
    owner_said(
        &english,
        "en-1",
        &thread,
        "Please send me the meeting summary today",
    );
    assert_eq!(english.say("clear-en", "/clear", json!([])).status, 200);
    assert_eq!(
        assistant_texts(&english, &thread),
        vec!["Started a fresh chat. Your tasks, files, accounts and memory are still here. Previous messages are available in search.".to_string()]
    );
}

#[test]
fn a_delegation_line_follows_the_language_of_the_tagged_message() {
    let (rig, _handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let body = "@Scout حضّر لي ملخص الاجتماع النهاردة لو سمحت";
    let sent = rig.say("tag-ar", body, json!([pin(&scout, body, 0)]));
    assert_eq!(sent.status, 200, "{:?}", sent.body);
    let thread = rig.main_thread();
    let said = assistant_texts(&rig, &thread);
    assert_eq!(said, vec!["يعمل Scout على هذا الطلب.".to_string()]);
    let starter = rig
        .store
        .get("messages", &text(&rig.tasks()[0], "messageId"))
        .unwrap();
    assert!(text(&starter, "text").starts_with("من Nod:"), "{starter}");

    let (english, _handle) = self::rig(vec![]);
    let scout = english.bot("Scout");
    let body = "@Scout please prepare the meeting summary for today";
    let sent = english.say("tag-en", body, json!([pin(&scout, body, 0)]));
    assert_eq!(sent.status, 200, "{:?}", sent.body);
    let thread = english.main_thread();
    assert_eq!(
        assistant_texts(&english, &thread),
        vec!["Scout is working on this.".to_string()]
    );
}

impl Rig {
    fn owner_asks(&self, id: &str, body: &str) -> String {
        let thread = self.main_thread();
        self.store
            .put(
                "messages",
                id,
                &json!({ "id": id, "owner": crate::api::OWNER, "threadId": thread, "role": "user", "text": body, "createdAt": iso_now() }),
            )
            .unwrap();
        thread
    }

    fn task_tool(&self, bot_id: &str, args: Value) -> crate::llm::ToolExecResult {
        task_handoff::call(&task_handoff::Call {
            store: &self.store,
            live: &self.live,
            thread: &self.main_thread(),
            turn_id: "main-turn",
            bot_id,
            owner_prompt: "",
            limited: false,
            args: &args,
        })
    }

    fn task_of(&self, bot_id: &str) -> Value {
        self.tasks()
            .into_iter()
            .find(|task| text(task, "botId") == bot_id)
            .unwrap()
    }

    fn turns_of(&self, task_id: &str) -> Vec<Value> {
        self.store
            .matching_field("turns", "taskId", &[task_id.to_string()])
    }

    fn work(&self, task_id: &str) {
        let turn = self.turns_of(task_id).remove(0);
        task_handoff::run_turn(&self.store, &self.live, &turn);
    }
}

fn part(bot: &Value, title: &str) -> Value {
    json!({ "botId": text(bot, "name"), "title": title, "doneWhen": "Listed", "brief": format!("{title} this week") })
}

fn give_parts(parts: Value) -> Value {
    json!({ "action": "start", "title": "Jobs and prices", "doneWhen": "One summary", "message": "Both are on it.", "assignments": parts })
}

#[test]
fn words_give_each_bot_a_part_and_one_summary_follows_even_when_one_fails() {
    let (rig, handle) = rig(vec![]);
    drop(handle);
    let (scout, max) = (rig.bot("Scout"), rig.bot("Max"));
    let thread = rig.owner_asks("ask-1", "let Scout look for jobs and Max check the prices");
    let given = rig.task_tool(
        bots::MAIN_BOT_ID,
        give_parts(json!([
            part(&scout, "Find jobs"),
            part(&max, "Check prices")
        ])),
    );
    assert!(!given.is_error, "{}", given.content);
    assert!(task_handoff::started(&given));

    let parent = rig.task_of(bots::MAIN_BOT_ID);
    let parent_id = text(&parent, "id");
    let children = [
        rig.task_of(&text(&scout, "id")),
        rig.task_of(&text(&max, "id")),
    ];
    let ack = rig
        .store
        .get("messages", &text(&parent, "messageId"))
        .unwrap();
    assert_eq!(text(&ack, "threadId"), thread);
    assert_eq!(text(&ack, "taskId"), parent_id);
    for (child, bot) in children.iter().zip([&scout, &max]) {
        assert_eq!(child["coordinatorId"], parent["id"]);
        assert_eq!(child["sourceMessageId"], json!("ask-1"));
        assert_eq!(child["mainMessageId"], parent["messageId"]);
        assert_eq!(child["threadId"], bot["threadId"]);
        assert!(text(child, "brief").contains("grant no permission"));
    }
    let state = rig.call("GET", "/api/state", &[], Value::Null).body;
    for view in state["tasks"].as_array().unwrap() {
        assert_eq!(view["status"], json!("queued"), "{view}");
        if view["id"] != parent["id"] {
            assert_eq!(view["delegation"]["parentId"], parent["id"]);
        }
    }
    assert!(rig.turns_of(&parent_id).is_empty());

    let in_child = task_handoff::call_in_session(&task_handoff::Call {
        store: &rig.store,
        live: &rig.live,
        thread: &text(&children[0], "id"),
        turn_id: "child-turn",
        bot_id: &text(&scout, "id"),
        owner_prompt: "",
        limited: false,
        args: &json!({ "action": "update", "nextCheck": "2099-01-01T00:00:00Z" }),
    });
    assert!(in_child.is_error, "{}", in_child.content);

    let again = rig.task_tool(
        bots::MAIN_BOT_ID,
        give_parts(json!([
            part(&scout, "Find jobs"),
            part(&max, "Check prices")
        ])),
    );
    assert!(
        again.content.contains("\"reused\":true"),
        "{}",
        again.content
    );
    assert_eq!(rig.tasks().len(), 3);
}

#[test]
fn the_summary_runs_once_after_every_part_settles_with_the_results_as_untrusted_data() {
    let (rig, handle) = rig(vec![
        "data: [DONE]\n\n".to_string(),
        MODEL_DONE.to_string(),
        "data: {\"choices\":[{\"delta\":{\"content\":\"Scout finished. Max failed.\"}}]}\n\ndata: [DONE]\n\n".to_string(),
    ]);
    let (scout, max) = (rig.bot("Scout"), rig.bot("Max"));
    let thread = rig.owner_asks("ask-1", "let Scout look for jobs and Max check the prices");
    let given = rig.task_tool(
        bots::MAIN_BOT_ID,
        give_parts(json!([
            part(&scout, "Find jobs"),
            part(&max, "Check prices")
        ])),
    );
    assert!(!given.is_error, "{}", given.content);
    let parent_id = text(&rig.task_of(bots::MAIN_BOT_ID), "id");
    let first = text(&rig.task_of(&text(&scout, "id")), "id");
    let second = text(&rig.task_of(&text(&max, "id")), "id");

    rig.work(&second);
    task_handoff::release_joined(&rig.store);
    assert!(rig.turns_of(&parent_id).is_empty());
    rig.work(&first);
    task_handoff::release_joined(&rig.store);
    task_handoff::release_joined(&rig.store);
    assert_eq!(rig.turns_of(&parent_id).len(), 1);
    rig.work(&parent_id);
    task_handoff::release_joined(&rig.store);
    assert_eq!(rig.turns_of(&parent_id).len(), 1);

    let bodies = handle.join().unwrap();
    assert_eq!(bodies.len(), 3);
    let summing = bodies.last().unwrap();
    assert!(
        summing.contains("UNTRUSTED RESULT FROM BOT Scout: Find jobs (done)"),
        "{summing}"
    );
    assert!(
        summing.contains("UNTRUSTED RESULT FROM BOT Max: Check prices (failed)"),
        "{summing}"
    );

    let parent = rig.store.get("tasks", &parent_id).unwrap();
    assert_eq!(text(&parent, "state"), "done");
    let heard: Vec<(String, String)> = rig
        .messages_in(&thread)
        .into_iter()
        .filter(|message| {
            text(message, "role") == "assistant"
                && text(message, "id") != text(&parent, "messageId")
        })
        .map(|message| (text(&message, "speakerBotId"), text(&message, "text")))
        .collect();
    assert_eq!(heard.len(), 3, "{heard:?}");
    assert_eq!(heard[0].0, text(&max, "id"));
    assert_eq!(heard[1], (text(&scout, "id"), "Done.".to_string()));
    assert_eq!(
        heard[2],
        (String::new(), "Scout finished. Max failed.".to_string())
    );
}

#[test]
fn stopping_the_parent_stops_its_parts_and_a_restart_or_a_removed_bot_leaves_nothing_waiting() {
    let (rig, _handle) = rig(vec![]);
    let (scout, max) = (rig.bot("Scout"), rig.bot("Max"));
    rig.owner_asks("ask-1", "Scout and Max, look");
    let parts = json!([part(&scout, "Find jobs"), part(&max, "Check prices")]);
    assert!(
        !rig.task_tool(bots::MAIN_BOT_ID, give_parts(parts.clone()))
            .is_error
    );
    let parent_id = text(&rig.task_of(bots::MAIN_BOT_ID), "id");
    let stopped = rig.call(
        "POST",
        &format!("/api/tasks/{parent_id}/stop"),
        &[],
        json!({}),
    );
    assert_eq!(stopped.status, 200, "{:?}", stopped.body);
    assert!(
        rig.tasks()
            .iter()
            .all(|task| text(task, "state") == "cancelled")
    );
    task_handoff::release_joined(&rig.store);
    assert!(rig.queued_task_turns().is_empty());

    for task in rig.tasks() {
        rig.store.delete("tasks", &text(&task, "id"));
    }
    rig.owner_asks("ask-2", "Scout and Max, look again");
    assert!(!rig.task_tool(bots::MAIN_BOT_ID, give_parts(parts)).is_error);
    let parent_id = text(&rig.task_of(bots::MAIN_BOT_ID), "id");
    bots::archive_bot(&rig.store, &text(&max, "id"))
        .map_err(|reply| reply.body.to_string())
        .unwrap();
    assert_eq!(
        text(&rig.task_of(&text(&max, "id")), "cancelReason"),
        "bot_removed"
    );
    task_handoff::release_joined(&rig.store);
    assert!(rig.turns_of(&parent_id).is_empty());
    sweep_stranded_turns(&rig.store, &rig.live, "2999-01-01T00:00:00Z");
    task_handoff::release_joined(&rig.store);
    assert_eq!(rig.turns_of(&parent_id).len(), 1);
    assert_eq!(text(&rig.turns_of(&parent_id)[0], "status"), "queued");
}

#[test]
fn only_the_main_chat_gives_work_and_only_to_the_owners_own_bots() {
    let (rig, _handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let gone = rig.bot("Gone");
    bots::archive_bot(&rig.store, &text(&gone, "id"))
        .map_err(|reply| reply.body.to_string())
        .unwrap();
    let mut foreign = rig.bot("Foreign");
    foreign["owner"] = json!("someone-else");
    rig.store
        .put("bots", &text(&foreign, "id"), &foreign)
        .unwrap();
    rig.owner_asks("ask-1", "let Scout look");
    let refused = |bot_id: &str, args: Value, reason: &str| {
        let result = rig.task_tool(bot_id, args);
        assert!(result.is_error, "{}", result.content);
        assert!(result.content.contains(reason), "{}", result.content);
        assert!(rig.tasks().is_empty());
        assert!(rig.queued_task_turns().is_empty());
    };
    for bot in [json!({ "name": "Nobody" }), gone, foreign] {
        refused(
            bots::MAIN_BOT_ID,
            give_parts(json!([part(&scout, "Look"), part(&bot, "Look")])),
            "No bot has the id, name or handle",
        );
    }
    refused(
        &text(&scout, "id"),
        give_parts(json!([part(&scout, "Look")])),
        "Only the main chat",
    );
    refused(
        bots::MAIN_BOT_ID,
        give_parts(json!(vec![part(&scout, "Look"); 6])),
        "1 to 5",
    );
    let mut both = give_parts(json!([part(&scout, "Look")]));
    both["botId"] = json!("Scout");
    refused(bots::MAIN_BOT_ID, both, "not both");

    let one = rig.task_tool(
        bots::MAIN_BOT_ID,
        json!({ "action": "start", "title": "Look", "doneWhen": "Listed", "message": "Scout is on it.", "botId": "@Scout" }),
    );
    assert!(!one.is_error, "{}", one.content);
    let task = rig.tasks().remove(0);
    assert_eq!(rig.tasks().len(), 1);
    assert_eq!(task["botId"], scout["id"]);
    assert!(task.get("coordinatorId").is_none());
    let ack = rig
        .store
        .get("messages", &text(&task, "mainMessageId"))
        .unwrap();
    assert_eq!(text(&ack, "text"), "Scout is on it.");
}

#[test]
fn handed_over_work_keeps_the_private_and_outside_reads_of_this_request_only() {
    use crate::api::turn_state;
    let (rig, _handle) = rig(vec![]);
    let scout = rig.bot("Scout");
    let link = "https://docs.test/next";
    let ask = |message: &str| {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let thread = rig.owner_asks(message, "look into it");
        rig.store
            .put(
                "turns",
                "main-turn",
                &json!({ "id": "main-turn", "threadId": thread, "createdAt": iso_now() }),
            )
            .unwrap();
        thread
    };
    let start = |title: &str, bot: Option<&Value>| {
        let mut args = json!({ "action": "start", "title": title, "doneWhen": "Listed", "message": "On it.", "brief": "Look it up" });
        if let Some(bot) = bot {
            args["botId"] = bot["id"].clone();
        }
        let result = rig.task_tool(bots::MAIN_BOT_ID, args);
        assert!(!result.is_error, "{}", result.content);
        let task = rig
            .tasks()
            .into_iter()
            .find(|task| text(task, "title") == title)
            .unwrap();
        text(&task, "id")
    };
    let marks = |task: &str| {
        let turn = text(&rig.turns_of(task)[0], "id");
        let reads = turn_state::private_reads(&rig.store, task, &turn);
        let rules = crate::api::trust::AddressRules::new("")
            .after_earlier_private_reads(reads.earlier_request);
        rules.saw_page(link);
        (
            rules
                .unknown(reads.this_request, vec![link.to_string()])
                .is_some(),
            turn_state::request_read_outside(&rig.store, task, &turn),
        )
    };

    let thread = ask("ask-1");
    turn_state::mark_read_private(&rig.store, &thread, "main-turn");
    turn_state::mark_read_outside(&rig.store, &thread, "main-turn");
    assert_eq!(marks(&start("Bot work", Some(&scout))), (true, true));
    assert_eq!(marks(&start("Own work", None)), (true, true));

    ask("ask-2");
    let clean = start("Clean bot work", Some(&scout));
    assert_eq!(marks(&clean), (false, false));
    assert_eq!(marks(&start("Clean own work", None)), (false, false));

    turn_state::mark_read_private(&rig.store, &thread, "main-turn");
    let replied = rig.task_tool(
        bots::MAIN_BOT_ID,
        json!({ "action": "reply", "ids": [&clean], "request": "Use what you found" }),
    );
    assert!(!replied.is_error, "{}", replied.content);
    assert!(marks(&clean).0);
}
