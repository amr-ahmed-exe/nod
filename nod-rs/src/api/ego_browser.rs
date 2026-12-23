use super::browser::{self, Unread, tool_failure, value_text};
use super::chrome_redact::{mentions_code, screen, screen_control, screen_page, sign_in_address};
use super::chrome_tool;
use super::locale::Lang;
use super::trust::{self, Gate};
use super::{Ctx, OWNER, Reply};
use crate::db::Store;
use crate::llm::{ToolExecResult, ToolSpec};
use crate::runtime::ego::{Ego, Failure};
use crate::runtime::outbound::{DnsResolver, SystemDnsResolver};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

const PATH: &str = "/api/ego-browser";
pub const CHOICE: &str = "ego";
pub const ONLY_ACTIONS: &[&str] = &["click_at", "finish"];
const UNSUPPORTED: &[&str] = &[
    "evaluate", "download", "upload", "check", "uncheck", "back", "forward",
];
const PICTURE_WIDTH: u32 = 1280;
const STEP_LIMIT: Duration = Duration::from_secs(60);
const IDLE_LIMIT: Duration = Duration::from_secs(60 * 60);
const ELEMENT_CHARS: usize = 300;
const TITLE_CHARS: usize = 120;
const PICTURE_BYTES: u64 = 16 * 1024 * 1024;
const NOT_ON: &str = "The owner's ego lite browser is off or not installed. The owner can turn it on in Settings, Computer use, in the desktop app on Windows.";
const HELD: &str = "The owner has control of the ego lite window, so Nod stopped and did nothing. Tell the owner in one line and end the turn. Nod continues only after they say continue.";
const OPEN_FIRST: &str =
    "There is no open ego lite page for this job. Call open with a public address first.";
const CHANGED: &str = "The page changed since Nod looked at it, so nothing was done. Read the page again, then ask again.";
const SECRET: &str = "This control or page has a password, code or card field. Nod does not use or photograph it. Hand the step to the owner with handoff.";
const NO_PICTURE: &str = "This page shows a password, code or card, so Nod did not take or keep a picture of it. Use snapshot to read it.";
const JOB_GONE: &str = "Nod restarted or the job ended since you were asked, so nothing was done. Open the page again and ask again.";

#[derive(Clone)]
struct Shot {
    place: Value,
    width: u32,
    height: u32,
    png: Arc<Vec<u8>>,
}

#[derive(Default)]
struct Job {
    space: String,
    page: String,
    sites: HashSet<String>,
    held: bool,
    shot: Option<Shot>,
    running: Vec<Arc<AtomicBool>>,
    used: Option<SystemTime>,
}

static JOBS: LazyLock<Mutex<HashMap<String, Job>>> = LazyLock::new(Mutex::default);

fn jobs() -> MutexGuard<'static, HashMap<String, Job>> {
    let mut all = JOBS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    all.retain(|_, job| {
        !job.running.is_empty()
            || job
                .used
                .and_then(|used| used.elapsed().ok())
                .is_some_and(|idle| idle < IDLE_LIMIT)
    });
    all
}

fn with_job<T>(thread: &str, apply: impl FnOnce(&mut Job) -> T) -> T {
    let mut all = jobs();
    let job = all.entry(thread.to_string()).or_insert_with(|| Job {
        space: format!("Nod {}", &crate::util::uuid()[..8]),
        page: "p1".to_string(),
        ..Job::default()
    });
    job.used = Some(SystemTime::now());
    apply(job)
}

pub fn active(thread: &str) -> bool {
    jobs().contains_key(thread)
}

pub fn stop_thread(thread: &str) {
    if let Some(job) = jobs().get(thread) {
        for flag in &job.running {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

fn stop_all() {
    for job in jobs().values() {
        for flag in &job.running {
            flag.store(true, Ordering::SeqCst);
        }
    }
    jobs().clear();
}

pub fn chosen(args: &Value) -> bool {
    args["browser"] == json!(CHOICE)
}

fn setting_key(owner: &str) -> String {
    format!("ego_browser:{owner}")
}

fn enabled(store: &Store) -> bool {
    store
        .setting(&setting_key(OWNER))
        .and_then(|saved| saved.get("enabled").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn supported() -> bool {
    cfg!(all(windows, feature = "desktop")) && crate::runtime::mode::server_runtime().is_none()
}

fn installed() -> Option<Ego> {
    supported().then(Ego::installed).flatten()
}

pub fn offered(store: &Store, owner_started: bool) -> bool {
    owner_started && enabled(store) && installed().is_some()
}

pub fn asked_for(owner_words: &str) -> bool {
    let words = owner_words.to_lowercase();
    [Lang::English, Lang::Arabic].into_iter().any(|lang| {
        lang.say("ego.words", &[])
            .split('|')
            .any(|word| words.contains(word))
    })
}

fn resumes(owner_words: &str) -> bool {
    let plain: String = owner_words
        .to_lowercase()
        .chars()
        .filter(|character| !('\u{64b}'..='\u{652}').contains(character))
        .map(|character| {
            if character.is_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect();
    let spaced = format!(
        " {} ",
        plain.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    [Lang::English, Lang::Arabic].into_iter().any(|lang| {
        lang.say("ego.continue", &[])
            .split('|')
            .any(|word| spaced.contains(&format!(" {word} ")))
    })
}

pub struct Env<'a> {
    pub store: &'a Store,
    pub ego: &'a Ego,
    pub dns: &'a dyn DnsResolver,
}

pub struct Turn<'a> {
    pub env: Env<'a>,
    pub thread: &'a str,
    pub owner_words: &'a str,
    pub owner_started: bool,
    pub scheduled: bool,
}

#[derive(Debug)]
enum Missed {
    Refused(String),
    Uncertain(String),
}

impl Missed {
    fn into_result(self) -> ToolExecResult {
        match self {
            Missed::Refused(error) => tool_failure(error),
            Missed::Uncertain(error) => ToolExecResult {
                content:
                    json!({ "ok": false, "uncertain": true, "retryable": false, "error": error })
                        .to_string(),
                is_error: true,
            },
        }
    }
}

fn take_over(thread: &str) -> Missed {
    with_job(thread, |job| job.held = true);
    Missed::Refused(HELD.to_string())
}

fn drive(env: &Env, thread: &str, mut fields: Value, resume: bool) -> Result<Value, Missed> {
    let action = value_text(&fields, "action");
    let flag = Arc::new(AtomicBool::new(false));
    with_job(thread, |job| {
        fields["space"] = json!(job.space);
        fields["page"] = json!(job.page);
        job.running.push(Arc::clone(&flag));
    });
    fields["resume"] = json!(resume);
    let ran = env
        .ego
        .run(fields, STEP_LIMIT, &|| flag.load(Ordering::SeqCst));
    if let Some(job) = jobs().get_mut(thread) {
        job.running.retain(|known| !Arc::ptr_eq(known, &flag));
    }
    let changes = trust::BROWSER_MUTATING_ACTIONS.contains(&action.as_str())
        || matches!(action.as_str(), "click_at" | "open");
    let unsure = |text: String| {
        if changes {
            Missed::Uncertain(format!("{text} The step may have run."))
        } else {
            Missed::Refused(text)
        }
    };
    let found = match ran {
        Ok(found) => found,
        Err(Failure::UserControl) => return Err(take_over(thread)),
        Err(Failure::Stopped) => return Err(unsure("The owner pressed Stop.".to_string())),
        Err(Failure::TimedOut) => {
            return Err(unsure(format!(
                "ego lite did not finish within {} seconds.",
                STEP_LIMIT.as_secs()
            )));
        }
        Err(Failure::Failed(error)) => return Err(unsure(error)),
    };
    if found["ok"] == json!(true) {
        if let Some(job) = jobs().get_mut(thread) {
            job.held = false;
            if let Some(page) = found["page"].as_str() {
                job.page = page.to_string();
            }
        }
        return Ok(found);
    }
    let said = screen(&value_text(&found, "error"));
    Err(match value_text(&found, "code").as_str() {
        "user_control" => take_over(thread),
        "changed" => Missed::Refused(CHANGED.to_string()),
        "secret" => Missed::Refused(SECRET.to_string()),
        "no_space" | "no_page" => Missed::Refused(OPEN_FIRST.to_string()),
        "dialog" => Missed::Refused(format!(
            "A page dialog is open: {said}. Use accept_dialog or dismiss_dialog."
        )),
        "stopped" => unsure("The owner pressed Stop.".to_string()),
        _ if found["uncertain"] == json!(true) => {
            Missed::Uncertain(format!("ego lite failed: {said} The step may have run."))
        }
        _ => Missed::Refused(format!("ego lite failed: {said}")),
    })
}

fn site_of(address: &url::Url) -> String {
    let host = address.host_str().unwrap_or_default().to_ascii_lowercase();
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

fn approved(thread: &str, site: &str) -> bool {
    jobs()
        .get(thread)
        .is_some_and(|job| job.sites.contains(site))
}

fn allowed_page(env: &Env, thread: &str, raw: &str) -> Result<url::Url, String> {
    let address = chrome_tool::checked_address(env.store, env.dns, raw)?;
    let site = site_of(&address);
    if !approved(thread, &site) {
        return Err(format!(
            "The page is now on {site}, which the owner has not approved for this job, so Nod did not read it. Call open with that address; the owner gets a card."
        ));
    }
    Ok(address)
}

fn shown_text(found: &Value, address: &url::Url) -> String {
    let text = value_text(found, "text");
    let hint =
        found["secret"] == json!(true) || sign_in_address(address.as_str()) || mentions_code(&text);
    let mut shown = screen_page(&text, hint);
    if let Some(dialog) = found["dialog"].as_str() {
        shown = format!("A page dialog is open: {}", screen(dialog));
    }
    shown
}

fn landed(env: &Env, thread: &str, found: &Value) -> Result<Value, ToolExecResult> {
    let raw = value_text(found, "url");
    let address = allowed_page(env, thread, &raw).map_err(|note| ToolExecResult {
        content: json!({ "ok": false, "url": screen(&raw), "note": note }).to_string(),
        is_error: false,
    })?;
    let title: String = screen(&value_text(found, "title"))
        .chars()
        .take(TITLE_CHARS)
        .collect();
    let mut text = shown_text(found, &address);
    if !title.is_empty() && !text.is_empty() {
        text = format!("Title: {title}\n{text}");
    }
    Ok(json!({ "ok": true, "url": screen(address.as_str()), "text": text }))
}

fn element_line(element: &str) -> String {
    let flat = element.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    screen_control(&browser::page_words(&flat), mentions_code(&flat))
        .chars()
        .take(ELEMENT_CHARS)
        .collect()
}

fn ask(env: &Env, thread: &str, action: &str, input: Value, seen: Value) -> ToolExecResult {
    browser::request_browser_approval(env.store, thread, action, input, seen)
}

fn open_card(env: &Env, thread: &str, address: &url::Url) -> ToolExecResult {
    let space = with_job(thread, |job| job.space.clone());
    let input = json!({
        "action": "open",
        "browser": CHOICE,
        "url": address.as_str(),
        "site": site_of(address),
        "space": space,
    });
    ask(env, thread, "open", input, Value::Null)
}

pub fn request_open(store: &Store, thread: &str, url: &str) -> ToolExecResult {
    let Some(ego) = installed().filter(|_| enabled(store)) else {
        return tool_failure(NOT_ON);
    };
    let env = Env {
        store,
        ego: &ego,
        dns: &SystemDnsResolver,
    };
    match chrome_tool::checked_address(store, env.dns, url) {
        Ok(address) => open_card(&env, thread, &address),
        Err(error) => tool_failure(error),
    }
}

fn point(args: &Value, key: &str, side: u32) -> Result<f64, String> {
    args.get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0 && *value < f64::from(side))
        .ok_or_else(|| {
            format!(
                "click_at needs x and y in picture pixels; {key} must be from 0 to below {side}."
            )
        })
}

fn describe(env: &Env, thread: &str, input: &Value, resume: bool) -> Result<Value, Missed> {
    let mut fields = json!({ "action": "describe" });
    for key in ["selector", "targetSelector"] {
        if let Some(value) = input[key].as_str() {
            fields[key] = json!(value);
        }
    }
    drive(env, thread, fields, resume)
}

fn same_place(shot: &Value, found: &Value) -> bool {
    ["url", "w", "h", "sx", "sy"]
        .iter()
        .all(|key| shot[*key] == found[*key])
}

fn marked(png: &[u8], x: f64, y: f64) -> Result<Vec<u8>, String> {
    let mut picture = image::load_from_memory(png)
        .map_err(|error| format!("The screenshot could not be read: {error}"))?
        .to_rgb8();
    let (width, height) = picture.dimensions();
    let (center_x, center_y) = (x.round() as i64, y.round() as i64);
    for dy in -24_i64..=24 {
        for dx in -24_i64..=24 {
            let distance = ((dx * dx + dy * dy) as f64).sqrt();
            let ring = (13.0..=17.0).contains(&distance);
            let cross = (dx.abs() <= 1 || dy.abs() <= 1) && (5.0..=24.0).contains(&distance);
            if !ring && !cross {
                continue;
            }
            let (at_x, at_y) = (center_x + dx, center_y + dy);
            if at_x >= 0 && at_y >= 0 && at_x < i64::from(width) && at_y < i64::from(height) {
                picture.put_pixel(at_x as u32, at_y as u32, image::Rgb([230, 20, 60]));
            }
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|error| format!("The screenshot could not be marked: {error}"))?;
    Ok(bytes.into_inner())
}

fn click_at(
    env: &Env,
    thread: &str,
    args: &Value,
    resume: bool,
    attachments: &mut Vec<Value>,
) -> Result<ToolExecResult, Missed> {
    let Some(shot) = jobs().get(thread).and_then(|job| job.shot.clone()) else {
        return Err(Missed::Refused(
            "Take a screenshot in this job before click_at.".to_string(),
        ));
    };
    let x = point(args, "x", shot.width).map_err(Missed::Refused)?;
    let y = point(args, "y", shot.height).map_err(Missed::Refused)?;
    let found = describe(env, thread, &json!({}), resume)?;
    if !same_place(&shot.place, &found) {
        return Err(Missed::Refused(CHANGED.to_string()));
    }
    let address = allowed_page(env, thread, &value_text(&found, "url")).map_err(Missed::Refused)?;
    let css = shot.place["w"].as_f64().unwrap_or_default() / f64::from(shot.width);
    let picture = marked(&shot.png, x, y)
        .and_then(|bytes| browser::save_screenshot(env.store, thread, &bytes, "ego-click"))
        .map_err(Missed::Refused)?;
    attachments.push(picture);
    let input = json!({
        "action": "click_at",
        "browser": CHOICE,
        "x": (x * css).round(),
        "y": (y * css).round(),
        "picture": format!("{x:.0}, {y:.0} of {} x {} (marked in chat)", shot.width, shot.height),
        "expectUrl": address.as_str(),
        "expect": shot.place,
        "site": site_of(&address),
        "space": with_job(thread, |job| job.space.clone()),
    });
    Ok(ask(env, thread, "click_at", input, Value::Null))
}

fn change(env: &Env, thread: &str, input: Value, resume: bool) -> Result<ToolExecResult, Missed> {
    if !active(thread) {
        return Err(Missed::Refused(OPEN_FIRST.to_string()));
    }
    let action = value_text(&input, "action");
    let found = describe(env, thread, &input, resume)?;
    let address = allowed_page(env, thread, &value_text(&found, "url")).map_err(Missed::Refused)?;
    if found["dialog"].is_string() && !action.ends_with("_dialog") {
        return Err(Missed::Refused(
            "A page dialog is open. Use accept_dialog or dismiss_dialog.".to_string(),
        ));
    }
    let mut input = input;
    let mut expect = json!({ "url": found["url"] });
    let mut seen = Map::new();
    for key in ["element", "target"] {
        if let Some(element) = found[key].as_str() {
            expect[key] = json!(element);
            seen.insert(key.to_string(), json!(element_line(element)));
        }
    }
    if let Some(dialog) = found["dialog"].as_str() {
        seen.insert("dialog".to_string(), json!(screen(dialog)));
    }
    input["browser"] = json!(CHOICE);
    input["expect"] = expect;
    input["expectUrl"] = json!(address.as_str());
    input["site"] = json!(site_of(&address));
    input["space"] = json!(with_job(thread, |job| job.space.clone()));
    Ok(ask(env, thread, &action, input, Value::Object(seen)))
}

fn screenshot(
    env: &Env,
    thread: &str,
    resume: bool,
    attachments: &mut Vec<Value>,
) -> Result<ToolExecResult, Missed> {
    let path = std::env::temp_dir().join(format!("nod-ego-shot-{}.png", crate::util::uuid()));
    let taken = drive(
        env,
        thread,
        json!({ "action": "screenshot", "shot": path.display().to_string() }),
        resume,
    );
    let kept = taken.and_then(|found| {
        let address =
            allowed_page(env, thread, &value_text(&found, "url")).map_err(Missed::Refused)?;
        let text = value_text(&found, "text");
        let removed = |value: &str| value.matches("[removed]").count();
        if sign_in_address(address.as_str())
            || removed(&screen_page(&text, mentions_code(&text))) > removed(&text)
        {
            return Err(Missed::Refused(NO_PICTURE.to_string()));
        }
        let picture = read_picture(&path).map_err(Missed::Refused)?;
        Ok((found, address, picture))
    });
    let _ = std::fs::remove_file(&path);
    let (found, address, (png, width, height)) = kept.map_err(|missed| match missed {
        Missed::Refused(error) if error == SECRET => Missed::Refused(NO_PICTURE.to_string()),
        other => other,
    })?;
    let artifact =
        browser::save_screenshot(env.store, thread, &png, "ego").map_err(Missed::Refused)?;
    attachments.push(artifact.clone());
    let place = json!({
        "url": found["url"], "w": found["w"], "h": found["h"], "sx": found["sx"], "sy": found["sy"],
    });
    with_job(thread, |job| {
        job.shot = Some(Shot {
            place,
            width,
            height,
            png: Arc::new(png),
        });
    });
    Ok(ToolExecResult {
        content: json!({
            "ok": true,
            "url": screen(address.as_str()),
            "attachment": artifact,
            "picture": { "width": width, "height": height },
            "note": "To click a position, call click_at with x and y in these picture pixels.",
        })
        .to_string(),
        is_error: false,
    })
}

fn read_picture(path: &std::path::Path) -> Result<(Vec<u8>, u32, u32), String> {
    let failed =
        |error: &dyn std::fmt::Display| format!("The screenshot could not be read: {error}");
    let size = std::fs::metadata(path)
        .map_err(|error| failed(&error))?
        .len();
    if size > PICTURE_BYTES {
        return Err("The screenshot was too large.".to_string());
    }
    let mut picture = image::open(path).map_err(|error| failed(&error))?;
    if picture.width() > PICTURE_WIDTH {
        picture = picture.resize(
            PICTURE_WIDTH,
            u32::MAX,
            image::imageops::FilterType::Triangle,
        );
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .to_rgb8()
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|error| failed(&error))?;
    Ok((bytes.into_inner(), picture.width(), picture.height()))
}

fn answered(result: ToolExecResult) -> Result<Value, Unread> {
    Err(Unread::Answered(result))
}

fn refused(error: impl Into<String>) -> Result<Value, Unread> {
    answered(tool_failure(error))
}

fn finished(outcome: Result<ToolExecResult, Missed>) -> Result<Value, Unread> {
    answered(outcome.unwrap_or_else(Missed::into_result))
}

pub(super) fn step(
    turn: &Turn,
    args: &Value,
    attachments: &mut Vec<Value>,
) -> Result<Value, Unread> {
    let action = value_text(args, "action");
    let action = action.as_str();
    if !browser::TOOL_ACTIONS.contains(&action) && !ONLY_ACTIONS.contains(&action) {
        return refused("Your ego lite browser does not support that action.");
    }
    let env = &turn.env;
    let thread = turn.thread;
    let address = (action == "open")
        .then(|| chrome_tool::checked_address(env.store, env.dns, &value_text(args, "url")));
    let site_approved =
        matches!(&address, Some(Ok(address)) if approved(thread, &site_of(address)));
    let gate = trust::ego_step_gate(turn.owner_started, turn.scheduled, action, site_approved);
    if let Gate::Refuse(reason) = &gate {
        return refused(reason.clone());
    }
    if !enabled(env.store) {
        return refused(NOT_ON);
    }
    if UNSUPPORTED.contains(&action) {
        return refused(format!(
            "{action} is not available in your ego lite browser."
        ));
    }
    let resume = resumes(turn.owner_words);
    if jobs().get(thread).is_some_and(|job| job.held) && !resume {
        return refused(HELD);
    }
    if action == "click_at" {
        return finished(click_at(env, thread, args, resume, attachments));
    }
    if action == "finish" {
        if !active(thread) {
            return refused(OPEN_FIRST);
        }
        let keep = args["keep"] == json!(true);
        return match drive(
            env,
            thread,
            json!({ "action": "finish", "keep": keep }),
            resume,
        ) {
            Ok(_) => {
                jobs().remove(thread);
                answered(ToolExecResult {
                    content: json!({ "ok": true, "finished": true, "kept": keep }).to_string(),
                    is_error: false,
                })
            }
            Err(missed) => answered(missed.into_result()),
        };
    }
    if action == "handoff" {
        let told: String = screen(&value_text(args, "text"))
            .chars()
            .take(ELEMENT_CHARS)
            .collect();
        return finished(drive(env, thread, json!({ "action": "handoff" }), resume).map(|_| {
            with_job(thread, |job| job.held = true);
            ToolExecResult {
                content: json!({
                    "ok": true,
                    "status": "handed_to_owner",
                    "note": format!("The owner now has the ego lite window. Tell them: {told} Then end the turn. Nod continues only after they say continue."),
                })
                .to_string(),
                is_error: false,
            }
        }));
    }
    if action == "screenshot" {
        if !active(thread) {
            return refused(OPEN_FIRST);
        }
        return finished(screenshot(env, thread, resume, attachments));
    }
    let input = match browser::browser_input(args, action) {
        Ok(input) => input,
        Err(error) => return refused(error),
    };
    if ["fill", "type"].contains(&action)
        && super::memory::personal_secret(input["text"].as_str().unwrap_or_default())
    {
        return refused("Nod does not type passwords, codes or card numbers.");
    }
    if let Some(reason) = browser::deny_reason(env.store, action, &input) {
        return refused(reason);
    }
    if let Some(address) = address {
        let address = match address {
            Ok(address) => address,
            Err(error) => return refused(error),
        };
        if gate == Gate::Ask {
            return answered(open_card(env, thread, &address));
        }
        return match drive(
            env,
            thread,
            json!({ "action": "open", "url": address.as_str() }),
            resume,
        ) {
            Ok(found) => landed(env, thread, &found).or_else(answered),
            Err(missed) => answered(missed.into_result()),
        };
    }
    if gate == Gate::Ask {
        return finished(change(env, thread, input, resume));
    }
    if !active(thread) {
        return refused(OPEN_FIRST);
    }
    let mut fields = input.clone();
    if action == "wait"
        && ["text", "url", "load"]
            .iter()
            .all(|key| input.get(key).is_none())
    {
        std::thread::sleep(browser::pause_length(&input).unwrap_or_default());
        fields = json!({ "action": "snapshot" });
    }
    if action == "scroll" && fields.get("amount").is_none() {
        fields["amount"] = json!(600);
    }
    match drive(env, thread, fields, resume) {
        Ok(found) if action == "tab_list" => {
            let tabs: Vec<Value> = found["tabs"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|tab| {
                    let url = value_text(tab, "url");
                    let readable = chrome_tool::checked_address(env.store, env.dns, &url)
                        .is_ok_and(|address| approved(thread, &site_of(&address)));
                    json!({
                        "tabId": tab["tabId"],
                        "url": screen(&url),
                        "title": readable.then(|| screen(&value_text(tab, "title"))),
                    })
                })
                .collect();
            answered(ToolExecResult {
                content: format!("[UNTRUSTED BROWSER CONTENT]\n{}", json!({ "tabs": tabs })),
                is_error: false,
            })
        }
        Ok(found) => landed(env, thread, &found).or_else(answered),
        Err(missed) => answered(missed.into_result()),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn step_in_chat(
    store: &Store,
    thread: &str,
    args: &Value,
    owner_words: &str,
    owner_started: bool,
    scheduled: bool,
    attachments: &mut Vec<Value>,
) -> Result<Value, Unread> {
    let Some(ego) = installed() else {
        return refused(NOT_ON);
    };
    step(
        &Turn {
            env: Env {
                store,
                ego: &ego,
                dns: &SystemDnsResolver,
            },
            thread,
            owner_words,
            owner_started,
            scheduled,
        },
        args,
        attachments,
    )
}

pub(super) fn execute_approved(store: &Store, action: &Value) -> Result<Value, String> {
    let Some(ego) = installed() else {
        return Err(NOT_ON.to_string());
    };
    run_approved(
        &Env {
            store,
            ego: &ego,
            dns: &SystemDnsResolver,
        },
        action,
    )
}

fn run_approved(env: &Env, action: &Value) -> Result<Value, String> {
    let thread = value_text(action, "threadId");
    let input = &action["input"];
    let name = value_text(input, "action");
    if thread.is_empty() || name.is_empty() {
        return Err("The approval is missing the browser step.".to_string());
    }
    if !enabled(env.store) {
        return Err(NOT_ON.to_string());
    }
    let space = value_text(input, "space");
    if name == "open" {
        with_job(&thread, |job| job.space = space.clone());
    } else if !jobs().get(&thread).is_some_and(|job| job.space == space) {
        return Err(JOB_GONE.to_string());
    }
    if jobs().get(&thread).is_some_and(|job| job.held) {
        return Err(HELD.to_string());
    }
    let mut fields = json!({ "action": name });
    for key in [
        "url",
        "selector",
        "targetSelector",
        "text",
        "key",
        "x",
        "y",
        "expect",
    ] {
        if let Some(value) = input.get(key) {
            fields[key] = value.clone();
        }
    }
    if name == "open" {
        let address = chrome_tool::checked_address(env.store, env.dns, &value_text(input, "url"))?;
        fields["url"] = json!(address.as_str());
        with_job(&thread, |job| job.sites.insert(site_of(&address)));
    }
    let outcome = drive(env, &thread, fields, false);
    if let Some(job) = jobs().get_mut(&thread) {
        job.shot = None;
    }
    match outcome {
        Ok(found) => {
            let raw = value_text(&found, "url");
            let mut body = json!({ "ok": true, "url": screen(&raw) });
            if let Err(note) = allowed_page(env, &thread, &raw) {
                body["note"] = json!(note);
            }
            Ok(body)
        }
        Err(Missed::Uncertain(error)) => {
            Ok(json!({ "ok": false, "uncertain": true, "error": error }))
        }
        Err(Missed::Refused(error)) => Err(error),
    }
}

pub fn augment(tools: &mut [ToolSpec]) {
    for tool in tools {
        let guide = match tool.name.as_str() {
            "browser" => {
                "\n\nThe owner asked for their own ego lite browser, which has their sign-ins: pass browser \"ego\" on every step of this request. Start with open {url}; the first visit to each site shows the owner a card. Then snapshot, scroll, reload, tab_list, tab_switch, wait and screenshot are free, and click, fill, type, press, select, hover and drag show a card. After a screenshot, click_at {x, y} in picture pixels clicks a position, with a card. evaluate, download, upload, check, uncheck, back and forward are not available there. For a login, CAPTCHA or code use handoff {text}. If the owner takes control, stop and tell them; continue only after they say continue. When done call finish, with keep true only if the owner should see the result page."
            }
            "browser_run" => {
                "\n\nThe owner asked for their ego lite browser: pass browser \"ego\" to run these steps there."
            }
            _ => continue,
        };
        tool.description.push_str(guide);
        let Some(properties) = tool
            .parameters
            .get_mut("properties")
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        properties.insert(
            "browser".to_string(),
            json!({ "type": "string", "enum": ["nod", CHOICE] }),
        );
        if tool.name != "browser" {
            continue;
        }
        properties.insert("x".to_string(), json!({ "type": "number", "minimum": 0 }));
        properties.insert("y".to_string(), json!({ "type": "number", "minimum": 0 }));
        properties.insert("keep".to_string(), json!({ "type": "boolean" }));
        if let Some(actions) = properties
            .get_mut("action")
            .and_then(|action| action.get_mut("enum"))
            .and_then(Value::as_array_mut)
        {
            actions.extend(ONLY_ACTIONS.iter().map(|action| json!(action)));
        }
    }
}

fn status(store: &Store) -> Value {
    let found = installed();
    json!({
        "available": found.is_some(),
        "enabled": enabled(store),
        "path": found.map(|ego| ego.program().display().to_string()),
    })
}

pub fn handle(ctx: &Ctx) -> Option<Reply> {
    if ctx.path != PATH {
        return None;
    }
    match ctx.method {
        "GET" => Some(Reply::ok(status(ctx.store))),
        "PATCH" => Some(match ctx.body.get("enabled").and_then(Value::as_bool) {
            None => Reply::error(400, "Choose on or off."),
            Some(on) if on && installed().is_none() => Reply::error(
                409,
                "ego lite was not found. It can be used only from the Nod desktop app on Windows.",
            ),
            Some(on) => {
                let mut saved = Map::new();
                saved.insert("enabled".to_string(), json!(on));
                ctx.store
                    .set_setting(&setting_key(ctx.owner), &Value::Object(saved));
                if !on {
                    stop_all();
                }
                ctx.refresh();
                Reply::ok(status(ctx.store))
            }
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
