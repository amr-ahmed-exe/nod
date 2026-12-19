pub const RETURN_NOTE: &str = "[Note from Nod, not from the owner] The owner returned control of the private browser to you. Take a snapshot of the current page and check whether the step they did by hand is finished. Continue the earlier request from there. Do not assume it worked, and never ask for a password or a code in chat.";

pub const SIGN_IN_TITLE: &str = "Sign in with a saved login";
pub const SIGN_IN_SITE: &str = "Site";
pub const SIGN_IN_LOGIN: &str = "Saved login";
pub const SIGN_IN_STEP: &str = "Step";
pub const SIGN_IN_SUBMITS: &str = "Submits the form";
pub const YES: &str = "Yes";
pub const NO: &str = "No";
pub const NOTHING_TYPED: &str = "Nothing was typed.";

pub fn sign_in_step(kind: &str, with_username: bool) -> String {
    match kind {
        "identifier" => "Type the saved username".to_string(),
        "otp" => "Type the current one-time code from the saved authenticator key".to_string(),
        _ if with_username => "Type the saved password and the saved username".to_string(),
        _ => "Type the saved password".to_string(),
    }
}

pub fn sign_in_summary(host: &str, label: &str) -> String {
    format!(
        "Nod asks to sign in to {host} with your saved login \"{label}\". Allow once types the saved details into the page. Nod and the model never see them."
    )
}

pub fn page_moved(host: &str) -> String {
    format!("The page is no longer on {host}, so Nod did not sign in. {NOTHING_TYPED}")
}

pub const UPLOAD_TITLE: &str = "Upload a file to a page";
pub const DOWNLOAD_TITLE: &str = "Download a file from a page";
pub const OPEN_PAGE: &str = "the open page";
pub const FIELD_PAGE: &str = "Page";
pub const FIELD_CONTROL: &str = "Control";
pub const FIELD_FILE: &str = "File";
pub const FIELD_SIZE: &str = "Size";
pub const FIELD_HASH: &str = "SHA-256";
pub const FIELD_PATH: &str = "Workspace path";
pub const FIELD_SAVE_AS: &str = "Save as";
pub const FILE_CHANGED: &str = "The file changed after the owner saw it, so Nod did not upload it. Ask again to show the new file.";

pub fn upload_summary(page: &str) -> String {
    format!(
        "Nod asks to put one file into a field on {page}. Allow once uploads exactly this file; it does not retry if the page or the file changed."
    )
}

pub fn download_summary(page: &str) -> String {
    format!(
        "Nod asks to click one control on {page} that downloads a file into the private workspace. Allow once runs this exact step; it does not retry if the page changed."
    )
}

pub fn card(rows: Vec<(&str, String)>) -> (serde_json::Value, String) {
    let preview = rows
        .iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    let fields = rows
        .into_iter()
        .map(|(label, value)| serde_json::json!({ "label": label, "value": value }))
        .collect();
    (serde_json::Value::Array(fields), preview)
}
