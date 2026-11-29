use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Condvar, Mutex};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

use crate::osc::StreamScanner;

pub mod conpty;
pub mod shell;

pub type PaneId = String;

/// Every pane's processes inherit this: it is how `mira` (and therefore an
/// agent's hooks) knows which pane it is running in, on every platform.
/// The tty-based lookup remains as a fallback for processes that lose the
/// environment.
pub const PANE_ENV: &str = "MIRA_PANE";

/// Pause reading the PTY when this many bytes are in flight to the UI…
const HIGH_WATERMARK: u64 = 2 * 1024 * 1024;
/// …and resume once the UI has acked back down to this level.
const LOW_WATERMARK: u64 = 512 * 1024;

#[derive(Default)]
struct FlowState {
    unacked: u64,
    closed: bool,
    /// Never pause: the consumer applies its own backpressure (a holder
    /// writing to a blocking socket) or must never stop reading (a holder
    /// with nobody attached).
    unthrottled: bool,
    /// When the child last printed anything the consumer was handed.
    last_output: Option<std::time::Instant>,
    /// The reader is waiting for the UI: from when it stops at the high
    /// watermark until it is woken to read again, at the low one.
    paused: bool,
}

/// What a pane's output is doing, read without the UI: when it last
/// printed, and whether its reader is held back waiting for the UI to
/// draw what it already has, so that no output says nothing of the child.
#[derive(Debug, Clone, Copy)]
pub struct Output {
    pub last: Option<std::time::Instant>,
    pub paused: bool,
}

/// Byte-accounting backpressure between the PTY reader thread and the UI.
/// Without it, a fast producer (`yes`, `cat bigfile`) overruns the webview.
/// When the reader pauses, the kernel pipe buffer fills and blocks the child
/// process — the same flow control a native terminal gets.
#[derive(Default)]
struct FlowControl {
    state: Mutex<FlowState>,
    cond: Condvar,
}

impl FlowControl {
    /// Counts `n` bytes handed to the consumer. Called under the pane's sink
    /// lock, in the same step as the hand-off — see `forward_chunk`.
    fn add(&self, n: u64) {
        let mut s = self.state.lock().unwrap();
        s.last_output = Some(std::time::Instant::now());
        if !s.unthrottled {
            s.unacked += n;
        }
    }

    fn output(&self) -> Output {
        let s = self.state.lock().unwrap();
        Output { last: s.last_output, paused: s.paused }
    }

    /// Called by the reader thread after each hand-off; blocks while the
    /// high watermark is exceeded. Returns false if the pane was closed.
    fn wait(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        while !s.unthrottled && s.unacked >= HIGH_WATERMARK && !s.closed {
            s.paused = true;
            s = self.cond.wait(s).unwrap();
        }
        s.paused = false;
        !s.closed
    }

    /// A new consumer starts with nothing in flight. Whatever the previous
    /// one was handed and never acked went with it: the new one acks only
    /// what it receives, so that remainder would never come down — and once
    /// it sat above the low watermark, a paused reader would never wake.
    fn reset(&self) {
        self.state.lock().unwrap().unacked = 0;
        self.cond.notify_all();
    }

    fn ack(&self, n: u64) {
        let mut s = self.state.lock().unwrap();
        s.unacked = s.unacked.saturating_sub(n);
        if s.unacked <= LOW_WATERMARK {
            self.cond.notify_all();
        }
    }

    fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.cond.notify_all();
    }
}

type Sink = Arc<Mutex<Box<dyn FnMut(&[u8]) + Send>>>;

/// Passes one chunk of the child's output to the pane's current sink, then
/// waits out the flow-control window. Returns false once the pane is closed.
///
/// What is counted is what the sink was handed, not what was read: the
/// scanner strips notification sequences, and the UI can only ack bytes it
/// received. Counting the input made every stripped byte a debt nothing
/// would ever pay — 2 MB of notifications and the reader stopped for good,
/// the pane frozen and its child blocked on its next write.
///
/// The count is taken under the sink lock, with the hand-off. `set_sink`
/// swaps the sink and resets the count under the same lock, so a chunk is
/// always counted against the consumer that got it; counted after the lock
/// was let go, a chunk handed to the old sink could land on the new count.
fn forward_chunk(
    scanner: &mut dyn StreamScanner,
    sink: &Sink,
    flow: &FlowControl,
    chunk: &[u8],
) -> bool {
    let out = scanner.scan(chunk);
    if !out.is_empty() {
        let mut sink = sink.lock().unwrap();
        (sink)(&out);
        flow.add(out.len() as u64);
    }
    flow.wait()
}

/// The pane's exit callback, held so whichever thread observes the exit
/// first can consume it. `FnOnce` behind a lock is the one-shot guard.
type ExitHook = Arc<Mutex<Option<Box<dyn FnOnce(&str, Option<i32>) + Send>>>>;

struct PtyPane {
    /// Input queue drained by the pane's writer thread. A PTY input write
    /// blocks whenever the child isn't reading its stdin (a busy agent, a
    /// suspended process, a large paste into ConPTY); done inline under the
    /// panes lock, one stalled pane froze every other pane's ack, resize and
    /// exit polling — and, from `write_pty`, the UI thread with them.
    input: std::sync::mpsc::Sender<Vec<u8>>,
    backend: Backend,
    flow: Arc<FlowControl>,
    /// Replaceable output callback: a remounted frontend pane re-attaches
    /// with a fresh channel without respawning the shell.
    sink: Sink,
    pid: Option<u32>,
}

/// Where a pane's terminal lives.
enum Backend {
    /// In this process: the PTY master and the child are ours.
    Local {
        /// Taken to close the PTY. On Windows that is what finally unblocks
        /// a reader parked on a dead child — see `spawn_exit_watcher`.
        master: Option<Box<dyn MasterPty + Send>>,
        child: Box<dyn Child + Send + Sync>,
    },
    /// In a session holder (`crate::hold`): resize, kill and detach are
    /// frames for its writer thread.
        Held {
        control: std::sync::mpsc::Sender<crate::hold::wire::Frame>,
    },
}

impl Backend {
    /// The child, when it is ours to wait on or kill directly.
    fn child_mut(&mut self) -> Option<&mut Box<dyn Child + Send + Sync>> {
        match self {
            Backend::Local { child, .. } => Some(child),
                        Backend::Held { .. } => None,
        }
    }
}

#[derive(Default)]
struct Inner {
    panes: Mutex<HashMap<PaneId, PtyPane>>,
    /// Background tree kills still running (Windows); `finish_kills` waits
    /// for them so quitting right after a close can't orphan the tree.
    kills: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

/// Owns every live PTY. Reader threads stream output through the `on_data`
/// callback supplied at spawn time, so this crate stays free of any IPC or
/// Tauri dependency.
#[derive(Default, Clone)]
pub struct PtyManager {
    inner: Arc<Inner>,
    /// See `FlowState::unthrottled`; set for every pane this manager spawns.
    unthrottled: bool,
}

impl PtyManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// A manager whose panes never wait for `ack`: for a session holder,
    /// whose output goes to a socket (backpressure enough) or, detached, to
    /// a buffer that must keep up with the child.
    pub fn unthrottled() -> Self {
        Self {
            unthrottled: true,
            ..Self::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        &self,
        id: &str,
        cols: u16,
        rows: u16,
        cwd: Option<&str>,
        command: Option<CommandBuilder>,
        mut scanner: Box<dyn StreamScanner>,
        on_data: impl FnMut(&[u8]) + Send + 'static,
        on_exit: impl FnOnce(&str, Option<i32>) + Send + 'static,
    ) -> Result<(), String> {
        if self.inner.panes.lock().unwrap().contains_key(id) {
            return Err(format!("pane {id} already running"));
        }
        conpty::prepare();
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())?;

        let mut command = command.unwrap_or_else(|| shell::interactive(cwd));
        command.env(PANE_ENV, id);
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        // Close our copy of the slave end so reads hit EOF when the child exits.
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;

        let id = id.to_string();

        // Unbounded so `write` never waits; the thread ends (dropping the
        // writer) once the pane leaves the map and the sender goes with it.
        let (input, input_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name(format!("pty-writer-{id}"))
            .spawn(move || {
                let mut writer = writer;
                while let Ok(data) = input_rx.recv() {
                    if writer.write_all(&data).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        let pid = child.process_id();
        let flow = Arc::new(FlowControl::default());
        flow.state.lock().unwrap().unthrottled = self.unthrottled;
        let sink: Sink = Arc::new(Mutex::new(Box::new(on_data)));
        let hook: ExitHook = Arc::new(Mutex::new(Some(Box::new(on_exit))));

        {
            let inner = Arc::clone(&self.inner);
            let flow = Arc::clone(&flow);
            let sink = Arc::clone(&sink);
            let hook = Arc::clone(&hook);
            let id = id.clone();

            // Reader → forwarder handoff. Bounded so a paused forwarder
            // backpressures the reader, which in turn lets the kernel tty
            // buffer fill and block the child — end-to-end flow control.
            let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);

            std::thread::Builder::new()
                .name(format!("pty-reader-{id}"))
                .spawn(move || {
                    let mut buf = [0u8; 8192];
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if tx.send(buf[..n].to_vec()).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    // Dropping tx disconnects the forwarder, which owns cleanup.
                })
                .map_err(|e| e.to_string())?;

            std::thread::Builder::new()
                .name(format!("pty-forward-{id}"))
                .spawn(move || {
                    // Coalesce whatever the reader has produced into one IPC
                    // message (tty queues yield tiny chunks; per-message
                    // webview overhead dominates throughput otherwise).
                    const MAX_BATCH: usize = 128 * 1024;
                    // After close() we keep draining so the dying child's
                    // blocked tty writes can flush and the reader sees EOF.
                    let mut forwarding = true;
                    while let Ok(first) = rx.recv() {
                        let mut batch = first;
                        while batch.len() < MAX_BATCH {
                            match rx.try_recv() {
                                Ok(more) => batch.extend_from_slice(&more),
                                Err(_) => break,
                            }
                        }
                        if !forwarding {
                            continue;
                        }
                        if !forward_chunk(scanner.as_mut(), &sink, &flow, &batch) {
                            forwarding = false;
                        }
                    }
                    // EOF: the child is gone and everything it wrote has been
                    // forwarded. On unix this is the normal path.
                    finish(&inner, &id, &hook, None);
                })
                .map_err(|e| e.to_string())?;
        }

        self.inner.panes.lock().unwrap().insert(
            id.clone(),
            PtyPane {
                input,
                backend: Backend::Local {
                    master: Some(pair.master),
                    child,
                },
                flow,
                sink,
                pid,
            },
        );
        #[cfg(windows)]
        spawn_exit_watcher(Arc::clone(&self.inner), id, hook);
        Ok(())
    }

    /// Redirects a running pane's output to a new callback (frontend
    /// remount), whose flow-control count starts from zero: the old
    /// callback's unacked bytes will never be acked. Returns false if the
    /// pane is not running.
    pub fn set_sink(&self, id: &str, on_data: impl FnMut(&[u8]) + Send + 'static) -> bool {
        let Some((sink, flow)) = self
            .inner
            .panes
            .lock()
            .unwrap()
            .get(id)
            .map(|pane| (Arc::clone(&pane.sink), Arc::clone(&pane.flow)))
        else {
            return false;
        };
        // One step under the sink lock, as the reader counts — see
        // `forward_chunk`.
        let mut sink = sink.lock().unwrap();
        *sink = Box::new(on_data);
        flow.reset();
        true
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.inner.panes.lock().unwrap().contains_key(id)
    }

    /// (pane_id, shell pid) for every live pane.
    pub fn pids(&self) -> Vec<(String, u32)> {
        self.inner
            .panes
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(id, p)| p.pid.map(|pid| (id.clone(), pid)))
            .collect()
    }

    /// Queues `data` for the pane's writer thread; never blocks on the child.
    pub fn write(&self, id: &str, data: &[u8]) -> Result<(), String> {
        let panes = self.inner.panes.lock().unwrap();
        let pane = panes.get(id).ok_or_else(|| format!("no pane {id}"))?;
        pane.input
            .send(data.to_vec())
            .map_err(|_| format!("pane {id} is closing"))
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let panes = self.inner.panes.lock().unwrap();
        let pane = panes.get(id).ok_or_else(|| format!("no pane {id}"))?;
        match &pane.backend {
            Backend::Local { master, .. } => master
                .as_ref()
                .ok_or_else(|| format!("pane {id} is closing"))?
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| e.to_string()),
                        Backend::Held { control } => control
                .send(crate::hold::wire::Frame::Resize { cols, rows })
                .map_err(|_| format!("pane {id} is closing")),
        }
    }

    /// What the pane's output is doing ([`Output`]); None for no such pane.
    pub fn output(&self, id: &str) -> Option<Output> {
        self.inner.panes.lock().unwrap().get(id).map(|pane| pane.flow.output())
    }

    /// Acknowledge `n` bytes processed by the UI, potentially resuming a
    /// paused reader. Unknown panes are ignored (acks race pane exit).
    pub fn ack(&self, id: &str, n: u64) {
        if let Some(pane) = self.inner.panes.lock().unwrap().get(id) {
            pane.flow.ack(n);
        }
    }

    /// Kill the pane's process tree. Removal and reaping happen in the
    /// reader thread's cleanup path once it sees EOF.
    pub fn close(&self, id: &str) -> Result<(), String> {
        let mut panes = self.inner.panes.lock().unwrap();
        if let Some(pane) = panes.get_mut(id) {
            // Unpark a flow-control-paused reader; it switches to drain mode
            // so the child's pending tty writes can flush and EOF arrives.
            pane.flow.close();
            // A holder ends its own child's process group, which it leads
            // and we cannot see from here.
                        if let Backend::Held { control } = &pane.backend {
                let _ = control.send(crate::hold::wire::Frame::Kill);
                return Ok(());
            }
            let pid = pane.pid;
            signal_group(pid, Signal::Hangup);
            #[cfg(windows)]
            {
                // No process groups: taskkill /T walks the tree so a shell's
                // children (the dev server, the test runner) go with it.
                // taskkill takes hundreds of ms per pane and close runs on
                // the UI thread, so the kill happens off it. The pane stays
                // in the map until its exit is observed, so `child` is still
                // ours to kill once the tree is gone.
                let inner = Arc::clone(&self.inner);
                let id = id.to_string();
                let kill = std::thread::spawn({
                    let inner = Arc::clone(&inner);
                    move || {
                        kill_tree(pid);
                        if let Some(child) = inner
                            .panes
                            .lock()
                            .unwrap()
                            .get_mut(&id)
                            .and_then(|pane| pane.backend.child_mut())
                        {
                            let _ = child.kill();
                        }
                    }
                });
                let mut kills = inner.kills.lock().unwrap();
                kills.retain(|k| !k.is_finished());
                kills.push(kill);
            }

            // Escalate to SIGKILL if the process ignores SIGHUP. The pane
            // still being in the map guarantees the pid hasn't been reaped,
            // so it can't have been reused by another process.
            #[cfg(unix)]
            {
                let inner = Arc::clone(&self.inner);
                let id = id.to_string();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    if inner.panes.lock().unwrap().contains_key(&id) {
                        signal_group(pid, Signal::Kill);
                    }
                });
            }
        }
        Ok(())
    }

    /// Blocks until every tree kill started by `close` has run. Call before
    /// the process exits: a pending `taskkill` dies with it, leaving the
    /// closed pane's grandchildren (a dev server, say) running.
    pub fn finish_kills(&self) {
        let kills = std::mem::take(&mut *self.inner.kills.lock().unwrap());
        for kill in kills {
            let _ = kill.join();
        }
    }
}

impl PtyManager {
    /// Attaches a pane to its session holder instead of spawning a child:
    /// the holder's replay is scanned once with events suppressed (they
    /// already happened), then live output flows through the same scanner,
    /// sink and flow control as a local pane. Every other method works on
    /// the pane as before; `close` asks the holder to end it.
    ///
    /// Returns the notifications the child raised while nothing was
    /// attached, as a count and the last one, for the caller to summarize.
    #[allow(clippy::too_many_arguments)]
    pub fn attach_held(
        &self,
        id: &str,
        socket: &std::path::Path,
        cols: u16,
        rows: u16,
        mut scanner: Box<dyn StreamScanner>,
        on_data: impl FnMut(&[u8]) + Send + 'static,
        on_exit: impl FnOnce(&str, Option<i32>) + Send + 'static,
    ) -> Result<(u32, Option<String>), String> {
        use crate::hold::client::attach;
        use crate::hold::wire::{read_frame, write_frame, Frame};

        if self.inner.panes.lock().unwrap().contains_key(id) {
            return Err(format!("pane {id} already running"));
        }
        let attached = attach(socket, cols, rows).map_err(|e| e.to_string())?;
        let missed = (attached.missed, attached.last_missed);
        let mut reader = attached.stream;
        let mut writer = reader.try_clone().map_err(|e| e.to_string())?;
        let id = id.to_string();

        // One writer for every frame, so input, resizes and the kill never
        // interleave on the socket — and a holder slow to read blocks this
        // thread, never the UI.
        let (control, control_rx) = std::sync::mpsc::channel::<Frame>();
        std::thread::Builder::new()
            .name(format!("held-writer-{id}"))
            .spawn(move || {
                for frame in control_rx {
                    if write_frame(&mut writer, &frame).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let (input, input_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        {
            let control = control.clone();
            std::thread::Builder::new()
                .name(format!("held-input-{id}"))
                .spawn(move || {
                    for bytes in input_rx {
                        if control.send(Frame::Input(bytes)).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
        }

        let flow = Arc::new(FlowControl::default());
        let sink: Sink = Arc::new(Mutex::new(Box::new(on_data)));
        let hook: ExitHook = Arc::new(Mutex::new(Some(Box::new(on_exit))));
        // In the map before any output is read, so an exit that arrives at
        // once still finds the pane to remove.
        self.inner.panes.lock().unwrap().insert(
            id.clone(),
            PtyPane {
                input,
                backend: Backend::Held { control },
                flow: Arc::clone(&flow),
                sink: Arc::clone(&sink),
                pid: attached.pid,
            },
        );

        let inner = Arc::clone(&self.inner);
        let replay = attached.replay;
        std::thread::Builder::new()
            .name(format!("held-reader-{id}"))
            .spawn(move || {
                let mut forwarding = true;
                let mut forward = |scanner: &mut Box<dyn StreamScanner>, bytes: &[u8]| {
                    if forwarding && !forward_chunk(scanner.as_mut(), &sink, &flow, bytes) {
                        forwarding = false;
                    }
                };
                scanner.set_replaying(true);
                forward(&mut scanner, &replay);
                scanner.set_replaying(false);

                let mut code = None;
                loop {
                    match read_frame(&mut reader) {
                        Ok(Some(Frame::Output(bytes))) => forward(&mut scanner, &bytes),
                        Ok(Some(Frame::Exited(c))) => {
                            code = c;
                            break;
                        }
                        // EOF without an exit: the holder was killed, or
                        // another client took the pane over.
                        Ok(None) | Err(_) => break,
                        Ok(Some(_)) => {}
                    }
                }
                finish(&inner, &id, &hook, code);
            })
            .map_err(|e| e.to_string())?;
        Ok(missed)
    }
}

/// `Kill` is only used by the unix escalation path.
#[cfg_attr(not(unix), allow(dead_code))]
enum Signal {
    Hangup,
    Kill,
}

/// Signal the child's whole process group (it is a session leader, so its
/// pgid == pid). Catches pipeline children like `yes` under `sh -c`.
#[cfg(unix)]
fn signal_group(pid: Option<u32>, signal: Signal) {
    if let Some(pid) = pid {
        let sig = match signal {
            Signal::Hangup => libc::SIGHUP,
            Signal::Kill => libc::SIGKILL,
        };
        unsafe {
            libc::killpg(pid as i32, sig);
        }
    }
}

#[cfg(not(unix))]
fn signal_group(_pid: Option<u32>, _signal: Signal) {}

/// Reports a pane's exit exactly once, whichever thread notices first, and
/// takes the pane out of the map on the way. `code` is what the caller
/// already knows; otherwise the child is reaped here for it.
fn finish(inner: &Arc<Inner>, id: &str, hook: &ExitHook, code: Option<i32>) {
    // Claiming the hook is what makes this one-shot: the EOF path and the
    // Windows watcher can both fire for the same pane.
    let Some(on_exit) = hook.lock().unwrap().take() else {
        return;
    };
    let pane = inner.panes.lock().unwrap().remove(id);
    let code = code.or_else(|| {
        pane.and_then(|mut pane| {
            let status = pane.backend.child_mut()?.wait().ok()?;
            Some(status.exit_code() as i32)
        })
    });
    on_exit(id, code);
}

/// Watches for the child's exit, because on Windows nothing else will.
///
/// A unix pty reports EOF to the reader once the last writer closes, and
/// that EOF is what drives cleanup. ConPTY has no equivalent: the
/// pseudoconsole's output pipe stays open until the pseudoconsole itself is
/// closed, and — as Windows CI proved — closing it does not wake a read
/// already blocked in `ReadFile`. So the reader cannot be part of exit
/// detection here at all; this thread owns it instead, and reports the exit
/// directly rather than trying to manufacture an EOF for someone else.
///
/// portable-pty exposes no waitable process handle, so this polls; the cost
/// is one wakeup per pane per 100ms.
#[cfg(windows)]
fn spawn_exit_watcher(inner: Arc<Inner>, id: String, hook: ExitHook) {
    let _ = std::thread::Builder::new()
        .name(format!("pty-exit-{id}"))
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let code = {
                let mut panes = inner.panes.lock().unwrap();
                let Some(pane) = panes.get_mut(&id) else {
                    return; // pane already gone: closed, or cleaned up
                };
                match pane.backend.child_mut().map(|child| child.try_wait()) {
                    Some(Ok(Some(status))) => status.exit_code() as i32,
                    _ => continue,
                }
            };
            // The child is gone but its last writes may still be in flight;
            // let the forwarder drain them before the pane disappears, or
            // the final line of output never reaches the screen.
            std::thread::sleep(std::time::Duration::from_millis(200));
            finish(&inner, &id, &hook, Some(code));
            return;
        });
}

/// Kills a process and everything it spawned. `taskkill` is the supported
/// way to do this without holding a job object per pane.
#[cfg(windows)]
fn kill_tree(pid: Option<u32>) {
    if let Some(pid) = pid {
        let _ = crate::proc::command("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
}

/// Runs everywhere, through whichever shell the platform uses. Exit
/// detection is the thing worth covering on both: ConPTY shipped broken
/// precisely because the PTY tests below were unix-only, so nothing here
/// noticed that a finished command never reported its exit code.
#[cfg(test)]
mod exit_tests {
    use super::*;
    use crate::osc::PassthroughScanner;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_finished_command_reports_its_output_and_exit_code() {
        let mgr = PtyManager::new();
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
        let (exit_tx, exit_rx) = mpsc::channel::<Option<i32>>();

        let id = "pane-exit-code".to_string();
        let terminal = mgr.clone();
        let terminal_pane = id.clone();
        mgr.spawn(
            &id,
            80,
            24,
            None,
            Some(shell::run_command("echo hello-mirador; exit 7", None)),
            Box::new(PassthroughScanner),
            move |bytes| {
                // ConPTY opens by asking the terminal where the cursor is
                // (DSR, `ESC [ 6 n`) and the child does not proceed until
                // something answers. xterm.js does this in the app, so the
                // harness has to as well or nothing ever runs.
                if bytes.windows(4).any(|w| w == b"\x1b[6n") {
                    for _ in 0..20 {
                        if terminal.write(&terminal_pane, b"\x1b[1;1R").is_ok() {
                            break;
                        }
                        // The pane lands in the map just after the reader
                        // starts; a query that beats it is retried.
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                let _ = out_tx.send(bytes.to_vec());
            },
            move |_, code| {
                let _ = exit_tx.send(code);
            },
        )
        .unwrap();

        // Generous: a cold PowerShell start on a CI runner is not fast.
        let outcome = exit_rx.recv_timeout(Duration::from_secs(60));

        // Drain regardless of outcome — on failure, whether the output
        // arrived is what distinguishes "the command never ran" from "it
        // ran but its exit went unnoticed".
        let mut all = Vec::new();
        while let Ok(chunk) = out_rx.try_recv() {
            all.extend(chunk);
        }
        let text = String::from_utf8_lossy(&all).into_owned();

        let code = outcome.unwrap_or_else(|_| {
            panic!("exit was never reported. Output received meanwhile: {text:?}")
        });
        assert_eq!(code, Some(7), "the command's exit code must survive");
        assert!(
            text.contains("hello-mirador"),
            "output written before exit must not be lost: {text:?}"
        );
    }

    /// Is this pid still around? Reuses the sidebar's process snapshot, so
    /// it works the same way on Toolhelp and on `ps`.
    fn pid_alive(pid: u32) -> bool {
        crate::ports::process_children()
            .values()
            .any(|children| children.contains(&pid))
    }

    /// Closing a pane must take the whole tree with it, not just the shell.
    /// This is what frees the port when someone closes a pane running a dev
    /// server — and the two platforms do it by completely different means
    /// (SIGHUP to the process group vs `taskkill /T`), so it is worth
    /// asserting on both.
    #[test]
    fn closing_a_pane_kills_the_whole_process_tree() {
        // Start a long-lived grandchild, print its pid, then linger so the
        // shell itself is alive when the pane is closed.
        #[cfg(windows)]
        let script = "$p = Start-Process -FilePath powershell.exe \
             -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 300' \
             -PassThru -WindowStyle Hidden; \
             Write-Output \"CHILD:$($p.Id)\"; Start-Sleep -Seconds 300";
        #[cfg(not(windows))]
        let script = "sleep 300 & echo CHILD:$!; sleep 300";

        let mgr = PtyManager::new();
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();

        let id = "pane-kill-tree".to_string();
        let terminal = mgr.clone();
        let terminal_pane = id.clone();
        mgr.spawn(
            &id,
            80,
            24,
            None,
            Some(shell::run_command(script, None)),
            Box::new(PassthroughScanner),
            move |bytes| {
                if bytes.windows(4).any(|w| w == b"\x1b[6n") {
                    let _ = terminal.write(&terminal_pane, b"\x1b[1;1R");
                }
                let _ = out_tx.send(bytes.to_vec());
            },
            |_, _| {},
        )
        .unwrap();

        // Collect output until the grandchild announces its pid.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut text = String::new();
        let child_pid = loop {
            if let Ok(chunk) = out_rx.recv_timeout(Duration::from_millis(500)) {
                text.push_str(&String::from_utf8_lossy(&chunk));
            }
            if let Some(pid) = text
                .split("CHILD:")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|digits| {
                    let digits: String =
                        digits.chars().take_while(|c| c.is_ascii_digit()).collect();
                    digits.parse::<u32>().ok()
                })
            {
                break pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the shell never reported a child pid. Output: {text:?}"
            );
        };

        assert!(
            pid_alive(child_pid),
            "the grandchild {child_pid} should be running before the pane closes"
        );

        mgr.close(&id).unwrap();

        // Killing a tree is not instant on either platform.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while pid_alive(child_pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
        }
        assert!(
            !pid_alive(child_pid),
            "closing the pane left grandchild {child_pid} running — a dev \
             server would keep holding its port"
        );
    }
}

/// Flow control and signal handling, exercised with POSIX one-liners
/// (`yes`, `dd`) that have no portable equivalent.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::osc::PassthroughScanner;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    fn shell_cmd(script: &str) -> CommandBuilder {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg(script);
        cmd
    }

    #[test]
    fn spawn_streams_output_and_exits() {
        let mgr = PtyManager::new();
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let (exit_tx, exit_rx) = mpsc::channel::<()>();

        let id = "pane-basic".to_string();
        mgr.spawn(
                &id,
                80,
                24,
                None,
                Some(shell_cmd("printf hello-cmux")),
                Box::new(PassthroughScanner),
                move |bytes| {
                    let _ = tx.send(bytes.to_vec());
                },
                move |_, _| {
                    let _ = exit_tx.send(());
                },
            )
            .unwrap();

        exit_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("child should exit");

        let mut all = Vec::new();
        while let Ok(chunk) = rx.try_recv() {
            all.extend(chunk);
        }
        let text = String::from_utf8_lossy(&all);
        assert!(text.contains("hello-cmux"), "got: {text:?}");

        // Cleanup path removed the pane: writes now fail.
        assert!(mgr.write(&id, b"x").is_err());
    }

    #[test]
    fn flow_control_pauses_fast_producer_until_acked() {
        let mgr = PtyManager::new();
        let received = Arc::new(AtomicU64::new(0));
        let (exit_tx, exit_rx) = mpsc::channel::<()>();

        const BURST: u64 = 32 * 1024 * 1024;

        let recv = Arc::clone(&received);
        let id = "pane-flow".to_string();
        mgr.spawn(
                &id,
                80,
                24,
                None,
                // 32MB of NULs in 64KB blocks: fast, and no LF→CRLF expansion
                Some(shell_cmd("dd if=/dev/zero bs=65536 count=512 2>/dev/null")),
                Box::new(PassthroughScanner),
                move |bytes| {
                    recv.fetch_add(bytes.len() as u64, Ordering::SeqCst);
                },
                move |_, _| {
                    let _ = exit_tx.send(());
                },
            )
            .unwrap();

        // Without acks the reader must stall right at the high watermark.
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while received.load(Ordering::SeqCst) < HIGH_WATERMARK
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let stalled = received.load(Ordering::SeqCst);
        assert!(
            stalled >= HIGH_WATERMARK,
            "producer never reached the watermark, got {stalled}"
        );
        // Overshoot is bounded by one coalesced batch (128KB max).
        assert!(
            stalled < HIGH_WATERMARK + 128 * 1024,
            "reader overshot the high watermark, got {stalled}"
        );
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            received.load(Ordering::SeqCst),
            stalled,
            "reader must stay paused without acks"
        );

        // Ack everything repeatedly: the producer drains to completion.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            mgr.ack(&id, HIGH_WATERMARK);
            match exit_rx.recv_timeout(Duration::from_millis(20)) {
                Ok(()) => break,
                Err(_) if std::time::Instant::now() < deadline => continue,
                Err(e) => panic!("producer never finished after acks: {e}"),
            }
        }
        assert!(
            received.load(Ordering::SeqCst) >= BURST,
            "should receive the full burst, got {}",
            received.load(Ordering::SeqCst)
        );
    }

    #[test]
    fn close_unblocks_paused_reader() {
        let mgr = PtyManager::new();
        let (exit_tx, exit_rx) = mpsc::channel::<()>();

        let id = "pane-close".to_string();
        mgr.spawn(
                &id,
                80,
                24,
                None,
                Some(shell_cmd("yes")),
                Box::new(PassthroughScanner),
                |_| {},
                move |_, _| {
                    let _ = exit_tx.send(());
                },
            )
            .unwrap();

        // Let it hit the watermark and park, then close.
        std::thread::sleep(Duration::from_millis(500));
        mgr.close(&id).unwrap();
        exit_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("close must unblock the paused reader thread");
    }
}

/// Flow-control accounting, driven through `forward_chunk` — the step both
/// readers take — with no child process, so it runs on every platform.
/// Each case here once left bytes counted that the UI could never ack:
/// past the low watermark, the reader paused at the high one for good, and
/// the pane froze with its child blocked on its next write.
#[cfg(test)]
mod flow_tests {
    use super::*;
    use crate::osc::{OscScanner, PassthroughScanner};
    use std::sync::mpsc;
    use std::time::Duration;

    fn unacked(flow: &FlowControl) -> u64 {
        flow.state.lock().unwrap().unacked
    }

    /// A running pane as `attach_held` leaves it, minus the holder: the map
    /// entry `set_sink` and `ack` work on, with its flow and sink handed
    /// back for the test to feed.
    fn pane(
        mgr: &PtyManager,
        id: &str,
        on_data: impl FnMut(&[u8]) + Send + 'static,
    ) -> (Sink, Arc<FlowControl>) {
        let flow = Arc::new(FlowControl::default());
        let sink: Sink = Arc::new(Mutex::new(Box::new(on_data)));
        let (input, _) = mpsc::channel();
        let (control, _) = mpsc::channel();
        mgr.inner.panes.lock().unwrap().insert(
            id.to_string(),
            PtyPane {
                input,
                backend: Backend::Held { control },
                flow: Arc::clone(&flow),
                sink: Arc::clone(&sink),
                pid: None,
            },
        );
        (sink, flow)
    }

    /// Runs `forward_chunk` on its own thread, as a reader does, and says
    /// whether it came back within `timeout` (false: parked at the high
    /// watermark).
    fn forwards_within(
        scanner: Box<dyn StreamScanner>,
        sink: &Sink,
        flow: &Arc<FlowControl>,
        chunk: Vec<u8>,
        timeout: Duration,
    ) -> bool {
        let (sink, flow) = (Arc::clone(sink), Arc::clone(flow));
        let (done_tx, done_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut scanner = scanner;
            let open = forward_chunk(scanner.as_mut(), &sink, &flow, &chunk);
            let _ = done_tx.send(open);
        });
        done_rx.recv_timeout(timeout).is_ok()
    }

    #[test]
    fn stripped_notifications_are_not_counted_against_the_ui() {
        let mgr = PtyManager::new();
        let (got_tx, got_rx) = mpsc::channel::<Vec<u8>>();
        let (sink, flow) = pane(&mgr, "pane-osc", move |bytes| {
            let _ = got_tx.send(bytes.to_vec());
        });

        // 3 MB of OSC 99 with an empty payload: stripped from the stream,
        // and raising nothing. Then something the UI does get to see.
        let mut chunk = b"\x1b]99;;\x07".repeat(3 * 1024 * 1024 / 7);
        chunk.extend_from_slice(b"visible");
        assert!(chunk.len() as u64 > HIGH_WATERMARK);

        let scanner = Box::new(OscScanner::new(|_| {}));
        assert!(
            forwards_within(scanner, &sink, &flow, chunk, Duration::from_secs(5)),
            "the reader parked on bytes the UI never received, so can never ack"
        );
        let got: Vec<u8> = got_rx.try_iter().flatten().collect();
        assert_eq!(got, b"visible");
        assert_eq!(
            unacked(&flow),
            got.len() as u64,
            "the count is what the sink was handed, not what was read"
        );
    }

    /// When a pane last printed, and whether its reader waits on the UI,
    /// are read without the UI: what a send to a Codex goes by when its
    /// screen cannot be read.
    #[test]
    fn output_says_when_it_last_printed_and_whether_the_ui_holds_it_back() {
        let mgr = PtyManager::new();
        let (sink, flow) = pane(&mgr, "pane-out", |_| {});
        let out = || mgr.output("pane-out").unwrap();
        assert!(out().last.is_none() && !out().paused);
        let before = std::time::Instant::now();
        assert!(forwards_within(Box::new(PassthroughScanner), &sink, &flow, b"typed".to_vec(), Duration::from_secs(5)));
        assert!(out().last.is_some_and(|t| t >= before));
        assert!(!out().paused);
        // A UI that acks nothing holds the reader back at the high watermark.
        let flood = vec![b'x'; HIGH_WATERMARK as usize];
        assert!(!forwards_within(Box::new(PassthroughScanner), &sink, &flow, flood, Duration::from_millis(300)));
        assert!(out().paused);
        assert!(mgr.output("no-such-pane").is_none());
    }

    /// Paused is the reader's own state: stopped at the high watermark, it
    /// is woken only at the low one, so an ack that leaves more than that
    /// in flight leaves it paused, and only its waking clears it.
    #[test]
    fn a_reader_stays_paused_until_the_ui_acks_it_down_to_the_low_watermark() {
        let mgr = PtyManager::new();
        let (sink, flow) = pane(&mgr, "pane-held", |_| {});
        let paused = || mgr.output("pane-held").unwrap().paused;
        let (woke_tx, woke_rx) = mpsc::channel();
        {
            let (sink, flow) = (Arc::clone(&sink), Arc::clone(&flow));
            std::thread::spawn(move || {
                let mut scanner = PassthroughScanner;
                let burst = vec![b'x'; HIGH_WATERMARK as usize];
                let _ = woke_tx.send(forward_chunk(&mut scanner, &sink, &flow, &burst));
            });
        }
        assert!(woke_rx.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(paused());
        // Under the high watermark, still over the low one.
        mgr.ack("pane-held", HIGH_WATERMARK - LOW_WATERMARK - 1);
        assert!(woke_rx.recv_timeout(Duration::from_millis(300)).is_err(), "woken over the low watermark");
        assert!(paused(), "read as reading while the reader still waits");
        mgr.ack("pane-held", 1);
        assert_eq!(woke_rx.recv_timeout(Duration::from_secs(5)), Ok(true));
        assert!(!paused());
    }

    #[test]
    fn a_new_sink_starts_with_nothing_in_flight() {
        let mgr = PtyManager::new();
        let (sink, flow) = pane(&mgr, "pane-remount", |_| {});

        // The mount that is going away was handed 1.5 MB it never acked —
        // under the high watermark, so nothing paused yet.
        let chunk = vec![b'x'; 1536 * 1024];
        assert!(forwards_within(
            Box::new(PassthroughScanner),
            &sink,
            &flow,
            chunk,
            Duration::from_secs(5)
        ));
        assert_eq!(unacked(&flow), 1536 * 1024);

        let (got_tx, got_rx) = mpsc::channel::<Vec<u8>>();
        assert!(mgr.set_sink("pane-remount", move |bytes| {
            let _ = got_tx.send(bytes.to_vec());
        }));
        assert_eq!(
            unacked(&flow),
            0,
            "the new mount can only ack what it receives: the old one's debt would stay forever"
        );

        // The new mount gets the next 1 MB, and acking all of it clears the
        // count — with the old debt kept it would sit at 1.5 MB, above the
        // low watermark, and the next pause would be the last.
        assert!(forwards_within(
            Box::new(PassthroughScanner),
            &sink,
            &flow,
            vec![b'y'; 1024 * 1024],
            Duration::from_secs(5)
        ));
        let got = got_rx.try_iter().map(|b| b.len() as u64).sum::<u64>();
        assert_eq!(got, 1024 * 1024);
        mgr.ack("pane-remount", got);
        assert_eq!(unacked(&flow), 0);
    }

    #[test]
    fn a_new_sink_wakes_a_reader_the_old_one_left_paused() {
        let mgr = PtyManager::new();
        let (sink, flow) = pane(&mgr, "pane-paused", |_| {});

        // The old mount stopped acking (unmounted mid-burst): the reader
        // parks at the high watermark, and nothing the new mount will ever
        // receive can ack it free.
        let (woke_tx, woke_rx) = mpsc::channel();
        {
            let (sink, flow) = (Arc::clone(&sink), Arc::clone(&flow));
            std::thread::spawn(move || {
                let mut scanner = PassthroughScanner;
                let burst = vec![b'x'; HIGH_WATERMARK as usize];
                let _ = woke_tx.send(forward_chunk(&mut scanner, &sink, &flow, &burst));
            });
        }
        assert!(
            woke_rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "with nothing acked the reader must pause at the high watermark"
        );

        assert!(mgr.set_sink("pane-paused", |_| {}));
        assert_eq!(
            woke_rx.recv_timeout(Duration::from_secs(5)),
            Ok(true),
            "the remount must release the reader, or the pane stays frozen"
        );
        assert_eq!(unacked(&flow), 0);
    }
}
