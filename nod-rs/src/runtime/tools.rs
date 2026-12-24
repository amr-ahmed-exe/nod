use super::process;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const OWN_DATA: [(&str, &str); 4] = [
    ("XDG_DATA_HOME", "data"),
    ("XDG_CONFIG_HOME", "config"),
    ("XDG_STATE_HOME", "state"),
    ("XDG_CACHE_HOME", "cache"),
];

pub fn this_environment() -> HashMap<String, String> {
    std::env::vars_os()
        .map(|(name, value)| {
            (
                name.to_string_lossy().to_ascii_uppercase(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

pub fn find(
    environment: &HashMap<String, String>,
    program: &str,
    installed_in: (&str, &str),
) -> Option<PathBuf> {
    let mut folders: Vec<PathBuf> = environment
        .get("PATH")
        .map(|path| std::env::split_paths(path).collect())
        .unwrap_or_default();
    let (base, relative) = installed_in;
    if let Some(base) = environment.get(base) {
        folders.push(
            relative
                .split('/')
                .fold(PathBuf::from(base), |folder, part| folder.join(part)),
        );
    }
    folders.retain(|folder| folder.is_absolute());
    let extensions: &[&str] = if cfg!(windows) {
        &["exe", "cmd"]
    } else {
        &[""]
    };
    extensions
        .iter()
        .flat_map(|extension| {
            folders
                .iter()
                .map(move |folder| folder.join(program).with_extension(extension))
        })
        .find(|candidate| candidate.is_file())
}

pub fn cleared(
    environment: &HashMap<String, String>,
    fixed: &[(&str, &str)],
    own_data: Option<&Path>,
) -> Vec<(String, String)> {
    let mut child: Vec<(String, String)> = process::USER_ENVIRONMENT
        .iter()
        .filter_map(|name| {
            environment
                .get(*name)
                .map(|value| (name.to_string(), value.clone()))
        })
        .collect();
    child.extend(
        fixed
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string())),
    );
    if let Some(own) = own_data {
        for (name, folder) in OWN_DATA {
            child.push((name.to_string(), own.join(folder).display().to_string()));
        }
    }
    child
}
