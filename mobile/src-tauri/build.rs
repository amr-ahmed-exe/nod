fn main() {
    let commands = tauri_build::AppManifest::new()
        .commands(&["saved", "connect", "pair", "open", "forget", "newer"]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(commands))
        .expect("could not prepare the app");
}
