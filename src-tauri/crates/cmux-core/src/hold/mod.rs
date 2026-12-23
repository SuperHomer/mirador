//! Session holders: one process per pane that owns its PTY and child, so
//! terminals keep running when the app quits and a relaunch reattaches to
//! them. Design and rationale: docs/design/session-persistence.md.
//!
//! A holder listens on a Unix socket (macOS, Linux) or a named pipe
//! (Windows) — see [`conn`]. Where those live is a *location*: a directory
//! of sockets, or a pipe-name prefix.

pub mod client;
pub mod conn;
pub mod replay;
pub mod server;
pub mod wire;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

/// Where this user's holders live.
///
/// On unix, a directory in the runtime dir (`config::runtime_dir`, which
/// says why there).
///
/// On Windows, a pipe-name prefix carrying the user name, like the
/// automation pipe's: named pipes live in one machine-wide namespace.
pub fn location() -> PathBuf {
    #[cfg(unix)]
    {
        crate::config::runtime_dir().join("holders")
    }
    #[cfg(windows)]
    {
        let user: String = std::env::var("USERNAME")
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        PathBuf::from(format!(r"\\.\pipe\mirador-hold-{user}"))
    }
}

/// A pane's holder endpoint. Pane ids are uuids we generate; still, never
/// trust one as a path component.
pub fn socket_path(pane_id: &str) -> PathBuf {
    conn::endpoint(&location(), &safe_id(pane_id))
}

fn safe_id(pane_id: &str) -> String {
    pane_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect()
}

/// Starts `mira __hold` for a pane and returns once it accepts
/// connections. `mira` is the bundled CLI next to the app binary.
pub fn launch(
    mira: &Path,
    pane: &str,
    socket: &Path,
    cwd: Option<&str>,
    cols: u16,
    rows: u16,
    program: &server::Program,
) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut cmd = Command::new(mira);
    cmd.arg("__hold")
        .args(["--pane", pane])
        .arg("--socket")
        .arg(socket)
        .args(["--cols", &cols.to_string(), "--rows", &rows.to_string()]);
    if let Some(cwd) = cwd {
        cmd.args(["--cwd", cwd]);
    }
    match program {
        server::Program::Shell => {}
        server::Program::Command(line) => {
            cmd.args(["--command", line]);
        }
        server::Program::Ssh(host, command) => {
            cmd.args(["--ssh", host]);
            if let Some(command) = command {
                cmd.args(["--ssh-command", command]);
            }
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = spawn_detached(&mut cmd)?;

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if conn::is_alive(socket) {
            // The holder is our child until we exit: on unix a thread
            // waits on it, or one that ends while the app runs would linger
            // as a zombie. Windows has no zombies; the handle just closes.
            #[cfg(unix)]
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
        if Instant::now() >= deadline || matches!(child.try_wait(), Ok(Some(_))) {
            // Never leave a holder behind that nobody can reach.
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("holder for {pane} never opened {}", socket.display()),
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// On unix the holder detaches itself (`setsid` in `mira __hold`). On
/// Windows it has to be started detached: no console, and — where the job
/// the app runs in allows it — outside that job, so closing the app's job
/// cannot take the holders with it.
///
/// Not `CREATE_NEW_PROCESS_GROUP`: that starts the process ignoring Ctrl+C,
/// which every descendant inherits, so Ctrl+C in a pane stopped nothing.
/// A process with no console receives no console control events anyway,
/// so the group bought nothing.
fn spawn_detached(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, DETACHED_PROCESS};
        let detached = DETACHED_PROCESS;
        match cmd.creation_flags(detached | CREATE_BREAKAWAY_FROM_JOB).spawn() {
            Ok(child) => return Ok(child),
            // A job that forbids breakaway refuses the flag outright; stay
            // in it rather than not start at all.
            Err(e) if e.raw_os_error() == Some(5) => {}
            Err(e) => return Err(e),
        }
        cmd.creation_flags(detached).spawn()
    }
    #[cfg(not(windows))]
    {
        cmd.spawn()
    }
}

/// Whether a live holder answers for this pane.
pub fn is_alive(pane_id: &str) -> bool {
    conn::is_alive(&socket_path(pane_id))
}

/// Whether nothing is left of this pane's holder, so a new one can take its
/// place. On unix its socket file must be gone too: a holder stops
/// answering a moment before it removes that file, and would take a new
/// holder's away.
pub fn is_gone(pane_id: &str) -> bool {
    let socket = socket_path(pane_id);
    !conn::is_alive(&socket) && (cfg!(windows) || !socket.exists())
}

/// Pane ids with a live holder at this user's location.
pub fn live_panes() -> Vec<String> {
    conn::live_panes(&location())
}

/// Live holders no pane in the session names: what is left when the app
/// crashed, or died before saving a pane it had just opened. Reopened
/// rather than killed — those are exactly the cases where the holder has
/// work the user wants back.
pub fn orphans(live: &[String], session_panes: &[String]) -> Vec<String> {
    live.iter()
        .filter(|p| !session_panes.contains(p))
        .cloned()
        .collect()
}

/// Ends every holder at this user's location — attached or not, orphaned
/// or not — and waits up to `patience` for them to go. For "Quit and end
/// all sessions". Returns the panes whose holder was still answering at the
/// deadline.
pub fn end_all(patience: std::time::Duration) -> Vec<String> {
    end_all_in(&location(), patience)
}

/// Each connection stays open until its holder reports the exit: a holder
/// whose child dies with nobody attached waits a day for someone to
/// collect it, so hanging up straight after `Kill` would leave it there.
pub fn end_all_in(location: &Path, patience: std::time::Duration) -> Vec<String> {
    let panes = conn::live_panes(location);
    let endpoints: Vec<PathBuf> = panes.iter().map(|p| conn::endpoint(location, p)).collect();
    let left = end_these(&endpoints, patience);
    panes.into_iter().zip(endpoints).filter(|(_, e)| left.contains(e)).map(|(p, _)| p).collect()
}

/// Ends `pane`'s holder at this user's location, as [`end_all`] does each
/// one; whether it went within `patience`. None answering is gone already.
pub fn end(pane: &str, patience: std::time::Duration) -> bool {
    end_these(&[socket_path(pane)], patience).is_empty()
}

/// Ends the holders at `endpoints` all at once — `Kill` to each, then each
/// waited for — and gives those still answering at the deadline.
fn end_these(endpoints: &[PathBuf], patience: std::time::Duration) -> Vec<PathBuf> {
    use std::time::Instant;
    let deadline = Instant::now() + patience;
    let mut attached = Vec::new();
    for endpoint in endpoints {
        // Attaching takes the pane over from whoever had it: it is ending.
        if let Ok(mut a) = client::attach(endpoint, 80, 24) {
            if wire::write_frame(&mut a.stream, &wire::Frame::Kill).is_ok() {
                attached.push(a);
            }
        }
    }
    for mut a in attached {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || a.stream.set_read_timeout(Some(left)).is_err() {
                break;
            }
            match wire::read_frame(&mut a.stream) {
                Ok(Some(wire::Frame::Exited(_))) | Ok(None) | Err(_) => break,
                Ok(Some(_)) => {}
            }
        }
    }
    // A holder goes away as it exits; give the last ones a moment.
    loop {
        let left: Vec<PathBuf> = endpoints.iter().filter(|e| conn::is_alive(e)).cloned().collect();
        if left.is_empty() || Instant::now() >= deadline {
            return left;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Windows: a holder that dies takes its pane's processes with it.
///
/// A holder that dies abruptly (killed, or the test process hosting one
/// exiting with it still running) leaves its ConPTY host and the shell
/// under it behind. A healthy host exits once its pipes break, and the
/// shell with it; but some of WezTerm's OpenConsole hosts spin from the
/// moment they start and never notice, each holding a core for good.
/// Mirador cannot make those hosts behave; it can make sure nothing
/// outlives a holder that died. So the holder's process goes into a job
/// that kills every process in it once its last handle closes, which the
/// kernel does when the process ends; its PTY host, its shell and what
/// they start are created after, and inherit the job.
///
/// Only a holder that died: one that ends normally lifts the kill first,
/// so what its shell left running (a `Start-Process` server) outlives it,
/// as before. A process that asks to break away from the job may, as a
/// holder started from a pane does ([`spawn_detached`]).
///
/// All of it is best effort: a call that fails is said on stderr, as
/// `pty::conpty` does (only a run from a console shows it, a holder's
/// stderr being null), and the holder goes on. Without a job, or with the
/// kill not set, it runs as it did before there was one.
#[cfg(windows)]
mod job {
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// Holders running in this process: one in `mira __hold`, any number in
    /// the tests, which run them in threads.
    static RUNNING: Mutex<usize> = Mutex::new(0);

    /// From now until [`disarm`], this process dying ends every process it
    /// starts. Call before the PTY is opened, so its host is in the job.
    pub fn arm() {
        let Some(job) = job() else { return };
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if *running == 0 {
            kill_on_close(job, true);
        }
        *running += 1;
    }

    /// A holder ended normally: once none is running here, this process
    /// ending kills nothing.
    pub fn disarm() {
        let Some(job) = job() else { return };
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        *running = running.saturating_sub(1);
        if *running == 0 {
            kill_on_close(job, false);
        }
    }

    /// This process's job, made and joined once. Its handle is never
    /// closed: the kernel closes it when the process ends, which is the
    /// point. None when it cannot be had, say an outer job that allows no
    /// nesting: the holder then runs as it did without one.
    fn job() -> Option<isize> {
        static JOB: OnceLock<Option<isize>> = OnceLock::new();
        *JOB.get_or_init(|| {
            // SAFETY: plain calls on handles this function owns; the job is
            // closed again only when joining it failed.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    let e = std::io::Error::last_os_error();
                    eprintln!("mirador: no job for this holder, so its pane's processes can outlive it: {e}");
                    return None;
                }
                if AssignProcessToJobObject(job, GetCurrentProcess()) == 0 {
                    let e = std::io::Error::last_os_error();
                    CloseHandle(job);
                    eprintln!("mirador: this holder could not join its job, so its pane's processes can outlive it: {e}");
                    return None;
                }
                Some(job as isize)
            }
        })
    }

    /// Sets the kill on close, or lifts it. Should the call fail, the job
    /// keeps the limit it had. A failed arm leaves the kill off, as before
    /// there was a job: a holder that dies can leave its processes behind.
    /// A failed disarm leaves it on: this process ending, even normally,
    /// then ends what its shell left running. Either is said on stderr.
    fn kill_on_close(job: isize, kill: bool) {
        // SAFETY: a zeroed struct is a valid "no limits"; the call reads it.
        let set = unsafe {
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_BREAKAWAY_OK | if kill { JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE } else { 0 };
            SetInformationJobObject(
                job as HANDLE,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if set == 0 {
            let e = std::io::Error::last_os_error();
            if kill {
                eprintln!("mirador: could not set this holder's job to end its pane's processes with it: {e}");
            } else {
                eprintln!("mirador: could not lift this holder's job's kill, so what its shell left running ends with it: {e}");
            }
        }
    }
}
