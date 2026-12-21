use super::{EXTENSION_ORIGIN, HOST_NAME, manifest_path};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Browser {
    pub name: &'static str,
    pub registry_key: &'static str,
    pub programs: &'static [(Folder, &'static str)],
}

#[derive(Clone, Copy)]
pub enum Folder {
    ProgramFiles,
    LocalAppData,
}

pub const BROWSERS: &[Browser] = &[
    Browser {
        name: "Google Chrome",
        registry_key: r"Google\Chrome",
        programs: &[
            (
                Folder::ProgramFiles,
                r"Google\Chrome\Application\chrome.exe",
            ),
            (
                Folder::LocalAppData,
                r"Google\Chrome\Application\chrome.exe",
            ),
        ],
    },
    Browser {
        name: "Chromium",
        registry_key: "Chromium",
        programs: &[(Folder::LocalAppData, r"Chromium\Application\chrome.exe")],
    },
    Browser {
        name: "Microsoft Edge",
        registry_key: r"Microsoft\Edge",
        programs: &[(
            Folder::ProgramFiles,
            r"Microsoft\Edge\Application\msedge.exe",
        )],
    },
    Browser {
        name: "Brave",
        registry_key: r"BraveSoftware\Brave-Browser",
        programs: &[
            (
                Folder::ProgramFiles,
                r"BraveSoftware\Brave-Browser\Application\brave.exe",
            ),
            (
                Folder::LocalAppData,
                r"BraveSoftware\Brave-Browser\Application\brave.exe",
            ),
        ],
    },
];

pub trait Registry {
    fn key_exists(&self, path: &str) -> bool;
    fn set_default(&self, path: &str, value: &str) -> Result<(), String>;
    fn default_value(&self, path: &str) -> Option<String>;
    fn delete_key(&self, path: &str) -> Result<(), String>;
}

#[derive(Debug, Clone, Default)]
pub struct Folders {
    pub program_files: Vec<PathBuf>,
    pub local_app_data: Option<PathBuf>,
}

impl Folders {
    pub fn from_environment() -> Self {
        let read = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        Self {
            program_files: ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
                .iter()
                .filter_map(|name| read(name))
                .collect(),
            local_app_data: read("LOCALAPPDATA"),
        }
    }

    fn roots(&self, folder: Folder) -> Vec<&Path> {
        match folder {
            Folder::ProgramFiles => self.program_files.iter().map(PathBuf::as_path).collect(),
            Folder::LocalAppData => self.local_app_data.iter().map(PathBuf::as_path).collect(),
        }
    }
}

fn hosts_key(browser: &Browser) -> String {
    format!(r"{}\NativeMessagingHosts\{HOST_NAME}", browser.registry_key)
}

pub fn host_manifest(exe: &Path) -> Result<Value, String> {
    if !exe.is_absolute() {
        return Err(format!(
            "The Chrome host must be registered with a full path, not {}.",
            exe.display()
        ));
    }
    let path = exe
        .to_str()
        .ok_or("The Nod program path is not valid text, so Chrome cannot be told where it is.")?;
    Ok(json!({
        "name": HOST_NAME,
        "description": "Connects your Chrome browser to Nod.",
        "path": path,
        "type": "stdio",
        "allowed_origins": [EXTENSION_ORIGIN],
    }))
}

pub fn detect(folders: &Folders, registry: &dyn Registry) -> Vec<&'static Browser> {
    BROWSERS
        .iter()
        .filter(|browser| {
            registry.key_exists(&format!(r"{}\BLBeacon", browser.registry_key))
                || browser.programs.iter().any(|(folder, relative)| {
                    folders
                        .roots(*folder)
                        .iter()
                        .any(|root| root.join(relative).is_file())
                })
        })
        .collect()
}

pub fn register(
    bridge_dir: &Path,
    exe: &Path,
    folders: &Folders,
    registry: &dyn Registry,
) -> Result<Vec<&'static str>, String> {
    let manifest = host_manifest(exe)?;
    let manifest_file = manifest_path(bridge_dir);
    let text = serde_json::to_vec_pretty(&manifest)
        .map_err(|error| format!("Could not write the Chrome host file: {error}"))?;
    crate::runtime::storage::atomic_write(&manifest_file, &text)
        .map_err(|error| format!("Could not write the Chrome host file: {error}"))?;
    let value = manifest_file
        .to_str()
        .ok_or("The Chrome host file path is not valid text.")?;
    let mut registered = Vec::new();
    for browser in detect(folders, registry) {
        registry
            .set_default(&hosts_key(browser), value)
            .map_err(|error| format!("Could not register Nod with {}: {error}", browser.name))?;
        registered.push(browser.name);
    }
    Ok(registered)
}

pub fn unregister(bridge_dir: &Path, registry: &dyn Registry) -> Result<(), String> {
    let mut first_error = None;
    for browser in BROWSERS {
        if let Err(error) = registry.delete_key(&hosts_key(browser)) {
            first_error.get_or_insert(format!(
                "Could not remove Nod from {}: {error}",
                browser.name
            ));
        }
        let _ = registry.delete_key(&format!(r"{}\NativeMessagingHosts", browser.registry_key));
    }
    match fs::remove_file(manifest_path(bridge_dir)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            first_error.get_or_insert(format!("Could not remove the Chrome host file: {error}"));
        }
    }
    first_error.map_or(Ok(()), Err)
}

pub fn registered(bridge_dir: &Path, registry: &dyn Registry) -> Vec<&'static str> {
    let expected = manifest_path(bridge_dir);
    BROWSERS
        .iter()
        .filter(|browser| {
            registry
                .default_value(&hosts_key(browser))
                .is_some_and(|value| Path::new(&value) == expected)
        })
        .map(|browser| browser.name)
        .collect()
}

#[cfg(windows)]
pub use windows_registry::WindowsRegistry;

#[cfg(windows)]
mod windows_registry {
    use super::Registry;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegGetValueW, RegOpenKeyExW,
        RegSetValueExW,
    };

    pub struct WindowsRegistry {
        base: String,
    }

    impl WindowsRegistry {
        pub fn current_user() -> Self {
            Self::under("Software")
        }

        pub fn under(base: &str) -> Self {
            Self {
                base: base.trim_end_matches('\\').to_string(),
            }
        }

        fn full(&self, path: &str) -> Vec<u16> {
            if path.is_empty() {
                wide(&self.base)
            } else {
                wide(&format!(r"{}\{path}", self.base))
            }
        }

        #[cfg(test)]
        pub fn delete_tree(&self) {
            use windows_sys::Win32::System::Registry::RegDeleteTreeW;
            unsafe {
                RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.base).as_ptr());
                RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.base).as_ptr());
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl Registry for WindowsRegistry {
        fn key_exists(&self, path: &str) -> bool {
            let mut key: HKEY = null_mut();
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    self.full(path).as_ptr(),
                    0,
                    KEY_READ,
                    &mut key,
                )
            };
            if status == ERROR_SUCCESS {
                unsafe { RegCloseKey(key) };
                true
            } else {
                false
            }
        }

        fn set_default(&self, path: &str, value: &str) -> Result<(), String> {
            let mut key: HKEY = null_mut();
            let status = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    self.full(path).as_ptr(),
                    0,
                    null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    null(),
                    &mut key,
                    null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                return Err(format!("Windows error {status} while creating the key."));
            }
            let data = wide(value);
            let status = unsafe {
                RegSetValueExW(
                    key,
                    null(),
                    0,
                    REG_SZ,
                    data.as_ptr().cast::<u8>(),
                    (data.len() * 2) as u32,
                )
            };
            unsafe { RegCloseKey(key) };
            if status == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(format!("Windows error {status} while saving the value."))
            }
        }

        fn default_value(&self, path: &str) -> Option<String> {
            let full = self.full(path);
            let mut size: u32 = 0;
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    full.as_ptr(),
                    null(),
                    RRF_RT_REG_SZ,
                    null_mut(),
                    null_mut(),
                    &mut size,
                )
            };
            if status != ERROR_SUCCESS || size == 0 || size > 65_536 {
                return None;
            }
            let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    full.as_ptr(),
                    null(),
                    RRF_RT_REG_SZ,
                    null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            if status != ERROR_SUCCESS {
                return None;
            }
            let length = buffer
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(buffer.len());
            Some(String::from_utf16_lossy(&buffer[..length]))
        }

        fn delete_key(&self, path: &str) -> Result<(), String> {
            let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, self.full(path).as_ptr()) };
            if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!("Windows error {status} while removing the key."))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Mutex;

    #[derive(Default)]
    struct MemoryRegistry {
        values: Mutex<BTreeMap<String, String>>,
        present: Mutex<BTreeSet<String>>,
    }

    impl MemoryRegistry {
        fn with_key(key: &str) -> Self {
            let registry = Self::default();
            registry.present.lock().unwrap().insert(key.to_string());
            registry
        }
    }

    impl Registry for MemoryRegistry {
        fn key_exists(&self, path: &str) -> bool {
            self.present.lock().unwrap().contains(path)
                || self
                    .values
                    .lock()
                    .unwrap()
                    .keys()
                    .any(|key| key.starts_with(&format!("{path}\\")))
        }

        fn set_default(&self, path: &str, value: &str) -> Result<(), String> {
            self.values
                .lock()
                .unwrap()
                .insert(path.to_string(), value.to_string());
            Ok(())
        }

        fn default_value(&self, path: &str) -> Option<String> {
            self.values.lock().unwrap().get(path).cloned()
        }

        fn delete_key(&self, path: &str) -> Result<(), String> {
            self.values.lock().unwrap().remove(path);
            Ok(())
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "nod-chrome-register-{name}-{}",
            crate::util::uuid()
        ))
    }

    fn windows_exe() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\Users\Zoe O'Neil\AppData\Local\Programs\Nod\nod.exe")
        } else {
            PathBuf::from("/home/zoe/Nod/nod")
        }
    }

    #[test]
    fn the_host_file_names_the_program_and_allows_only_our_extension() {
        let manifest = host_manifest(&windows_exe()).unwrap();
        assert_eq!(manifest["name"], "com.nodrs.chrome");
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(
            manifest["allowed_origins"],
            json!(["chrome-extension://ginhjibgfaphffallppgciiffionmdno/"])
        );
        let text = serde_json::to_string(&manifest).unwrap();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            parsed["path"].as_str().map(Path::new),
            Some(windows_exe().as_path())
        );
        assert!(host_manifest(Path::new("nod.exe")).is_err());
        assert!(host_manifest(Path::new("")).is_err());
    }

    #[test]
    fn registering_writes_the_host_file_and_only_the_browsers_that_are_there() {
        let dir = temp_dir("register");
        let program_files = dir.join("Program Files");
        let chrome = program_files.join(r"Google\Chrome\Application\chrome.exe");
        fs::create_dir_all(chrome.parent().unwrap()).unwrap();
        fs::write(&chrome, b"").unwrap();
        let folders = Folders {
            program_files: vec![program_files],
            local_app_data: Some(dir.join("Local")),
        };
        let registry = MemoryRegistry::with_key(r"Chromium\BLBeacon");
        let bridge = dir.join("bridge");
        let names = register(&bridge, &windows_exe(), &folders, &registry).unwrap();
        assert_eq!(names, vec!["Google Chrome", "Chromium"]);
        let file = manifest_path(&bridge);
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["name"], HOST_NAME);
        assert_eq!(
            registry.default_value(r"Google\Chrome\NativeMessagingHosts\com.nodrs.chrome"),
            file.to_str().map(str::to_string)
        );
        assert!(
            registry
                .default_value(r"Microsoft\Edge\NativeMessagingHosts\com.nodrs.chrome")
                .is_none()
        );
        assert_eq!(
            registered(&bridge, &registry),
            vec!["Google Chrome", "Chromium"]
        );
        let moved = register(&bridge, &windows_exe(), &folders, &registry).unwrap();
        assert_eq!(moved.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_written_when_no_browser_is_found() {
        let dir = temp_dir("none");
        let registry = MemoryRegistry::default();
        let names = register(&dir, &windows_exe(), &Folders::default(), &registry).unwrap();
        assert!(names.is_empty());
        assert!(registry.values.lock().unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn removing_the_host_clears_every_browser_and_can_run_twice() {
        let dir = temp_dir("remove");
        let registry = MemoryRegistry::default();
        for browser in BROWSERS {
            registry.set_default(&hosts_key(browser), "x").unwrap();
        }
        registry
            .set_default(r"Google\Chrome\NativeMessagingHosts\other.host", "keep")
            .unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(manifest_path(&dir), b"{}").unwrap();
        unregister(&dir, &registry).unwrap();
        assert!(!manifest_path(&dir).exists());
        assert_eq!(
            registry.values.lock().unwrap().keys().collect::<Vec<_>>(),
            vec![r"Google\Chrome\NativeMessagingHosts\other.host"]
        );
        unregister(&dir, &registry).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_registry_round_trips_under_a_private_test_key() {
        let base = format!(r"Software\nod-test-{}", crate::util::uuid());
        let registry = WindowsRegistry::under(&base);
        let dir = temp_dir("windows");
        let folders = Folders::default();
        assert!(!registry.key_exists(r"Chromium\BLBeacon"));
        registry
            .set_default(r"Chromium\BLBeacon", "present")
            .unwrap();
        let names = register(&dir, &windows_exe(), &folders, &registry).unwrap();
        assert_eq!(names, vec!["Chromium"]);
        let key = r"Chromium\NativeMessagingHosts\com.nodrs.chrome";
        let expected = manifest_path(&dir);
        assert_eq!(
            registry.default_value(key).as_deref().map(Path::new),
            Some(expected.as_path())
        );
        assert_eq!(registered(&dir, &registry), vec!["Chromium"]);
        unregister(&dir, &registry).unwrap();
        assert!(registry.default_value(key).is_none());
        unregister(&dir, &registry).unwrap();
        registry.delete_tree();
        assert!(!WindowsRegistry::under(&base).key_exists(""));
        let _ = fs::remove_dir_all(&dir);
    }
}
