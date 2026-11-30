fn main() {
    // Declaring the app's commands generates an `allow-<command>` permission for
    // each, which capabilities/default.json grants to the Beatlab site.
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["presence_update"])),
    )
    .expect("failed to run tauri-build");
}
