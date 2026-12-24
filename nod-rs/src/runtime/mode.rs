#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerRuntime {
    pub workspace: String,
    pub browser: String,
    pub scripts: String,
}

impl ServerRuntime {
    pub fn validate(&self) -> Result<(), String> {
        let mut problems = Vec::new();
        if !valid_container_name(&self.workspace) {
            problems.push("WORKSPACE_CONTAINER is missing or invalid");
        }
        if !valid_container_name(&self.browser) {
            problems.push("BROWSER_CONTAINER is missing or invalid");
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    pub fn timeout_secs(&self) -> u64 {
        std::env::var("NOD_SERVER_START_TIMEOUT")
            .ok()
            .and_then(|value| value.trim().parse().ok())
            .filter(|value: &u64| (10..=1800).contains(value))
            .unwrap_or(180)
    }
}

pub fn valid_container_name(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn server_flag(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn is_server_for(desktop_feature: bool, lookup: &dyn Fn(&str) -> Option<String>) -> bool {
    !desktop_feature || server_flag(lookup("NOD_SERVER").as_deref())
}

pub fn server_runtime() -> Option<ServerRuntime> {
    runtime_for(cfg!(feature = "desktop"), &|key| std::env::var(key).ok())
}

fn runtime_for(
    desktop_feature: bool,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<ServerRuntime> {
    if !is_server_for(desktop_feature, lookup) {
        return None;
    }
    Some(ServerRuntime {
        workspace: lookup("WORKSPACE_CONTAINER")
            .unwrap_or_default()
            .trim()
            .to_string(),
        browser: lookup("BROWSER_CONTAINER")
            .unwrap_or_default()
            .trim()
            .to_string(),
        scripts: lookup("SCRIPTS_CONTAINER")
            .unwrap_or_default()
            .trim()
            .to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    fn lookup(values: &HashMap<String, String>) -> impl Fn(&str) -> Option<String> + '_ {
        |key| values.get(key).cloned()
    }

    #[test]
    fn desktop_builds_are_not_server_mode() {
        assert!(!is_server_for(true, &lookup(&env(&[]))));
        assert!(!is_server_for(true, &lookup(&env(&[("NOD_SERVER", "0")]))));
    }

    #[test]
    fn server_builds_and_explicit_desktop_servers_use_the_host_daemon() {
        assert!(is_server_for(true, &lookup(&env(&[("NOD_SERVER", "1")]))));
        assert!(is_server_for(
            true,
            &lookup(&env(&[("NOD_SERVER", "true")]))
        ));
        assert!(is_server_for(true, &lookup(&env(&[("NOD_SERVER", "yes")]))));
        assert!(is_server_for(false, &lookup(&env(&[]))));
    }

    #[test]
    fn named_containers_are_read_or_reported_missing() {
        let names = runtime_for(
            true,
            &lookup(&env(&[
                ("NOD_SERVER", "1"),
                ("WORKSPACE_CONTAINER", " nod-workspace-demo "),
                ("BROWSER_CONTAINER", "nod-browser-demo"),
            ])),
        )
        .expect("server mode");
        assert_eq!(names.workspace, "nod-workspace-demo");
        assert_eq!(names.browser, "nod-browser-demo");
        assert!(names.validate().is_ok());

        let missing = runtime_for(false, &lookup(&env(&[]))).expect("server mode");
        assert!(missing.validate().is_err());
        assert!(
            missing
                .validate()
                .unwrap_err()
                .contains("WORKSPACE_CONTAINER")
        );
    }

    #[test]
    fn container_names_reject_flags_and_spaces() {
        assert!(valid_container_name("nod-workspace-abc"));
        assert!(valid_container_name("nod.browser_1"));
        assert!(!valid_container_name(""));
        assert!(!valid_container_name("--privileged"));
        assert!(!valid_container_name("nod browser"));
        assert!(runtime_for(true, &lookup(&env(&[]))).is_none());
    }
}
