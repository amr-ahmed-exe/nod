use crate::runtime::storage::atomic_write;
use std::fs;
use std::io;
use std::path::Path;

const FILES: &[(&str, &str)] = &[
    (
        "manifest.json",
        include_str!("../../../../extension/chrome/manifest.json"),
    ),
    (
        "background.js",
        include_str!("../../../../extension/chrome/background.js"),
    ),
    (
        "controller.js",
        include_str!("../../../../extension/chrome/controller.js"),
    ),
    (
        "page.js",
        include_str!("../../../../extension/chrome/page.js"),
    ),
    (
        "url-guard.js",
        include_str!("../../../../extension/chrome/url-guard.js"),
    ),
    (
        "popup.html",
        include_str!("../../../../extension/chrome/popup.html"),
    ),
    (
        "popup.js",
        include_str!("../../../../extension/chrome/popup.js"),
    ),
    (
        "popup.css",
        include_str!("../../../../extension/chrome/popup.css"),
    ),
];

pub fn extract(destination: &Path) -> io::Result<()> {
    fs::create_dir_all(destination)?;
    for (name, text) in FILES {
        let target = destination.join(name);
        if fs::read(&target).is_ok_and(|current| current == text.as_bytes()) {
            continue;
        }
        atomic_write(&target, text.as_bytes())?;
    }
    for entry in fs::read_dir(destination)? {
        let entry = entry?;
        let known = entry
            .file_name()
            .to_str()
            .is_some_and(|name| FILES.iter().any(|(file, _)| *file == name));
        if !known && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::chrome::EXTENSION_ID;
    use serde_json::Value;
    use sha2::{Digest, Sha256};

    fn temp_dir() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("nod-chrome-extension-{}", crate::util::uuid()))
    }

    #[test]
    fn the_folder_holds_every_file_and_a_second_extract_changes_nothing() {
        let dir = temp_dir();
        extract(&dir).unwrap();
        for (name, text) in FILES {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), *text);
        }
        let before = fs::metadata(dir.join("manifest.json"))
            .unwrap()
            .modified()
            .unwrap();
        fs::write(dir.join("old-file.js"), "stale").unwrap();
        fs::write(dir.join("popup.css"), "changed").unwrap();
        extract(&dir).unwrap();
        assert!(!dir.join("old-file.js").exists());
        assert_eq!(
            fs::read_to_string(dir.join("popup.css")).unwrap(),
            FILES
                .iter()
                .find(|(name, _)| *name == "popup.css")
                .unwrap()
                .1
        );
        assert_eq!(
            fs::metadata(dir.join("manifest.json"))
                .unwrap()
                .modified()
                .unwrap(),
            before
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_manifest_key_gives_the_extension_id_the_host_allows() {
        let manifest: Value = serde_json::from_str(FILES[0].1).unwrap();
        let key = crate::util::base64_decode(manifest["key"].as_str().unwrap()).unwrap();
        let digest = Sha256::digest(&key);
        let id: String = digest[..16]
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 15])
            .map(|nibble| char::from(b'a' + nibble))
            .collect();
        assert_eq!(id, EXTENSION_ID);
    }
}
