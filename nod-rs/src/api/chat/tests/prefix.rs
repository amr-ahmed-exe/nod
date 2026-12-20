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
