use std::sync::{Condvar, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, State};

use cmux_core::osc::{OscEvent, OscScanner};
use cmux_protocol::{
    BoardPoint, BoardRect, Camera, Direction, NotificationDto, Preset, SplitDir, View, WorkspaceSnapshot,
};

use cmux_core::teams::Place;

use crate::{notify, runs, AppState};

#[derive(Clone, Serialize)]
struct PaneExitPayload {
    pane_id: String,
    exit_code: Option<i32>,
    /// True for command panes: a keypress reruns instead of opening a shell.
    is_command: bool,
    /// True for SSH panes: a keypress reconnects.
    is_remote: bool,
    /// True for a remote agent's pane: its agent runs on under a holder
    /// there, so a lost connection reattaches by itself.
    reconnects: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTabResult {
    pub tab_id: String,
    pub pane_id: String,
}

fn build_snapshot(state: &AppState) -> WorkspaceSnapshot {
    let mut snapshot = {
        let ws = state.workspace.lock().unwrap();
        let meta = state.meta.lock().unwrap();
        ws.snapshot(&meta)
    };
    notify::decorate_snapshot(state, &mut snapshot);
    snapshot.agent_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                m.command.as_ref().map(|c| cmux_protocol::AgentPane {
                    pane_id: pane.clone(),
                    command: c.clone(),
                })
            })
            .collect()
    };
    // PR status per tab, from the focused pane's (repo, branch).
    {
        let meta = state.meta.lock().unwrap();
        let pr_cache = state.pr_cache.lock().unwrap();
        for tab in &mut snapshot.tabs {
            let key = meta.get(&tab.focused_pane).and_then(|m| {
                Some((m.repo_root.clone()?, m.branch.clone()?))
            });
            if let Some(key) = key {
                tab.pr = pr_cache.get(&key).cloned().flatten();
            }
        }
    }
    snapshot.browser_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                m.browser_url.as_ref().map(|u| cmux_protocol::BrowserPane {
                    pane_id: pane.clone(),
                    url: u.clone(),
                })
            })
            .collect()
    };
    snapshot.diff_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                Some(cmux_protocol::DiffPane {
                    pane_id: pane.clone(),
                    repo: m.diff_repo.clone()?,
                    spec: m.diff_spec.clone()?,
                    path: m.diff_path.clone(),
                })
            })
            .collect()
    };
    snapshot.whats_new_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                m.whats_new.as_ref().map(|v| cmux_protocol::WhatsNewPane {
                    pane_id: pane.clone(),
                    version: v.clone(),
                    since: m.whats_new_since.clone(),
                })
            })
            .collect()
    };
    snapshot.graph_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                m.graph_repo.as_ref().map(|r| cmux_protocol::GraphPane {
                    pane_id: pane.clone(),
                    repo: r.clone(),
                })
            })
            .collect()
    };
    snapshot.markdown_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                m.markdown_path.as_ref().map(|p| cmux_protocol::MarkdownPane {
                    pane_id: pane.clone(),
                    path: p.clone(),
                })
            })
            .collect()
    };
    snapshot.file_tree_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                m.tree_root.as_ref().map(|r| cmux_protocol::FileTreePane {
                    pane_id: pane.clone(),
                    root: r.clone(),
                })
            })
            .collect()
    };
    snapshot.agent_editor_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter(|(_, m)| m.agent_editor)
            .map(|(pane, m)| cmux_protocol::AgentEditorPane { pane_id: pane.clone(), cwd: m.cwd.clone() })
            .collect()
    };
    snapshot.settings_panes = {
        let meta = state.meta.lock().unwrap();
        let path = cmux_core::config::config_path().to_string_lossy().into_owned();
        meta.iter()
            .filter(|(_, m)| m.settings)
            .map(|(pane, _)| cmux_protocol::SettingsPane { pane_id: pane.clone(), path: path.clone() })
            .collect()
    };
    snapshot.usage_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter(|(_, m)| m.usage)
            .map(|(pane, _)| cmux_protocol::UsagePane { pane_id: pane.clone() })
            .collect()
    };
    snapshot.gpu_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter(|(_, m)| m.gpu)
            .map(|(pane, _)| cmux_protocol::GpuPane { pane_id: pane.clone() })
            .collect()
    };
    snapshot.computers_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter(|(_, m)| m.computers)
            .map(|(pane, _)| cmux_protocol::ComputersPane { pane_id: pane.clone() })
            .collect()
    };
    snapshot.shop_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter(|(_, m)| m.shop)
            .map(|(pane, m)| cmux_protocol::ShopPane { pane_id: pane.clone(), idle: m.shop_idle })
            .collect()
    };
    snapshot.agents = agent_infos(state);
    let per_tab = state.config.lock().unwrap().agents_per_tab;
    cmux_core::wall::fill(&mut snapshot, per_tab);
    snapshot.remote_panes = {
        let meta = state.meta.lock().unwrap();
        meta.iter()
            .filter_map(|(pane, m)| {
                m.remote_host.as_ref().map(|h| cmux_protocol::RemotePane {
                    pane_id: pane.clone(),
                    host: cmux_core::ssh::display_host(h),
                })
            })
            .collect()
    };
    snapshot
}

/// Every pane running an agent — one seen in its process table, or a
/// Claude Code one that recorded a session or was started and has not
/// exited — in tab and layout order, which is the order the wall draws
/// them in.
pub fn agent_infos(state: &AppState) -> Vec<cmux_protocol::AgentInfo> {
    // Each pane with its tab, and its name in the tab's team if it has one.
    let panes: Vec<(String, String, Option<String>)> = {
        let ws = state.workspace.lock().unwrap();
        ws.tabs
            .iter()
            .flat_map(|t| {
                cmux_core::layout::pane_ids(&t.root).into_iter().map(move |p| {
                    let member = t
                        .team
                        .as_ref()
                        .and_then(|run| run.members.iter().find(|s| s.pane == p))
                        .map(|s| s.name.clone());
                    (t.id.clone(), p, member)
                })
            })
            .collect()
    };
    // Before `meta`: `trail_file` takes these two locks the other way round.
    let rollouts: std::collections::HashSet<String> = state
        .trail_files
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, file)| matches!(file, TrailFile::Codex(_)))
        .map(|(pane, _)| pane.clone())
        .collect();
    let queued: std::collections::HashMap<String, u32> =
        state.queued.lock().unwrap().iter().map(|(pane, q)| (pane.clone(), q.len() as u32)).collect();
    let mut claude_accounts = claude_agent_accounts(state);
    // Read from disk at most once a list, and only when a pane asks.
    let pi_installed = std::cell::OnceCell::new();
    let opencode_installed = std::cell::OnceCell::new();
    let antigravity_installed = std::cell::OnceCell::new();
    let meta = state.meta.lock().unwrap();
    panes
        .into_iter()
        .filter_map(|(tab_id, pane, member)| {
            let m = meta.get(&pane)?;
            let harness = m.harness()?;
            let has_activity = m.has_activity(rollouts.contains(&pane));
            let integration_missing = !has_activity
                && m.remote_host.is_none()
                && match harness {
                    cmux_protocol::Harness::Pi => !*pi_installed.get_or_init(cmux_core::pi_integration::installed),
                    cmux_protocol::Harness::OpenCode => {
                        !*opencode_installed.get_or_init(cmux_core::opencode_integration::installed)
                    }
                    cmux_protocol::Harness::Antigravity => {
                        !*antigravity_installed.get_or_init(cmux_core::antigravity_integration::installed)
                    }
                    _ => false,
                };
            Some(cmux_protocol::AgentInfo {
                tab_id,
                harness,
                member,
                role: m.agent_role.clone(),
                name: m.agent_name.clone(),
                has_activity,
                integration_missing,
                model: m.agent_model.clone(),
                effort: m.agent_effort.clone(),
                status: m.status(),
                message: m.agent_message.clone(),
                asking: m.agent_asking.clone().filter(|_| m.status() == Some(cmux_protocol::AgentStatus::NeedsYou)),
                background: m.agent_background.clone(),
                topic: m.title.as_deref().and_then(|t| {
                    cmux_core::agents::title_topic(t, harness, &[m.agent_role.as_deref(), m.agent_name.as_deref()])
                }),
                since_ms: m.agent_since_ms,
                cwd: m.cwd.clone(),
                branch: m.branch.clone(),
                remote_host: m.remote_host.clone(),
                queued: queued.get(&pane).copied().unwrap_or(0),
                account: claude_accounts.get(&pane).and_then(|(_, label)| label.clone()),
                claude_config_dir: claude_accounts.remove(&pane).and_then(|(dir, _)| Some(dir?.display().to_string())),
                pane_id: pane,
            })
        })
        .collect()
}

/// A Claude Code agent's progress and its subagents', read from its
/// transcripts. Its hooks say where the session's transcript is; until one
/// has, there is nothing to read. A Codex agent's, from the rollout it
/// holds open: its model and counts, and no tasks or subagents. A Pi's or
/// an OpenCode's, what its extension or plugin last reported: its model
/// and context alone. An Antigravity's hooks report no context, so it has
/// none to show.
pub fn agent_activity(
    state: &AppState,
    pane_id: &str,
) -> Result<cmux_protocol::AgentActivity, String> {
    let (harness, reported, remote) = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(pane_id).filter(|m| m.is_agent()).ok_or("not an agent pane")?;
        (m.harness(), m.reported_summary(), m.remote_host.is_some())
    };
    if let Some(
        h @ (cmux_protocol::Harness::Pi | cmux_protocol::Harness::OpenCode | cmux_protocol::Harness::Antigravity),
    ) = harness
    {
        let session = reported.ok_or_else(|| {
            let (through, installed) = match h {
                cmux_protocol::Harness::Pi => ("extension", cmux_core::pi_integration::installed as fn() -> bool),
                cmux_protocol::Harness::OpenCode => ("plugin", cmux_core::opencode_integration::installed as fn() -> bool),
                _ => ("hooks", cmux_core::antigravity_integration::installed as fn() -> bool),
            };
            let is = if through == "hooks" { "are" } else { "is" };
            if !remote && !installed() {
                format!(
                    "the {} {through} {is} not installed: palette → App: Set Up Claude Code Integration, or `mira hooks setup`",
                    h.label()
                )
            } else if h == cmux_protocol::Harness::Antigravity {
                "Antigravity reports no context to its hooks".to_string()
            } else {
                format!(
                    "no context reported yet: {} reports it through the {through} `mira hooks setup` installs; \
                     one started before the setup reports once restarted",
                    h.label()
                )
            }
        })?;
        return Ok(cmux_protocol::AgentActivity { pane_id: pane_id.to_string(), session, subagents: Vec::new() });
    }
    if harness == Some(cmux_protocol::Harness::Codex) {
        let TrailFile::Codex(known) = trail_file(state, pane_id)? else {
            return Err("no Codex session found".into());
        };
        let session = state
            .codex_stats
            .lock()
            .unwrap()
            .read(&known.path)
            .map(cmux_core::codex_trail::CodexStats::summary)
            .ok_or("its Codex session file cannot be read")?;
        return Ok(cmux_protocol::AgentActivity { pane_id: pane_id.to_string(), session, subagents: Vec::new() });
    }
    let (transcript, live) = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(pane_id).filter(|m| m.is_agent()).ok_or("not an agent pane")?;
        if m.harness() != Some(cmux_protocol::Harness::Claude) {
            return Err("only Claude Code, Codex, Pi and OpenCode agents report their activity".into());
        }
        let transcript = m.agent_transcript.clone().ok_or(
            "no transcript yet: Claude Code reports it with its hooks \
             (the palette's Set Up Claude Code Integration installs them)",
        )?;
        // Where the process table is not read (Windows) a session is
        // never seen running, and its subagents would all look stopped.
        (transcript, m.agent_live || !cmux_core::agents::AUTO_RESUME)
    };
    let (session, subagents) = state.transcripts.lock().unwrap().activity(&transcript, live);
    Ok(cmux_protocol::AgentActivity {
        pane_id: pane_id.to_string(),
        session,
        subagents,
    })
}

/// [`agent_activity`] for the panel, off the main thread: the first read
/// of a long session's transcript takes a moment.
#[tauri::command]
pub async fn get_agent_activity(
    app: AppHandle,
    pane_id: String,
) -> Result<cmux_protocol::AgentActivity, String> {
    tauri::async_runtime::spawn_blocking(move || agent_activity(&app.state::<AppState>(), &pane_id))
        .await
        .map_err(|e| e.to_string())?
}

/// Where an agent's trail is read from.
#[derive(Clone)]
pub enum TrailFile {
    Claude(std::path::PathBuf),
    Codex(cmux_core::codex_trail::KnownRollout),
}

/// How many panes' trail files are kept: a pane's goes when it closes,
/// and this bounds what nothing else would.
const TRAIL_FILES: usize = 256;

/// The file a pane's agent writes what it does to, or why there is none
/// to read: Claude Code's transcript, which its hooks name, or the rollout
/// its Codex holds open. Once the agent is gone, the one it last wrote.
pub fn trail_file(state: &AppState, pane_id: &str) -> Result<TrailFile, String> {
    let agent = {
        let meta = state.meta.lock().unwrap();
        meta.get(pane_id).filter(|m| m.is_agent()).map(|m| (m.harness(), m.agent_transcript.clone(), m.agent_pid))
    };
    let found = match agent {
        None => {
            return state.trail_files.lock().unwrap().get(pane_id).cloned().ok_or_else(|| "not an agent pane".into())
        }
        Some((Some(cmux_protocol::Harness::Claude), transcript, _)) => transcript
            .filter(|p| p.is_file())
            .map(TrailFile::Claude)
            .ok_or_else(|| "no transcript found".to_string()),
        Some((Some(cmux_protocol::Harness::Codex), _, pid)) => codex_rollout(state, pane_id, pid).map(TrailFile::Codex),
        Some(_) => Err("only Claude Code and Codex agents have a trail".into()),
    };
    // The pane's agent now has this file, or none: what an agent before
    // it wrote is not this one's.
    let mut files = state.trail_files.lock().unwrap();
    match &found {
        Ok(file) => {
            if files.len() >= TRAIL_FILES && !files.contains_key(pane_id) {
                let open = state.meta.lock().unwrap();
                files.retain(|pane, _| open.contains_key(pane));
            }
            files.insert(pane_id.to_string(), file.clone());
        }
        Err(_) => {
            files.remove(pane_id);
        }
    }
    found
}

/// The rollout the Codex running in `pane_id` holds open. Finding it runs
/// `lsof`, so what was found is kept while it can still be right: the same
/// process, no rollout started since, and no other thread named by its
/// notify (see `needs_lookup`).
///
/// Windows lists no processes, so there a Codex has no pid (0 stands in)
/// and the rollout is found by its thread (`find_rollout`).
fn codex_rollout(
    state: &AppState,
    pane_id: &str,
    pid: Option<u32>,
) -> Result<cmux_core::codex_trail::KnownRollout, String> {
    use cmux_core::codex_trail::{needs_lookup, newest_rollout, sessions_of, thread_id, KnownRollout};
    let thread = {
        let meta = state.meta.lock().unwrap();
        meta.get(pane_id).and_then(|m| thread_id(m.agent_session.as_deref()?.strip_prefix("codex:")?))
    };
    let pid = if cfg!(unix) { pid.ok_or("no Codex session found: Codex is not running here")? } else { 0 };
    let known = match state.trail_files.lock().unwrap().get(pane_id) {
        Some(TrailFile::Codex(known)) => Some(known.clone()),
        _ => None,
    };
    let newest = known.as_ref().and_then(|k| sessions_of(&k.path)).and_then(newest_rollout);
    let lookup = needs_lookup(known.as_ref(), pid, newest.as_deref(), thread.as_deref());
    let looked_for = thread.clone();
    match known {
        Some(known) if !lookup => Ok(known),
        known => match find_rollout(pid, thread.as_deref()) {
            Ok(path) => {
                // The first time, where its sessions are is known only now.
                let newest = newest.or_else(|| sessions_of(&path).and_then(newest_rollout));
                Ok(KnownRollout { pid, path, newest, looked_for })
            }
            // The same process holding none any more has exited: what it
            // wrote is still its trail. One holding more than one, or none
            // of the thread named, keeps it too, and is not asked again
            // for that thread.
            Err(_) if known.as_ref().is_some_and(|k| k.pid == pid) => Ok(KnownRollout { looked_for, ..known.unwrap() }),
            Err(0) => Err("no Codex session found".into()),
            Err(_) => Err("more than one Codex session in this pane".into()),
        },
    }
}

/// The rollout a pane's Codex writes, else how many it could be. Where
/// processes are listed, the one its process holds open (`lsof`). On
/// Windows, the one named after its thread under the Codex home: known
/// from its notify after its first turn, or the one a restored pane
/// resumes. So a Codex there is followed only from its first turn's end,
/// and one typed by hand in a shell, given no notify, never is. After a
/// `/new` the old rollout is followed until the new thread's first
/// notify; that turn shows Idle, its pane no longer read from its screen.
fn find_rollout(pid: u32, thread: Option<&str>) -> Result<std::path::PathBuf, usize> {
    use cmux_core::codex_trail::{open_rollout, rollout_by_thread};
    if cfg!(unix) {
        return open_rollout(pid);
    }
    let home = cmux_core::codex_integration::codex_dir().ok_or(0usize)?;
    thread.and_then(|t| rollout_by_thread(&home, t)).ok_or(0)
}

/// What a pane's agent did, turn by turn: its last `turns` turns, and any
/// begun since `since_ms` (`trail::window`). No file to read from is no
/// error: the trail is empty, and says why.
pub fn agent_trail(
    state: &AppState,
    pane_id: &str,
    turns: Option<u32>,
    since_ms: Option<u64>,
) -> cmux_protocol::AgentTrail {
    use cmux_core::trail::{version, window, Window};
    // The window of what the file says now, and how far into it that is.
    fn read<T: cmux_core::transcript::Feed>(
        cache: &Mutex<cmux_core::transcript::Cache<T>>,
        path: &std::path::Path,
        turns_of: fn(&T) -> &[cmux_protocol::TrailTurn],
        turns: Option<u32>,
        since_ms: Option<u64>,
    ) -> Option<(Window, String)> {
        let mut cache = cache.lock().unwrap();
        let window = window(turns_of(cache.read(path)?), turns, since_ms);
        let consumed = cache.consumed(path).unwrap_or(0);
        Some((window, version(path, consumed, turns, since_ms)))
    }
    let empty = |reason: String| cmux_protocol::AgentTrail {
        pane_id: pane_id.to_string(),
        turns: Vec::new(),
        older: 0,
        gap: 0,
        version: None,
        reason: Some(reason),
    };
    let read = match trail_file(state, pane_id) {
        Ok(TrailFile::Claude(path)) => read(&state.trails, &path, cmux_core::trail::Trail::turns, turns, since_ms),
        Ok(TrailFile::Codex(known)) => {
            read(&state.codex_trails, &known.path, cmux_core::codex_trail::CodexTrail::turns, turns, since_ms)
        }
        Err(reason) => return empty(reason),
    };
    let Some((window, version)) = read else { return empty("no transcript found".into()) };
    cmux_protocol::AgentTrail {
        pane_id: pane_id.to_string(),
        turns: window.turns,
        older: window.older as u32,
        gap: window.gap as u32,
        version: Some(version),
        reason: None,
    }
}

/// One action of a pane's trail in full, read from its agent's file.
pub fn trail_detail(state: &AppState, pane_id: &str, action_id: &str) -> Result<cmux_protocol::ActionDetail, String> {
    match trail_file(state, pane_id)? {
        TrailFile::Claude(path) => cmux_core::trail::action_detail(&path, action_id),
        TrailFile::Codex(known) => cmux_core::codex_trail::action_detail(&known.path, action_id),
    }
    .ok_or_else(|| format!("no action {action_id} in this agent's trail"))
}

/// [`agent_trail`] for the board, off the main thread like the activity.
#[tauri::command]
pub async fn get_agent_trail(
    app: AppHandle,
    pane_id: String,
    turns: Option<u32>,
    since_ms: Option<u64>,
) -> Result<cmux_protocol::AgentTrail, String> {
    tauri::async_runtime::spawn_blocking(move || agent_trail(&app.state::<AppState>(), &pane_id, turns, since_ms))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_trail_detail(
    app: AppHandle,
    pane_id: String,
    action_id: String,
) -> Result<cmux_protocol::ActionDetail, String> {
    tauri::async_runtime::spawn_blocking(move || trail_detail(&app.state::<AppState>(), &pane_id, &action_id))
        .await
        .map_err(|e| e.to_string())?
}

pub fn emit_workspace(app: &AppHandle) {
    let state = app.state::<AppState>();
    state
        .session_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    broadcast_workspace(app);
}

/// Shows the first pane whose meta `wanted` picks, in whatever tab it is:
/// focuses it and returns it. None when no pane is wanted.
pub(crate) fn show_existing_pane(
    app: &AppHandle,
    state: &AppState,
    wanted: impl Fn(&cmux_core::state::PaneMeta) -> bool,
) -> Option<String> {
    let mut ws = state.workspace.lock().unwrap();
    let pane = {
        let meta = state.meta.lock().unwrap();
        ws.find_pane(|p| meta.get(p).is_some_and(&wanted))
    }?;
    ws.focus_pane(&pane);
    drop(ws);
    emit_workspace(app);
    Some(pane)
}

/// Sends a fresh snapshot without scheduling a session save: for changes
/// the session file doesn't hold, like derived pane titles.
pub(crate) fn broadcast_workspace(app: &AppHandle) {
    let state = app.state::<AppState>();
    let snapshot = build_snapshot(&state);
    let _ = app.emit("workspace-changed", snapshot);
}

/// Minimum gap between snapshots requested through `request_workspace_emit`.
const COALESCED_EMIT_INTERVAL: Duration = Duration::from_millis(100);

/// Pending flag for snapshot changes driven by terminal output. Agent CLIs
/// animate their window title several times a second; a full snapshot per
/// frame, per pane, re-rendered every pane of every tab and kept the webview
/// busy enough to stop responding once a few agents ran side by side.
#[derive(Default)]
pub struct EmitCoalescer {
    pending: Mutex<bool>,
    cond: Condvar,
}

/// Coalesced snapshot broadcast: the first request after a quiet period
/// goes out at once, later ones fold into at most one emit per interval.
/// For high-frequency sources only — user actions keep the immediate emit.
/// It does not schedule a session save (an animated title would rewrite
/// the session file every second); callers changing persisted state set
/// `session_dirty` themselves.
pub fn request_workspace_emit(app: &AppHandle) {
    let state = app.state::<AppState>();
    *state.emit_coalescer.pending.lock().unwrap() = true;
    state.emit_coalescer.cond.notify_one();
}

pub fn spawn_emit_coalescer(handle: AppHandle) {
    std::thread::spawn(move || loop {
        {
            let state = handle.state::<AppState>();
            let mut pending = state.emit_coalescer.pending.lock().unwrap();
            while !*pending {
                pending = state.emit_coalescer.cond.wait(pending).unwrap();
            }
            *pending = false;
        }
        broadcast_workspace(&handle);
        std::thread::sleep(COALESCED_EMIT_INTERVAL);
    });
}

#[tauri::command]
pub fn workspace_snapshot(state: State<'_, AppState>) -> WorkspaceSnapshot {
    build_snapshot(&state)
}

#[tauri::command]
pub fn list_notifications(state: State<'_, AppState>) -> Vec<NotificationDto> {
    state.notifications.lock().unwrap().clone()
}

#[tauri::command]
pub fn mark_all_notifications_read(app: AppHandle, state: State<'_, AppState>) {
    if notify::mark_all_read(&state) {
        emit_workspace(&app);
    }
}

/// Frontend answers a `read-screen-request` round-trip from the socket:
/// the text, and the cursor as (row, column) in it when its row is there.
#[tauri::command]
pub fn resolve_screen_read(
    state: State<'_, AppState>,
    request_id: u64,
    text: String,
    cursor: Option<(usize, usize)>,
    after_cursor: String,
) {
    if let Some(tx) = state.screen_requests.lock().unwrap().remove(&request_id) {
        let _ = tx.send(crate::ScreenRead { text, cursor, after_cursor });
    }
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> cmux_protocol::ResolvedConfig {
    state.config.lock().unwrap().clone()
}

/// `command`, when set, makes the new pane a command pane (its PTY runs
/// the command directly; exit is detected, output captured).
#[tauri::command]
pub fn new_tab(
    app: AppHandle,
    state: State<'_, AppState>,
    command: Option<String>,
) -> NewTabResult {
    let (tab_id, pane_id) = state.workspace.lock().unwrap().new_tab();
    // A fresh tab has no pane to inherit a directory from the way a split
    // does, so its one pane starts in `defaultCwd` when that is configured.
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta.entry(pane_id.clone()).or_default();
        entry.cwd = cmux_core::config::default_cwd();
        entry.command = command;
    }
    emit_workspace(&app);
    NewTabResult { tab_id, pane_id }
}

#[tauri::command]
pub fn close_tab(app: AppHandle, state: State<'_, AppState>, tab_id: String) {
    let before = state.workspace.lock().unwrap().all_pane_ids();
    let killed = state.workspace.lock().unwrap().close_tab(&tab_id);
    seed_recreated_panes(&state, &before);
    kill_panes(&app, &state, &killed);
    emit_workspace(&app);
}

/// Closing the last tab makes the workspace recreate an empty one, whether
/// the tab was closed directly or by closing its last pane. That pane is as
/// new as a new tab's, so it opens in `defaultCwd` — and since the workspace
/// creates it internally, it is spotted by diffing pane ids rather than
/// threaded back out through two return types.
fn seed_recreated_panes(state: &AppState, before: &[String]) {
    let fresh: Vec<String> = {
        let ws = state.workspace.lock().unwrap();
        ws.all_pane_ids()
            .into_iter()
            .filter(|p| !before.contains(p))
            .collect()
    };
    if fresh.is_empty() {
        return;
    }
    let cwd = cmux_core::config::default_cwd();
    let mut meta = state.meta.lock().unwrap();
    for pane in fresh {
        meta.entry(pane).or_default().cwd = cwd.clone();
    }
}

#[tauri::command]
pub fn set_active_tab(app: AppHandle, state: State<'_, AppState>, tab_id: String) {
    let focused = {
        let mut ws = state.workspace.lock().unwrap();
        ws.set_active_tab(&tab_id);
        ws.focused_pane()
    };
    notify::mark_pane_read(&state, &focused);
    emit_workspace(&app);
}

#[tauri::command]
pub fn rename_tab(app: AppHandle, state: State<'_, AppState>, tab_id: String, title: String) {
    state.workspace.lock().unwrap().rename_tab(&tab_id, &title);
    emit_workspace(&app);
}

/// Opens the pane's directory — the one the sidebar shows for it — in the
/// person's editor (`externalEditor`), off the main thread: finding the
/// editor may wait on the user's shell for its PATH.
#[tauri::command]
pub async fn open_in_editor(app: AppHandle, pane_id: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let dir = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(&pane_id).ok_or("that pane is gone")?;
        if let Some(host) = &m.remote_host {
            return Err(format!("this pane is on {host}: its directory is not on this computer"));
        }
        m.cwd.clone().ok_or("this pane's directory is not known yet")?
    };
    let editor = state.config.lock().unwrap().external_editor.clone();
    tauri::async_runtime::spawn_blocking(move || {
        cmux_core::external_editor::open(&editor, std::path::Path::new(&dir))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The pane's directory and home, to resolve a path its output printed
/// against. A remote pane's paths are on another computer: none is ever
/// looked up here.
fn local_path_base(state: &AppState, pane_id: &str) -> Result<(Option<std::path::PathBuf>, Option<std::path::PathBuf>), String> {
    let meta = state.meta.lock().unwrap();
    let m = meta.get(pane_id).ok_or("that pane is gone")?;
    if let Some(host) = &m.remote_host {
        return Err(format!("this pane is on {host}: its paths are not on this computer"));
    }
    Ok((m.cwd.clone().map(std::path::PathBuf::from), cmux_core::config::home_dir().map(std::path::PathBuf::from)))
}

/// The paths in some rows of a terminal pane's output that exist, for the
/// page to underline: a path xterm wrapped, or an agent broke onto the
/// next line, is found whole. None for a remote pane. Off the main thread:
/// each word is a lookup on disk, so a page asking about more rows than a
/// few lines around the mouse is refused.
#[tauri::command]
pub async fn terminal_path_links(
    app: AppHandle,
    pane_id: String,
    rows: Vec<cmux_protocol::TerminalRow>,
) -> Result<Vec<cmux_protocol::TerminalPathLink>, String> {
    const MAX_ROWS: usize = 64;
    if rows.len() > MAX_ROWS {
        return Err(format!("{} rows asked, at most {MAX_ROWS}", rows.len()));
    }
    let Ok((cwd, home)) = local_path_base(&app.state::<AppState>(), &pane_id) else {
        return Ok(Vec::new());
    };
    let rows: Vec<_> = rows
        .into_iter()
        .map(|r| cmux_core::term_paths::Row { text: r.text, wrapped: r.wrapped, gap: r.gap })
        .collect();
    let pos = |p: cmux_core::term_paths::Pos| cmux_protocol::TerminalRowPos { row: p.row, col: p.col };
    tauri::async_runtime::spawn_blocking(move || {
        cmux_core::term_paths::links_in_rows(&rows, cwd.as_deref(), home.as_deref())
            .into_iter()
            .map(|l| cmux_protocol::TerminalPathLink { start: pos(l.start), last: pos(l.last), text: l.text, path: l.path })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// The messages agents sent each other with `mira agent send` that some
/// rows of a terminal show, for the page to color, given the bodies
/// earlier passes on that terminal saw (`seen`), and those to keep for
/// its next: what counts as one is decided in `handoff::received`, where
/// it is tested. Refused past a few screens of rows, or more bodies than
/// it remembers.
#[tauri::command]
pub async fn terminal_message_rows(
    rows: Vec<String>,
    seen: Vec<cmux_protocol::TerminalSeenBody>,
) -> Result<cmux_protocol::TerminalMessages, String> {
    use cmux_core::handoff::{SeenBody, SEEN_MESSAGES};
    use cmux_protocol::{TerminalMessageSpan, TerminalMessages, TerminalSeenBody};
    const MAX_ROWS: usize = 500;
    if rows.len() > MAX_ROWS {
        return Err(format!("{} rows asked, at most {MAX_ROWS}", rows.len()));
    }
    if seen.len() > SEEN_MESSAGES {
        return Err(format!("{} bodies given, at most {SEEN_MESSAGES}", seen.len()));
    }
    let seen_rows: usize = seen.iter().map(|b| b.rows.len()).sum();
    if seen_rows > SEEN_MESSAGES * MAX_ROWS {
        return Err(format!("{seen_rows} rows of bodies given, at most {}", SEEN_MESSAGES * MAX_ROWS));
    }
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    let seen: Vec<SeenBody> = seen.into_iter().map(|b| SeenBody { rows: b.rows, open: b.open }).collect();
    let (spans, seen) = cmux_core::handoff::received(&rows, &seen);
    Ok(TerminalMessages {
        spans: spans.into_iter().map(|s| TerminalMessageSpan { row: s.row, start: s.start, end: s.end }).collect(),
        seen: seen.into_iter().map(|b| TerminalSeenBody { rows: b.rows, open: b.open }).collect(),
    })
}

/// Acts on a path a terminal pane printed, as `term_paths::click_action`
/// decides: a folder opens, a file is revealed in Finder or Explorer, and a
/// Markdown file, when `markdownClick` is view, opens in a Markdown pane —
/// split beside the pane clicked, or in a tab when `markdownOpensIn` says
/// so. `text` is the word as the page saw it, resolved again here against
/// the pane's directory: the page never names a path the app acts on.
#[tauri::command]
pub async fn open_terminal_path(app: AppHandle, pane_id: String, text: String) -> Result<(), String> {
    use cmux_core::term_paths::Action;
    let state = app.state::<AppState>();
    let (cwd, home) = local_path_base(&state, &pane_id)?;
    let (markdown, tab) = {
        let config = state.config.lock().unwrap();
        (config.markdown_click, config.markdown_opens_in == cmux_protocol::OpensIn::Tab)
    };
    let viewed = tauri::async_runtime::spawn_blocking(move || {
        let path = cmux_core::term_paths::resolve(&text, cwd.as_deref(), home.as_deref())
            .ok_or_else(|| format!("{text} is not a path on this computer"))?;
        match cmux_core::term_paths::click_action(&path, markdown) {
            Action::Reveal => tauri_plugin_opener::reveal_item_in_dir(&path).map(|()| None),
            Action::OpenFolder => tauri_plugin_opener::open_path(&path, None::<&str>).map(|()| None),
            Action::ViewMarkdown => return Ok(Some(path)),
        }
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some(file) = viewed {
        open_markdown(app.clone(), app.state(), Some(pane_id), file.to_string_lossy().into_owned(), tab)?;
    }
    Ok(())
}

/// Opens a file tree pane's row in the person's editor. `path` is relative
/// to the root the pane was opened on, read from its meta; the page names
/// only a row, and `file_tree::resolve` refuses one outside the tree.
/// Off the main thread, as `open_in_editor`.
#[tauri::command]
pub async fn open_tree_file_in_editor(app: AppHandle, pane_id: String, path: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let root = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(&pane_id).ok_or("that pane is gone")?;
        m.tree_root.clone().ok_or("not a file tree pane")?
    };
    let editor = state.config.lock().unwrap().external_editor.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let file = cmux_core::file_tree::resolve(std::path::Path::new(&root), &path)?;
        cmux_core::external_editor::open(&editor, &file)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens the uncommitted diff of one row of a file tree pane — split
/// beside it, or in a tab when `diffOpensIn` says so. `path` is relative
/// to the root the pane was opened on, read from its meta; `open_diff`
/// checks it is in the repository.
#[tauri::command]
pub fn open_tree_file_diff(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    path: String,
) -> Result<String, String> {
    let root = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(&pane_id).ok_or("that pane is gone")?;
        m.tree_root.clone().ok_or("not a file tree pane")?
    };
    // A tree outside a repository has no diff; its root is the repository's
    // own otherwise, so the row is relative to the repository too.
    if cmux_core::git::find_repo_root(&root).is_none() {
        return Err(format!("{root} is not in a git repository"));
    }
    let tab = state.config.lock().unwrap().diff_opens_in == cmux_protocol::OpensIn::Tab;
    open_diff(app, state, Some(pane_id), tab, None, None, Some(path))
}

/// The palette's actions, for the menu bar to list. The page sends them
/// once it has mounted: the table lives beside the code each one runs.
#[tauri::command]
pub fn set_menu_actions(app: AppHandle, actions: Vec<cmux_protocol::MenuAction>) -> Result<(), String> {
    *app.state::<AppState>().menu_actions.lock().unwrap() = actions;
    crate::set_menu(&app).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_tab_color(app: AppHandle, state: State<'_, AppState>, tab_id: String, color: Option<String>) {
    state.workspace.lock().unwrap().set_tab_color(&tab_id, color.as_deref());
    emit_workspace(&app);
}

/// Moves the tab to place `to` (from 0); answers whether it moved.
#[tauri::command]
pub fn move_tab(app: AppHandle, state: State<'_, AppState>, tab_id: String, to: usize) -> bool {
    let moved = state.workspace.lock().unwrap().move_tab(&tab_id, to);
    if moved {
        emit_workspace(&app);
    }
    moved
}

/// Splits `pane_id`, adding a fresh (not yet attached) pane to the tree.
/// The frontend mounts a TerminalPane for it and calls `attach_pane`. A
/// shell split from a remote pane is on the same remote, in the directory
/// its shell is in now when the app can know it, else the one it was
/// opened in (`PaneMeta::split_remote`), from the app and from `mira
/// split` alike. A `command` pane runs here, whatever it was split from.
///
/// Off the main thread (`async`): finding a remote shell's directory may
/// wait on the remote, up to a few seconds, and the window must not.
#[tauri::command(async)]
pub fn split_pane(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    dir: SplitDir,
    command: Option<String>,
) -> Result<String, String> {
    // Asked before the split and with no lock held: the pane appears once
    // its directory is known.
    let ask = command.is_none().then(|| state.meta.lock().unwrap().get(&pane_id).and_then(cmux_core::state::PaneMeta::remote_shell_to_ask));
    let live_dir = ask.flatten().and_then(|(host, pid)| cmux_core::ssh::shell_cwd(&host, pid));
    let new_pane = state
        .workspace
        .lock()
        .unwrap()
        .split_pane(&pane_id, dir)
        .ok_or_else(|| format!("no pane {pane_id}"))?;
    {
        let mut meta = state.meta.lock().unwrap();
        let source = meta.get(&pane_id);
        let remote = source
            .and_then(cmux_core::state::PaneMeta::split_remote)
            .filter(|_| command.is_none())
            .map(|(host, dir)| (host, live_dir.or(dir)));
        let inherited_cwd = source.and_then(|m| m.cwd.clone());
        let entry = meta.entry(new_pane.clone()).or_default();
        match remote {
            Some((host, dir)) => {
                entry.remote_host = Some(host);
                entry.remote_dir = dir;
            }
            // Inherit the source pane's cwd so the new pane opens there.
            None => {
                entry.cwd = inherited_cwd;
                entry.command = command;
            }
        }
    }
    emit_workspace(&app);
    Ok(new_pane)
}

#[tauri::command]
pub fn close_pane(app: AppHandle, state: State<'_, AppState>, pane_id: String) {
    let before = state.workspace.lock().unwrap().all_pane_ids();
    let killed = state.workspace.lock().unwrap().close_pane(&pane_id);
    seed_recreated_panes(&state, &before);
    kill_panes(&app, &state, &killed);
    emit_workspace(&app);
}

#[tauri::command]
pub fn focus_pane(app: AppHandle, state: State<'_, AppState>, pane_id: String) {
    let focused = state.workspace.lock().unwrap().focus_pane(&pane_id);
    let read_changed = notify::mark_pane_read(&state, &pane_id);
    if focused || read_changed {
        emit_workspace(&app);
    }
}

/// Clears a pane's unread notifications without focusing it — the agent
/// wall, where clicking into an agent's terminal reads what it said and
/// leaves the tab's focused pane where it was.
#[tauri::command]
pub fn mark_pane_read(app: AppHandle, state: State<'_, AppState>, pane_id: String) {
    if notify::mark_pane_read(&state, &pane_id) {
        emit_workspace(&app);
    }
}

/// Shows `pane` alone, filling its tab (activating it), or — with
/// `zoom: false` — shows the whole tab again. With `zoom` absent it
/// toggles. The sidebar's agent entries zoom to their agent.
#[tauri::command]
pub fn zoom_pane(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    zoom: Option<bool>,
) -> Result<bool, String> {
    let zoomed = {
        let mut ws = state.workspace.lock().unwrap();
        let is_zoomed = ws
            .tabs
            .iter()
            .any(|t| t.zoomed.as_deref() == Some(pane_id.as_str()));
        if zoom.unwrap_or(!is_zoomed) {
            if !ws.zoom_pane(&pane_id) {
                return Err(format!("no pane {pane_id}"));
            }
            true
        } else {
            ws.unzoom(&pane_id);
            false
        }
    };
    if zoomed {
        notify::mark_pane_read(&state, &pane_id);
    }
    emit_workspace(&app);
    Ok(zoomed)
}

#[tauri::command]
pub fn focus_direction(app: AppHandle, state: State<'_, AppState>, direction: Direction) {
    let next = state.workspace.lock().unwrap().focus_direction(direction);
    if let Some(pane) = next {
        notify::mark_pane_read(&state, &pane);
        emit_workspace(&app);
    }
}

/// Swaps the pane with its neighbor in `direction`, the focus going with it.
/// Each of these four answers whether the tab changed.
#[tauri::command]
pub fn swap_pane(app: AppHandle, state: State<'_, AppState>, pane_id: String, direction: Direction) -> bool {
    let swapped = state.workspace.lock().unwrap().swap_pane(&pane_id, direction);
    if swapped {
        emit_workspace(&app);
    }
    swapped
}

/// Moves the pane onto `target`, a pane of its tab: swapped with it when
/// `side` is none, docked beside it on `side` otherwise. The focus goes with
/// it.
#[tauri::command]
pub fn move_pane(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    target: String,
    side: Option<Direction>,
) -> bool {
    let moved = state.workspace.lock().unwrap().move_pane(&pane_id, &target, side);
    if moved {
        emit_workspace(&app);
    }
    moved
}

#[tauri::command]
pub fn rotate_panes(app: AppHandle, state: State<'_, AppState>, tab_id: String, forward: bool) -> bool {
    let rotated = state.workspace.lock().unwrap().rotate_panes(&tab_id, forward);
    if rotated {
        emit_workspace(&app);
    }
    rotated
}

#[tauri::command]
pub fn equalize_panes(app: AppHandle, state: State<'_, AppState>, tab_id: String) -> bool {
    let evened = state.workspace.lock().unwrap().equalize_panes(&tab_id);
    if evened {
        emit_workspace(&app);
    }
    evened
}

#[tauri::command]
pub fn apply_layout(app: AppHandle, state: State<'_, AppState>, tab_id: String, preset: Preset) -> bool {
    let laid_out = state.workspace.lock().unwrap().apply_layout(&tab_id, preset);
    if laid_out {
        emit_workspace(&app);
    }
    laid_out
}

/// Saves an image pasted into `pane` and answers the text to type there:
/// its path, on the pane's remote for an SSH pane, quoted for the shell
/// the pane types into (`send_files`). The bytes come as
/// the raw body, not a JSON array of numbers three times their size; a
/// raw body carries nothing else, so the pane comes in the `mirador-pane`
/// header.
///
/// Off the main thread (`async`): it writes up to 20 MB, maybe over ssh.
#[tauri::command(async)]
pub fn paste_image(state: State<'_, AppState>, request: tauri::ipc::Request<'_>) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("a pasted image comes as raw bytes".into());
    };
    let pane = request
        .headers()
        .get("mirador-pane")
        .and_then(|v| v.to_str().ok())
        .ok_or("no pane to paste the image into")?;
    crate::send_files::image(&state, pane, bytes)
}

/// The text to type into `pane_id` for files dropped on it: their own
/// paths in a local pane, copies sent to the remote in an SSH pane, quoted
/// for the shell the pane types into. Off the main thread (`async`): that
/// may be an upload.
#[tauri::command(async)]
pub fn send_files(state: State<'_, AppState>, pane_id: String, paths: Vec<String>) -> Result<String, String> {
    crate::send_files::files(&state, &pane_id, paths).map(|sent| sent.text)
}

#[tauri::command]
pub fn set_split_ratios(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    path: Vec<usize>,
    ratios: Vec<f32>,
) {
    if state
        .workspace
        .lock()
        .unwrap()
        .set_split_ratios(&tab_id, &path, ratios)
    {
        emit_workspace(&app);
    }
}

/// Shows the workspace as tabs or as the board.
#[tauri::command]
pub fn set_view(app: AppHandle, state: State<'_, AppState>, view: View) {
    if state.workspace.lock().unwrap().set_view(view) {
        emit_workspace(&app);
    }
}

/// Saved with the session but never broadcast: the board moving it shows
/// it already, and a snapshot per frame of a pan would re-render every
/// pane. `seen` comes with the board's own save: how many cameras set
/// from outside it had been told of (`Workspace::set_camera`). None is
/// one set from outside, through the socket.
#[tauri::command]
pub fn set_camera(
    state: State<'_, AppState>,
    x: f64,
    y: f64,
    zoom: f64,
    width: Option<f64>,
    height: Option<f64>,
    seen: Option<u64>,
) -> Result<(), String> {
    let camera = cmux_core::board::camera(x, y, zoom)?;
    let viewport = match (width, height) {
        (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => Some((w, h)),
        _ => None,
    };
    if state.workspace.lock().unwrap().set_camera(camera, viewport, seen) {
        state
            .session_dirty
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
pub fn set_card_rect(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<BoardRect, String> {
    let rect = cmux_core::board::card(x, y, w, h)?;
    let placed = state
        .workspace
        .lock()
        .unwrap()
        .set_card_rect(&pane_id, rect)
        .ok_or_else(|| format!("no pane {pane_id}"))?;
    // Refused or not: a drag that ended on a taken place snaps back to
    // what this snapshot says.
    emit_workspace(&app);
    Ok(placed)
}

#[tauri::command]
pub fn set_frame_position(
    app: AppHandle,
    state: State<'_, AppState>,
    tab_id: String,
    x: f64,
    y: f64,
) -> Result<BoardPoint, String> {
    let origin = cmux_core::board::frame_origin(x, y)?;
    let placed = state
        .workspace
        .lock()
        .unwrap()
        .set_frame_position(&tab_id, origin)
        .ok_or_else(|| format!("no tab {tab_id}"))?;
    emit_workspace(&app);
    Ok(placed)
}

/// The camera that shows the whole board in a `width` × `height` viewport.
/// Only answers: the board moves there itself and saves where it ends up.
#[tauri::command]
pub fn board_fit(state: State<'_, AppState>, width: f64, height: f64) -> Camera {
    let ws = state.workspace.lock().unwrap();
    cmux_core::board::fit(ws.tabs.iter().map(|t| t.frame_rect()), width, height)
}

/// Packs the frames into rows, in tab order, for a `width` × `height`
/// viewport (`Workspace::arrange_frames`), and answers the camera that
/// shows them all there — the board flies to it, as to Fit's.
#[tauri::command]
pub fn board_arrange(app: AppHandle, state: State<'_, AppState>, width: f64, height: f64) -> Camera {
    let camera = {
        let mut ws = state.workspace.lock().unwrap();
        ws.arrange_frames(width, height);
        cmux_core::board::fit(ws.tabs.iter().map(|t| t.frame_rect()), width, height)
    };
    emit_workspace(&app);
    camera
}

/// The camera that shows `pane_id`'s card centred in a `width` × `height`
/// viewport: at 100% — where double-clicking its header goes — or at
/// `zoom`, to bring it into view as the board is.
#[tauri::command]
pub fn board_card_camera(
    state: State<'_, AppState>,
    pane_id: String,
    width: f64,
    height: f64,
    zoom: Option<f64>,
) -> Result<Camera, String> {
    let ws = state.workspace.lock().unwrap();
    let tab = ws.tab_of_pane(&pane_id).ok_or_else(|| format!("no pane {pane_id}"))?;
    let card = tab.cards.get(&pane_id).ok_or_else(|| format!("no card for {pane_id}"))?;
    let on_board = BoardRect { x: tab.frame.x + card.x, y: tab.frame.y + card.y, ..*card };
    let zoom = zoom.unwrap_or(1.0).clamp(cmux_core::board::MIN_ZOOM, cmux_core::board::MAX_ZOOM);
    Ok(cmux_core::board::centre_on(on_board, width, height, zoom))
}

/// Serializes attaches. The command is async so a ConPTY spawn (tens to
/// hundreds of ms) stays off the UI thread when a restored session mounts
/// many panes at once; holding this keeps the old one-at-a-time ordering,
/// so two attaches for one pane can never both see it idle and both spawn.
/// Taken on a blocking-pool thread: queued attaches waiting on it inside
/// the async runtime would tie up its workers, and `write_pty`/`ack_pty`
/// run there too.
static ATTACH_LOCK: Mutex<()> = Mutex::new(());

/// Connects a mounted frontend pane to its PTY: spawns on first attach
/// (or after exit), swaps the output channel on remount. Returns
/// "spawned", "reattached", or "restored" (command pane from a previous
/// session: left idle, keypress reruns).
///
/// `rerun` is the frontend saying a keypress asked for it. Mounting, a
/// remount, or any other attach leaves a session-restored pane idle — only
/// the user starts last session's command.
#[tauri::command]
pub async fn attach_pane(
    app: AppHandle,
    pane_id: String,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
    rerun: bool,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _serialized = ATTACH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        attach_pane_blocking(&app, pane_id, cols, rows, on_data, rerun)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn attach_pane_blocking(
    app: &AppHandle,
    pane_id: String,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
    rerun: bool,
) -> Result<String, String> {
    let state = app.state::<AppState>();
    // Remote panes run `ssh -tt <host>`; command panes run their command
    // directly in the PTY (exit detection, output capture); shell panes get
    // an interactive login shell.
    let (cwd, pane_command, remote_host, remote_command, remote_dir, claude_config_dir) = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(&pane_id);
        (
            m.and_then(|m| m.cwd.clone()),
            m.and_then(|m| m.command.clone()),
            m.and_then(|m| m.remote_host.clone()),
            m.and_then(|m| m.remote_command.clone()),
            m.and_then(|m| m.remote_dir.clone()),
            m.and_then(|m| m.local_config_dir().map(String::from)),
        )
    };
    // What `ssh -tt` runs there: an agent's attach, a shell in a directory,
    // or (none) a login shell in the home. Only an agent's is
    // `remote_command`, which makes its pane reconnect by itself and the
    // app's socket forwarded: a shell in a directory waits for a keypress.
    // With none, ssh gives a plain login, with its motd and last-login
    // line; printing the shell's pid there (`shell_in`) would make it a
    // command session instead, so its splits are not followed: they start
    // in the home, unless its shell reports OSC 7.
    let ssh_command = remote_command.clone().or_else(|| remote_dir.as_deref().map(cmux_core::ssh::shell_in));

    // A factory: a held pane that fails to attach falls back to a local
    // one, and each attempt consumes its own sink.
    let make_sink = || {
        let on_data = on_data.clone();
        let sink_app = app.clone();
        let pane = pane_id.clone();
        // An SSH session isn't a "run": no output capture, no history.
        let capture = pane_command.is_some() && remote_host.is_none();
        // A restored agent pane types its resume command once the shell
        // has printed something. Checked from every sink, not just the
        // spawning one, so a remount before the first prompt (StrictMode)
        // cannot lose it; `take` makes it happen once.
        let mut startup_pending = pane_command.is_none() && remote_host.is_none();
        move |bytes: &[u8]| {
            let _ = on_data.send(InvokeResponseBody::Raw(bytes.to_vec()));
            if capture {
                let state = sink_app.state::<AppState>();
                crate::runs::capture_output(&state, &pane, bytes);
            }
            if startup_pending {
                startup_pending = false;
                type_startup_input(&sink_app, &pane);
            }
        }
    };

    if state.pty.is_running(&pane_id) {
        state.pty.set_sink(&pane_id, make_sink());
        let _ = state.pty.resize(&pane_id, cols, rows);
        return Ok("reattached".into());
    }

    // A pane whose holder outlived the last quit: its process never
    // stopped, so it is reattached rather than restored — and none of the
    // idle-until-keypress rules apply, because nothing is being started.
    if state.pending_reattach.lock().unwrap().remove(&pane_id) {
        let socket = cmux_core::hold::socket_path(&pane_id);
        match state.pty.attach_held(
            &pane_id,
            &socket,
            cols,
            rows,
            pane_scanner(app, &pane_id),
            make_sink(),
            pane_exit_hook(app),
        ) {
            Ok((missed, last)) => {
                summarize_missed(app, &pane_id, missed, last);
                return Ok("resumed".into());
            }
            // It died since launch: open the pane as if it had none.
            Err(e) => eprintln!("mirador: reattaching {pane_id}: {e}"),
        }
    }

    // Session-restored command/remote panes attach idle: never auto-rerun
    // `npm test` (or auto-reconnect an SSH session) just because the app
    // relaunched — a keypress does it.
    let was_restored = state.restored_panes.lock().unwrap().contains(&pane_id)
        && (pane_command.is_some() || remote_host.is_some());
    if was_restored && !rerun {
        return Ok("restored".into());
    }
    state.restored_panes.lock().unwrap().remove(&pane_id);

    // A local pane saved in Windows' own folder starts in the person's
    // folder instead, and is saved there (`instead_of_system_folder`). Only
    // here, where a process is started: a live one, reattached above, is
    // where it is, and its saved folder says so. `allowSystemFolder` lets
    // it start there.
    #[cfg(windows)]
    let cwd = {
        let instead = cwd.as_deref().filter(|_| remote_host.is_none() && !cmux_core::config::allow_system_folder()).zip(std::env::var("SystemRoot").ok()).and_then(
            |(saved, root)| {
                cmux_core::cwd::instead_of_system_folder(saved, &root, cmux_core::config::default_cwd, cmux_core::config::home_dir)
            },
        );
        if let Some(instead) = &instead {
            if let Some(m) = state.meta.lock().unwrap().get_mut(&pane_id) {
                m.cwd = Some(instead.clone());
            }
            emit_workspace(app);
        }
        instead.or(cwd)
    };

    // A restored Claude Code's resume, run on a keypress, runs in the
    // config directory its session is kept in, as a typed one does. The
    // pane, its run history and its output keep the command as saved.
    let run_line = match (pane_command.as_deref(), claude_config_dir.as_deref()) {
        (Some(cmd), Some(dir)) => {
            let notice = cmux_core::agents::conversation_gone(cmux_protocol::Harness::Claude);
            let notice = cmux_core::pty::shell::say_first(&notice);
            let set = |l: &str| cmux_core::pty::shell::with_env("CLAUDE_CONFIG_DIR", dir, l);
            let line = cmux_core::agents::with_claude_config_dir(cmd, &notice, set);
            Some(line)
        }
        (cmd, _) => cmd.map(String::from),
    };

    let command_builder = match remote_host.as_deref() {
        // Remote pane: the system ssh handles auth/agent/2FA/ProxyJump.
        Some(host) => Some(cmux_core::ssh::interactive_command(host, ssh_command.as_deref())),
        None => run_line
            .as_deref()
            .map(|cmd| cmux_core::pty::shell::run_command(cmd, cwd.as_deref())),
    };

    if remote_host.is_none() {
        if let Some(cmd) = &pane_command {
            crate::runs::record_start(&state, &pane_id, cmd);
        }
    }

    // A remote agent reaches this app through its forwarded socket, which
    // lives only as long as the connection that forwarded it: made sure of
    // before the pane attaches (`forward_socket` leaves a working one
    // alone), so an agent reattached after a drop, or from a restored
    // pane, reaches the app again. Once per attach, not per key. A failure
    // is left to show in the pane, where ssh meets the same trouble.
    #[cfg(not(windows))]
    if let (Some(host), Some(_)) = (remote_host.as_deref(), remote_command.as_deref()) {
        if let Err(e) = cmux_core::ssh::forward_socket(host, &cmux_core::ipc::default_socket_path()) {
            eprintln!("mirador: forwarding the app to {host} for {pane_id}: {e}");
        }
    }

    let program = match (remote_host.as_deref(), run_line.as_deref()) {
        (Some(host), _) => Program::Ssh(host.to_string(), ssh_command.clone()),
        (None, Some(cmd)) => Program::Command(cmd.to_string()),
        (None, None) => Program::Shell,
    };
    // A new process from here on, held or not — a failed reattach above
    // included: not the shell that reported the pane's directory. The
    // latch is saved, so clearing it is too.
    if state.meta.lock().unwrap().get_mut(&pane_id).is_some_and(|m| m.fresh_shell()) {
        state.session_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if spawn_held(app, &pane_id, cwd.as_deref(), cols, rows, &program, &make_sink) {
        return Ok("spawned".into());
    }

    state.pty.spawn(
        &pane_id,
        cols,
        rows,
        cwd.as_deref(),
        command_builder,
        pane_scanner(app, &pane_id),
        make_sink(),
        pane_exit_hook(app),
    )?;

    Ok("spawned".into())
}

/// The OSC scanner every terminal pane's output goes through. Its events
/// run on the pane's reader thread.
fn pane_scanner(app: &AppHandle, pane_id: &str) -> Box<dyn cmux_core::osc::StreamScanner> {
let app = app.clone();
let pane_id = pane_id.to_string();
    Box::new(OscScanner::new(move |event| match event {
        OscEvent::Notification { title, body } => {
            notify::handle_notification(&app, &pane_id, title, body, None);
        }
        OscEvent::Cwd(path) => {
            let state = app.state::<AppState>();
            let changed = state.meta.lock().unwrap().entry(pane_id.clone()).or_default().observe_shell_cwd(path);
            if changed {
                // cwd is restored with the session; titles are not.
                state
                    .session_dirty
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                request_workspace_emit(&app);
            }
        }
        OscEvent::ShellPid(pid) => {
            let state = app.state::<AppState>();
            state.meta.lock().unwrap().entry(pane_id.clone()).or_default().remote_shell_pid = Some(pid);
        }
        OscEvent::Title(title) => {
            let state = app.state::<AppState>();
            let changed = {
                let mut meta = state.meta.lock().unwrap();
                let entry = meta.entry(pane_id.clone()).or_default();
                let title = if title.trim().is_empty()
                    || !cmux_core::state::is_meaningful_title(&title)
                {
                    None
                } else {
                    Some(title)
                };
                if entry.title != title {
                    entry.title = title;
                    true
                } else {
                    false
                }
            };
            if changed {
                request_workspace_emit(&app);
            }
        }
    }))
}

/// What a terminal pane does when its process exits, wherever it ran.
fn pane_exit_hook(app: &AppHandle) -> impl FnOnce(&str, Option<i32>) + Send + 'static {
    let exit_app = app.clone();
    move |exited_id, exit_code| {
        let is_command = crate::runs::finish_run(&exit_app, exited_id, exit_code);
        let (is_remote, reconnects) = {
            let state = exit_app.state::<AppState>();
            let mut meta = state.meta.lock().unwrap();
            meta.get_mut(exited_id).map_or((false, false), |m| {
                m.forget_remote_shell();
                (m.remote_host.is_some(), m.remote_command.is_some())
            })
        };
        let _ = exit_app.emit(
            "pane-exit",
            PaneExitPayload {
                pane_id: exited_id.to_string(),
                exit_code,
                is_command,
                is_remote,
                reconnects,
            },
        );
        // Only now, so that a restart's own event reaches the page after
        // this one (`teams::end_agents`).
        use cmux_core::state::AgentRestart::{Ended, Ending};
        let state = exit_app.state::<AppState>();
        let mut meta = state.meta.lock().unwrap();
        if let Some(m) = meta.get_mut(exited_id).filter(|m| m.agent_restart == Some(Ending)) {
            m.agent_restart = Some(Ended);
        }
    }
}

/// Where a terminal pane's process runs.
enum Program {
    Shell,
    Command(String),
    /// The host, and the command line there it runs instead of a login
    /// shell: for an agent, attaching to its holder there.
    Ssh(String, Option<String>),
}

/// With `persistSessions` on, runs the pane in a session holder so it
/// outlives the app. Returns false — and the caller spawns locally — when
/// it is off, or anything about the holder fails: a broken holder must
/// never cost the user a terminal.
fn spawn_held<S: FnMut(&[u8]) + Send + 'static>(
    app: &AppHandle,
    pane_id: &str,
    cwd: Option<&str>,
    cols: u16,
    rows: u16,
    program: &Program,
    make_sink: &impl Fn() -> S,
) -> bool {
    use cmux_core::hold::server::Program as Held;
    if !cmux_core::config::persist_sessions() {
        return false;
    }
    let Some(mira) = mira_binary() else {
        eprintln!("mirador: persistSessions is on but the mira binary is missing");
        return false;
    };
    let socket = cmux_core::hold::socket_path(pane_id);
    let held = match program {
        Program::Shell => Held::Shell,
        Program::Command(cmd) => Held::Command(cmd.clone()),
        Program::Ssh(host, command) => Held::Ssh(host.clone(), command.clone()),
    };
    let state = app.state::<AppState>();
    let result = cmux_core::hold::launch(&mira, pane_id, &socket, cwd, cols, rows, &held)
        .map_err(|e| e.to_string())
        .and_then(|()| {
            // A holder this new has had no time to miss anything.
            state.pty.attach_held(
                pane_id,
                &socket,
                cols,
                rows,
                pane_scanner(app, pane_id),
                make_sink(),
                pane_exit_hook(app),
            )
        })
        .map(|_| ());
    match result {
        Ok(()) => true,
        Err(e) => {
            eprintln!("mirador: session holder for {pane_id} failed, running it locally: {e}");
            false
        }
    }
}

/// One notification for everything a held pane raised while Mirador was
/// closed: replaying them one by one would be noise, and dropping them
/// would hide a finished agent.
fn summarize_missed(app: &AppHandle, pane_id: &str, count: u32, last: Option<String>) {
    if count == 0 {
        return;
    }
    let last = last.unwrap_or_default();
    // Said in the body too: an agent's notification is titled with the
    // agent and its tab, and that title replaces this one.
    let body = if count == 1 {
        format!("While Mirador was closed: {last}")
    } else {
        format!("While Mirador was closed: {count} notifications — the last: {last}")
    };
    notify::handle_notification(app, pane_id, Some("While Mirador was closed".into()), body, None);
}

/// Whether to offer the Claude Code integration: Claude Code is used here,
/// none of our hooks are installed, nobody has answered the offer, and this
/// build has a `mira` for the hooks to call.
#[tauri::command]
pub fn claude_integration_offer() -> bool {
    use cmux_core::claude_integration as ci;
    mira_binary().is_some() && ci::should_offer(&ci::status(), ci::offer_answered())
}

/// Shows the usage pane if one is open, in whatever tab: it shows every
/// account there is, so a second would only show them twice. Otherwise
/// opens one, a split of `pane_id` (the focused pane when absent) or a
/// tab of its own.
#[tauri::command]
pub fn open_usage(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    tab: bool,
) -> Result<String, String> {
    if let Some(pane) = show_existing_pane(&app, &state, |m| m.usage) {
        return Ok(pane);
    }
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let pane = if tab {
        state.workspace.lock().unwrap().new_tab().1
    } else {
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&source, cmux_protocol::SplitDir::Row)
            .ok_or_else(|| format!("no pane {source}"))?
    };
    state.meta.lock().unwrap().entry(pane.clone()).or_default().usage = true;
    emit_workspace(&app);
    Ok(pane)
}

/// Each harness's account and what it used, read from its own files
/// through the shared cache: the first read goes through a week of
/// transcripts, so off the main thread; later ones read what was appended.
#[tauri::command]
pub async fn account_usage(app: AppHandle) -> Result<Vec<cmux_protocol::AccountUsage>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let seen = seen_claude_dirs(&state);
        let accounts = state.usage.lock().unwrap().accounts(&seen);
        accounts
    })
    .await
    .map_err(|e| e.to_string())
}

/// Each Claude Code agent on this computer, by pane: its process and the
/// transcript its hooks reported, which say the account it runs on. An
/// agent on a remote has its account there, never one of this machine's.
fn local_claude_agents(
    meta: &std::collections::HashMap<String, cmux_core::state::PaneMeta>,
) -> Vec<(String, Option<u32>, Option<std::path::PathBuf>)> {
    meta.iter()
        .filter(|(_, m)| m.harness() == Some(cmux_protocol::Harness::Claude) && m.remote_host.is_none())
        .map(|(pane, m)| (pane.clone(), m.agent_pid, m.agent_transcript.clone()))
        .collect()
}

/// The config directories this computer's Claude Code agents run with:
/// the accounts usage shows beside the default and the configured ones.
pub fn seen_claude_dirs(state: &AppState) -> Vec<std::path::PathBuf> {
    let agents: Vec<_> =
        local_claude_agents(&state.meta.lock().unwrap()).into_iter().map(|(_, pid, t)| (pid, t)).collect();
    state.agent_accounts.lock().unwrap().seen(&agents)
}

/// Each local Claude Code agent's account, by pane: its config directory,
/// None for the default account, and the label its usage row has.
fn claude_agent_accounts(
    state: &AppState,
) -> std::collections::HashMap<String, (Option<std::path::PathBuf>, Option<String>)> {
    let agents = local_claude_agents(&state.meta.lock().unwrap());
    if agents.is_empty() {
        return Default::default();
    }
    let mut accounts = state.agent_accounts.lock().unwrap();
    let pairs: Vec<_> = agents.iter().map(|(_, pid, t)| (*pid, t.clone())).collect();
    let homes = cmux_core::usage::claude_homes_here(&accounts.seen(&pairs));
    agents
        .into_iter()
        .filter_map(|(pane, pid, transcript)| {
            let dir = accounts.config_dir(pid, transcript.as_deref());
            let (dir, label) = accounts.account(&homes, dir.as_deref())?;
            let default = homes.first().is_some_and(|h| h.dir == dir);
            Some((pane, ((!default).then_some(dir), label)))
        })
        .collect()
}

/// Shows the GPU pane if one is open, in whatever tab: it shows every GPU
/// there is, so a second would only show them twice. Otherwise opens one,
/// a split of `pane_id` (the focused pane when absent) or a tab of its own.
#[tauri::command]
pub fn open_gpu(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    tab: bool,
) -> Result<String, String> {
    if let Some(pane) = show_existing_pane(&app, &state, |m| m.gpu) {
        return Ok(pane);
    }
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let pane = if tab {
        state.workspace.lock().unwrap().new_tab().1
    } else {
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&source, cmux_protocol::SplitDir::Row)
            .ok_or_else(|| format!("no pane {source}"))?
    };
    state.meta.lock().unwrap().entry(pane.clone()).or_default().gpu = true;
    emit_workspace(&app);
    Ok(pane)
}

/// This computer's GPUs, from `nvidia-smi` or `ioreg`: each tool may take
/// up to its deadline, so off the main thread.
#[tauri::command]
pub async fn gpu_status() -> Result<cmux_protocol::GpuReport, String> {
    tauri::async_runtime::spawn_blocking(cmux_core::gpu::read).await.map_err(|e| e.to_string())
}

/// The GPUs the sidebar shows a line for, read as `gpu_status` reads them.
#[tauri::command]
pub async fn gpu_sidebar() -> Result<Vec<cmux_protocol::Gpu>, String> {
    tauri::async_runtime::spawn_blocking(|| cmux_core::gpu::sidebar(cmux_core::gpu::read()))
        .await
        .map_err(|e| e.to_string())
}

/// Sets the integration up: `mira` on PATH (agents and the skills call it
/// by name), then the hooks (which call it by path) and the skills, and
/// Codex's, Pi's and OpenCode's where each is installed. Answers
/// the offer either way, so a failure is not offered again unasked — the
/// palette entry is how to retry. Returns what was done, line by line.
#[tauri::command]
pub async fn setup_claude_integration(app: AppHandle) -> Result<Vec<String>, String> {
    use cmux_core::claude_integration as ci;
    // The accounts agents run on too, configured or not: the limits a
    // usage row asks to set up are that row's directory's.
    let seen = seen_claude_dirs(&app.state::<AppState>());
    let done = tauri::async_runtime::spawn_blocking(move || {
        ci::mark_offer_answered();
        let mira = mira_binary().ok_or("this build has no mira binary beside it")?;
        let mut done = ci::install_on_path(&mira)?;
        done.extend(ci::all_hooks(ci::Action::Setup, &mira, &seen)?);
        Ok::<_, String>(done)
    })
    .await
    .map_err(|e| e.to_string())??;
    // A Pi or OpenCode pane that offered this setup stops offering it.
    broadcast_workspace(&app);
    Ok(done)
}

/// "Not now": the offer is not made again. The palette entry remains.
#[tauri::command]
pub fn dismiss_claude_integration() {
    cmux_core::claude_integration::mark_offer_answered();
}

/// Points hooks at this `mira` again when the one they call is gone — the
/// app was moved, or reinstalled elsewhere — or names it by a verbatim
/// `\\?\C:\…` path, which Git Bash cannot run (#174). Only then: a hook calling some
/// other `mira` that still exists (a release build, while this is a dev
/// one) is left alone, and so is the older form that calls `mira` by name.
/// Repairing is not a new decision — the hooks are already ours.
///
/// Hooks from a version that installed fewer events get the rest, calling
/// the `mira` they already call when it still exists: the agent wall's
/// status needs `UserPromptSubmit` and `PostToolUse`, and an install from
/// before it has neither.
pub fn repair_claude_hooks() {
    use cmux_core::claude_integration as ci;
    let mira = match ci::status().hooks {
        ci::HookState::Broken => mira_binary(),
        ci::HookState::Outdated => ci::installed_mira().or_else(mira_binary),
        ci::HookState::Missing | ci::HookState::Installed => return,
    };
    let Some(mira) = mira else { return };
    // Repair, not Setup: a status line of the user's is wrapped only by an
    // explicit setup, whose offer says so.
    match ci::hooks(ci::Action::Repair, &mira, &[]) {
        Ok(_) => eprintln!("mirador: Claude Code hooks updated to call {}", mira.display()),
        Err(e) => eprintln!("mirador: could not repair the Claude Code hooks: {e}"),
    }
}

/// [`repair_claude_hooks`] for a Claude Code config directory a Claude
/// ran under (`CLAUDE_CONFIG_DIR`), which it reads its hooks from: the
/// hooks there only, and only when they are already ours. Without
/// `SessionEnd` there, its exit is never reported, and its conversation
/// would come back on every launch.
pub fn repair_claude_hooks_in(dir: &str) {
    match cmux_core::claude_integration::repair_hooks_in(std::path::Path::new(dir), mira_binary().as_deref()) {
        Ok(done) if done.is_empty() => {}
        Ok(_) => eprintln!("mirador: Claude Code hooks in {dir} updated"),
        Err(e) => eprintln!("mirador: could not repair the Claude Code hooks in {dir}: {e}"),
    }
}

/// Ends every terminal session — including ones still waiting in their
/// holders, and agents on remotes — then quits. Cmd+Q leaves them running;
/// this is the way to mean "everything".
#[tauri::command]
pub async fn quit_ending_sessions(app: AppHandle) {
    let remote: Vec<_> = {
        let state = app.state::<AppState>();
        let meta = state.meta.lock().unwrap();
        meta.iter().filter_map(|(pane, m)| remote_agent(pane, m)).collect()
    };
    let _ = tauri::async_runtime::spawn_blocking(|| {
        let patience = std::time::Duration::from_secs(3);
        let deadline = std::time::Instant::now() + patience;
        let remote = end_remote_agents(remote);
        let left = cmux_core::hold::end_all(patience);
        if !left.is_empty() {
            eprintln!("mirador: holders still running at quit: {left:?}");
        }
        // A remote that is slow to answer does not hold the quit up.
        while remote.iter().any(|h| !h.is_finished()) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    })
    .await;
    app.exit(0);
}

/// A remote agent's pane, its host, and the `mira` there that ends it.
// Ended only where remote agents are done (not Windows yet).
#[cfg_attr(windows, allow(dead_code))]
struct RemoteAgent {
    pane: String,
    host: String,
    mira: String,
}

fn remote_agent(pane: &str, m: &cmux_core::state::PaneMeta) -> Option<RemoteAgent> {
    Some(RemoteAgent {
        pane: pane.to_string(),
        host: m.remote_host.clone()?,
        mira: cmux_core::ssh::mira_of(m.remote_command.as_deref()?)?,
    })
}

/// Ends each agent on its remote, its holder there with it, each from a
/// thread of its own: a remote can take seconds to answer, or never. One
/// that fails lives on there, until someone attaches to it or ends it.
fn end_remote_agents(agents: Vec<RemoteAgent>) -> Vec<std::thread::JoinHandle<()>> {
    #[cfg(windows)]
    return {
        let _ = agents;
        Vec::new()
    };
    #[cfg(not(windows))]
    agents
        .into_iter()
        .map(|a| {
            std::thread::spawn(move || {
                if let Err(e) = cmux_core::ssh::end_held(&a.host, &a.mira, &a.pane) {
                    eprintln!("mirador: could not end {} on {}: {e}; it runs on there", a.pane, a.host);
                }
            })
        })
        .collect()
}

/// The bundled `mira` CLI, which doubles as the session holder. It sits
/// next to the app binary — in the bundle, and in `target/<profile>` when
/// the workspace has been built.
pub(crate) fn mira_binary() -> Option<std::path::PathBuf> {
    let name = if cfg!(windows) { "mira.exe" } else { "mira" };
    let path = std::env::current_exe().ok()?.parent()?.join(name);
    path.is_file().then_some(path)
}


/// Types a restored pane's `startup_input` into its shell. The first output
/// is usually the start of the prompt, not the end of shell startup, so it
/// waits a moment longer; input that still arrives early is not lost —
/// the tty holds it until the line editor reads it.
fn type_startup_input(app: &AppHandle, pane_id: &str) {
    let state = app.state::<AppState>();
    let Some(input) = state
        .meta
        .lock()
        .unwrap()
        .get_mut(pane_id)
        .and_then(|m| m.startup_input.take())
    else {
        return;
    };
    let app = app.clone();
    let pane = pane_id.to_string();
    // A restored pane's line once reached the shell without its first byte
    // (`laude --resume …`), under load; 142 logged restores never showed
    // why — nothing was written before it, and zsh's line editor was always
    // already reading. A ^U first is kill-line on an empty prompt in zsh,
    // bash and fish, so losing a first byte costs nothing. Not on Windows,
    // where PowerShell and cmd may take it as a character.
    let kill_line = if cfg!(windows) { "" } else { "\x15" };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let _ = app
            .state::<AppState>()
            .pty
            .write(&pane, format!("{kill_line}{input}\r").as_bytes());
    });
}

/// Opens a browser pane: split of `pane_id` (or a new tab when `tab` is
/// true). The child webview is created when the frontend reports bounds.
#[tauri::command]
pub fn open_browser(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    tab: bool,
    url: String,
) -> Result<String, String> {
    // Before the pane exists: a URL that does not parse opens no pane.
    let url = crate::browser::parse_url(&app, &url, None)?.to_string();
    let new_pane = if tab {
        let (_, pane) = state.workspace.lock().unwrap().new_tab();
        pane
    } else {
        let target = pane_id.unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&target, SplitDir::Row)
            .ok_or_else(|| format!("no pane {target}"))?
    };
    state
        .meta
        .lock()
        .unwrap()
        .entry(new_pane.clone())
        .or_default()
        .browser_url = Some(url);
    emit_workspace(&app);
    Ok(new_pane)
}

/// Opens a diff pane: split of `pane_id` (or a new tab when `tab` is
/// true). The repository comes from the source pane, so `mira diff` needs
/// no path — it reviews whatever repo you (or your agent) are working in.
/// With `path`, absolute or relative to that repository's root, the pane
/// shows that one file.
#[tauri::command]
pub fn open_diff(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    tab: bool,
    spec: Option<String>,
    worktree: Option<String>,
    path: Option<String>,
) -> Result<String, String> {
    // `mira diff` reports the pane it ran in, so an agent's diff lands on
    // its own repository rather than whichever pane the human is looking
    // at. Fall back to the focused pane when that id is absent (an older
    // CLI, or a lost environment) or stale (the pane has since closed).
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    // Resolve the repo before the layout changes: a new tab's pane has no
    // cwd of its own yet, and a split's does not until its shell reports one.
    let repo = source_repo(&state, &source)?;
    // `--worktree` reviews another checkout than the one the calling pane
    // sits in; without it the pane's own checkout is the subject, which is
    // what `mira diff` has always meant.
    let repo = match worktree {
        Some(wanted) => resolve_worktree(std::path::Path::new(&repo), &wanted)?,
        None => repo,
    };

    let spec = spec.unwrap_or_else(|| cmux_core::diff::WORKTREE.to_string());
    cmux_core::diff::verify_spec(std::path::Path::new(&repo), &spec)?;
    // Whoever sent it, the file must be in the repository: it reaches git
    // as a pathspec. Not required to exist — a deleted file has a diff.
    let path = path
        .map(|p| cmux_core::file_tree::relative_to(std::path::Path::new(&repo), &p))
        .transpose()?;

    let new_pane = if tab {
        let (_, pane) = state.workspace.lock().unwrap().new_tab();
        pane
    } else {
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&source, SplitDir::Row)
            .ok_or_else(|| format!("no pane {source}"))?
    };
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta.entry(new_pane.clone()).or_default();
        entry.cwd = Some(repo.clone());
        entry.diff_repo = Some(repo);
        entry.diff_spec = Some(spec);
        entry.diff_path = path;
    }
    emit_workspace(&app);
    Ok(new_pane)
}

/// Runs the pane's diff. Async so a `git diff` over a large repository
/// never blocks the UI thread — the pane shows a spinner meanwhile.
#[tauri::command]
pub async fn load_diff(
    state: State<'_, AppState>,
    pane_id: String,
) -> Result<cmux_protocol::DiffResult, String> {
    let (repo, spec, path) = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(&pane_id).ok_or_else(|| format!("no pane {pane_id}"))?;
        (
            m.diff_repo.clone().ok_or("not a diff pane")?,
            m.diff_spec.clone().ok_or("not a diff pane")?,
            m.diff_path.clone(),
        )
    };
    cmux_core::diff::load(std::path::Path::new(&repo), &spec, path.as_deref())
}

/// The repository a *source* pane speaks for: the intel poller's answer
/// when it has one, else the repo containing the pane's cwd. Inside a
/// linked worktree this is that worktree's root, which is what makes
/// `mira diff` review the checkout you ran it in.
fn source_repo(state: &AppState, pane_id: &str) -> Result<String, String> {
    let meta = state.meta.lock().unwrap();
    let m = meta.get(pane_id);
    m.and_then(|m| m.repo_root.clone())
        .or_else(|| {
            let cwd = m.and_then(|m| m.cwd.clone())?;
            Some(cmux_core::git::find_repo_root(&cwd)?.to_string_lossy().to_string())
        })
        .ok_or_else(|| "not inside a git repository".to_string())
}

/// Every checkout of the repository a source pane sits in — the socket's
/// listing, which runs from a terminal pane rather than a diff pane.
pub fn worktrees_for_source(
    state: &AppState,
    pane_id: &str,
) -> Result<Vec<cmux_protocol::Worktree>, String> {
    let repo = source_repo(state, pane_id)?;
    cmux_core::worktree::list(std::path::Path::new(&repo))
}

/// The repository root a diff pane is reading, or an error naming why the
/// pane has none.
fn diff_repo_of(state: &AppState, pane_id: &str) -> Result<String, String> {
    let meta = state.meta.lock().unwrap();
    let m = meta
        .get(pane_id)
        .ok_or_else(|| format!("no pane {pane_id}"))?;
    m.diff_repo.clone().ok_or_else(|| "not a diff pane".into())
}

/// Every checkout of a diff pane's repository, for the pane's worktree
/// picker. Listed on demand rather than polled: `git worktree list` is a
/// process spawn, and worktrees are created by hand, not by the second.
#[tauri::command]
pub fn list_worktrees(
    state: State<'_, AppState>,
    pane_id: String,
) -> Result<Vec<cmux_protocol::Worktree>, String> {
    let repo = diff_repo_of(&state, &pane_id)?;
    cmux_core::worktree::list(std::path::Path::new(&repo))
}

/// Points a diff pane at another checkout of the same repository, by path
/// or by branch name. The spec is left alone, so switching worktrees keeps
/// you on "uncommitted changes" (or whichever view you were reading).
#[tauri::command]
pub fn set_diff_worktree(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    worktree: String,
) -> Result<(), String> {
    let repo = diff_repo_of(&state, &pane_id)?;
    let target = resolve_worktree(std::path::Path::new(&repo), &worktree)?;
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta
            .get_mut(&pane_id)
            .ok_or_else(|| format!("no pane {pane_id}"))?;
        entry.diff_repo = Some(target.clone());
        // The pane's cwd follows, so a `mira diff` run from inside the pane
        // and the sidebar's branch both describe the checkout on screen.
        entry.cwd = Some(target);
    }
    state
        .session_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    emit_workspace(&app);
    Ok(())
}

/// Resolves a worktree the caller named against `repo`, rejecting one that
/// cannot be diffed. Shared by the picker and by `mira diff --worktree`, so
/// a branch name means the same thing in the UI and on the command line.
fn resolve_worktree(repo: &std::path::Path, wanted: &str) -> Result<String, String> {
    let worktrees = cmux_core::worktree::list(repo)?;
    let found = cmux_core::worktree::resolve(&worktrees, wanted).ok_or_else(|| {
        let known: Vec<&str> = worktrees
            .iter()
            .map(|w| w.branch.as_deref().unwrap_or(w.path.as_str()))
            .collect();
        format!("no worktree `{wanted}` (have: {})", known.join(", "))
    })?;
    // A bare repository has no files on disk, and a pruned one's directory
    // is gone: either would make `git diff` fail with git's own wording
    // some way into the pane. Say so here instead.
    if found.bare {
        return Err(format!("`{wanted}` is a bare repository: nothing is checked out"));
    }
    if found.prunable {
        return Err(format!(
            "worktree `{wanted}` is stale — its directory is gone (`git worktree prune`)"
        ));
    }
    Ok(found.path.clone())
}

/// Points an existing diff pane at another spec (the pane's own header
/// switcher: uncommitted / staged / HEAD).
#[tauri::command]
pub fn set_diff_spec(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    spec: String,
) -> Result<(), String> {
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta.get_mut(&pane_id).ok_or_else(|| format!("no pane {pane_id}"))?;
        if entry.diff_spec.is_none() {
            return Err("not a diff pane".into());
        }
        entry.diff_spec = Some(spec);
    }
    emit_workspace(&app);
    Ok(())
}

/// Opens a commit-graph pane: split of `pane_id` (or a new tab), reading
/// the repository of the pane it was opened from — the same rule as
/// `open_diff`, so both review surfaces follow the pane you work in.
#[tauri::command]
pub fn open_graph(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    tab: bool,
) -> Result<String, String> {
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let repo = source_repo(&state, &source)?;

    // In a tab of its own, a graph of this repository already open is
    // shown again rather than opened twice. A split always opens one,
    // beside the pane it was asked from.
    if tab {
        let shown = show_existing_pane(&app, &state, |m| {
            m.graph_repo
                .as_deref()
                .is_some_and(|g| cmux_core::state::same_place(Some(&repo), None, Some(g), None))
        });
        if let Some(pane) = shown {
            return Ok(pane);
        }
    }
    let new_pane = if tab {
        let (_, pane) = state.workspace.lock().unwrap().new_tab();
        pane
    } else {
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&source, SplitDir::Row)
            .ok_or_else(|| format!("no pane {source}"))?
    };
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta.entry(new_pane.clone()).or_default();
        entry.cwd = Some(repo.clone());
        entry.graph_repo = Some(repo);
    }
    emit_workspace(&app);
    Ok(new_pane)
}

/// Opens a markdown pane on `path`: split of `pane_id` (or the focused
/// pane), or a new tab. In a tab of its own, a pane already on that file is
/// shown again rather than a second one opened — the rule the graph and the
/// editor follow.
#[tauri::command]
pub fn open_markdown(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    path: String,
    tab: bool,
) -> Result<String, String> {
    let file = std::path::Path::new(&path);
    if !file.is_absolute() {
        return Err(format!("not an absolute path: {path}"));
    }
    if !file.is_file() {
        return Err(format!("no such file: {path}"));
    }
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());

    if tab {
        let shown = show_existing_pane(&app, &state, |m| {
            m.markdown_path
                .as_deref()
                .is_some_and(|p| cmux_core::state::same_place(None, Some(&path), None, Some(p)))
        });
        if let Some(pane) = shown {
            return Ok(pane);
        }
    }
    let new_pane = if tab {
        let (_, pane) = state.workspace.lock().unwrap().new_tab();
        pane
    } else {
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&source, SplitDir::Row)
            .ok_or_else(|| format!("no pane {source}"))?
    };
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta.entry(new_pane.clone()).or_default();
        // A split from it opens beside the file.
        entry.cwd = file.parent().map(|d| d.to_string_lossy().into_owned());
        entry.markdown_path = Some(path);
    }
    emit_workspace(&app);
    Ok(new_pane)
}

/// Reads the pane's file into blocks. Async so that a slow disk or a file
/// still being written never blocks the UI thread.
#[tauri::command]
pub async fn read_markdown(
    state: State<'_, AppState>,
    pane_id: String,
) -> Result<Vec<cmux_protocol::NoteBlock>, String> {
    let path = {
        let meta = state.meta.lock().unwrap();
        let m = meta
            .get(&pane_id)
            .ok_or_else(|| format!("no pane {pane_id}"))?;
        m.markdown_path.clone().ok_or("not a markdown pane")?
    };
    tauri::async_runtime::spawn_blocking(move || {
        cmux_core::notes::read_file(std::path::Path::new(&path))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens a file tree pane: split of `pane_id` (or the focused pane), or a
/// new tab. It lists `dir`'s repository, or `dir` outside one; without
/// `dir`, the source pane's directory's. In a tab of its own, a pane
/// already on that root is shown again rather than a second one opened —
/// the rule the graph and the markdown pane follow.
#[tauri::command]
pub fn open_file_tree(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    tab: bool,
    dir: Option<String>,
) -> Result<String, String> {
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let dir = match dir {
        Some(dir) => dir,
        None => {
            let meta = state.meta.lock().unwrap();
            let m = meta.get(&source).ok_or("that pane is gone")?;
            if let Some(host) = &m.remote_host {
                return Err(format!("this pane is on {host}: its directory is not on this computer"));
            }
            m.cwd.clone().ok_or("this pane's directory is not known yet")?
        }
    };
    let path = std::path::Path::new(&dir);
    if !path.is_absolute() {
        return Err(format!("not an absolute path: {dir}"));
    }
    if !path.is_dir() {
        return Err(format!("no such directory: {dir}"));
    }
    let root = cmux_core::file_tree::tree_root(path).to_string_lossy().into_owned();

    if tab {
        let shown = show_existing_pane(&app, &state, |m| {
            m.tree_root
                .as_deref()
                .is_some_and(|r| cmux_core::state::same_place(None, Some(&root), None, Some(r)))
        });
        if let Some(pane) = shown {
            return Ok(pane);
        }
    }
    let new_pane = if tab {
        let (_, pane) = state.workspace.lock().unwrap().new_tab();
        pane
    } else {
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&source, SplitDir::Row)
            .ok_or_else(|| format!("no pane {source}"))?
    };
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta.entry(new_pane.clone()).or_default();
        // A split from it opens at the top of the tree.
        entry.cwd = Some(root.clone());
        entry.tree_root = Some(root);
    }
    emit_workspace(&app);
    Ok(new_pane)
}

/// Lists the pane's root, from its meta and never from a path the page
/// sends. Async: `git status` over a large repository, or a walk of a
/// large directory, must not block the UI thread.
#[tauri::command]
pub async fn load_file_tree(
    state: State<'_, AppState>,
    pane_id: String,
) -> Result<cmux_protocol::FileTree, String> {
    let root = {
        let meta = state.meta.lock().unwrap();
        let m = meta
            .get(&pane_id)
            .ok_or_else(|| format!("no pane {pane_id}"))?;
        m.tree_root.clone().ok_or("not a file tree pane")?
    };
    tauri::async_runtime::spawn_blocking(move || cmux_core::file_tree::list(std::path::Path::new(&root)))
        .await
        .map_err(|e| e.to_string())?
}

/// What a file tree pane says of its row `path`, relative to the root the
/// pane was opened on, read from its meta; `file_tree::info` refuses one
/// outside the tree. Async, as `load_file_tree`: it runs git.
#[tauri::command]
pub async fn file_tree_info(
    state: State<'_, AppState>,
    pane_id: String,
    path: String,
) -> Result<cmux_protocol::FileTreeInfo, String> {
    let root = {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(&pane_id).ok_or("that pane is gone")?;
        m.tree_root.clone().ok_or("not a file tree pane")?
    };
    tauri::async_runtime::spawn_blocking(move || cmux_core::file_tree::info(std::path::Path::new(&root), &path))
        .await
        .map_err(|e| e.to_string())?
}

/// The markdown files a palette can offer from `pane_id` (or the focused
/// pane): its repository's, or its directory's outside one.
#[tauri::command]
pub async fn list_markdown(
    state: State<'_, AppState>,
    pane_id: Option<String>,
) -> Result<cmux_protocol::MarkdownFiles, String> {
    let dir = {
        let source = pane_id
            .filter(|id| state.meta.lock().unwrap().contains_key(id))
            .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
        let meta = state.meta.lock().unwrap();
        meta.get(&source)
            .and_then(|m| m.repo_root.clone().or_else(|| m.cwd.clone()))
            .ok_or("this pane's directory is not known yet")?
    };
    tauri::async_runtime::spawn_blocking(move || cmux_core::notes::list_files(std::path::Path::new(&dir)))
        .await
        .map_err(|e| e.to_string())?
}

/// Reads the pane's graph. Async for the same reason as `load_diff`: a
/// `git log` over a large repository must not block the UI thread.
#[tauri::command]
pub async fn load_graph(
    state: State<'_, AppState>,
    pane_id: String,
    limit: Option<usize>,
) -> Result<cmux_protocol::GraphResult, String> {
    let repo = {
        let meta = state.meta.lock().unwrap();
        let m = meta
            .get(&pane_id)
            .ok_or_else(|| format!("no pane {pane_id}"))?;
        m.graph_repo.clone().ok_or("not a graph pane")?
    };
    let limit = limit.unwrap_or(cmux_core::graph::DEFAULT_LIMIT);
    tauri::async_runtime::spawn_blocking(move || {
        cmux_core::graph::load(std::path::Path::new(&repo), limit)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Shows a commit picked in the graph.
///
/// The graph keeps one diff pane and retargets it, because clicking through
/// history is how the graph is read and a pane per commit would bury the
/// graph itself within a dozen clicks. The remembered pane is used only
/// while it still exists and is still a diff pane — closing it means the
/// next click opens a fresh one.
#[tauri::command]
pub fn graph_show_commit(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: String,
    sha: String,
) -> Result<String, String> {
    let (repo, existing) = {
        let meta = state.meta.lock().unwrap();
        let m = meta
            .get(&pane_id)
            .ok_or_else(|| format!("no pane {pane_id}"))?;
        (
            m.graph_repo.clone().ok_or("not a graph pane")?,
            m.graph_diff_pane.clone(),
        )
    };
    cmux_core::diff::verify_spec(std::path::Path::new(&repo), &sha)?;

    let reusable = existing.filter(|id| {
        let meta = state.meta.lock().unwrap();
        meta.get(id).is_some_and(|m| m.diff_spec.is_some())
    });
    if let Some(diff_pane) = reusable {
        {
            let mut meta = state.meta.lock().unwrap();
            if let Some(entry) = meta.get_mut(&diff_pane) {
                entry.diff_spec = Some(sha);
            }
        }
        emit_workspace(&app);
        return Ok(diff_pane);
    }

    let diff_pane = open_diff(
        app.clone(),
        state.clone(),
        Some(pane_id.clone()),
        false,
        Some(sha),
        None,
        None,
    )?;
    state
        .meta
        .lock()
        .unwrap()
        .entry(pane_id)
        .or_default()
        .graph_diff_pane = Some(diff_pane.clone());
    emit_workspace(&app);
    Ok(diff_pane)
}

/// Starts a Claude Code agent, as the person starts one: here, or at the
/// `place` they chose in the palette's Where step (`start_places` offers
/// them; [`start_place`] resolves it). A host is never taken from the
/// page. A shell pane (a split of `pane_id` — the
/// usual way, so the agent works in the tab beside you — or a new tab)
/// with `claude` typed into it, carrying the role's model and prompt and
/// `task` as its first message. A shell rather than a command pane, as a
/// restored agent is: `/exit` leaves a prompt, and the session it records
/// resumes like any other.
// Off the main thread: a role that keeps a list of skills or plugins
// asks Claude Code for its inventory first, which takes a second.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn open_agent(
    app: AppHandle,
    state: State<'_, AppState>,
    role: Option<String>,
    task: Option<String>,
    pane_id: Option<String>,
    tab: bool,
    harness: Option<cmux_protocol::Harness>,
    place: Option<cmux_protocol::StartPlace>,
) -> Result<String, String> {
    let (remote, folder) = match start_place(&state, pane_id.as_deref(), place)? {
        Place::Local(folder) => (None, folder),
        Place::Remote(host, dir) => (Some((host, dir)), None),
    };
    open_agent_from(app, state, role, task, pane_id, tab, harness, None, "you".into(), remote, folder)
}

/// Where the person's start from `pane_id` runs: `place` resolved
/// ([`cmux_core::teams::resolve_place`]), here when none was chosen. The
/// pane's remote is read from that pane ([`remote_of_source`]) and a
/// saved computer from the app's config, both now.
pub(crate) fn start_place(
    state: &AppState,
    pane_id: Option<&str>,
    place: Option<cmux_protocol::StartPlace>,
) -> Result<Place, String> {
    let Some(place) = place else { return Ok(Place::Local(None)) };
    // As `start_places_from` says: from no pane, only here. From one that
    // is gone, nothing: the person chose from a pane that has closed.
    if !matches!(place, cmux_protocol::StartPlace::Local { .. }) {
        let Some(pane) = pane_id else { return Err(cmux_core::teams::STARTED_FROM_NO_PANE.into()) };
        if !state.meta.lock().unwrap().contains_key(pane) {
            return Err(PANE_GONE.into());
        }
    }
    cmux_core::teams::resolve_place(crate::settings::saved_config(), remote_of_source(state, pane_id), place)
}

/// Whether `role`, asked for from `source`, joins the team running in
/// `source`'s tab, as `team add` would make it: a role, split into a
/// team's tab rather than opened in a tab of its own. It then runs where
/// the team does, so the person is not asked where.
fn joins_team(state: &AppState, role: &str, source: &str, tab: bool) -> bool {
    !role.trim().is_empty() && !tab && crate::teams::team_here(state, Some(source)).is_ok()
}

/// Why nothing starts when the pane a start was chosen from has closed
/// meanwhile.
const PANE_GONE: &str = "the pane it was started from is gone: nothing was started";

/// The remote the pane `pane_id` is on, as an agent or a team the person
/// chose to start there from it runs: its host, in its directory there or
/// the home. That pane only, never the focused one in its place: if it
/// closed while the person chose, another pane may be on another host,
/// and nothing starts.
pub(crate) fn remote_of_source(state: &AppState, pane_id: Option<&str>) -> Result<(String, String), String> {
    let pane = pane_id.ok_or("started on a remote from no pane: nothing was started")?;
    let meta = state.meta.lock().unwrap();
    let m = meta.get(pane).ok_or(PANE_GONE)?;
    m.start_remote().ok_or_else(|| "the pane it was started from is on no remote: nothing was started".into())
}

/// Where what the person is starting from `pane_id` — a role, a plain
/// harness, or a team — could run besides this computer
/// ([`start_places_from`]).
#[tauri::command]
pub fn start_places(
    state: State<'_, AppState>,
    pane_id: Option<String>,
    role: Option<String>,
    harness: Option<cmux_protocol::Harness>,
    team: Option<String>,
) -> Result<cmux_protocol::StartPlaces, String> {
    start_places_from(&state, pane_id, role, harness, team)
}

/// Where what the person is starting from `pane_id` could run besides
/// this computer: every saved computer, and the remote that pane is on
/// unless a saved computer is that remote, which then comes first
/// ([`cmux_core::teams::start_places`]). The palette asks "This computer,
/// or …?" when there is any. When no remote can run it — Codex, a role or
/// team member a remote would refuse, a start from no pane — the places
/// are listed all the same, with why (`unavailable`), for the palette to
/// show and not offer; the start paths refuse them on their own. A role
/// that joins its tab's team gets no places at all: it runs where the
/// team does, so there is nothing to say. Nor on Windows, where agents on
/// a remote are not done and offering one would only fail after the
/// choice (`reach_remote`). A mirador.json that does not parse lists no
/// computers and says why, rather than blocking a start that does not
/// need the file; the pane's remote is then named by its host. The
/// person's `defaultCwd` comes with every answer, Windows included, for
/// Path to offer first on this computer when it is another folder than
/// `here` ([`cmux_core::teams::default_folder`]).
pub(crate) fn start_places_from(
    state: &AppState,
    pane_id: Option<String>,
    role: Option<String>,
    harness: Option<cmux_protocol::Harness>,
    team: Option<String>,
) -> Result<cmux_protocol::StartPlaces, String> {
    // Where it runs here unless another folder is picked, as the start
    // reads it: offered whatever else is.
    let here = crate::teams::cwd_of(state, pane_id.as_deref());
    // The person's own default, offered first: the active pane is often
    // unrelated to the work about to start.
    let default_dir = cmux_core::teams::default_folder(cmux_core::config::default_cwd(), here.as_deref());
    if cfg!(windows) {
        return Ok(cmux_protocol::StartPlaces { here, default_dir, ..Default::default() });
    }
    // The pane given, as the start will read it (`remote_of_source`):
    // never the focused one in its place.
    let source = pane_id.filter(|p| state.meta.lock().unwrap().contains_key(p));
    let role = role.filter(|r| !r.trim().is_empty());
    if let (Some(role), Some(source)) = (role.as_deref(), source.as_deref()) {
        if joins_team(state, role, source, false) {
            return Ok(cmux_protocol::StartPlaces { here, default_dir, ..Default::default() });
        }
    }
    let catalog = || cmux_core::roles::catalog(crate::teams::cwd_of(state, source.as_deref()).as_deref().map(std::path::Path::new));
    let unavailable = if source.is_none() {
        Some(cmux_core::teams::STARTED_FROM_NO_PANE.to_string())
    } else if let Some(team) = team {
        let catalog = catalog();
        match catalog.teams.iter().find(|t| t.name == team) {
            None => Some(format!("no team `{team}`")),
            Some(def) => def.problem.as_ref().map(|p| format!("team `{team}`: {p}")).or_else(|| def.remote.clone()),
        }
    } else if let Some(role) = role.as_deref() {
        cmux_core::roles::refuse_on_remote(&catalog(), role).err()
    } else {
        cmux_core::agents::refuse_plain_on_remote(cmux_core::agents::plain_harness(harness)?).err()
    };
    let pane_remote = source.and_then(|s| state.meta.lock().unwrap().get(&s).and_then(cmux_core::state::PaneMeta::start_remote));
    let places = cmux_core::teams::start_places(crate::settings::saved_config(), pane_remote, here, unavailable);
    Ok(cmux_protocol::StartPlaces { default_dir, ..places })
}

/// The directories on the remote `place` stands for that complete what
/// the person `typed` in the palette's Path step
/// ([`cmux_core::ssh::remote_dirs`]). The host is resolved here as a
/// start's is ([`start_place`]): a saved computer by its name, the pane's
/// remote from the pane, never one from the page.
#[tauri::command(async)]
pub fn remote_dirs(
    state: State<'_, AppState>,
    pane_id: Option<String>,
    place: cmux_protocol::StartPlace,
    typed: String,
) -> Result<Vec<String>, String> {
    let Place::Remote(host, dir) = start_place(&state, pane_id.as_deref(), Some(place))? else {
        return Err("a folder on this computer is picked in the system's dialog".into());
    };
    #[cfg(windows)]
    return {
        let _ = (host, dir, typed);
        Ok(Vec::new())
    };
    #[cfg(not(windows))]
    cmux_core::ssh::remote_dirs(&host, &dir, &typed)
}

/// [`open_agent`], its task logged as given by `from`: a person, from the
/// app; whoever ran `mira agent new`, from the socket. `harness` is for an
/// agent without a role: Claude Code, else Codex. `title` is the task's
/// card's, instead of one made from the task. `remote` runs it on that ssh
/// host instead, in that directory there ([`open_remote_agent`]); `folder`
/// in that folder on this computer instead of the source pane's directory,
/// with the roles it sees.
///
/// A role split into a team's tab joins the running team, as `team add`
/// would make it: an agent there that is not a member is in no `team
/// list` and was never told its teammates, so nobody could hand it work.
/// A plain Claude Code or Codex does not join, because a seat is a role.
/// A role with `remote` there is refused, for now: a member on a remote is
/// not something `team add` can make yet, and outside the team it would be
/// the agent nobody could hand work to.
#[allow(clippy::too_many_arguments)]
pub fn open_agent_from(
    app: AppHandle,
    state: State<'_, AppState>,
    role: Option<String>,
    task: Option<String>,
    pane_id: Option<String>,
    tab: bool,
    harness: Option<cmux_protocol::Harness>,
    title: Option<String>,
    from: String,
    remote: Option<(String, String)>,
    folder: Option<String>,
) -> Result<String, String> {
    if role.is_some() && harness.is_some() {
        return Err("a role names its own harness: give a role or a harness, not both".into());
    }
    let plain = cmux_core::agents::plain_harness(harness)?;
    // Started from `pane_id` when it is a pane, else from the focused one.
    let source = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    if let Some(role) = role.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        if joins_team(&state, role, &source, tab) {
            if folder.is_some() {
                return Err("a role in a team's tab works where the team does, not in another folder".into());
            }
            if remote.is_some() {
                return Err("a role on a remote in a team's tab is not done yet: start it in a tab of its own (--tab), or from another tab".into());
            }
            return crate::teams::team_add_from(app, state, role.to_string(), None, task, Some(source), title, from);
        }
    }
    // The agent works where it was asked from, whichever way it opens, or
    // in the folder asked for, and gets the roles that directory sees: its
    // repository's, then yours.
    let cwd = match folder {
        Some(_) if remote.is_some() => return Err("an agent on a remote works in its directory there, not in a folder here".into()),
        Some(folder) => Some(cmux_core::teams::start_folder(&folder)?),
        None => crate::teams::cwd_of(&state, Some(&source)),
    };
    if let Some((host, dir)) = remote {
        cmux_core::agents::refuse_plain_on_remote(plain)?;
        return open_remote_agent(app, state, &host, &dir, role.as_deref(), cwd.as_deref(), task, &source, tab, title, from);
    }
    let launch = prepare_launch(role.as_deref(), plain, None, cwd.as_deref(), &[], None, task.as_deref(), None)?;

    let new_pane = if tab {
        state.workspace.lock().unwrap().new_tab().1
    } else {
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&source, SplitDir::Row)
            .ok_or_else(|| format!("no pane {source}"))?
    };
    {
        let mut meta = state.meta.lock().unwrap();
        mark_launched(meta.entry(new_pane.clone()).or_default(), launch, cwd);
    }
    emit_workspace(&app);
    if let Some(task) = &task {
        crate::tasks::given(&app, cmux_protocol::TaskSource::AgentNew, from, &new_pane, task, None, title);
    }
    Ok(new_pane)
}

/// Starts Claude Code on `host`, in `dir` there — plain, or as `role`,
/// which comes from this computer's catalog (what `cwd` sees), as for an
/// agent here — in a pane split from `source` (or a tab). Its files are
/// sent there before any pane opens ([`send_remote_launch`]), once the
/// remote is reached ([`reach_remote`]): its `mira`, and this app's socket,
/// named to the agent as `MIRA_SOCKET`, with its pane as `MIRA_PANE`. The
/// agent runs there under a holder ([`start_remote_agent`]), and the pane
/// only attaches to it, over ssh, with that `mira attach`.
///
/// Mirador sees no process on the remote, so the agent counts as ready at
/// once (`handoff::readiness`) and its status comes from the hooks it is
/// given. Restored at the next launch, the pane comes back idle like any
/// SSH pane, and a keypress attaches again — to the agent still running
/// there; to its last screen and exit code, if it ended within its
/// holder's grace; or, its holder gone, to `mira attach` saying so — after
/// forwarding the socket again (`attach_pane_blocking`).
#[allow(clippy::too_many_arguments)]
fn open_remote_agent(
    app: AppHandle,
    state: State<'_, AppState>,
    host: &str,
    dir: &str,
    role: Option<&str>,
    cwd: Option<&str>,
    task: Option<String>,
    source: &str,
    tab: bool,
    title: Option<String>,
    from: String,
) -> Result<String, String> {
    if dir.trim().is_empty() {
        return Err("an agent on a remote needs both a host and a directory there".into());
    }
    let catalog = cmux_core::roles::catalog(cwd.map(std::path::Path::new));
    if let Some(name) = role.map(str::trim).filter(|r| !r.is_empty()) {
        cmux_core::roles::refuse_on_remote(&catalog, name)?;
    }
    let remote = reach_remote(host)?;
    let launch = prepare_launch(role, cmux_protocol::Harness::Claude, Some(&catalog), cwd, &[], None, task.as_deref(), None)?;
    // A split's source is looked for before the upload, so a gone one
    // leaves no files there that nothing starts; and again as the pane
    // opens, since it could close during the round trip.
    if !tab && !state.workspace.lock().unwrap().has_pane(source) {
        return Err(format!("no pane {source}"));
    }
    // Sent before its pane opens: an open pane not yet marked remote would
    // be shown, by any snapshot sent meanwhile, and run a shell here.
    let pane = cmux_core::state::Workspace::fresh_pane_ids(1).remove(0);
    let sent = send_remote_launch(&remote, &pane, dir, &launch, task.as_deref())?;
    {
        let mut ws = state.workspace.lock().unwrap();
        if tab {
            ws.new_tab_with(pane.clone());
        } else {
            ws.split_pane_as(source, SplitDir::Row, pane.clone()).ok_or_else(|| format!("no pane {source}"))?;
        }
    }
    start_remote_launched(&app, &state, &remote, &pane, sent)?;
    emit_workspace(&app);
    if let Some(task) = &task {
        crate::tasks::given(&app, cmux_protocol::TaskSource::AgentNew, from, &pane, task, None, title);
    }
    Ok(pane)
}

/// A remote computer, reached for agents: its home, where their files go;
/// the `mira` of this version there, which their hooks and prompts call;
/// and this app's socket forwarded there, which that `mira` reaches.
// Read and built only where remote agents are done (not Windows yet).
#[cfg_attr(windows, allow(dead_code))]
pub(crate) struct Remote {
    pub host: String,
    pub home: String,
    pub mira: String,
    pub socket: String,
}

/// Gets `host` ready for agents, once for all of them: a home they can be
/// started in, its `mira` (a remote without one is refused here, not in an
/// agent's first hook), and this app's socket forwarded.
pub(crate) fn reach_remote(host: &str) -> Result<Remote, String> {
    let host = host.trim();
    if host.is_empty() {
        return Err("an agent on a remote needs both a host and a directory there".into());
    }
    #[cfg(windows)]
    return Err("an agent on a remote is not done on Windows yet".into());
    #[cfg(not(windows))]
    Ok(Remote {
        home: cmux_core::ssh::remote_home(host)?,
        mira: cmux_core::ssh::ensure_mira(host, env!("CARGO_PKG_VERSION"))?,
        socket: cmux_core::ssh::forward_socket(host, &cmux_core::ipc::default_socket_path())?,
        host: host.to_string(),
    })
}

/// What an agent on a remote is started with: its run script there, the
/// command its pane runs there to attach to it, and its files there.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) struct RemoteLaunch {
    pub run: String,
    /// The directory it works in there: where a shell split from its pane
    /// starts.
    pub dir: String,
    pub command: String,
    pub role: Option<cmux_protocol::AgentRole>,
    pub settings: String,
    pub prompt: Option<String>,
}

/// Sends `pane`'s agent to `remote`: the role's prompt and settings
/// `launch` worked out here (`prepare_launch` wrote them), sent as
/// `<pane>.prompt.md` and `<pane>.settings.json` beside its run script,
/// `<pane>.sh` (`ssh::run_script`), which starts it in `dir` once
/// [`start_remote_agent`] runs it. Every agent
/// there, role or plain, has Mirador's hooks added to its settings,
/// calling the remote's `mira`: its status reaches this app whatever the
/// remote's own Claude Code settings hold. Not the status line: that is
/// the person's own.
pub(crate) fn send_remote_launch(remote: &Remote, pane: &str, dir: &str, launch: &Launch, task: Option<&str>) -> Result<RemoteLaunch, String> {
    let prompt = launch.prompt.as_deref().map(std::fs::read_to_string).transpose().map_err(|e| format!("could not read the role's prompt: {e}"))?;
    let mut settings: serde_json::Value = match launch.settings.as_deref() {
        Some(file) => std::fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or("could not read the role's settings")?,
        None => serde_json::json!({}),
    };
    let quote = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
    // The file names this computer's `mira`; the agent there calls the
    // remote's, by its path as the run script spells it.
    if launch.role.as_ref().and_then(|r| r.mira) != Some(false) {
        let theirs = cmux_core::role_limits::mira_rules(Some(std::path::Path::new(&remote.mira)), quote);
        cmux_core::role_limits::add_mira_rules(&mut settings, &theirs)?;
    }
    let hooks = settings.as_object_mut().ok_or("the role's settings are not an object")?.entry("hooks").or_insert(serde_json::json!({}));
    if let (Some(hooks), serde_json::Value::Object(ours)) =
        (hooks.as_object_mut(), cmux_core::claude_integration::hooks_for(std::path::Path::new(&remote.mira)))
    {
        for (event, matchers) in ours {
            if let Some(list) = hooks.entry(event).or_insert(serde_json::json!([])).as_array_mut() {
                list.extend(matchers.as_array().into_iter().flatten().cloned());
            }
        }
    }
    let base = format!("{}/.mirador/run/{pane}", remote.home);
    let (run, prompt_file, settings_file) = (format!("{base}.sh"), format!("{base}.prompt.md"), format!("{base}.settings.json"));
    let line = cmux_core::agents::launch_command(
        launch.role.as_ref(),
        cmux_protocol::Harness::Claude,
        prompt.as_deref(),
        prompt.as_ref().map(|_| std::path::Path::new(&prompt_file)),
        Some(std::path::Path::new(&settings_file)),
        task,
        None,
        None,
        None,
        quote,
    );
    #[cfg(windows)]
    return {
        let _ = (dir, line, run, settings);
        Err("an agent on a remote is not done on Windows yet".into())
    };
    #[cfg(not(windows))]
    {
        let host = &remote.host;
        if let Some(prompt) = &prompt {
            cmux_core::ssh::put_file(host, &prompt_file, prompt.as_bytes())?;
        }
        let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        cmux_core::ssh::put_file(host, &settings_file, text.as_bytes())?;
        cmux_core::ssh::put_file(host, &run, cmux_core::ssh::run_script(&run, pane, &remote.socket, dir, &line).as_bytes())?;
        let command = cmux_core::ssh::attach_line(&remote.mira, pane);
        Ok(RemoteLaunch { run, dir: dir.to_string(), command, role: launch.role.clone(), settings: settings_file, prompt: prompt.map(|_| prompt_file) })
    }
}

/// Starts the agent sent to `remote` for `pane` (its run script, `run`),
/// under a holder there: it outlives the pane's connection, and the pane
/// only attaches to it (`mira attach`). Only once the pane is marked
/// remote (`mark_remote_launched`) and in a tab: the agent's first hook,
/// which names its pane, comes at once, and is only believed for a remote
/// pane the app has (`server::resolve_pane`).
pub(crate) fn start_remote_agent(remote: &Remote, pane: &str, run: &str) -> Result<(), String> {
    #[cfg(windows)]
    return {
        let _ = (remote, pane, run);
        Err("an agent on a remote is not done on Windows yet".into())
    };
    #[cfg(not(windows))]
    cmux_core::ssh::start_held(&remote.host, &remote.mira, pane, run)
}

/// Marks `pane`, already in its tab, as running the agent `sent` to
/// `remote`, then starts it there. In that order: the agent's first hook,
/// which names its pane, comes at once, and is only believed for a remote
/// pane in a tab (`server::resolve_pane`). A pane whose agent does not
/// start goes as if never opened.
pub(crate) fn start_remote_launched(app: &AppHandle, state: &State<'_, AppState>, remote: &Remote, pane: &str, sent: RemoteLaunch) -> Result<(), String> {
    let run = sent.run.clone();
    mark_remote_launched(state.meta.lock().unwrap().entry(pane.to_string()).or_default(), remote, sent);
    if let Err(e) = start_remote_agent(remote, pane, &run) {
        let killed = state.workspace.lock().unwrap().close_pane(pane);
        kill_panes(app, state, &killed);
        return Err(e);
    }
    Ok(())
}

/// Marks a pane as running an agent on `remote`, as `mark_launched` does a
/// local one: nothing to type, attaching to its holder there instead, and
/// for a role, what the sidebar and `agent list` show (its files are the
/// remote's).
pub(crate) fn mark_remote_launched(entry: &mut cmux_core::state::PaneMeta, remote: &Remote, sent: RemoteLaunch) {
    entry.remote_host = Some(remote.host.clone());
    entry.remote_command = Some(sent.command);
    entry.remote_dir = Some(sent.dir);
    entry.agent_launched = true;
    entry.agent_started_at = Some(std::time::Instant::now());
    entry.agent_harness = Some(cmux_protocol::Harness::Claude);
    if let Some(role) = sent.role {
        entry.agent_model = role.model;
        entry.agent_effort = role.effort;
        entry.agent_role = Some(role.name);
        entry.agent_settings = Some(sent.settings);
        entry.agent_prompt = sent.prompt;
    }
}

/// An agent ready to be typed into a pane: the command line, and what to
/// remember about it on the pane.
pub(crate) struct Launch {
    pub input: String,
    /// What it runs: the role's harness, or the plain one.
    pub harness: cmux_protocol::Harness,
    pub role: Option<cmux_protocol::AgentRole>,
    pub settings: Option<String>,
    /// The role's prompt file: Claude Code's, or a Codex override.
    pub prompt: Option<String>,
    /// The `agent_session` it is started on, where Mirador picks the
    /// conversation's id: a Pi's or an OpenCode's (`agents::session_of`).
    pub session: Option<String>,
}

/// Works out how to start an agent in `cwd`: plain Claude Code, or `role`
/// (looked up in `catalog`, else in what `cwd` sees) with its prompt and
/// limits; without a role, `plain` (`agents::plain_harness`). `extra`
/// follows the role's prompt — a team member's own layers
/// (`teams::seat_layers`) — and `name` is the session's name instead of
/// the role's. `session` is a Pi's or an OpenCode's conversation to
/// continue, from a save; without one, either starts on a new id
/// (`agents::new_session`). Every file it
/// needs is written; nothing is opened, so a refusal changes nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_launch(
    role: Option<&str>,
    plain: cmux_protocol::Harness,
    catalog: Option<&cmux_protocol::RoleCatalog>,
    cwd: Option<&str>,
    extra: &[cmux_protocol::PromptLayer],
    name: Option<&str>,
    task: Option<&str>,
    session: Option<&str>,
) -> Result<Launch, String> {
    let (role, mut layers) = match role.map(str::trim).filter(|r| !r.is_empty()) {
        Some(role) => {
            let read;
            let catalog = match catalog {
                Some(c) => c,
                None => {
                    read = cmux_core::roles::catalog(cwd.map(std::path::Path::new));
                    &read
                }
            };
            let (role, layers) = cmux_core::roles::role_layers(catalog, role)?;
            (Some(role), layers)
        }
        None => (None, Vec::new()),
    };
    layers.extend_from_slice(extra);
    let prompt = cmux_core::roles::join_layers(&layers);
    // Every Claude Code, a role's or plain, gets a settings file: the `mira`
    // a team talks with, allowed unasked (`role_limits::mira_rules`), by
    // the path its prompt names it by (`teams::mira_for_prompt`); and for
    // a role, the MCP servers, plugins, skills and tools it may use. A list
    // of skills or plugins to keep needs every name there is, which only
    // Claude Code knows — asked in the directory the agent will work in,
    // on the PATH its shell would give it. Nothing starts if that fails:
    // an agent meant to be limited must not start with everything.
    let harness = role.as_ref().map_or(plain, |r| r.harness);
    // agy gets a role's prompt from our hook, and nowhere else.
    if role.is_some() && harness == cmux_protocol::Harness::Antigravity {
        cmux_core::antigravity_integration::ready_for_roles()?;
    }
    let settings_file = match harness {
        cmux_protocol::Harness::Claude => {
            let plain_role = cmux_protocol::AgentRole { name: "claude".into(), ..Default::default() };
            let r = role.as_ref().unwrap_or(&plain_role);
            let inventory = if cmux_core::role_limits::needs_inventory(r) {
                #[cfg(unix)]
                let path = cmux_core::pty::shell::interactive_path();
                #[cfg(not(unix))]
                let path: Option<&str> = None;
                Some(
                    cmux_core::role_limits::probe(cwd.map(std::path::Path::new), path)
                        .map_err(|e| format!("role `{}`: {e}", r.name))?,
                )
            } else {
                None
            };
            let mira = cmux_core::role_limits::mira_rules(mira_binary().as_deref(), cmux_core::pty::shell::quote_arg);
            let settings = cmux_core::role_limits::settings(r, inventory.as_ref(), &mira)
                .map_err(|e| format!("role `{}`: {e}", r.name))?;
            Some(
                cmux_core::roles::write_settings(&r.name, &settings)
                    .map_err(|e| format!("could not write the agent's settings: {e}"))?,
            )
        }
        _ => None,
    };
    // Claude Code, Pi, OpenCode and agy read a role's prompt from a file; Codex
    // too, through the shell, where the shell can
    // (`agents::codex_instructions`) — else inline: ConPTY has no line
    // discipline to cut a long line. Written once the role is known to
    // start, so a refused one leaves none.
    use cmux_protocol::Harness::{Antigravity, Claude, OpenCode, Pi};
    let prompt_file = match (&role, &prompt) {
        (Some(r), Some(p)) if matches!(r.harness, Claude | Pi | OpenCode | Antigravity) => {
            Some(cmux_core::roles::write_prompt(name.unwrap_or(&r.name), p))
        }
        (Some(r), Some(p)) if r.harness == cmux_protocol::Harness::Codex && cmux_core::pty::shell::takes_command_substitution() => {
            Some(cmux_core::roles::write_codex_prompt(name.unwrap_or(&r.name), p))
        }
        _ => None,
    }
    .transpose()
    .map_err(|e| format!("could not write the role's prompt: {e}"))?;
    // The session goes by the member's name; the pane keeps the role's, to
    // find it again on a restore.
    let named = role.clone().map(|r| cmux_protocol::AgentRole { name: name.unwrap_or(&r.name).to_string(), ..r });
    // Codex is allowed Mirador's socket on top of the profile it would run
    // on anyway.
    let socket = if harness == cmux_protocol::Harness::Codex { codex_socket(role.as_ref(), cwd) } else { None };
    // And told each turn's thread, which Windows has no other way to learn.
    let notify = if harness == cmux_protocol::Harness::Codex { codex_notify(role.as_ref()) } else { None };
    let resuming = session.is_some();
    let session = session.map(str::to_string).or_else(|| cmux_core::agents::new_session(harness));
    let input = cmux_core::agents::launch_command(
        named.as_ref(),
        plain,
        prompt.as_deref(),
        prompt_file.as_deref(),
        settings_file.as_deref(),
        task,
        socket.as_ref().map(|(base, socket)| (base.as_str(), socket.as_path())),
        notify.as_deref(),
        session.as_deref(),
        cmux_core::pty::shell::quote_arg,
    );
    // An Antigravity role's prompt, in the variable its hook reads, set as
    // the pane's shell sets one: a fresh start is refused where it cannot
    // be. Not for a resume from a save (`session` given by the caller),
    // whose conversation holds the prompt already
    // (`checkpoints::resume_command` builds on this line as it is).
    let input = if resuming {
        input
    } else {
        cmux_core::agents::with_launch_env(named.as_ref(), plain, prompt_file.as_deref(), input, cmux_core::pty::shell::env_for)?
    };
    Ok(Launch {
        input,
        harness,
        role,
        settings: settings_file.map(|f| f.to_string_lossy().into_owned()),
        prompt: prompt_file.map(|f| f.to_string_lossy().into_owned()),
        session: session.and_then(|id| cmux_core::agents::session_of(harness, &id)),
    })
}

/// The person's Codex `config.toml`, and the role's profile file beside it
/// (`<profile>.config.toml`), as text. No file is no config; a config that
/// cannot be read is None, not guessed at. A missing profile is Codex's
/// to report.
fn codex_config(role: Option<&cmux_protocol::AgentRole>) -> Option<(Option<String>, Option<String>)> {
    let home = cmux_core::codex_integration::codex_dir();
    let config = match home.as_ref().map(|h| std::fs::read_to_string(h.join("config.toml"))) {
        Some(Ok(text)) => Some(text),
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => return None,
        _ => None,
    };
    // Codex 0.164 keeps a profile in its own file beside config.toml.
    let profile = role.and_then(|r| r.profile.as_ref()).and_then(|p| {
        let file = home.as_ref()?.join(format!("{p}.config.toml"));
        std::fs::read_to_string(file).ok()
    });
    Some((config, profile))
}

/// The profile a Codex started in `cwd` with `role` runs on, and Mirador's
/// socket, for `agents::launch_command` to allow it on top — on Unix:
/// Windows has a named pipe, and no such sandbox. None adds nothing.
pub(crate) fn codex_socket(
    role: Option<&cmux_protocol::AgentRole>,
    cwd: Option<&str>,
) -> Option<(String, std::path::PathBuf)> {
    if cfg!(not(unix)) {
        return None;
    }
    let (config, profile) = codex_config(role)?;
    cmux_core::agents::codex_base_profile(config.as_deref(), cwd.map(std::path::Path::new), profile.as_deref())
        .map(|base| (base, cmux_core::ipc::default_socket_path()))
}

/// The `notify` a Codex started with `role` is given: the bundled `mira`,
/// then the person's own (`agents::codex_notify_argv`). None — the
/// person's notify left as it is — when their config cannot be read, or
/// this build has no `mira` beside it.
pub(crate) fn codex_notify(role: Option<&cmux_protocol::AgentRole>) -> Option<Vec<String>> {
    let (config, profile) = codex_config(role)?;
    let theirs = cmux_core::agents::codex_user_notify(config.as_deref(), profile.as_deref());
    Some(cmux_core::agents::codex_notify_argv(&mira_binary()?, theirs))
}

/// Marks `entry` as the pane `launch` starts in: typed into its shell once
/// it first prints, and an agent from now on.
pub(crate) fn mark_launched(entry: &mut cmux_core::state::PaneMeta, launch: Launch, cwd: Option<String>) {
    entry.cwd = cwd;
    entry.startup_input = Some(launch.input);
    entry.agent_launched = true;
    entry.agent_started_at = Some(std::time::Instant::now());
    // A Codex is a Codex agent from the start, not a Claude one until the
    // poller sees otherwise — and on Windows, which lists no processes, the
    // poller never would.
    if launch.harness != cmux_protocol::Harness::Claude {
        entry.agent_harness = Some(launch.harness);
    }
    // Known from the start for a Pi or an OpenCode, whose id Mirador
    // picked: what a restart resumes.
    if launch.session.is_some() {
        entry.agent_session = launch.session;
    }
    // A plain Claude Code's too: a restore passes it again, as a role's.
    entry.agent_settings = launch.settings;
    if let Some(role) = launch.role {
        entry.agent_model = role.model;
        entry.agent_effort = role.effort;
        entry.agent_role = Some(role.name);
        entry.agent_prompt = launch.prompt;
    }
}

/// The roles and ways of working `pane_id`'s directory sees (the focused
/// pane's when absent): its repository's `.mirador`, then the user's.
/// With `cwd`, the ones that folder sees instead.
#[tauri::command]
pub fn agent_roles(state: State<'_, AppState>, pane_id: Option<String>, cwd: Option<String>) -> cmux_protocol::RoleCatalog {
    let cwd = cwd.or_else(|| {
        let pane = pane_id.unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
        state
            .meta
            .lock()
            .unwrap()
            .get(&pane)
            .and_then(|m| m.cwd.clone())
            .or_else(cmux_core::config::default_cwd)
    });
    cmux_core::roles::catalog(cwd.as_deref().map(std::path::Path::new))
}

/// A folder the person picks in the system's dialog, opened at `start`
/// when given; `None` when they cancel. The dialog is started on the main
/// thread, as tauri-plugin-dialog did: rfd does its AppKit work when the
/// dialog is called, not when it is awaited. The main thread only starts
/// it — a sheet on the window — and the answer comes back over a channel
/// this command, on a thread of its own (`async`), waits on.
#[tauri::command(async)]
pub fn pick_folder(app: AppHandle, start: Option<String>) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let main = app.clone();
    app.run_on_main_thread(move || {
        let mut dialog = rfd::AsyncFileDialog::new();
        if let Some(start) = start.filter(|s| std::path::Path::new(s).is_dir()) {
            dialog = dialog.set_directory(start);
        }
        if let Some(window) = main.get_webview_window("main") {
            dialog = dialog.set_parent(&window);
        }
        let picked = dialog.pick_folder();
        tauri::async_runtime::spawn(async move {
            let folder = picked.await.map(|f| f.path().to_string_lossy().into_owned());
            let _ = tx.send(folder);
        });
    })
    .ok()?;
    rx.recv().ok().flatten()
}

/// Shows the tab of `pane_id` (the focused pane when absent) as its wall's
/// agents in the `mode` layout, turning the wall on if it is off.
pub fn show_wall_in(
    app: &AppHandle,
    state: &AppState,
    pane_id: Option<String>,
    mode: cmux_protocol::WallMode,
) -> Result<(), String> {
    let pane = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    if !state.workspace.lock().unwrap().show_wall_in(&pane, mode) {
        return Err(format!("no pane {pane}"));
    }
    emit_workspace(app);
    Ok(())
}

/// The layout of the wall of `pane_id`'s tab (the focused pane's when
/// absent).
pub fn wall_mode(state: &AppState, pane_id: Option<&str>) -> cmux_protocol::WallMode {
    let ws = state.workspace.lock().unwrap();
    let pane = pane_id.map(String::from).unwrap_or_else(|| ws.focused_pane());
    ws.tab_of_pane(&pane).map(|t| t.wall_mode).unwrap_or_default()
}

/// Shows the tab of `pane_id` (the focused pane when absent) as the wall
/// of its agents, or its splits again when it already is. The new state.
#[tauri::command]
pub fn toggle_agent_wall(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
) -> Result<bool, String> {
    let pane = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let on = state
        .workspace
        .lock()
        .unwrap()
        .toggle_wall(&pane)
        .ok_or_else(|| format!("no pane {pane}"))?;
    emit_workspace(&app);
    Ok(on)
}

/// Shows the tab of `pane_id` (the focused pane when absent) as its wall,
/// on the `view` side: its agents, or its task board.
#[tauri::command]
pub fn set_wall_view(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    view: cmux_protocol::WallView,
) -> Result<(), String> {
    let pane = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    if !state.workspace.lock().unwrap().show_wall(&pane, view) {
        return Err(format!("no pane {pane}"));
    }
    emit_workspace(&app);
    Ok(())
}

/// Lays the Agents side of the wall of `pane_id`'s tab (the focused pane's
/// when absent) out as `mode`, without turning the wall on.
#[tauri::command]
pub fn set_wall_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    mode: cmux_protocol::WallMode,
) -> Result<(), String> {
    let pane = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    if !state.workspace.lock().unwrap().set_wall_mode(&pane, mode) {
        return Err(format!("no pane {pane}"));
    }
    emit_workspace(&app);
    Ok(())
}

/// Lays the Tasks side of the wall of `pane_id`'s tab (the focused pane's
/// when absent) out as `layout`, without turning the wall on.
#[tauri::command]
pub fn set_task_layout(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    layout: cmux_protocol::TaskLayout,
) -> Result<(), String> {
    let pane = pane_id
        .filter(|id| state.meta.lock().unwrap().contains_key(id))
        .unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    if !state.workspace.lock().unwrap().set_task_layout(&pane, layout) {
        return Err(format!("no pane {pane}"));
    }
    emit_workspace(&app);
    Ok(())
}

/// Sets how many agents a page of the wall's Grid holds: 4, 6 or 9, in
/// mirador.json. The config watcher picks the file up like any edit, and
/// a new snapshot refills the pages.
#[tauri::command]
pub fn set_agents_per_tab(n: u8) -> Result<(), String> {
    cmux_core::config::set_agents_per_tab(n)
}

/// Opens a remote (SSH) pane: split of `pane_id` (or a new tab). Its PTY
/// runs `ssh -tt <host>`, so auth/agent/2FA behave exactly as in any
/// terminal; disconnect leaves the pane idle and a keypress reconnects.
/// With `dir`, its shell starts in that directory there (a saved
/// computer's), else in the home.
#[tauri::command]
pub fn open_ssh(
    app: AppHandle,
    state: State<'_, AppState>,
    pane_id: Option<String>,
    tab: bool,
    host: String,
    dir: Option<String>,
) -> Result<String, String> {
    if host.trim().is_empty() {
        return Err("ssh host required".into());
    }
    let new_pane = if tab {
        let (_, pane) = state.workspace.lock().unwrap().new_tab();
        pane
    } else {
        let target = pane_id.unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
        state
            .workspace
            .lock()
            .unwrap()
            .split_pane(&target, SplitDir::Row)
            .ok_or_else(|| format!("no pane {target}"))?
    };
    {
        let mut meta = state.meta.lock().unwrap();
        let entry = meta.entry(new_pane.clone()).or_default();
        entry.remote_host = Some(host.trim().to_string());
        entry.remote_dir = dir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
    }
    emit_workspace(&app);
    Ok(new_pane)
}

/// Host aliases from ~/.ssh/config, for the palette's SSH entries.
#[tauri::command]
pub fn ssh_hosts() -> Vec<String> {
    cmux_core::ssh::config_hosts()
}

/// Frontend reports a browser pane's rect; creates or repositions the
/// native child webview.
///
/// Async, so off the main thread: a sync command runs there, inside the
/// host webview's IPC handler, and on Windows WebView2 cannot create a
/// webview from in there (tauri-apps/wry#583). `add_child` waited forever
/// for a page that never came, and every IPC call queued behind it — the
/// board still panned, being the frontend's alone, but no button or
/// palette action reached Rust again.
#[tauri::command]
pub async fn set_browser_bounds(
    app: AppHandle,
    pane_id: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> Result<(), String> {
    crate::browser::ensure_webview(&app, &pane_id, x, y, w, h)
}

/// The pane's page as PNG bytes, for its card on the board to show while
/// the page itself is hidden. On a blocking thread: the capture waits on
/// the main thread, which takes the snapshot.
#[tauri::command]
pub async fn browser_screenshot(app: AppHandle, pane_id: String) -> Result<tauri::ipc::Response, String> {
    let png = tauri::async_runtime::spawn_blocking(move || crate::browser::screenshot(&app, &pane_id))
        .await
        .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(png))
}

#[tauri::command]
pub fn set_browser_visible(app: AppHandle, pane_id: String, visible: bool) {
    crate::browser::set_visible(&app, &pane_id, visible);
}

/// Async: off the main thread, which `browser::webview` may wait on.
#[tauri::command]
pub async fn browser_navigate(app: AppHandle, pane_id: String, url: String) -> Result<(), String> {
    // The URL bar does not wait for the page: the person watches it load.
    crate::browser::navigate(&app, &pane_id, &url).map(|_| ())
}

/// Async: off the main thread, which `browser::webview` may wait on.
#[tauri::command]
pub async fn browser_history(app: AppHandle, pane_id: String, action: String) -> Result<(), String> {
    crate::browser::history(&app, &pane_id, &action).map(|_| ())
}

/// Frontend persists a pane's serialized scrollback (30s tick / blur).
/// Async: up to 10k lines per pane go to disk, which must not happen on the
/// UI thread.
#[tauri::command]
pub async fn store_scrollback(pane_id: String, data: String) {
    if let Err(e) = cmux_core::session::save_scrollback(&pane_id, &data) {
        eprintln!("mirador: scrollback save failed for {pane_id}: {e}");
    }
}

/// Scrollback from the previous session, if any.
#[tauri::command]
pub async fn load_scrollback(
    state: State<'_, AppState>,
    pane_id: String,
) -> Result<Option<cmux_protocol::SavedScrollback>, ()> {
    // A pane reattaching to its holder gets the holder's replay, which is
    // newer than any saved scrollback; showing both would print the same
    // history twice.
    if state.held_at_launch.contains(&pane_id) {
        return Ok(None);
    }
    Ok(cmux_core::session::load_scrollback(&pane_id))
}

/// Async so keystrokes never queue behind the UI thread's other work
/// (output delivery, snapshot emits); the frontend keeps one call in flight
/// per pane, which preserves their order. Held back while a handoff is
/// typing a message into the pane (`handoff::Typing`).
#[tauri::command]
pub async fn write_pty(app: AppHandle, pane_id: String, data: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    if cmux_core::handoff::is_typing(&data) {
        state.typed_at.lock().unwrap().insert(pane_id.clone(), std::time::Instant::now());
    }
    let mut hold = state.key_hold.lock().unwrap();
    if hold.keep(&pane_id, data.as_bytes()) {
        return Ok(());
    }
    state.pty.write(&pane_id, data.as_bytes())
}

#[tauri::command]
pub fn resize_pty(
    state: State<'_, AppState>,
    pane_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.pty.resize(&pane_id, cols, rows)
}

/// Frontend acknowledges processed output bytes; resumes a reader paused at
/// the flow-control high watermark.
#[tauri::command]
pub async fn ack_pty(app: AppHandle, pane_id: String, bytes: u64) {
    app.state::<AppState>().pty.ack(&pane_id, bytes);
}

pub(crate) fn kill_panes(app: &AppHandle, state: &State<'_, AppState>, panes: &[String]) {
    let mut meta = state.meta.lock().unwrap();
    let mut agents = Vec::new();
    let mut remote = Vec::new();
    for pane in panes {
        let _ = state.pty.close(pane);
        let Some(m) = meta.remove(pane) else { continue };
        if m.is_agent() {
            agents.push(pane.clone());
        }
        remote.extend(remote_agent(pane, &m));
    }
    drop(meta);
    // Its pane gone, nothing would reach the agent there again.
    end_remote_agents(remote);
    for pane in agents {
        let end = cmux_protocol::TurnEnd::Exited;
        crate::tasks::record(app, cmux_protocol::TaskEventKind::TurnEnded { pane, end });
    }
    notify::forget_panes(state, panes);
    state.trail_files.lock().unwrap().retain(|pane, _| !panes.contains(pane));
    state.typed_at.lock().unwrap().retain(|pane, _| !panes.contains(pane));
    // Its threads end once they see it gone.
    state.telegram.lock().unwrap().retain(|pane, _| !panes.contains(pane));
    for pane in panes {
        crate::browser::destroy(app, pane);
        runs::forget_pane(state, pane);
        cmux_core::session::delete_scrollback(pane);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(role: Option<cmux_protocol::AgentRole>) -> Launch {
        Launch { input: "claude\n".into(), harness: cmux_protocol::Harness::Claude, role, settings: None, prompt: None, session: None }
    }

    #[test]
    fn a_launched_agent_shows_its_roles_model_and_effort() {
        let role = cmux_protocol::AgentRole {
            name: "planner".into(),
            model: Some("opus".into()),
            effort: Some("high".into()),
            ..Default::default()
        };
        let mut m = cmux_core::state::PaneMeta::default();
        mark_launched(&mut m, launch(Some(role)), None);
        assert_eq!(m.agent_model.as_deref(), Some("opus"));
        assert_eq!(m.agent_effort.as_deref(), Some("high"));

        // A role that sets no effort, and no role at all, show none.
        let mut m = cmux_core::state::PaneMeta::default();
        let plain = cmux_protocol::AgentRole { name: "dev".into(), ..Default::default() };
        mark_launched(&mut m, launch(Some(plain)), None);
        assert_eq!(m.agent_effort, None);
        let mut m = cmux_core::state::PaneMeta::default();
        mark_launched(&mut m, launch(None), None);
        assert_eq!(m.agent_effort, None);
    }
}
