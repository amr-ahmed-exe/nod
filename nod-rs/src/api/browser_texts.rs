use super::locale::Lang;
use serde_json::{Value, json};

pub const RETURN_NOTE: &str = "[Note from Nod, not from the owner] The owner returned control of the private browser to you. Take a snapshot of the current page and check whether the step they did by hand is finished. Continue the earlier request from there. Do not assume it worked, and never ask for a password or a code in chat.";

pub fn sign_in_title(lang: Lang) -> String {
    lang.say("browser.sign_in.title", &[])
}

pub fn sign_in_site(lang: Lang) -> String {
    lang.say("browser.sign_in.site", &[])
}

pub fn sign_in_login(lang: Lang) -> String {
    lang.say("browser.sign_in.login", &[])
}

pub fn sign_in_step_label(lang: Lang) -> String {
    lang.say("browser.sign_in.step", &[])
}

pub fn sign_in_checks_label(lang: Lang) -> String {
    lang.say("browser.sign_in.checks", &[])
}

pub fn sign_in_checks(lang: Lang, host: &str) -> String {
    lang.say("browser.sign_in.checks_value", &[("host", host)])
}

pub fn sign_in_submits(lang: Lang) -> String {
    lang.say("browser.sign_in.submits", &[])
}

pub fn yes_no(lang: Lang, yes: bool) -> String {
    if yes {
        lang.say("browser.yes", &[])
    } else {
        lang.say("browser.no", &[])
    }
}

pub fn sign_in_step(lang: Lang, kind: &str, with_username: bool) -> String {
    let key = match kind {
        "identifier" => "browser.sign_in.step_username",
        "otp" => "browser.sign_in.step_code",
        _ if with_username => "browser.sign_in.step_password_user",
        _ => "browser.sign_in.step_password",
    };
    lang.say(key, &[])
}

pub fn sign_in_summary(lang: Lang, host: &str, label: &str) -> String {
    lang.say(
        "browser.sign_in.summary",
        &[("host", host), ("label", label)],
    )
}

pub fn not_typed(lang: Lang, reason_key: &str, args: &[(&str, &str)]) -> String {
    format!(
        "{} {}",
        lang.say(reason_key, args),
        lang.say("browser.sign_in.nothing_typed", &[])
    )
}

pub fn upload_title(lang: Lang) -> String {
    lang.say("browser.file.upload_title", &[])
}

pub fn download_title(lang: Lang) -> String {
    lang.say("browser.file.download_title", &[])
}

pub fn open_page(lang: Lang) -> String {
    lang.say("browser.file.open_page", &[])
}

pub fn upload_summary(lang: Lang, page: &str) -> String {
    lang.say("browser.file.upload_summary", &[("page", page)])
}

pub fn download_summary(lang: Lang, page: &str) -> String {
    lang.say("browser.file.download_summary", &[("page", page)])
}

pub fn file_changed(lang: Lang) -> String {
    lang.say("browser.file.changed", &[])
}

pub struct FileLabels {
    pub page: String,
    pub control: String,
    pub file: String,
    pub size: String,
    pub kind: String,
    pub hash: String,
    pub path: String,
    pub save_as: String,
}

pub fn file_labels(lang: Lang) -> FileLabels {
    FileLabels {
        page: lang.say("browser.file.page", &[]),
        control: lang.say("browser.file.control", &[]),
        file: lang.say("browser.file.file", &[]),
        size: lang.say("browser.file.size", &[]),
        kind: lang.say("browser.file.type", &[]),
        hash: lang.say("browser.file.hash", &[]),
        path: lang.say("browser.file.path", &[]),
        save_as: lang.say("browser.file.save_as", &[]),
    }
}

pub fn size_with_bytes(lang: Lang, size: &str, bytes: u64) -> String {
    lang.say(
        "browser.file.size_bytes",
        &[("size", size), ("bytes", &bytes.to_string())],
    )
}

pub fn card(rows: Vec<(String, String)>) -> (Value, String) {
    card_with_details(rows, Vec::new())
}

pub fn card_with_details(
    rows: Vec<(String, String)>,
    details: Vec<(String, String)>,
) -> (Value, String) {
    let rows: Vec<(String, String)> = rows
        .into_iter()
        .map(|(label, value)| (label, super::card_text::visible(&value)))
        .collect();
    let details: Vec<(String, String)> = details
        .into_iter()
        .map(|(label, value)| (label, super::card_text::visible(&value)))
        .collect();
    let preview = rows
        .iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let fields = rows
        .into_iter()
        .map(|(label, value)| json!({ "label": label, "value": value }))
        .chain(
            details
                .into_iter()
                .map(|(label, value)| json!({ "label": label, "value": value, "more": true })),
        )
        .collect();
    (Value::Array(fields), preview)
}

pub fn nothing_typed_after(lang: Lang, reason: &str) -> String {
    format!(
        "{reason} {}",
        lang.say("browser.sign_in.nothing_typed", &[])
    )
}

pub fn size_small(lang: Lang, bytes: u64) -> String {
    lang.say("browser.file.size_small", &[("bytes", &bytes.to_string())])
}
