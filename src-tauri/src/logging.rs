//! A file-backed `tracing` subscriber.
//!
//! The headless daemon has no terminal: its stdout and stderr are
//! redirected to a file. Without a subscriber every `tracing` event — the
//! warnings that say why a signal handler could not be installed, the
//! errors of a tunnel that could not be started — is dropped on the floor.
//! A daemon that fails silently is worse than one that is loud.
//!
//! The crate has no `tracing-subscriber` dependency outside the GUI build,
//! so the subscriber is written by hand. It is deliberately small: one
//! line per event, no spans, no formatting layers.

use crate::error::AppError;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::{Event, Id, Metadata, Subscriber};

/// The name of the daemon's log file, inside the data directory.
pub const DAEMON_LOG_FILE: &str = "daemon.log";

/// How big the log file may get before it is rotated.
///
/// The daemon writes a handful of lines per lifecycle, so the file grows
/// very slowly — but "very slowly" is not "never", and a file that only
/// ever grows is a file that eventually fills the disk.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Open the log file — appending, so a restart does not lose the history.
///
/// The file is **rotated** when it is already bigger than
/// [`MAX_LOG_BYTES`]: the current one becomes `daemon.log.1` and a fresh
/// one is started. Only the last one is kept — the daemon's log answers
/// "what happened recently", it is not an archive.
pub fn open_log_file(path: &Path) -> std::io::Result<File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    rotate_if_oversized(path);
    OpenOptions::new().create(true).append(true).open(path)
}

/// Move an oversized log file out of the way.
///
/// **Best effort**: a log file that cannot be rotated is still a log file
/// — the daemon says so and carries on. Failing to open the log at all
/// would be worse than a log that grows.
fn rotate_if_oversized(path: &Path) {
    let size = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        // No file yet — nothing to rotate.
        Err(_) => return,
    };
    if size <= MAX_LOG_BYTES {
        return;
    }
    let backup = path.with_extension("log.1");
    // The old backup is replaced — only the last one is kept.
    let _ = std::fs::remove_file(&backup);
    if let Err(e) = std::fs::rename(path, &backup) {
        eprintln!(
            "janus-ssh: cannot rotate the log file {}: {e}",
            path.display()
        );
    }
}

/// Install the file subscriber as the process's global subscriber.
///
/// Fails when a subscriber is already installed — the GUI installs its
/// own — and when the log file cannot be opened. Neither must take the
/// process down: the caller says what happened on stderr, and the log
/// file itself carries a warning about the failed installation — a daemon
/// that writes a file nobody ever reads must not do so silently.
pub fn install(path: &Path) -> Result<(), AppError> {
    let file = open_log_file(path).map_err(|e| AppError::Io {
        path: path.display().to_string(),
        reason: format!("cannot open the daemon log: {e}"),
    })?;
    let level = level_from_env();
    let subscriber = FileSubscriber {
        file: Arc::new(Mutex::new(file)),
        level,
    };
    // Fails only if a global subscriber is already installed.
    if let Err(e) = tracing::subscriber::set_global_default(subscriber) {
        let reason = format!("the tracing subscriber could not be installed: {e}");
        warn_in_log(path, &reason);
        return Err(AppError::Io {
            path: path.display().to_string(),
            reason,
        });
    }
    Ok(())
}

/// Write a line into the log file.
///
/// Used when the subscriber itself could not be installed: the file is
/// the only place left to say so.
fn warn_in_log(path: &Path, message: &str) {
    if let Ok(mut file) = open_log_file(path) {
        let _ = writeln!(
            file,
            "{} WARN  janus_ssh_lib {message}",
            chrono::Utc::now().to_rfc3339()
        );
        let _ = file.flush();
    }
}

/// The level the events are filtered at.
///
/// `RUST_LOG` wins when it names one; otherwise `INFO` — a daemon that
/// says nothing is not much use, and one that says everything is noise.
fn level_from_env() -> LevelFilter {
    level_from(&std::env::var("RUST_LOG").unwrap_or_default())
}

/// The level a `RUST_LOG` value asks for.
fn level_from(raw: &str) -> LevelFilter {
    for part in raw.split(',') {
        let part = part.trim();
        match part {
            "error" => return LevelFilter::ERROR,
            "warn" => return LevelFilter::WARN,
            "info" => return LevelFilter::INFO,
            "debug" => return LevelFilter::DEBUG,
            "trace" => return LevelFilter::TRACE,
            _ => {}
        }
    }
    LevelFilter::INFO
}

/// A `tracing` subscriber that writes one line per event to a file.
struct FileSubscriber {
    file: Arc<Mutex<File>>,
    level: LevelFilter,
}

impl Subscriber for FileSubscriber {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        match self.level.into_level() {
            Some(max) => *metadata.level() <= max,
            // `OFF` — nothing is logged.
            None => false,
        }
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> Id {
        // Spans are not tracked: the daemon's events are point-in-time
        // facts, not a tree of them.
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = EventVisitor::default();
        event.record(&mut visitor);
        let metadata = event.metadata();
        let line = format!(
            "{} {:<5} {} {}{}",
            chrono::Utc::now().to_rfc3339(),
            metadata.level().as_str(),
            metadata.target(),
            visitor.message,
            visitor.fields(),
        );
        if let Ok(mut file) = self.file.lock() {
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

/// The fields of one event.
#[derive(Default)]
struct EventVisitor {
    message: String,
    fields: String,
}

impl Visit for EventVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.push(field, &format!("{:?}", value));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.push(field, value);
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.push(field, &value.to_string());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.push(field, &value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.push(field, &value.to_string());
    }
}

impl EventVisitor {
    /// The `message` field is the line's text; the others are appended as
    /// `key=value`.
    fn push(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
            return;
        }
        if !self.fields.is_empty() {
            self.fields.push(' ');
        }
        self.fields.push_str(field.name());
        self.fields.push('=');
        self.fields.push_str(value);
    }

    /// The fields as they follow the message — with a space in front, so
    /// the line reads as one sentence.
    fn fields(&self) -> String {
        if self.fields.is_empty() {
            String::new()
        } else {
            format!(" {}", self.fields)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_comes_from_the_environment() {
        assert_eq!(level_from("error"), LevelFilter::ERROR);
        assert_eq!(level_from("warn,janus_ssh_lib=trace"), LevelFilter::WARN);
        assert_eq!(level_from("debug"), LevelFilter::DEBUG);
        // Nothing usable in the variable — the default.
        assert_eq!(level_from("janus_ssh_lib=trace"), LevelFilter::INFO);
        assert_eq!(level_from(""), LevelFilter::INFO);
    }
}
