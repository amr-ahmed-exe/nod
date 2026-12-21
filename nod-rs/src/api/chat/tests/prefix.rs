use super::*;

fn requests(handle: std::thread::JoinHandle<Vec<String>>) -> Vec<Value> {
    handle
        .join()
        .unwrap()
        .iter()
        .map(|body| serde_json::from_str(body).unwrap())
        .collect()
}

struct Starter {
    owner_started: bool,
    schedule: bool,
}

fn run_turn(
    store: &Store,
    live: &Live,
    starter: &Starter,
    system: &str,
    history: &[(String, String)],
) {
    let turn = format!("turn-{}", uuid());
    let prompt = history.last().unwrap().1.clone();
    store
        .put(
            "turns",
            &turn,
            &json!({ "id": turn, "threadId": "thread-prefix", "status": "running", "createdAt": iso_now() }),
        )
        .unwrap();
    run_agent_with_tools(
        store,
        live,
        &turn,
        "thread-prefix",
        bots::MAIN_BOT_ID,
        starter.schedule,
        starter.schedule.then_some("schedule-prefix"),
        starter.owner_started,
        starter.owner_started,
        &prompt,
        None,
        None,
        Some(system),
        history,
        |_| {},
    )
    .unwrap();
}

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[test]
fn the_requests_of_a_turn_and_of_the_next_turn_repeat_everything_before_the_new_words() {
    let starters = [
        Starter {
            owner_started: true,
            schedule: false,
        },
        Starter {
            owner_started: false,
            schedule: true,
        },
    ];
    for starter in &starters {
        let (store, live, handle) = scripted_model(vec![
            model_call("memory_find", json!({ "query": "a" })),
            model_call("schedule_list", json!({})),
            MODEL_DONE.to_string(),
            model_call("memory_find", json!({ "query": "b" })),
            MODEL_DONE.to_string(),
        ]);
        let system = bots::build_system_prompt(&store, bots::MAIN_BOT_ID, false);
        let turn = |role: &str, text: &str| (role.to_string(), text.to_string());
        let first = vec![turn("user", "find AI hackathons")];
        run_turn(&store, &live, starter, &system, &first);
        let second = vec![
            turn("user", "find AI hackathons"),
            turn("assistant", "Done."),
            turn("user", "and offers"),
        ];
        run_turn(&store, &live, starter, &system, &second);
        let sent = requests(handle);
        assert_eq!(sent.len(), 5);

        for pair in [&sent[..3], &sent[3..]]
            .iter()
            .flat_map(|turn| turn.windows(2))
        {
            let (a, b) = (
                pair[0]["messages"].as_array().unwrap(),
                pair[1]["messages"].as_array().unwrap(),
            );
            assert_eq!(a[..], b[..a.len()], "rounds of one turn");
        }

        let owner = text_of(&sent[0]["messages"][1]);
        assert!(
            owner.starts_with("find AI hackathons\n\n[CURRENT CONTEXT]"),
            "{owner}"
        );
        assert_eq!(text_of(&sent[3]["messages"][1]), "find AI hackathons");
        assert_eq!(sent[0]["messages"][0], sent[3]["messages"][0]);
        for request in &sent {
            assert_eq!(request["tools"], sent[0]["tools"]);
        }
        let last = text_of(&sent[3]["messages"][3]);
        assert!(
            last.starts_with("and offers\n\n[CURRENT CONTEXT]"),
            "{last}"
        );
        assert!(last.ends_with(crate::llm::LANGUAGE_LINE));
    }
}

fn connect_app(store: &Store, id: &str, slug: &str, name: &str, tool: &str) {
    store
        .put(
            "apps",
            id,
            &json!({ "id": id, "slug": slug, "name": name, "status": "connected",
                "accessPaths": [{ "kind": "mcp" }],
                "toolSchemas": [{ "name": tool, "description": "Works with the service.", "inputSchema": { "type": "object", "properties": {} } }] }),
        )
        .unwrap();
}

#[test]
fn the_tools_of_a_chat_only_grow_when_the_talk_turns_to_an_app_and_stay_when_it_moves_on() {
    let (store, live, handle) = scripted_model(vec![MODEL_DONE.to_string(); 6]);
    connect_app(&store, "app-gmail", "gmail", "Gmail", "search_threads");
    connect_app(
        &store,
        "app-cal",
        "googlecalendar",
        "Google Calendar",
        "list_events",
    );
    let system = bots::build_system_prompt(&store, bots::MAIN_BOT_ID, false);
    let starter = Starter {
        owner_started: true,
        schedule: false,
    };
    let mut history: Vec<(String, String)> = Vec::new();
    for words in [
        "hello",
        "check my email inbox",
        "thanks",
        "what is the weather like",
        "add it to the Google Calendar",
        "bye",
    ] {
        history.push(("user".to_string(), words.to_string()));
        run_turn(&store, &live, &starter, &system, &history);
        history.push(("assistant".to_string(), "Done.".to_string()));
    }
    let lists: Vec<Vec<String>> = requests(handle)
        .iter()
        .map(|request| {
            request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["function"]["name"].as_str().unwrap().to_string())
                .collect()
        })
        .collect();
    assert_eq!(lists.len(), 6);
    let apps = |list: &[String]| -> Vec<String> {
        list.iter()
            .filter(|name| name.starts_with("mcp__"))
            .cloned()
            .collect()
    };
    let mail = "mcp__gmail__search_threads".to_string();
    let calendar = "mcp__googlecalendar__list_events".to_string();
    assert!(apps(&lists[0]).is_empty());
    for list in &lists[1..4] {
        assert_eq!(apps(list), vec![mail.clone()]);
    }
    for list in &lists[4..] {
        assert_eq!(apps(list), vec![mail.clone(), calendar.clone()]);
    }
    let changes = lists.windows(2).filter(|pair| pair[0] != pair[1]).count();
    assert_eq!(changes, 2);
    for pair in lists.windows(2) {
        assert_eq!(pair[0][..], pair[1][..pair[0].len()]);
    }
}

#[test]
fn an_app_tool_already_offered_stays_in_place_and_the_oldest_leave_first_beyond_the_limit() {
    let spec = |n: usize| crate::api::apps::ConnectedMcpToolSpec {
        connection_id: "app".to_string(),
        service: "app".to_string(),
        app_name: "App".to_string(),
        tool_name: format!("tool_{n:02}"),
        description: String::new(),
        input_schema: json!({ "type": "object" }),
    };
    let all: Vec<_> = (0..30).map(spec).collect();
    let kept: Vec<(String, String)> = (5..10)
        .map(|n| ("app".to_string(), format!("tool_{n:02}")))
        .collect();
    let names = |tools: Vec<crate::api::apps::ConnectedMcpToolSpec>| -> Vec<String> {
        tools.into_iter().map(|tool| tool.tool_name).collect()
    };
    let chosen = names(chosen_app_tools(all.clone(), Some("nothing here"), &kept));
    assert_eq!(
        chosen,
        ["tool_05", "tool_06", "tool_07", "tool_08", "tool_09"]
    );
    let crowded: Vec<(String, String)> = (0..12)
        .map(|n| ("app".to_string(), format!("tool_{n:02}")))
        .collect();
    let full = names(chosen_app_tools(all, Some("app"), &crowded));
    assert_eq!(full.len(), MOST_APP_TOOLS);
    assert_eq!(full[0], "tool_00");
}

#[test]
fn a_tool_is_callable_only_after_tool_search_loads_it_and_the_first_request_stays_small() {
    let (store, live, handle) = scripted_model(vec![
        model_call("schedule_list", json!({})),
        model_call("tool_search", json!({ "names": ["schedule_list"] })),
        model_call("schedule_list", json!({})),
        MODEL_DONE.to_string(),
    ]);
    let system = bots::build_system_prompt(&store, bots::MAIN_BOT_ID, false);
    let starter = Starter {
        owner_started: true,
        schedule: false,
    };
    run_turn(
        &store,
        &live,
        &starter,
        &system,
        &[("user".to_string(), "hello".to_string())],
    );
    let sent = requests(handle);
    assert_eq!(sent.len(), 4);
    let names = |request: &Value| -> Vec<String> {
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["function"]["name"].as_str().unwrap().to_string())
            .collect()
    };
    let first = names(&sent[0]);
    assert!(first.contains(&"tool_search".to_string()), "{first:?}");
    assert!(!first.contains(&"schedule_list".to_string()), "{first:?}");
    assert!(!first.contains(&"browser".to_string()), "{first:?}");
    assert_eq!(names(&sent[1]), first);
    assert!(names(&sent[2]).contains(&"schedule_list".to_string()));
    let size = sent[0]["tools"].to_string().len();
    assert!(
        size < 16_000,
        "{size} characters of tools on the first request"
    );
    let refused = text_of(
        &sent[1]["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone(),
    );
    assert!(refused.contains("is not loaded yet"), "{refused}");
    let ran = text_of(
        &sent[3]["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone(),
    );
    assert!(!ran.contains("is not loaded yet"), "{ran}");
    let kept = crate::api::tool_search::kept(&store, "thread-prefix");
    assert_eq!(kept, ["schedule_list"]);
}
