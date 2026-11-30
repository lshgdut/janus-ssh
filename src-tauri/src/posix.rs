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

/// The path of the executable a process is running.
///
/// `None` when the path cannot be read — **the caller has to treat that
/// as "nothing is known about this process"**, never as "it is ours".
/// (The Swift engine asked the same question with `proc_pidpath`.)
///
/// **Linux** — `/proc/<pid>/exe` is a symlink to the binary the process
/// was started from. **macOS** — `proc_pidpath` is the kernel's own
/// answer to the same question.
#[cfg(target_os = "linux")]
pub fn process_exe_path(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let link = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(link.to_string_lossy().into_owned())
}

/// The path of the executable a process is running — macOS.
///
/// `proc_pidpath` is part of libSystem, so no extra dependency is needed.
#[cfg(target_os = "macos")]
pub fn process_exe_path(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    /// `PROC_MAXPATHLEN` — the kernel's own limit.
    const MAX_PATH: usize = 4096;
    let mut buffer = [0u8; MAX_PATH];
    // SAFETY: the buffer is `MAX_PATH` bytes long and its length goes
    // along with it, so the kernel writes at most that many bytes into
    // it. The result is the number of bytes it wrote.
    let written = unsafe {
        proc_pidpath(
            pid,
            buffer.as_mut_ptr() as *mut std::ffi::c_void,
            MAX_PATH as i32,
        )
    };
    if written <= 0 {
        // The process is gone, or it belongs to somebody else and the
        // kernel will not say.
        return None;
    }
    let bytes = &buffer[..written as usize];
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

/// The path of the executable a process is running — nowhere to ask.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn process_exe_path(_pid: i32) -> Option<String> {
    None
}

// `proc_pidpath` — the path of the executable a process runs.
//
// Declared by hand: the crate has no `libc` dependency, and macOS keeps
// this one in libSystem.
#[cfg(target_os = "macos")]
extern "C" {
    fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, buffersize: i32) -> i32;
}

/// Does this process lead its own process group?
///
/// **The group kill only reaches the group when the pid is its leader.**
/// `kill(-pid, …)` addresses the process group whose id is `pid` — and
/// there is no such group unless the process leads it. The ssh children
/// this app spawns do (they are given a group of their own), but a pid
/// out of a registry the user can edit is not guaranteed to be one.
///
/// The answer decides whether the group may be signalled at all: a
/// `kill(-pid, …)` for a pid that is **not** a leader would address some
/// *other* group — so the check is what keeps the group kill safe.
pub fn is_process_group_leader(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: `getpgid` only reads the process table — it changes
        // nothing and it cannot fail in a way that matters here. A pid
        // that is gone (or that lives in another session) answers `-1`.
        unsafe { getpgid(pid) == pid }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

// `getpgid` — the process group a process belongs to.
#[cfg(unix)]
extern "C" {
    fn getpgid(pid: i32) -> i32;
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

    /// The executable path is the **proof** that a pid is still ours.
    #[cfg(unix)]
    #[test]
    fn the_executable_path_is_the_path_of_the_running_binary() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let path = process_exe_path(pid).expect("the path of a running process");
        assert!(path.ends_with("sleep"), "got: {path}");
        let _ = child.kill();
        let _ = child.wait();
    }

    /// A process that is gone has no path — and therefore no proof.
    #[cfg(unix)]
    #[test]
    fn a_process_that_is_gone_has_no_executable_path() {
        let mut gone = std::process::Command::new("true").spawn().unwrap();
        let pid = gone.id() as i32;
        gone.wait().unwrap();
        assert_eq!(process_exe_path(pid), None, "a reaped process has no path");
        assert_eq!(process_exe_path(0), None, "pid 0 is not a process");
    }

    /// The group kill only reaches the group when the pid **leads** it.
    #[cfg(unix)]
    #[test]
    fn a_plain_child_does_not_lead_a_process_group() {
        // The child is in **our** group: it does not lead one, so a
        // `kill(-pid, …)` would address somebody else's group.
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        assert!(
            !is_process_group_leader(pid),
            "a plain child must not be taken for a group leader"
        );
        let _ = child.kill();
        let _ = child.wait();
    }
}
