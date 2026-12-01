use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/nod.ico");
    println!("cargo:rerun-if-env-changed=NOD_DESKTOP_VERSION");
    println!("cargo:rerun-if-env-changed=NOD_DESKTOP_SOURCE");
    let manifest = desktop_manifest();
    println!(
        "cargo:rustc-env=NOD_DESKTOP_VERSION={}",
        desktop_version(&manifest)
    );
    println!(
        "cargo:rustc-env=NOD_DESKTOP_SOURCE={}",
        desktop_source(&manifest)
    );
    embed_web();
    #[cfg(windows)]
    embed_windows_resources();
}

fn desktop_manifest_path() -> PathBuf {
    Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("manifest directory"))
        .join("..")
        .join("desktop")
        .join("release.json")
}

fn desktop_manifest() -> Option<serde_json::Value> {
    let path = desktop_manifest_path();
    println!("cargo:rerun-if-changed={}", path.display());
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn is_semver(value: &str) -> bool {
    let core = value.split(['-', '+']).next().unwrap_or_default();
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn desktop_version(manifest: &Option<serde_json::Value>) -> String {
    if let Ok(value) = std::env::var("NOD_DESKTOP_VERSION")
        && is_semver(value.trim())
    {
        return value.trim().to_string();
    }
    if let Some(version) = manifest
        .as_ref()
        .and_then(|value| value.get("version"))
        .and_then(serde_json::Value::as_str)
    {
        let version = version.trim();
        if !is_semver(version) {
            panic!("desktop/release.json has an invalid version: {version}");
        }
        return version.to_string();
    }
    std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string())
}

fn desktop_source(manifest: &Option<serde_json::Value>) -> String {
    if let Ok(value) = std::env::var("NOD_DESKTOP_SOURCE") {
        let value = value.trim();
        if value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return value.to_string();
        }
    }
    manifest
        .as_ref()
        .and_then(|value| value.get("source"))
        .and_then(serde_json::Value::as_str)
        .map(|value| value.trim().to_string())
        .filter(|value| value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or_default()
}

#[cfg(windows)]
fn embed_windows_resources() {
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("assets/nod.ico");
    resource.set("ProductName", "Nod");
    resource.set("FileDescription", "Nod");
    resource.compile().expect("Windows resources");
}

fn embed_web() {
    let root = PathBuf::from("web");
    println!("cargo:rerun-if-changed=web");
    let mut files = Vec::new();
    collect(&root, &root, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut source = String::from("pub static EMBEDDED_WEB: &[(&str, &[u8])] = &[\n");
    let directory = std::env::current_dir().expect("current directory");
    for (relative, absolute) in files {
        let absolute = directory.join(absolute);
        println!("cargo:rerun-if-changed={}", absolute.display());
        source.push_str(&format!(
            "    ({:?}, include_bytes!({:?})),\n",
            relative,
            absolute.to_string_lossy()
        ));
    }
    source.push_str("];\n");

    let output = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("embedded_web.rs");
    std::fs::write(output, source).expect("write embedded web assets");
}

fn collect(root: &Path, directory: &Path, files: &mut Vec<(String, PathBuf)>) {
    let entries = std::fs::read_dir(directory).expect("read web directory");
    for entry in entries {
        let path = entry.expect("web entry").path();
        if path.is_dir() {
            collect(root, &path, files);
        } else {
            let relative = path
                .strip_prefix(root)
                .expect("relative web path")
                .to_string_lossy()
                .replace('\\', "/");
            files.push((relative, path));
        }
    }
}
