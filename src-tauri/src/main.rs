// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(feature = "gui")]
    janus_ssh_lib::run();

    #[cfg(not(feature = "gui"))]
    {
        eprintln!("janus-ssh: built without GUI support");
        std::process::exit(1);
    }
}
