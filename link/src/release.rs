const RELEASES: &str = "https://github.com/amr-ahmed-exe/nod/releases";
const APP_FILE: &str = "nod-android-arm64.apk";

pub const LATEST_APP: &str =
    "https://github.com/amr-ahmed-exe/nod/releases/latest/download/nod-android-arm64.apk";

#[derive(Debug, PartialEq, Eq)]
pub struct NewerApp {
    pub version: String,
    pub file: String,
    pub page: String,
}

pub fn newer_app(location: &str, installed: &str) -> Option<NewerApp> {
    let version = location
        .strip_prefix(RELEASES)?
        .strip_prefix("/download/nod-v")?
        .strip_suffix(APP_FILE)?
        .strip_suffix('/')?;
    (numbers(version)? > numbers(installed)?).then(|| NewerApp {
        version: version.to_string(),
        file: location.to_string(),
        page: format!("{RELEASES}/tag/nod-v{version}"),
    })
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|part| {
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    });
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_later_version_of_this_projects_app_is_offered() {
        let found = |tag: &str| format!("{RELEASES}/download/{tag}/{APP_FILE}");
        assert_eq!(
            newer_app(&found("nod-v0.10.0"), "0.9.3"),
            Some(NewerApp {
                version: "0.10.0".to_string(),
                file: found("nod-v0.10.0"),
                page: format!("{RELEASES}/tag/nod-v0.10.0"),
            })
        );
        assert!(LATEST_APP.ends_with(&format!("/latest/download/{APP_FILE}")));
        assert!(LATEST_APP.starts_with(RELEASES));
        for tag in [
            "nod-v0.9.3",
            "nod-v0.9.2",
            "nod-v1.0",
            "nod-v1.0.0.1",
            "nod-v1.0.0-rc1",
            "nod-v+1.0.0",
            "nod-v1.0.0/../..",
            "v1.0.0",
        ] {
            assert_eq!(newer_app(&found(tag), "0.9.3"), None, "{tag}");
        }
        for elsewhere in [
            found("nod-v1.0.0").replace("github.com", "github.com.example.com"),
            found("nod-v1.0.0").replace("amr-ahmed-exe/nod", "someone/nod"),
            found("nod-v1.0.0").replace("https", "http"),
            found("nod-v1.0.0").replace(APP_FILE, "other.apk"),
            String::new(),
        ] {
            assert_eq!(newer_app(&elsewhere, "0.9.3"), None, "{elsewhere}");
        }
    }
}
