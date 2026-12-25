//! Sidebar intelligence poller: per-pane cwd + git branch every tick (2s),
//! listening ports every other tick, PR status via `gh` every 30 ticks
//! (60s) or when a new (repo, branch) appears. Emits a fresh snapshot only
//! when something actually changed.

use std::collections::HashSet;
use std::time::Duration;

use cmux_protocol::PrStatus;
use tauri::Manager;

use crate::AppState;

pub fn spawn(handle: tauri::AppHandle) {
    std::thread::spawn(move || {
        let gh_available = which_gh();
        let mut tick: u64 = 0;
        let mut unread_screens = HashSet::new();
        let mut unfound_rollouts = HashSet::new();
        loop {
            std::thread::sleep(Duration::from_secs(2));
            tick += 1;
            let state = handle.state::<AppState>();
            let mut changed = false;

            let pids = state.pty.pids();

            // Remote panes hold an ssh client locally: its cwd/branch/ports
            // describe this machine, not the remote — skip them entirely.
            let remote_panes: Vec<String> = {
                let meta = state.meta.lock().unwrap();
                meta.iter()
                    .filter(|(_, m)| m.remote_host.is_some())
                    .map(|(id, _)| id.clone())
                    .collect()
            };
            let pids: Vec<(String, u32)> = pids
                .into_iter()
                .filter(|(pane, _)| !remote_panes.contains(pane))
                .collect();

            // cwd + branch every tick.
            for (pane, pid) in &pids {
                // A shell that reports OSC 7, or an agent that reported
                // where it started, is authoritative. Polling the OS would
                // fight it — on Windows the process working directory
                // never follows PowerShell's `cd`, so the poll would drag
                // the sidebar back to the launch directory between every
                // prompt.
                let (from_shell, known_cwd) = {
                    let meta = state.meta.lock().unwrap();
                    match meta.get(pane) {
                        Some(m) => (m.cwd_reported(), m.cwd.clone()),
                        None => (false, None),
                    }
                };
                // Syscalls stay outside the lock: this runs every 2s and
                // the UI takes the same mutex.
                let cwd = if from_shell {
                    known_cwd
                } else {
                    cmux_core::cwd::process_cwd(*pid).or(known_cwd)
                };
                let git = cwd
                    .as_deref()
                    .and_then(cmux_core::git::branch_for_cwd)
                    .map(|(root, branch)| (root.to_string_lossy().to_string(), branch));
                // A pane closed while the locks were released must not get
                // its meta back: nothing would ever remove it again, and the
                // PR refresh would go on running `gh` for its branch.
                // Workspace then meta, the order everything else takes them.
                let ws = state.workspace.lock().unwrap();
                let mut meta = state.meta.lock().unwrap();
                if !ws.has_pane(pane) {
                    continue;
                }
                if meta
                    .entry(pane.clone())
                    .or_default()
                    .observe_cwd(cwd, !from_shell, git)
                {
                    changed = true;
                }
            }

            // Agents: any pane whose terminal runs one — Claude Code, Codex,
            // OpenCode, … — counts as an agent pane while it does. Once a
            // pane's agent has been seen running and then is gone, it was
            // exited — forget it, or the next launch would type `claude
            // --resume` into a pane you had moved on from, and the wall
            // would keep a tile for a shell. Finding new agents waits for
            // every other tick; panes that already are agents are checked
            // on each. Windows lists no processes, so there only Claude's
            // hooks make agents, and nothing is ever seen or forgotten.
            let has_agents = {
                let meta = state.meta.lock().unwrap();
                pids.iter()
                    .any(|(pane, _)| meta.get(pane).is_some_and(|m| m.is_agent()))
            };
            if has_agents || tick.is_multiple_of(2) {
                let read_at = std::time::Instant::now();
                let procs = cmux_core::agents::process_table();
                let running = cmux_core::agents::panes_running_agents(&procs, &pids);
                let mut meta = state.meta.lock().unwrap();
                // What the task log learns on the way: agents gone, turns
                // ended. Logged once the lock is let go.
                let mut turns = Vec::new();
                for (pane, _) in &pids {
                    let Some(entry) = meta.get_mut(pane) else { continue };
                    // Started since the table was read, it is not in it:
                    // what is there is the one it replaced.
                    if entry.agent_started_at.is_some_and(|t| t > read_at) {
                        continue;
                    }
                    let was_agent = entry.is_agent();
                    let live = entry.agent_harness.filter(|_| entry.agent_live);
                    if entry.observe_agent(running.get(pane), cmux_core::agents::AUTO_RESUME) {
                        changed = true;
                    }
                    // Forgotten, or another agent in its place.
                    if was_agent && (!entry.is_agent() || live.is_some_and(|h| entry.agent_harness != Some(h))) {
                        turns.push(cmux_protocol::TaskEventKind::TurnEnded {
                            pane: pane.clone(),
                            end: cmux_protocol::TurnEnd::Exited,
                        });
                    }
                }
                // Claude Code's own record of each session — its name, and
                // busy or idle — read once per sessions directory, with the
                // lock released: the UI takes it too.
                let wanted: Vec<(String, std::path::PathBuf, Option<u32>, Option<String>)> = pids
                    .iter()
                    .filter_map(|(pane, _)| {
                        let m = meta.get(pane)?;
                        if m.harness() != Some(cmux_protocol::Harness::Claude) {
                            return None;
                        }
                        let dir = cmux_core::agents::sessions_dir(m.agent_transcript.as_deref())?;
                        Some((pane.clone(), dir, m.agent_pid, m.agent_session.clone()))
                    })
                    .collect();
                drop(meta);
                let mut by_dir: std::collections::HashMap<
                    std::path::PathBuf,
                    Vec<cmux_core::agents::ClaudeSession>,
                > = std::collections::HashMap::new();
                for (_, dir, _, _) in &wanted {
                    if !by_dir.contains_key(dir) {
                        by_dir.insert(dir.clone(), cmux_core::agents::claude_sessions(dir));
                    }
                }
                let mut meta = state.meta.lock().unwrap();
                for (pane, dir, pid, session) in &wanted {
                    let found = cmux_core::agents::find_claude_session(
                        &by_dir[dir],
                        *pid,
                        session.as_deref(),
                        running.get(pane).map(|r| r.args.as_str()),
                    );
                    let Some(m) = meta.get_mut(pane) else { continue };
                    let before = m.status();
                    if m.apply_claude_session(found) {
                        changed = true;
                    }
                    // Its hooks' status, when it has one, wins: this only
                    // tells a turn of an agent without them.
                    turns.extend(cmux_core::tasks::status_event(pane, before, m.status()));
                }
                drop(meta);
                let (ends, followed) = codex_turn_ends(&handle, &state, &mut unfound_rollouts);
                turns.extend(ends);
                codex_screens(&handle, &state, &followed, &mut unread_screens);
                for turn in turns {
                    crate::tasks::record(&handle, turn);
                }
            }

            if refresh_background_shells(&state) {
                changed = true;
            }

            // Ports every other tick (~4s).
            if tick.is_multiple_of(2) {
                let ports = cmux_core::ports::ports_for_panes(&pids);
                let ws = state.workspace.lock().unwrap();
                let mut meta = state.meta.lock().unwrap();
                for (pane, _) in &pids {
                    // As above: a closed pane stays closed.
                    if !ws.has_pane(pane) {
                        continue;
                    }
                    let entry = meta.entry(pane.clone()).or_default();
                    let new_ports = ports.get(pane).cloned().unwrap_or_default();
                    if entry.ports != new_ports {
                        entry.ports = new_ports;
                        changed = true;
                    }
                }
            }

            // PR status every 30 ticks (60s), or immediately for new branches.
            if gh_available {
                let targets: Vec<(String, String)> = {
                    let meta = state.meta.lock().unwrap();
                    let mut t: Vec<(String, String)> = meta
                        .values()
                        .filter_map(|m| Some((m.repo_root.clone()?, m.branch.clone()?)))
                        .collect();
                    t.sort();
                    t.dedup();
                    t
                };
                // The periodic refresh spawns `gh` per (repo, branch); in the
                // background nobody is looking at the badges, so only new
                // branches are fetched until the window has focus again.
                let focused = state
                    .window_focused
                    .load(std::sync::atomic::Ordering::Relaxed);
                let refresh_all = focused && tick.is_multiple_of(30);
                for (root, branch) in targets {
                    let known = state
                        .pr_cache
                        .lock()
                        .unwrap()
                        .contains_key(&(root.clone(), branch.clone()));
                    if refresh_all || !known {
                        let status = fetch_pr(&root, &branch);
                        let mut cache = state.pr_cache.lock().unwrap();
                        let key = (root.clone(), branch.clone());
                        if cache.get(&key) != Some(&status) {
                            cache.insert(key, status);
                            changed = true;
                        }
                    }
                }
            }

            if changed {
                crate::commands::emit_workspace(&handle);
            }
        }
    });
}

fn which_gh() -> bool {
    cmux_core::proc::command("gh")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// `gh pr view <branch>` in the repo root. None = no PR / error — both fine.
fn fetch_pr(repo_root: &str, branch: &str) -> Option<PrStatus> {
    let output = cmux_core::proc::command("gh")
        .args([
            "pr",
            "view",
            branch,
            "--json",
            "number,state,url,statusCheckRollup",
        ])
        .current_dir(repo_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let rollup = json["statusCheckRollup"].as_array();
    let checks = match rollup {
        None => "none",
        Some(items) if items.is_empty() => "none",
        Some(items) => {
            let conclusions: Vec<&str> = items
                .iter()
                .map(|c| {
                    c["conclusion"]
                        .as_str()
                        .or_else(|| c["state"].as_str())
                        .unwrap_or("")
                })
                .collect();
            if conclusions
                .iter()
                .any(|c| matches!(*c, "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT"))
            {
                "fail"
            } else if conclusions
                .iter()
                .any(|c| matches!(*c, "" | "PENDING" | "IN_PROGRESS" | "QUEUED" | "EXPECTED"))
            {
                "pending"
            } else {
                "pass"
            }
        }
    };
    Some(PrStatus {
        number: json["number"].as_u64()?,
        state: json["state"].as_str().unwrap_or("OPEN").to_string(),
        url: json["url"].as_str().unwrap_or("").to_string(),
        checks: checks.to_string(),
    })
}

/// Reads again which shells the agents at work, or waiting on some, have
/// running in the background, and says whether any list changed. A turn's
/// end lists them (`server`), but one that starts or ends mid-turn is said
/// by no hook the app acts on, and one the person stops while the agent is
/// idle (`x` in Claude Code's `/tasks`) starts no turn and fires no hook:
/// only the transcript says it. A plain idle agent is left out: its turn's
/// end just found none. Not only for agents the process table shows:
/// Windows lists none.
fn refresh_background_shells(state: &AppState) -> bool {
    use cmux_protocol::AgentStatus::{Background, NeedsYou, Working};
    let agents: Vec<_> = state
        .meta
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, m)| matches!(m.status(), Some(Working | NeedsYou | Background)))
        .filter_map(|(pane, m)| {
            Some((pane.clone(), m.agent_transcript.clone()?, m.agent_session_started_ms, m.agent_background.clone()))
        })
        .collect();
    let mut changed = false;
    for (pane, transcript, started_ms, seen) in agents {
        // The meta lock is not held while the file is read. One that
        // cannot be read says nothing.
        let read = state.trails.lock().unwrap().read(&transcript).map(|t| t.background().to_vec());
        let Some(running) = read else { continue };
        let running = cmux_core::trail::since_start(running, started_ms);
        if let Some(m) = state.meta.lock().unwrap().get_mut(&pane) {
            changed |= m.refresh_background(&seen, running);
        }
    }
    changed
}

/// The turns live Codex agents ended since the last tick. Codex has no
/// hooks; it writes a turn's end only to its rollout, so each live Codex
/// pane's is followed: the first from where it was when first seen — what
/// it held before is history, not logged again — and a newer session
/// after it (`/new`) from its start (`follow_from_start`). The rollout is
/// the one the trail reads, found under the same rule (`lsof` only when it
/// may have changed).
///
/// Its thread is recorded on the way (`agent_session`, `codex:<id>`): what
/// a restart resumes when the pane's Codex is gone by then. And a turn's
/// start is matched to the message handed to it with `codex queue`
/// (`handoff::turn_started`), which is delivered then, and its end to
/// finish it (`handoff::turn_ended`); one handed to a Codex no longer
/// running is dropped.
///
/// A pane whose rollout is not found is told once, until it is
/// (`unfound`), so a failed test's app log says which way it went.
///
/// Returns the turns ended, and the panes whose rollout says whether they
/// work: not one with a turn found open and no line of it since
/// (`RolloutTail::open_turn_unconfirmed`), which the screen decides.
fn codex_turn_ends(
    app: &tauri::AppHandle,
    state: &AppState,
    unfound: &mut HashSet<String>,
) -> (Vec<cmux_protocol::TaskEventKind>, Vec<String>) {
    // Windows lists no processes, so there no Codex is ever seen live:
    // a Codex pane whose terminal runs is taken for a live one.
    let mut codex: Vec<String> = state
        .meta
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, m)| (m.agent_live || cfg!(not(unix))) && m.harness() == Some(cmux_protocol::Harness::Codex))
        .map(|(pane, _)| pane.clone())
        .collect();
    codex.retain(|pane| cfg!(unix) || state.pty.is_running(pane));
    let mut ends = Vec::new();
    let mut followed = Vec::new();
    let mut changed = false;
    for pane in &codex {
        let known = match crate::commands::trail_file(state, pane) {
            Ok(crate::commands::TrailFile::Codex(known)) => {
                unfound.remove(pane);
                known
            }
            Ok(crate::commands::TrailFile::Claude(_)) => continue,
            Err(e) => {
                if unfound.insert(pane.clone()) {
                    eprintln!("mirador: no rollout for {pane}'s Codex: {e}");
                }
                continue;
            }
        };
        if let Some(record) = cmux_core::agents::codex_record(&known.path) {
            let mut meta = state.meta.lock().unwrap();
            // Still that pane's Codex: the file was found with the lock let go.
            let m = meta.get_mut(pane).filter(|m| m.harness() == Some(cmux_protocol::Harness::Codex));
            if let Some(m) = m.filter(|m| m.agent_session.as_ref() != Some(&record)) {
                m.agent_session = Some(record);
                state.session_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        use cmux_core::codex_trail::{follow_from_start, RolloutEvent, RolloutTail};
        // An open turn written since this Codex began is its own, running.
        let since = state.meta.lock().unwrap().get(pane).and_then(|m| m.agent_began_at);
        let mut tails = state.codex_tails.lock().unwrap();
        let before = tails.get(pane).map(|t| t.path.clone());
        if before.as_ref() != Some(&known.path) {
            let tail = if follow_from_start(before.as_deref(), &known.path) {
                RolloutTail::from_start(known.path)
            } else {
                RolloutTail::at_end(known.path).running_if_written_since(since)
            };
            // Which way a pane's status goes is decided here, unseen
            // otherwise: the rollout's, or its screen's until an open turn
            // it cannot tell running goes on. Told once for each rollout,
            // for a failed test's app log.
            eprintln!(
                "mirador: following {pane}'s Codex rollout {}: a turn open, not known running: {}",
                tail.path.display(),
                tail.open_turn_unconfirmed()
            );
            tails.insert(pane.clone(), tail);
        }
        let tail = tails.get_mut(pane).expect("followed above");
        let events = tail.events();
        // A turn found open says nothing until its end, so the screen
        // decides meanwhile, as for a pane with no rollout.
        if !tail.open_turn_unconfirmed() {
            followed.push(pane.clone());
        }
        drop(tails);
        for event in events {
            // Its status, which nothing else of Codex says is Working. No
            // task event for it: the end is recorded below, once.
            let working = !matches!(event, RolloutEvent::Ended { .. });
            if let Some(m) = state.meta.lock().unwrap().get_mut(pane) {
                changed |= m.apply_codex_turn(working, crate::runs::now_ms());
            }
            match event {
                RolloutEvent::Started { prompt, turn } => crate::handoff::turn_started(app, pane, &prompt, turn.as_deref()),
                RolloutEvent::Running { .. } => {}
                RolloutEvent::Ended { end, turn } => {
                    crate::handoff::turn_ended(app, pane, turn.as_deref(), None, crate::runs::now_ms());
                    ends.push(cmux_protocol::TaskEventKind::TurnEnded { pane: pane.clone(), end });
                }
            }
        }
    }
    state.codex_tails.lock().unwrap().retain(|pane, _| codex.contains(pane));
    crate::handoff::drop_handed(app);
    if changed {
        crate::commands::request_workspace_emit(app);
    }
    (ends, followed)
}

/// How long the poller waits for one Codex pane's screen: a webview round
/// trip, a few milliseconds when the page is well, kept short so a stuck
/// pane does not hold the tick for every other. Not shorter: a runner
/// busy with the local model's prompt may answer slowly, and a read that
/// misses tells no status at all.
const CODEX_SCREEN_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// The status of each Codex pane whose rollout does not say it — none
/// found yet (on Windows, before its first notify names its thread), a
/// lookup that failed, or a turn found open that has written nothing since
/// — read from its screen (`PaneMeta::apply_codex_screen`):
/// its notify tells only a turn's end. No task event: as with the
/// rollout's, the notify's end is not logged for a Codex, so none is
/// doubled. The first read that fails ends the pass: a page that missed
/// one will miss the rest, so a stuck page costs one wait a tick. A
/// pane's failed read is told once, until one succeeds (`unread`).
fn codex_screens(app: &tauri::AppHandle, state: &AppState, followed: &[String], unread: &mut HashSet<String>) {
    let panes: Vec<String> = state
        .meta
        .lock()
        .unwrap()
        .iter()
        .filter(|(pane, m)| m.harness() == Some(cmux_protocol::Harness::Codex) && !followed.contains(pane))
        .map(|(pane, _)| pane.clone())
        .collect();
    let mut changed = false;
    for pane in panes.iter().filter(|pane| state.pty.is_running(pane)) {
        let asked = std::time::Instant::now();
        let screen = match crate::server::read_screen(app, pane, None, CODEX_SCREEN_WAIT) {
            Ok(screen) => {
                unread.remove(pane);
                screen
            }
            Err(e) => {
                if unread.insert(pane.clone()) {
                    eprintln!("mirador: no status from {pane}'s Codex screen: {e} after {:?}", asked.elapsed());
                }
                break;
            }
        };
        let mut meta = state.meta.lock().unwrap();
        // Still a Codex: the screen was read with the lock let go.
        if let Some(m) = meta.get_mut(pane).filter(|m| m.harness() == Some(cmux_protocol::Harness::Codex)) {
            changed |= m.apply_codex_screen(&screen, crate::runs::now_ms());
        }
    }
    if changed {
        crate::commands::request_workspace_emit(app);
    }
}
