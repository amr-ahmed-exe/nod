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
    use sha2::{Digest, Sha256};
    use std::collections::HashSet;

    let root = PathBuf::from("web");
    let manifest_path = root.join("manifest.json");
    println!("cargo:rerun-if-changed=web/manifest.json");
    let manifest_raw = std::fs::read_to_string(&manifest_path).expect(
        "nod-rs/web/manifest.json is missing; run `pnpm run build && pnpm run assemble:rust-web`",
    );
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_raw).expect("invalid nod-rs/web/manifest.json");
    assert_eq!(
        manifest.get("version").and_then(serde_json::Value::as_u64),
        Some(1),
        "unsupported nod-rs/web/manifest.json version"
    );
    let entries = manifest
        .get("files")
        .and_then(serde_json::Value::as_array)
        .expect("nod-rs/web/manifest.json missing files array");
    assert!(!entries.is_empty(), "nod-rs/web/manifest.json has no files");

    let mut manifest_paths = HashSet::new();
    let mut files = Vec::with_capacity(entries.len());
    for entry in entries {
        let rel = entry
            .get("path")
            .and_then(serde_json::Value::as_str)
            .expect("manifest entry missing path");
        let expected_hash = entry
            .get("sha256")
            .and_then(serde_json::Value::as_str)
            .expect("manifest entry missing sha256");
        let expected_bytes = entry
            .get("bytes")
            .and_then(serde_json::Value::as_u64)
            .expect("manifest entry missing bytes");
        assert!(
            !rel.is_empty() && !rel.starts_with('/') && !rel.contains("..") && !rel.contains('\\'),
            "invalid manifest asset path: {rel}"
        );
        let asset_path = root.join(rel);
        let meta = std::fs::symlink_metadata(&asset_path)
            .unwrap_or_else(|e| panic!("missing assembled asset {rel}: {e}"));
        assert!(
            !meta.file_type().is_symlink() && meta.is_file(),
            "assembled asset must be a regular non-symlink file: {rel}"
        );
        let bytes = std::fs::read(&asset_path)
            .unwrap_or_else(|e| panic!("could not read assembled asset {rel}: {e}"));
        assert_eq!(
            bytes.len() as u64,
            expected_bytes,
            "byte length mismatch for {rel}"
        );
        let digest = Sha256::digest(&bytes);
        let actual_hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            actual_hash, expected_hash,
            "SHA-256 mismatch for {rel}; run `pnpm run assemble:rust-web`"
        );
        manifest_paths.insert(rel.to_string());
        files.push((rel.to_string(), asset_path));
    }

    let mut disk_files = Vec::new();
    collect(&root, &root, &mut disk_files);
    for (relative, _) in &disk_files {
        if relative != "manifest.json" && !manifest_paths.contains(relative) {
            panic!("unlisted file in nod-rs/web: {relative}; run `pnpm run assemble:rust-web`");
        }
    }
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
