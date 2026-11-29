fn main() {
    // The Tauri build helpers read `DEP_TAURI_DEV`, which is emitted by the
    // `tauri` crate's own build script. Without the `gui` feature there is no
    // `tauri` dependency, so the helpers would panic — skip them entirely.
    #[cfg(feature = "gui")]
    tauri_build::build()
}
