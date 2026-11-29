use crate::error::AppError;
use crate::ssh::ssh_command_builder::SshCommand;
use async_trait::async_trait;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tracing::debug;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum SshEvent {
    Stdout(String),
    Stderr(String),
    Terminated { exit_code: Option<i32>, signal: Option<i32> },
}

/// Handle to a spawned SSH process. Mirrors `SSHProcessHandle` from the Swift engine.
pub struct SshProcessHandle {
    pub id: Uuid,
    pub pid: Option<i32>,
    pub events: mpsc::Receiver<SshEvent>,
    child: Child,
}

impl SshProcessHandle {
    pub fn events(&mut self) -> &mut mpsc::Receiver<SshEvent> {
        &mut self.events
    }

    /// Graceful terminate → SIGTERM → 5s → SIGKILL.
    pub async fn terminate_gracefully(&mut self) -> Result<(), AppError> {
        if let Some(pid) = self.pid {
            unsafe { libc_kill(pid, 15) }; // SIGTERM
        }
        // Wait up to 5s for graceful exit
        match tokio::time::timeout(std::time::Duration::from_secs(5), self.child.wait()).await {
            Ok(_) => Ok(()),
            Err(_) => {
                if let Some(pid) = self.pid {
                    unsafe { libc_kill(pid, 9) }; // SIGKILL
                }
                let _ = self.child.kill().await;
                Ok(())
            }
        }
    }

    /// Synchronous, immediate SIGKILL — for App willTerminate path.
    pub fn terminate_now(&self) {
        if let Some(pid) = self.pid {
            unsafe { libc_kill(-(pid as i32), 9) }; // process group kill
        }
    }
}

/// Send a signal to a process.
///
/// Crate-internal so that the CLI's daemon management can ask a wedged
/// engine to terminate without growing a second copy of the FFI.
pub(crate) unsafe fn libc_kill(pid: i32, signal: i32) -> i32 {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    kill(pid, signal)
}

#[async_trait]
pub trait SshProcessManaging: Send + Sync {
    async fn launch(&self, profile_id: Uuid, cmd: SshCommand) -> Result<SshProcessHandle, AppError>;
    async fn terminate(&self, profile_id: Uuid) -> Result<(), AppError>;
    async fn terminate_all(&self) -> Result<(), AppError>;
    fn terminate_all_now(&self);
}

pub struct SshProcessManager {
    /// Track only running PIDs (not full handles) — needed for `terminate_all_now`
    /// synchronous kill. The actual `SshProcessHandle` is owned by the caller.
    live_pids: tokio::sync::Mutex<std::collections::HashMap<Uuid, i32>>,
}

impl SshProcessManager {
    pub fn new() -> Self {
        Self { live_pids: tokio::sync::Mutex::new(std::collections::HashMap::new()) }
    }
}

#[async_trait]
impl SshProcessManaging for SshProcessManager {
    async fn launch(&self, profile_id: Uuid, cmd: SshCommand) -> Result<SshProcessHandle, AppError> {
        debug!(profile_id = %profile_id, "spawning ssh");
        let mut command = Command::new(&cmd.executable);
        command
            .args(&cmd.arguments)
            .current_dir(&cmd.working_directory)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in &cmd.environment {
            if !v.is_empty() {
                command.env(k, v);
            }
        }

        let mut child = command.spawn().map_err(|e| AppError::SshSpawnFailed { underlying: e.to_string() })?;
        let pid = child.id().unwrap_or(0);
        let stdout = child.stdout.take().ok_or_else(|| AppError::SshSpawnFailed { underlying: "no stdout".to_string() })?;
        let stderr = child.stderr.take().ok_or_else(|| AppError::SshSpawnFailed { underlying: "no stderr".to_string() })?;

        let (tx, rx) = mpsc::channel::<SshEvent>(256);

        // stdout reader
        let tx2 = tx.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx.send(SshEvent::Stdout(line)).await.is_err() { break; }
            }
        });

        // stderr reader
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                if tx2.send(SshEvent::Stderr(line)).await.is_err() { break; }
            }
        });

        // Track PID for synchronous terminate_all_now
        if pid > 0 {
            self.live_pids.lock().await.insert(profile_id, pid as i32);
        }

        Ok(SshProcessHandle { id: profile_id, pid: Some(pid as i32), events: rx, child })
    }

    async fn terminate(&self, profile_id: Uuid) -> Result<(), AppError> {
        self.live_pids.lock().await.remove(&profile_id);
        Ok(())
    }

    async fn terminate_all(&self) -> Result<(), AppError> {
        self.live_pids.lock().await.clear();
        Ok(())
    }

    fn terminate_all_now(&self) {
        // Sync best-effort SIGKILL on all tracked PIDs (process group).
        if let Ok(mut pids) = self.live_pids.try_lock() {
            for (_id, pid) in pids.drain() {
                unsafe { libc_kill(-pid, 9) };
            }
        }
    }
}
