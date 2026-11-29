// Prevents additional console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let argv: Vec<String> = std::env::args().collect();

    // One binary, two roles: `argv[1]` decides between CLI and GUI.
    if janus_ssh_lib::cli::is_cli_invocation(&argv) {
        // Windows release builds have no console (windows_subsystem = "windows").
        // Attach to the parent console so the CLI can print.
        if !janus_ssh_lib::cli::attach_parent_console() {
            // Windows only: there is no parent console (started from Explorer,
            // a service, …). The CLI has no output channel — say so rather
            // than exiting in silence.
            eprintln!("janus-ssh: no console available; output may be lost");
        }

        let outcome = janus_ssh_lib::cli::run(argv);
        print!("{}", outcome.stdout);
        eprint!("{}", outcome.stderr);
        std::process::exit(outcome.exit_code);
    }

    #[cfg(feature = "gui")]
    janus_ssh_lib::run();

    #[cfg(not(feature = "gui"))]
    {
        eprintln!("janus-ssh: built without GUI support");
        std::process::exit(1);
    }
}
