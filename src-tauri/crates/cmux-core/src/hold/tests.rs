//! A real holder around a real shell, driven over its socket or pipe.
//! These run on every platform CI builds: on Windows they are the only
//! place the holder ever runs before a user's app does.
//!
//! Shell commands come in two spellings, POSIX for unix and PowerShell for
//! Windows (what a command pane runs there).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::client::{attach, Attached};
use super::conn;
use super::server::{serve, HoldConfig, Program};
use super::wire::{read_frame, write_frame, Frame};

/// A cold PowerShell start on a CI runner is not fast.
const PATIENCE: Duration = Duration::from_secs(if cfg!(windows) { 60 } else { 20 });

/// The POSIX or the PowerShell spelling of a test's command.
fn sh(posix: &str, pwsh: &str) -> String {
    if cfg!(windows) { pwsh } else { posix }.to_string()
}

/// Creates a file — the marker a command leaves as its last act, so a test
/// knows it ran without guessing how long a shell takes to start.
fn touch(path: &Path) -> String {
    let quoted = crate::pty::shell::quote_for(crate::pty::shell::Kind::PowerShell, &path.to_string_lossy());
    sh(
        &format!("touch '{}'", path.display()),
        &format!("New-Item -ItemType File -Force -Path {quoted} | Out-Null"),
    )
}

fn marker(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "mh-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_file(&path);
    path
}

fn wait_for_file(path: &Path) {
    let deadline = Instant::now() + PATIENCE;
    while !path.exists() {
        assert!(Instant::now() < deadline, "{} never appeared", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_file(path);
}

/// A private holder location per test. On unix a directory, short (socket
/// paths are capped at ~104 bytes) and 0700, which the holder insists on;
/// on Windows a pipe-name prefix.
fn location() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let id = format!("mh-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst));
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\{id}"))
    } else {
        let dir = PathBuf::from(format!("/tmp/{id}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }
}

fn socket() -> PathBuf {
    conn::endpoint(&location(), "p")
}

fn config(socket: &Path, command: &str, grace: Duration) -> HoldConfig {
    HoldConfig {
        pane: "test-pane".into(),
        socket: socket.to_path_buf(),
        cwd: None,
        cols: 80,
        rows: 24,
        program: Program::Command(command.into()),
        replay_bytes: HoldConfig::DEFAULT_REPLAY_BYTES,
        exited_grace: grace,
    }
}

fn spawn_at(socket: &Path, command: &str, grace: Duration) -> JoinHandle<io::Result<Option<i32>>> {
    let config = config(socket, command, grace);
    let holder = std::thread::spawn(move || serve(config));
    let deadline = Instant::now() + PATIENCE;
    while !conn::is_alive(socket) {
        assert!(Instant::now() < deadline, "holder never listened on {}", socket.display());
        std::thread::sleep(Duration::from_millis(10));
    }
    holder
}

fn start(command: &str, grace: Duration) -> (PathBuf, JoinHandle<io::Result<Option<i32>>>) {
    let path = socket();
    let holder = spawn_at(&path, command, grace);
    (path, holder)
}

fn connect(path: &Path) -> Attached {
    connect_sized(path, 80, 24)
}

fn connect_sized(path: &Path, cols: u16, rows: u16) -> Attached {
    let a = attach(path, cols, rows).expect("attach");
    a.stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    a
}

/// What a terminal does with live output that asks for the cursor: answer.
/// ConPTY asks before it starts the shell, and an attached client is the
/// terminal — the holder only answers while nobody is.
fn answer_queries(a: &mut Attached, bytes: &[u8]) {
    if bytes.windows(4).any(|w| w == b"\x1b[6n") {
        let _ = write_frame(&mut a.stream, &Frame::Input(b"\x1b[1;1R".to_vec()));
    }
}

fn timed_out(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

/// Reads `Output` until `needle` has appeared (searching `seen` too), or
/// until `Exited`/EOF. Returns everything seen and the exit, if any.
fn read_until(a: &mut Attached, mut seen: Vec<u8>, needle: &str) -> (String, Option<Option<i32>>) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if String::from_utf8_lossy(&seen).contains(needle) {
            return (String::from_utf8_lossy(&seen).into_owned(), None);
        }
        assert!(
            Instant::now() < deadline,
            "never saw {needle:?}; got {:?}",
            String::from_utf8_lossy(&seen)
        );
        match read_frame(&mut a.stream) {
            Ok(Some(Frame::Output(bytes))) => {
                answer_queries(a, &bytes);
                seen.extend(bytes);
            }
            Ok(Some(Frame::Exited(code))) => {
                return (String::from_utf8_lossy(&seen).into_owned(), Some(code))
            }
            Ok(None) => return (String::from_utf8_lossy(&seen).into_owned(), None),
            Ok(Some(_)) => {}
            Err(e) if timed_out(&e) => {}
            Err(e) => panic!("read: {e}"),
        }
    }
}

fn wait_exit(a: &mut Attached) -> Option<i32> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        assert!(Instant::now() < deadline, "no Exited frame");
        match read_frame(&mut a.stream) {
            Ok(Some(Frame::Exited(code))) => return code,
            Ok(Some(Frame::Output(bytes))) => answer_queries(a, &bytes),
            Ok(None) => panic!("EOF before Exited"),
            _ => {}
        }
    }
}

fn send(a: &mut Attached, frame: Frame) {
    write_frame(&mut a.stream, &frame).unwrap();
}

fn kill_and_join(mut a: Attached, holder: JoinHandle<io::Result<Option<i32>>>) {
    send(&mut a, Frame::Kill);
    wait_exit(&mut a);
    holder.join().unwrap().unwrap();
}

#[test]
fn output_input_and_exit_reach_the_client() {
    let (path, holder) = start(
        &sh(
            "echo hello; read x; echo got:$x",
            r#"echo hello; $x = Read-Host; echo "got:$x""#,
        ),
        PATIENCE,
    );
    let mut a = connect(&path);
    assert!(a.pid.is_some());
    assert_eq!(a.exit_code, None);
    let replay = std::mem::take(&mut a.replay);
    read_until(&mut a, replay, "hello");

    send(&mut a, Frame::Input(b"abc\r".to_vec()));
    let (seen, _) = read_until(&mut a, Vec::new(), "got:abc");
    assert!(seen.contains("got:abc"));
    assert_eq!(wait_exit(&mut a), Some(0));

    assert_eq!(holder.join().unwrap().unwrap(), Some(0));
    assert!(!conn::is_alive(&path), "still listening after its child exited");
}

/// The holder's last word must survive its closing the connection. On
/// Windows a disconnect discards whatever the client hasn't read, so this
/// client reads nothing until well after the holder is gone: the `Exited`
/// frame has to be waiting for it anyway.
#[test]
fn the_exit_frame_outlives_the_holder_closing() {
    let (path, holder) = start(&sh("echo ready; sleep 30", "echo ready; Start-Sleep 30"), PATIENCE);
    let mut a = connect(&path);
    let replay = std::mem::take(&mut a.replay);
    read_until(&mut a, replay, "ready");
    send(&mut a, Frame::Kill);
    // Not reading: let the holder write `Exited`, close, and finish first.
    holder.join().unwrap().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    wait_exit(&mut a);
}

#[test]
fn reattach_replays_what_was_printed_while_detached() {
    let printed = marker("two");
    let (path, holder) = start(
        &sh(
            &format!("echo one; sleep 1; echo two; {}; sleep 30", touch(&printed)),
            &format!("echo one; Start-Sleep 1; echo two; {}; Start-Sleep 30", touch(&printed)),
        ),
        PATIENCE,
    );
    let mut a = connect(&path);
    let replay = std::mem::take(&mut a.replay);
    read_until(&mut a, replay, "one");
    send(&mut a, Frame::Detach);
    drop(a);

    wait_for_file(&printed);
    let b = connect(&path);
    let replay = String::from_utf8_lossy(&b.replay).into_owned();
    assert!(replay.contains("one") && replay.contains("two"), "replay: {replay:?}");
    kill_and_join(b, holder);
}

#[test]
fn an_exit_while_detached_waits_for_a_client_to_collect_it() {
    let done = marker("done");
    let (path, holder) = start(&format!("echo bye; {}", touch(&done)), PATIENCE);
    wait_for_file(&done);
    std::thread::sleep(Duration::from_millis(1000));
    // Nobody attached when it exited, and the holder is still waiting.
    assert!(!holder.is_finished(), "holder quit before anyone saw the exit");

    let mut a = connect(&path);
    assert_eq!(a.exit_code, Some(0));
    assert!(String::from_utf8_lossy(&a.replay).contains("bye"));
    assert_eq!(wait_exit(&mut a), Some(0));
    assert_eq!(holder.join().unwrap().unwrap(), Some(0));
}

#[test]
fn an_uncollected_exit_gives_up_after_the_grace_period() {
    let (_path, holder) = start(&sh("true", "exit 0"), Duration::from_millis(300));
    let deadline = Instant::now() + PATIENCE;
    while !holder.is_finished() {
        assert!(Instant::now() < deadline, "holder outlived its grace period");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(holder.join().unwrap().unwrap(), Some(0));
}

#[test]
fn a_new_client_displaces_the_old_one() {
    let (path, holder) = start(&sh("echo ready; sleep 30", "echo ready; Start-Sleep 30"), PATIENCE);
    let mut first = connect(&path);
    let replay = std::mem::take(&mut first.replay);
    read_until(&mut first, replay, "ready");

    let second = connect(&path);
    let deadline = Instant::now() + PATIENCE;
    loop {
        assert!(Instant::now() < deadline, "first client never cut off");
        // The holder shuts the old connection down: EOF, or an error.
        match read_frame(&mut first.stream) {
            Ok(None) => break,
            Err(e) if timed_out(&e) => {}
            Err(_) => break,
            Ok(Some(_)) => {}
        }
    }
    kill_and_join(second, holder);
}

#[test]
fn the_attach_size_reaches_the_child() {
    let (path, holder) = start(
        &sh(
            "sleep 1; stty size; sleep 30",
            r#"Start-Sleep 1; $s = $Host.UI.RawUI.WindowSize; echo "$($s.Height) $($s.Width)"; Start-Sleep 30"#,
        ),
        PATIENCE,
    );
    let mut a = connect_sized(&path, 100, 30);
    let replay = std::mem::take(&mut a.replay);
    read_until(&mut a, replay, "30 100");
    kill_and_join(a, holder);
}

#[test]
fn a_live_holder_is_never_taken_over() {
    let (path, holder) = start(&sh("sleep 30", "Start-Sleep 30"), PATIENCE);
    let err = serve(config(&path, &sh("true", "exit 0"), PATIENCE)).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AddrInUse);

    let a = connect(&path);
    kill_and_join(a, holder);
}

/// Leaves a socket file nobody listens on. Not just bind-then-drop: on
/// macOS a socket is made close-on-exec a moment after it is created, so a
/// child that another test forks in that moment inherits it and keeps it
/// answering until the child exits. Wait that out.
#[cfg(unix)]
fn stale_socket(path: &Path) {
    use std::os::unix::net::{UnixListener, UnixStream};
    drop(UnixListener::bind(path).unwrap());
    let deadline = Instant::now() + PATIENCE;
    while UnixStream::connect(path).is_ok() {
        assert!(Instant::now() < deadline, "{} never went stale", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn private_dir(dir: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A socket file outlives a holder that died; a pipe does not, so there is
/// nothing like this on Windows.
#[cfg(unix)]
#[test]
fn a_stale_socket_file_is_replaced() {
    let path = socket();
    private_dir(path.parent().unwrap(), 0o700);
    stale_socket(&path);
    assert!(path.exists());
    assert_eq!(serve(config(&path, "echo fresh", Duration::from_millis(200))).unwrap(), Some(0));
}

/// The directory is unix's security boundary; Windows pipes get theirs from
/// the default security descriptor.
#[cfg(unix)]
#[test]
fn a_directory_others_can_enter_is_refused() {
    let path = socket();
    private_dir(path.parent().unwrap(), 0o755);
    let err = serve(config(&path, "true", Duration::from_millis(200))).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn notifications_raised_while_detached_are_reported_once() {
    // A marker, not polling: every attach counts as being seen live, so
    // checking by attaching could swallow the very notification under test.
    let sent = marker("sent");
    let (path, holder) = start(
        &sh(
            &format!(
                "echo up; read a; printf '\\033]777;notify;Claude Code;finished responding\\007'; \
                 {}; read b; printf '\\033]9;seen live\\007'; echo live; read c",
                touch(&sent)
            ),
            &format!(
                "echo up; $a = Read-Host; \
                 Write-Host -NoNewline \"$([char]27)]777;notify;Claude Code;finished responding$([char]7)\"; \
                 {}; $b = Read-Host; \
                 Write-Host -NoNewline \"$([char]27)]9;seen live$([char]7)\"; echo live; $c = Read-Host",
                touch(&sent)
            ),
        ),
        PATIENCE,
    );
    let mut a = connect(&path);
    assert_eq!(a.missed, 0);
    let replay = std::mem::take(&mut a.replay);
    read_until(&mut a, replay, "up");
    // Leave, then let the child notify with nobody attached.
    send(&mut a, Frame::Input(b"go\r".to_vec()));
    send(&mut a, Frame::Detach);
    drop(a);
    wait_for_file(&sent);

    let mut b = connect(&path);
    assert_eq!(b.missed, 1);
    assert_eq!(b.last_missed.as_deref(), Some("Claude Code: finished responding"));

    // One raised while attached was seen live: not counted for next time.
    send(&mut b, Frame::Input(b"go\r".to_vec()));
    read_until(&mut b, Vec::new(), "live");
    send(&mut b, Frame::Detach);
    drop(b);
    let c = connect(&path);
    assert_eq!((c.missed, c.last_missed.as_deref()), (0, None));
    kill_and_join(c, holder);
}

#[test]
fn end_all_ends_every_holder_it_finds() {
    let loc = location();
    let holders: Vec<_> = ["a", "b"]
        .iter()
        .map(|pane| spawn_at(&conn::endpoint(&loc, pane), &sh("sleep 60", "Start-Sleep 60"), PATIENCE))
        .collect();
    assert_eq!(conn::live_panes(&loc), vec!["a".to_string(), "b".to_string()]);

    // One of them has a client attached, as the app would.
    let _app = attach(&conn::endpoint(&loc, "a"), 80, 24).unwrap();
    assert!(super::end_all_in(&loc, PATIENCE).is_empty());
    for h in holders {
        h.join().unwrap().unwrap();
    }
    assert!(conn::live_panes(&loc).is_empty());
}

#[cfg(unix)]
#[test]
fn listing_sweeps_dead_socket_files() {
    let loc = location();
    let live = spawn_at(&conn::endpoint(&loc, "a"), "sleep 60", PATIENCE);
    stale_socket(&loc.join("dead.sock"));
    assert_eq!(conn::live_panes(&loc), vec!["a".to_string()]);
    assert!(!loc.join("dead.sock").exists(), "dead socket not swept");
    kill_and_join(attach(&conn::endpoint(&loc, "a"), 80, 24).unwrap(), live);
}

/// A program that asks where the cursor is, with nobody attached, would
/// otherwise wait forever: the holder answers in the terminal's place. On
/// Windows every test above that starts a shell before attaching depends
/// on this, because ConPTY asks before it runs the shell at all.
#[cfg(unix)]
#[test]
fn a_cursor_query_while_detached_is_answered() {
    let replied = marker("replied");
    // Raw mode, ask, and block until six bytes of reply arrive.
    let (path, holder) = start(
        &format!(
            "stty raw -echo; printf '\\033[6n'; dd bs=6 count=1 >/dev/null 2>&1; \
             stty sane; {}; sleep 30",
            touch(&replied)
        ),
        PATIENCE,
    );
    wait_for_file(&replied);
    kill_and_join(connect(&path), holder);
}

/// Ctrl+C in a pane stops what runs there. On Windows a holder can start
/// with "ignore Ctrl+C" set — the app's `CREATE_NEW_PROCESS_GROUP` used to
/// do that — and its children inherit it, so `npm run dev` ran on through
/// every ^C. This sets the flag as that launch did, and needs the holder to
/// clear it. (Another test's holder may clear it first, which can only make
/// this pass when it shouldn't, never fail when it shouldn't.)
#[test]
fn ctrl_c_stops_the_command() {
    #[cfg(windows)]
    // SAFETY: a null handler only sets this process's flag.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1);
    }
    // Far longer than PATIENCE: only ^C ends it in time.
    let (path, holder) = start(
        &sh("echo ready; sleep 600", "echo ready; ping -n 600 127.0.0.1"),
        PATIENCE,
    );
    let mut a = connect(&path);
    let replay = std::mem::take(&mut a.replay);
    read_until(&mut a, replay, "ready");
    // Past `echo`, into the long command, before ^C.
    std::thread::sleep(Duration::from_millis(500));
    send(&mut a, Frame::Input(b"\x03".to_vec()));
    wait_exit(&mut a);
    holder.join().unwrap().unwrap();
}

#[test]
fn orphans_are_live_holders_the_session_does_not_name() {
    let live = vec!["a".to_string(), "b".to_string(), "c".to_string()];
    let session = vec!["b".to_string(), "z".to_string()];
    assert_eq!(super::orphans(&live, &session), vec!["a".to_string(), "c".to_string()]);
    assert!(super::orphans(&[], &session).is_empty());
}

/// Windows: what a holder's death takes with it (`hold::job`). Each test
/// runs its holder in a process of its own, this test binary started again
/// for one probe, so it can end that process outright, as a test runner or
/// Task Manager would. Probes are started as the app starts a holder, with
/// no console, and run under Windows' own ConPTY through a config of their
/// own: some of WezTerm's OpenConsole hosts spin from birth in a fresh
/// test process, and a probe's shell has to run.
#[cfg(windows)]
mod death {
    use super::*;
    use std::io::BufRead;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use crate::pty::shell::{quote_for, Kind};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenThread, SuspendThread, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        PROCESS_TERMINATE, THREAD_SUSPEND_RESUME,
    };

    /// Set for a probe to run; without it a probe does nothing.
    const PROBE: &str = "MIRADOR_HOLD_PROBE";

    /// Everything a test started, ended when the test is over, passed or
    /// not: its probe, and every process it recorded, by handle so that a
    /// pid used again since is never hit.
    #[derive(Default)]
    struct Ends {
        probe: Option<Child>,
        handles: Vec<HANDLE>,
    }

    impl Ends {
        fn record(&mut self, pid: u32) -> Option<HANDLE> {
            // SAFETY: a plain call; the handle is closed in `drop`.
            let handle = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) };
            (!handle.is_null()).then(|| {
                self.handles.push(handle);
                handle
            })
        }
    }

    impl Drop for Ends {
        fn drop(&mut self) {
            if let Some(mut probe) = self.probe.take() {
                let _ = probe.kill();
                let _ = probe.wait();
            }
            for &handle in &self.handles {
                // SAFETY: handles this struct opened and owns.
                unsafe {
                    TerminateProcess(handle, 1);
                    CloseHandle(handle);
                }
            }
        }
    }

    /// This test binary again, running only the probe `name`; `file`, when
    /// given, is where the probe writes what it has to say.
    fn probe(name: &str, file: Option<&Path>) -> Child {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::DETACHED_PROCESS;
        let appdata = std::env::temp_dir().join(format!("mirador-hold-probe-{}-{name}", std::process::id()));
        std::fs::create_dir_all(appdata.join("mirador")).unwrap();
        std::fs::write(appdata.join("mirador").join("mirador.json"), r#"{ "conpty": "system" }"#).unwrap();
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("hold::tests::death::{name}"), "--ignored", "--nocapture", "--test-threads=1"])
            .env(PROBE, file.map_or_else(|| "1".into(), |f| f.as_os_str().to_owned()))
            .env("APPDATA", &appdata)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(DETACHED_PROCESS)
            .spawn()
            .unwrap()
    }

    /// The threads process `pid` has now.
    fn threads_of(pid: u32) -> Vec<u32> {
        let mut threads = Vec::new();
        // SAFETY: a snapshot this function opens and closes; the entry is
        // sized as the API asks.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            assert_ne!(snapshot, INVALID_HANDLE_VALUE, "no thread snapshot: {}", io::Error::last_os_error());
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
            let mut more = Thread32First(snapshot, &mut entry);
            while more != 0 {
                if entry.th32OwnerProcessID == pid {
                    threads.push(entry.th32ThreadID);
                }
                more = Thread32Next(snapshot, &mut entry);
            }
            CloseHandle(snapshot);
        }
        threads
    }

    /// Suspends thread `tid`, or says why it could not.
    fn suspend_thread(tid: u32) -> io::Result<()> {
        // SAFETY: a thread handle this function opens and closes.
        unsafe {
            let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, tid);
            if thread.is_null() {
                return Err(io::Error::last_os_error());
            }
            let suspended = SuspendThread(thread);
            let e = io::Error::last_os_error();
            CloseHandle(thread);
            if suspended == u32::MAX {
                return Err(e);
            }
        }
        Ok(())
    }

    /// Stops every thread of process `pid`: a host that no longer answers
    /// anything, as a spinning one does not notice its pipes break. Looks
    /// again until no thread of it is left running, and fails the test on
    /// any thread it cannot stop that is still there.
    fn suspend(pid: u32) {
        let mut suspended = std::collections::HashSet::new();
        for _ in 0..20 {
            let running: Vec<u32> = threads_of(pid).into_iter().filter(|t| !suspended.contains(t)).collect();
            if running.is_empty() {
                assert!(!suspended.is_empty(), "process {pid} has no thread to suspend");
                return;
            }
            for tid in running {
                match suspend_thread(tid) {
                    Ok(()) => {
                        suspended.insert(tid);
                    }
                    // One that ended in between needs no stopping.
                    Err(e) => assert!(!threads_of(pid).contains(&tid), "thread {tid} of process {pid} was not suspended: {e}"),
                }
            }
        }
        panic!("process {pid} kept starting threads while being suspended");
    }

    #[test]
    #[ignore = "a probe, run in a process of its own by a_dead_holder_takes_its_console_and_shell_with_it"]
    fn probe_a_holder_to_kill() {
        if std::env::var_os(PROBE).is_none() {
            return;
        }
        let (_path, _holder) = start("Start-Sleep 300", PATIENCE);
        println!("listening");
        std::thread::sleep(Duration::from_secs(300));
    }

    /// A holder killed outright takes its ConPTY host and its shell with
    /// it, even stopped ones that would never notice it went.
    #[test]
    fn a_dead_holder_takes_its_console_and_shell_with_it() {
        let mut ends = Ends::default();
        let probe = ends.probe.insert(probe("probe_a_holder_to_kill", None));
        let (pid, stdout) = (probe.id(), probe.stdout.take().unwrap());
        let (lines, listening) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
                if line.contains("listening") {
                    let _ = lines.send(());
                }
            }
        });
        listening.recv_timeout(PATIENCE).expect("the probe's holder never listened");
        // Its children: the ConPTY host and the shell under it.
        let deadline = Instant::now() + PATIENCE;
        let children = loop {
            let children = crate::ports::process_children().remove(&pid).unwrap_or_default();
            if children.len() >= 2 {
                break children;
            }
            assert!(Instant::now() < deadline, "the probe's holder never started its host and shell: {children:?}");
            std::thread::sleep(Duration::from_millis(50));
        };
        let handles: Vec<(u32, HANDLE)> = children
            .iter()
            .map(|&child| (child, ends.record(child).unwrap_or_else(|| panic!("process {child} ended early"))))
            .collect();
        for &child in &children {
            suspend(child);
        }

        let probe = ends.probe.as_mut().unwrap();
        probe.kill().unwrap();
        let _ = probe.wait();
        let deadline = Instant::now() + Duration::from_secs(10);
        for (child, handle) in handles {
            let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
            // SAFETY: a handle `ends` holds open.
            let waited = unsafe { WaitForSingleObject(handle, left) };
            match waited {
                WAIT_OBJECT_0 => {}
                WAIT_TIMEOUT => panic!("process {child} outlived its holder"),
                _ => panic!("waiting for process {child} failed ({waited:#x}): {}", io::Error::last_os_error()),
            }
        }
    }

    #[test]
    #[ignore = "a probe, run in a process of its own by a_holder_that_ends_normally_kills_nothing"]
    fn probe_a_holder_that_ends() {
        let Some(file) = std::env::var_os(PROBE) else { return };
        let command = format!(
            "$p = Start-Process -FilePath ping.exe -ArgumentList '-n','120','127.0.0.1' -WindowStyle Hidden -PassThru; \
             Set-Content -LiteralPath {} -Value $p.Id",
            quote_for(Kind::PowerShell, &file.to_string_lossy())
        );
        serve(config(&socket(), &command, Duration::from_millis(200))).unwrap();
    }

    /// A holder whose child ended, and which then ended normally, kills
    /// nothing: what its shell left running goes on.
    #[test]
    fn a_holder_that_ends_normally_kills_nothing() {
        let mut ends = Ends::default();
        let file = std::env::temp_dir().join(format!("mirador-hold-left-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let probe = ends.probe.insert(probe("probe_a_holder_that_ends", Some(&file)));
        let deadline = Instant::now() + PATIENCE * 2;
        let status = loop {
            if let Some(status) = probe.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "the probe's holder never ended");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(status.success(), "the probe failed: {status}");
        let left = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("its shell started nothing: {e}"));
        let _ = std::fs::remove_file(&file);
        let pid: u32 = left.trim().parse().unwrap();
        let died = format!("process {pid}, which its shell left running, died with the holder");
        let handle = ends.record(pid).unwrap_or_else(|| panic!("{died}"));
        // SAFETY: a handle `ends` holds open.
        let waited = unsafe { WaitForSingleObject(handle, 2000) };
        assert_eq!(waited, WAIT_TIMEOUT, "{died}");
    }
}
