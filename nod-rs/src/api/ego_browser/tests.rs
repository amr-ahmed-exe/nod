use super::*;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

const FAKE: &str = r#"
const fs = require('fs');
const path = require('path');
const folder = path.dirname(process.argv[1]);
let script = '';
process.stdin.on('data', (part) => (script += part));
process.stdin.on('end', () => {
  const found = /^const INPUT = "([A-Za-z0-9+\/=]*)";\n/.exec(script);
  const job = JSON.parse(Buffer.from(found[1], 'base64').toString('utf8'));
  const driver = fs.readFileSync(path.join(folder, 'driver'), 'utf8');
  const log = path.join(folder, 'log');
  const seen = { ...job, fixed: script.slice(found[0].length) === driver, args: process.argv.slice(2) };
  fs.appendFileSync(log, JSON.stringify(seen) + '\n');
  const state = JSON.parse(fs.readFileSync(path.join(folder, 'state'), 'utf8'));
  const say = (value) => console.error(`\nNODSTEP ${job.nonce} ${JSON.stringify(value)}\n[1 "space" ready]`);
  const place = { url: state.url, w: state.w, h: state.h, sx: 0, sy: 0 };
  const view = (url) => ({ ok: true, url, page: 'p1', title: 'T', text: state.text, secret: state.secret });
  if (state.owned && !job.resume) return say({ ok: false, code: 'user_control' });
  if (state.hang) {
    setInterval(() => fs.appendFileSync(path.join(folder, 'beat'), '.'), 25);
    return;
  }
  if (job.action === 'open') return say(view(state.redirect || job.url));
  if (job.action === 'describe') return say({ ok: true, page: 'p1', element: state.element, ...place });
  if (job.action === 'screenshot') {
    if (state.secret) return say({ ok: false, code: 'secret' });
    fs.writeFileSync(job.shot, Buffer.from(state.png, 'base64'));
    return say({ ...view(state.url), ...place });
  }
  if (job.expect && (job.expect.url !== state.url || (job.expect.element ?? state.element) !== state.element))
    return say({ ok: false, code: 'changed' });
  say(view(state.url));
});
"#;

const PUBLIC: Ipv4Addr = Ipv4Addr::new(93, 184, 216, 34);
const PRIVATE: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 7);

struct Dns;

impl DnsResolver for Dns {
    fn resolve(&self, host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
        Ok(vec![IpAddr::V4(if host.starts_with("rebind.") {
            PRIVATE
        } else {
            PUBLIC
        })])
    }
}

struct Rig {
    store: Store,
    folder: PathBuf,
    ego: Ego,
    thread: String,
}

fn node() -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|folder| folder.join(name))
        .find(|candidate| candidate.is_file())
}

fn picture(width: u32, height: u32) -> String {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(width, height, image::Rgb([250, 250, 250]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    crate::util::base64_encode(&bytes.into_inner())
}

impl Rig {
    fn new() -> Option<Self> {
        let folder = std::env::temp_dir().join(format!("nod-ego-test-{}", crate::util::uuid()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("fake.js"), FAKE).unwrap();
        std::fs::write(
            folder.join("driver"),
            include_str!("../../../assets/ego-driver.mjs"),
        )
        .unwrap();
        let environment = ["SYSTEMROOT", "TEMP", "TMP", "PATH"]
            .into_iter()
            .filter_map(|name| Some((name.to_string(), std::env::var(name).ok()?)))
            .collect();
        let ego = Ego::new(
            node()?,
            vec![folder.join("fake.js").into_os_string()],
            environment,
        );
        let store = Store::open_in_memory().unwrap();
        store.set_setting(&setting_key(OWNER), &json!({ "enabled": true }));
        let rig = Self {
            store,
            folder,
            ego,
            thread: crate::util::uuid(),
        };
        rig.set(json!({}));
        Some(rig)
    }

    fn set(&self, changes: Value) {
        let mut state = json!({
            "url": "https://example.com/", "w": 2560, "h": 1280, "text": "root\n  button \"Go\" [ref=2]",
            "element": "button [ref=2]\n  text \"Go\"", "secret": false, "png": picture(2560, 1280),
        });
        for (key, value) in changes.as_object().cloned().unwrap_or_default() {
            state[key] = value;
        }
        std::fs::write(self.folder.join("state"), state.to_string()).unwrap();
    }

    fn env(&self) -> Env<'_> {
        Env {
            store: &self.store,
            ego: &self.ego,
            dns: &Dns,
        }
    }

    fn run(
        &self,
        args: Value,
        words: &str,
        owner_started: bool,
        scheduled: bool,
        attachments: &mut Vec<Value>,
    ) -> ToolExecResult {
        let turn = Turn {
            env: self.env(),
            thread: &self.thread,
            owner_words: words,
            owner_started,
            scheduled,
        };
        match step(&turn, &args, attachments) {
            Ok(page) => browser::page_tool_result(page),
            Err(Unread::Answered(result)) => result,
            Err(Unread::Bridge(error)) => browser::bridge_tool_failure(error),
        }
    }

    fn step(&self, args: Value) -> ToolExecResult {
        self.run(args, "use ego lite", true, false, &mut Vec::new())
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.folder.join("log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn pending(&self) -> Vec<Value> {
        self.store
            .all("approvals")
            .into_iter()
            .filter(|row| row["threadId"] == json!(self.thread) && row["status"] == "pending")
            .collect()
    }

    fn approve_last(&self) -> Result<Value, String> {
        let approval = self.pending().pop().expect("a card");
        self.store
            .put(
                "approvals",
                approval["id"].as_str().unwrap(),
                &json!({ "status": "done" }),
            )
            .unwrap();
        run_approved(&self.env(), &approval["action"])
    }

    fn opened(&self) {
        let card = self.step(json!({ "action": "open", "url": "https://example.com/" }));
        assert!(
            card.content.contains("approval_required"),
            "{}",
            card.content
        );
        self.approve_last().unwrap();
    }

    fn done(&self) {
        jobs().remove(&self.thread);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn every_action() -> Vec<&'static str> {
    browser::TOOL_ACTIONS
        .iter()
        .chain(ONLY_ACTIONS)
        .copied()
        .collect()
}

#[test]
fn a_schedule_other_bots_and_a_switched_off_browser_never_reach_it() {
    let Some(rig) = Rig::new() else { return };
    for action in every_action() {
        let args = json!({ "action": action, "url": "https://example.com/", "selector": "@2", "text": "x" });
        for (owner_started, scheduled) in [(false, false), (true, true), (false, true)] {
            let result = rig.run(args.clone(), "", owner_started, scheduled, &mut Vec::new());
            assert!(
                result.is_error && result.content.contains("owner started"),
                "{action}"
            );
        }
    }
    rig.store
        .set_setting(&setting_key(OWNER), &json!({ "enabled": false }));
    for action in every_action() {
        let result = rig.step(json!({ "action": action, "url": "https://example.com/" }));
        assert!(result.content.contains("off or not installed"), "{action}");
    }
    assert!(rig.calls().is_empty() && rig.pending().is_empty());
    rig.done();
}

#[test]
fn actions_outside_the_list_and_private_or_kept_out_addresses_never_reach_it() {
    let Some(rig) = Rig::new() else { return };
    for action in ["cdp", "set_cookie", "fetch", "", "OPEN"] {
        assert!(rig.step(json!({ "action": action })).is_error, "{action}");
    }
    for action in UNSUPPORTED {
        let result =
            rig.step(json!({ "action": action, "script": "1", "path": "a", "selector": "@2" }));
        assert!(result.content.contains("not available"), "{action}");
    }
    rig.store
        .set_setting(&trust::keep_out_key(OWNER), &json!(["bank.example.net"]));
    for address in [
        "http://127.0.0.1:8080/",
        "http://localhost/",
        "http://192.168.1.1/",
        "http://intranet/",
        "https://rebind.example.com/",
        "https://bank.example.net/",
        "file:///C:/Windows/win.ini",
        "javascript:alert(1)",
    ] {
        let result = rig.step(json!({ "action": "open", "url": address }));
        assert!(result.is_error, "{address}: {}", result.content);
    }
    assert!(rig.calls().is_empty() && rig.pending().is_empty());
    rig.done();
}

#[test]
fn the_first_visit_and_every_change_wait_for_a_card_and_text_stays_data() {
    let Some(rig) = Rig::new() else { return };
    let card = rig.step(json!({ "action": "open", "url": "https://example.com/" }));
    assert!(card.content.contains("approval_required") && card.content.contains("example.com"));
    assert!(rig.calls().is_empty());
    let shown = rig.pending()[0]["preview"].as_str().unwrap().to_string();
    assert!(shown.contains("signed-in ego lite") && shown.contains("Site: example.com"));
    assert_eq!(rig.approve_last().unwrap()["ok"], true);
    let again = rig.step(json!({ "action": "open", "url": "https://example.com/next" }));
    assert!(
        again.content.contains("[UNTRUSTED BROWSER CONTENT]"),
        "{}",
        again.content
    );
    let before = rig.calls().len();
    let hostile = "\"; await page.evaluate(() => 1) //\n`${process.exit()}`";
    for action in [
        "click",
        "fill",
        "type",
        "press",
        "select",
        "hover",
        "drag",
        "accept_dialog",
        "dismiss_dialog",
    ] {
        let card = rig.step(json!({
            "action": action, "selector": "@2", "targetSelector": "@3", "text": hostile, "key": "Enter",
        }));
        assert!(
            card.content.contains("approval_required"),
            "{action}: {}",
            card.content
        );
    }
    let since = rig.calls();
    assert!(
        since[before..]
            .iter()
            .all(|call| call["action"] == "describe")
    );
    let filled = rig
        .pending()
        .into_iter()
        .find(|row| row["kind"] == "browser_fill")
        .unwrap();
    assert_eq!(
        run_approved(&rig.env(), &filled["action"]).unwrap()["ok"],
        true
    );
    let calls = rig.calls();
    let act = calls.last().unwrap();
    assert_eq!(
        (&act["action"], &act["text"]),
        (&json!("fill"), &json!(hostile.trim_end()))
    );
    assert!(
        calls
            .iter()
            .all(|call| call["fixed"] == true && call["args"] == json!(["nodejs"]))
    );
    rig.set(json!({ "element": "button [ref=2]\n  text \"Pay now\"" }));
    let refused = run_approved(&rig.env(), &filled["action"]).unwrap_err();
    assert!(refused.contains("changed"), "{refused}");
    rig.done();
}

#[test]
fn a_page_on_a_site_without_a_card_is_not_read_and_secrets_are_removed() {
    let Some(rig) = Rig::new() else { return };
    rig.opened();
    rig.set(json!({ "url": "https://example.com/", "text": "Your verification code is 482913\nCard 4111 1111 1111 1111" }));
    let read = rig.step(json!({ "action": "snapshot" }));
    assert!(
        !read.content.contains("482913") && !read.content.contains("4111"),
        "{}",
        read.content
    );
    rig.set(json!({ "url": "https://other.example.org/private", "text": "their mail" }));
    let away = rig.step(json!({ "action": "snapshot" }));
    assert!(away.content.contains("has not approved") && !away.content.contains("their mail"));
    assert!(
        rig.step(json!({ "action": "click", "selector": "@2" }))
            .is_error
    );
    rig.set(json!({ "url": "http://192.168.0.1/", "text": "router" }));
    assert!(
        !rig.step(json!({ "action": "snapshot" }))
            .content
            .contains("router")
    );
    rig.set(json!({ "secret": true }));
    let mut attachments = Vec::new();
    let shot = rig.run(
        json!({ "action": "screenshot" }),
        "",
        true,
        false,
        &mut attachments,
    );
    assert!(shot.content.contains("did not take") && attachments.is_empty());
    let typed =
        rig.step(json!({ "action": "type", "selector": "@2", "text": "4111 1111 1111 1111" }));
    assert!(typed.is_error, "{}", typed.content);
    rig.done();
}

#[test]
fn the_owner_taking_over_stops_the_job_until_they_say_continue() {
    let Some(rig) = Rig::new() else { return };
    rig.opened();
    rig.set(json!({ "owned": true }));
    assert!(
        rig.step(json!({ "action": "snapshot" }))
            .content
            .contains("owner has control")
    );
    let ran = rig.calls().len();
    for action in ["snapshot", "scroll", "click", "screenshot", "finish"] {
        assert!(
            rig.step(json!({ "action": action, "selector": "@2" }))
                .content
                .contains("owner has control")
        );
    }
    assert_eq!(rig.calls().len(), ran);
    assert!(!rig.calls().iter().any(|call| call["resume"] == true));
    let back = rig.run(
        json!({ "action": "snapshot" }),
        "كمّل من فضلك",
        true,
        false,
        &mut Vec::new(),
    );
    assert!(back.content.contains("[UNTRUSTED"), "{}", back.content);
    assert_eq!(rig.calls().last().unwrap()["resume"], true);
    rig.set(json!({}));
    let handed = rig.step(json!({ "action": "handoff", "text": "Sign in" }));
    assert!(
        handed.content.contains("handed_to_owner"),
        "{}",
        handed.content
    );
    assert!(
        rig.step(json!({ "action": "snapshot" }))
            .content
            .contains("owner has control")
    );
    rig.set(json!({ "owned": true }));
    let click = json!({ "action": "click", "selector": "@2" });
    let card = rig.run(click, "continue", true, false, &mut Vec::new());
    assert!(
        card.content.contains("approval_required"),
        "{}",
        card.content
    );
    rig.done();
}

#[test]
fn an_idle_job_ends_with_its_approved_site_so_the_next_step_asks_again() {
    let Some(rig) = Rig::new() else { return };
    rig.opened();
    let open = json!({ "action": "open", "url": "https://example.com/" });
    assert!(!rig.step(open.clone()).content.contains("approval_required"));
    JOBS.lock().unwrap().get_mut(&rig.thread).unwrap().used =
        SystemTime::now().checked_sub(IDLE_LIMIT);
    assert!(!active(&rig.thread));
    assert!(rig.step(open).content.contains("approval_required"));
    rig.done();
}

#[test]
fn a_click_by_position_needs_a_screenshot_of_the_same_page_and_a_card() {
    let Some(rig) = Rig::new() else { return };
    rig.opened();
    let early = rig.step(json!({ "action": "click_at", "x": 10, "y": 10 }));
    assert!(early.content.contains("screenshot"), "{}", early.content);
    let mut attachments = Vec::new();
    let shot = rig.run(
        json!({ "action": "screenshot" }),
        "",
        true,
        false,
        &mut attachments,
    );
    assert!(!shot.is_error, "{}", shot.content);
    assert!(shot.content.contains("\"width\":1280") && shot.content.contains("\"height\":640"));
    assert!(
        rig.step(json!({ "action": "click_at", "x": 1280, "y": 10 }))
            .is_error
    );
    rig.set(json!({ "url": "https://example.com/moved" }));
    let stale = rig.step(json!({ "action": "click_at", "x": 100, "y": 50 }));
    assert!(stale.content.contains("changed") && rig.pending().is_empty());
    rig.set(json!({}));
    let card = rig.run(
        json!({ "action": "click_at", "x": 100, "y": 50 }),
        "",
        true,
        false,
        &mut attachments,
    );
    assert!(
        card.content.contains("approval_required"),
        "{}",
        card.content
    );
    assert_eq!(attachments.len(), 2);
    assert!(
        rig.pending()[0]["preview"]
            .as_str()
            .unwrap()
            .contains("100, 50 of 1280 x 640 (marked in chat)")
    );
    rig.set(json!({ "url": "https://example.com/moved" }));
    let approval = rig.pending().pop().unwrap();
    assert!(
        run_approved(&rig.env(), &approval["action"])
            .unwrap_err()
            .contains("changed")
    );
    let sent = rig.calls().pop().unwrap();
    assert_eq!(
        (sent["x"].as_f64(), sent["y"].as_f64()),
        (Some(200.0), Some(100.0))
    );
    rig.done();
}

fn beats(folder: &Path) -> usize {
    std::fs::read(folder.join("beat")).map_or(0, |bytes| bytes.len())
}

#[test]
fn stop_kills_the_driver_and_tells_the_script_to_stop() {
    let Some(rig) = Rig::new() else { return };
    rig.opened();
    rig.set(json!({ "hang": true }));
    let began = Instant::now();
    let result = std::thread::scope(|scope| {
        let running = scope.spawn(|| rig.step(json!({ "action": "snapshot" })));
        while beats(&rig.folder) == 0 && began.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(25));
        }
        stop_thread(&rig.thread);
        running.join().unwrap()
    });
    assert!(
        result.content.contains("pressed Stop"),
        "{}",
        result.content
    );
    let after = beats(&rig.folder);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(beats(&rig.folder), after);
    let stop = value_text(rig.calls().last().unwrap(), "stop");
    assert!(Path::new(&stop).exists());
    let _ = std::fs::remove_file(stop);
    rig.done();
}

#[test]
fn only_the_words_that_name_it_load_it_and_only_a_continue_resumes() {
    for words in [
        "open ego lite and search",
        "use Ego-Browser",
        "افتح ايجو لايت",
        "افتح إيجو لايت",
    ] {
        assert!(asked_for(words), "{words}");
    }
    for words in ["open the browser", "my ego is fine", "افتح المتصفح"] {
        assert!(!asked_for(words), "{words}");
    }
    for words in ["continue", "I'm done.", "كمّل", "تم", "go on please"] {
        assert!(resumes(words), "{words}");
    }
    for words in ["what did you find?", "abandoned", "تمام كده"] {
        assert!(!resumes(words), "{words}");
    }
}
