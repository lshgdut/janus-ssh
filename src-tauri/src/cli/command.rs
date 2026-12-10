//! The clap command tree.
//!
//! Pure type definitions — no behaviour lives here. `cli/mod.rs` parses
//! into these types and dispatches them.

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "janus-ssh",
    version,
    about = "SSH tunnel manager",
    disable_help_subcommand = true,
    after_help = ENV_HELP
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// The environment variables the CLI honours.
///
/// They are part of the interface: a script that runs janus-ssh against a
/// scratch directory, or against a fake ssh, has to be able to find them.
const ENV_HELP: &str = "\
Environment:
  JANUS_DATA_DIR        The data directory (profiles, settings, the PID
                        registry). Default: the platform's app data
                        directory.
  JANUS_SSH_BIN         The ssh executable to run. Default: /usr/bin/ssh
  JANUS_SSH_DAEMON_BIN  The daemon executable to start. Must be an
                        absolute path to an existing file. Default: this
                        binary.
  RUST_LOG              The daemon's log level: error, warn, info, debug
                        or trace. Default: info";

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Manage tunnel profiles.
    Profile {
        #[command(subcommand)]
        cmd: ProfileCommand,
    },
    /// Manage projects.
    Project {
        #[command(subcommand)]
        cmd: ProjectCommand,
    },
    /// Manage tunnels.
    Tunnel {
        #[command(subcommand)]
        cmd: TunnelCommand,
    },
    /// Show and change application settings.
    Settings {
        #[command(subcommand)]
        cmd: SettingsCommand,
    },
    /// Inspect hosts in ~/.ssh/config.
    Host {
        #[command(subcommand)]
        cmd: HostCommand,
    },
    /// Manage the headless engine daemon.
    Daemon {
        #[command(subcommand)]
        cmd: DaemonCommand,
    },
    /// Run the headless engine daemon.
    #[command(hide = true)]
    Serve {
        /// Exit after this many idle seconds (0 = never).
        #[arg(long, default_value_t = 60)]
        idle_timeout: u64,
    },
}

#[derive(Subcommand, Debug)]
pub enum ProfileCommand {
    /// List all profiles.
    List {
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
        /// Only the profiles of this project (name or UUID).
        #[arg(long)]
        project: Option<String>,
    },
    /// Show one profile in detail.
    Show {
        /// Profile name or UUID.
        target: String,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Create a profile.
    Add {
        /// Profile name.
        #[arg(long)]
        name: String,
        /// SSH host alias from ~/.ssh/config.
        #[arg(long)]
        host: String,
        /// Port forward — `local_port:remote_port`, `local_port:remote_host:remote_port`
        /// or `local_host:local_port:remote_host:remote_port`. Repeatable.
        #[arg(long = "forward", value_name = "SPEC")]
        forward: Vec<String>,
        /// Set a scalar field, e.g. `behavior.auto_reconnect=false`.
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Put the new profile in this project (name or UUID).
        #[arg(long)]
        project: Option<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Modify a profile.
    Edit {
        /// Profile name or UUID.
        target: String,
        /// Set a scalar field, e.g. `name=prod`.
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Add a port forward. Repeatable.
        #[arg(long = "add-forward", value_name = "SPEC")]
        add_forward: Vec<String>,
        /// Remove the forward with this local port.
        #[arg(long = "remove-forward", value_name = "LOCAL_PORT")]
        remove_forward: Vec<u16>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Delete a profile.
    Rm {
        /// Profile name or UUID.
        target: String,
        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,
    },
    /// Duplicate a profile.
    Duplicate {
        /// Profile name or UUID.
        target: String,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum TunnelCommand {
    /// Start a tunnel — one profile, or every profile of a project.
    Start {
        /// Profile name or UUID.
        target: Option<String>,
        /// Start every profile of this project (name or UUID) instead of one
        /// profile.
        #[arg(long, value_name = "NAME|ID", conflicts_with = "target")]
        project: Option<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Stop a tunnel — one profile, or every profile of a project.
    Stop {
        /// Profile name or UUID.
        target: Option<String>,
        /// Stop every profile of this project (name or UUID) instead of one
        /// profile.
        #[arg(long, value_name = "NAME|ID", conflicts_with = "target")]
        project: Option<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Stop all tunnels.
    StopAll {
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Show tunnel status.
    Status {
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum SettingsCommand {
    /// Show the current settings.
    Show {
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Change a setting, e.g. `general.theme=Dark`.
    Set {
        /// `dotted.key=value` pairs. Repeatable.
        #[arg(value_name = "KEY=VALUE")]
        assignment: Vec<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum HostCommand {
    /// List hosts from ~/.ssh/config.
    List {
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Test connectivity to a host.
    Test {
        /// SSH host alias.
        alias: String,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum DaemonCommand {
    /// Show daemon / engine status.
    Status {
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Stop the daemon.
    Stop,
}

#[derive(Subcommand, Debug)]
pub enum ProjectCommand {
    /// List all projects.
    List {
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Show one project in detail.
    Show {
        /// Project name or UUID.
        target: String,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Create a project.
    Add {
        /// Project name.
        #[arg(long)]
        name: String,
        /// One of: slate, blue, green, amber, rose, violet, cyan, orange.
        #[arg(long, default_value = "slate")]
        color: String,
        /// An optional note shown next to the name.
        #[arg(long)]
        description: Option<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Modify a project.
    Edit {
        /// Project name or UUID.
        target: String,
        /// Set a scalar field, e.g. `name=prod`.
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Delete a project. The profiles in it go back to "ungrouped".
    Rm {
        /// Project name or UUID.
        target: String,
        /// Required — this command never asks for confirmation, and it
        /// refuses to delete without this flag.
        #[arg(long)]
        yes: bool,
    },
    /// Move profiles into a project.
    Assign {
        /// Project name or UUID.
        target: String,
        /// Profile names or UUIDs.
        #[arg(required = true)]
        profiles: Vec<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Take profiles out of their project.
    Unassign {
        /// Profile names or UUIDs.
        #[arg(required = true)]
        profiles: Vec<String>,
        /// Emit JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
}
