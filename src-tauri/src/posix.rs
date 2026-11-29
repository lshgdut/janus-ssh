//! The handful of POSIX calls the backend needs.
//!
//! The crate has no `libc` dependency, so the calls it needs are declared
//! by hand — **one** copy, so there is a single place to look and a single
//! place to get the signatures right. (The Swift engine had the same
//! handful: `kill`, and — for the daemon — `setsid`.)

/// `SIGTERM` — the polite way to ask a process to go away.
pub const SIGTERM: i32 = 15;

/// `SIGKILL` — the last resort.
pub const SIGKILL: i32 = 9;

/// Send a signal to a process.
///
/// A **negative** `pid` addresses a *process group* — every process whose
/// process group id is `-pid`.
///
/// # Safety
///
/// `pid` must be a process id (or process group id) the caller is allowed
/// to signal, and `signal` a real signal number.
#[cfg(unix)]
pub(crate) unsafe fn kill(pid: i32, signal: i32) -> i32 {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    kill(pid, signal)
}

/// No signals on this platform.
///
/// The stub keeps the call sites free of `cfg` — they simply do nothing.
/// (`kill` is not in the Windows CRT: a call to it compiles and fails to
/// **link**, which is why the real one is Unix-only.)
#[cfg(not(unix))]
pub(crate) unsafe fn kill(_pid: i32, _signal: i32) -> i32 {
    -1
}

/// Is this process still alive?
///
/// `kill(pid, 0)` asks the kernel about a process without signalling it:
/// it succeeds while the process exists and fails with `ESRCH` once it is
/// gone.
///
/// Without a way to ask, assume the process is alive. The safe direction:
/// a live process must not be orphaned, so refusing to replace it is the
/// answer that cannot hurt.
pub fn process_is_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 does not signal anything — it only asks the
        // kernel whether the process exists.
        let rc = unsafe { kill(pid, 0) };
        if rc == 0 {
            return true;
        }
        // `EPERM` means the process is there but belongs to another user: it
        // is alive, and definitely not ours to replace. (`EPERM` is 1 on
        // every Unix platform.)
        std::io::Error::last_os_error().raw_os_error() == Some(1)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Start a new session — detach from the controlling terminal.
///
/// This is what `setsid(2)` does: the calling process becomes the leader of
/// a **new session**, with no controlling terminal and no parent process
/// group. It is the difference between "a background process" and "a
/// daemon".
///
/// # Safety
///
/// The caller must not be a process group leader already — `setsid` fails
/// with `EPERM` in that case.
#[cfg(unix)]
pub(crate) unsafe fn setsid() -> i32 {
    extern "C" {
        fn setsid() -> i32;
    }
    setsid()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The liveness check is what keeps a stale pid from blocking a start.
    #[cfg(unix)]
    #[test]
    fn a_live_process_is_alive_and_a_dead_one_is_not() {
        // A process that is certainly gone.
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let dead_pid = gone.id() as i32;
        gone.wait().unwrap();
        assert!(!process_is_alive(dead_pid), "pid {dead_pid} is gone");

        // A process that is certainly there.
        let mut alive = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let live_pid = alive.id() as i32;
        assert!(process_is_alive(live_pid), "pid {live_pid} is running");
        let _ = alive.kill();
        let _ = alive.wait();

        // A pid that cannot exist.
        assert!(!process_is_alive(0));
        assert!(!process_is_alive(-1));
    }
}
