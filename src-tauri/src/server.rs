//! Automation socket server: newline-delimited JSON over a Unix domain
//! socket (macOS/Linux) or a named pipe (Windows). Every verb goes through
//! the same code paths as the UI commands, so the CLI and the UI can never
//! diverge in behavior.

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use cmux_core::transport::{self, Stream};
use cmux_protocol::{Direction, Request, RequestEnvelope, ResponseEnvelope, WallView};

use crate::{notify, AppState};

pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        let path = cmux_core::ipc::default_socket_path();

        // Another Mirador owning automation is an ordinary situation (a
        // dev build beside the installed app), not a failure — say so
        // plainly instead of leaking an errno. Binding still refuses to
        // steal the endpoint if one appears in between.
        if transport::is_live(&path) {
            eprintln!("mirador: automation socket already served by another instance");
            return;
        }

        let listener = match transport::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("mirador: automation socket unavailable: {e}");
                return;
            }
        };
        if let Err(e) = cmux_core::ipc::write_discovery(&path) {
            eprintln!("mirador: could not write socket discovery file: {e}");
        }

        loop {
            let Ok(stream) = listener.accept() else {
                // A listener that can no longer produce connections would
                // otherwise spin this thread at 100% CPU.
                std::thread::sleep(Duration::from_millis(200));
                continue;
            };
            let app = app.clone();
            std::thread::spawn(move || serve_connection(app, stream));
        }
    });
}

/// One client, one request stream. The reader owns the connection and
/// lends it back for each response — a duplex stream can't be split.
fn serve_connection(app: AppHandle, stream: Box<dyn Stream>) {
    let mut reader = BufReader::new(stream);

    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<RequestEnvelope>(&line) {
            Ok(envelope) => {
                let id = envelope.id;
                match dispatch(&app, envelope.req) {
                    Ok(data) => ResponseEnvelope {
                        id,
                        ok: true,
                        data: Some(data),
                        error: None,
                    },
                    Err(error) => ResponseEnvelope {
                        id,
                        ok: false,
                        data: None,
                        error: Some(error),
                    },
                }
            }
            Err(e) => ResponseEnvelope {
                id: None,
                ok: false,
                data: None,
                error: Some(format!("bad request: {e}")),
            },
        };
        let Ok(mut bytes) = serde_json::to_vec(&response) else {
            break;
        };
        bytes.push(b'\n');
        let stream = reader.get_mut();
        if stream.write_all(&bytes).is_err() || stream.flush().is_err() {
            break;
        }
    }
}

/// Who a request from `pane_id` comes from, for the task log: the agent
/// there, or else a person.
fn sender(state: &AppState, pane_id: Option<&str>) -> String {
    pane_id.and_then(|p| crate::handoff::sender(state, p)).unwrap_or_else(|| "you".into())
}

/// Where `agent new` and `team start` run: on `host` in `dir`, on the
/// saved computer `on` names (in `dir` if given, else its own), or here.
/// The app's own config names the computers, read now: a `mira` on a
/// remote has no mirador.json.
fn remote_of(host: Option<String>, dir: Option<String>, on: Option<String>) -> Result<Option<(String, String)>, String> {
    match (host, dir, on) {
        (None, None, None) => Ok(None),
        (Some(host), Some(dir), None) => Ok(Some((host, dir))),
        (None, dir, Some(on)) => cmux_core::config::computer_at(&crate::settings::saved_config()?, &on, dir.as_deref()).map(Some),
        (Some(_), _, Some(_)) => Err("a saved computer stands for a host: give --on or --host, not both".into()),
        _ => Err("a host and a directory there go together: give both, or neither".into()),
    }
}

/// The tab a tab-wide request is about: `tab_id`, else the tab holding
/// `pane_id` (the pane `mira` ran in), else the active tab.
fn layout_tab(state: &AppState, tab_id: Option<String>, pane_id: Option<String>) -> Result<String, String> {
    let ws = state.workspace.lock().unwrap();
    match (tab_id, pane_id) {
        (Some(tab), _) => ws.tabs.iter().any(|t| t.id == tab).then_some(tab.clone()).ok_or(format!("no tab {tab}")),
        (None, Some(pane)) => ws.tab_of_pane(&pane).map(|t| t.id.clone()).ok_or(format!("no pane {pane}")),
        (None, None) => Ok(ws.tabs[ws.active].id.clone()),
    }
}

fn focused_pane(state: &AppState) -> String {
    state.workspace.lock().unwrap().focused_pane()
}

/// The pane whose trail is asked for: the agent `name` as `agent send`
/// finds it from `pane_id`'s tab, else `pane_id`, else the focused pane.
fn trail_pane(state: &AppState, name: Option<String>, pane_id: Option<String>) -> Result<String, String> {
    match name {
        Some(name) => crate::handoff::find(state, &name, pane_id),
        None => Ok(pane_id.unwrap_or_else(|| focused_pane(state))),
    }
}

fn dispatch(app: &AppHandle, req: Request) -> Result<Value, String> {
    let state = app.state::<AppState>();
    match req {
        Request::ListTabs => {
            let snapshot = crate::commands::workspace_snapshot(app.state());
            serde_json::to_value(snapshot).map_err(|e| e.to_string())
        }
        Request::NewTab { command } => {
            let result = crate::commands::new_tab(app.clone(), app.state(), command);
            serde_json::to_value(result).map_err(|e| e.to_string())
        }
        Request::SplitPane {
            pane_id,
            dir,
            command,
        } => {
            let pane = pane_id.unwrap_or_else(|| focused_pane(&state));
            let new_pane =
                crate::commands::split_pane(app.clone(), app.state(), pane, dir, command)?;
            Ok(json!({ "paneId": new_pane }))
        }
        Request::ClosePane { pane_id } => {
            crate::commands::close_pane(app.clone(), app.state(), pane_id);
            Ok(Value::Null)
        }
        Request::CloseTab { tab_id } => {
            crate::commands::close_tab(app.clone(), app.state(), tab_id);
            Ok(Value::Null)
        }
        Request::FocusPane { pane_id } => {
            crate::commands::focus_pane(app.clone(), app.state(), pane_id.clone());
            // Asked for from outside, so on the board its card is brought
            // into view even when it already had the focus — the snapshot
            // alone says only that the focus changed, if it did.
            let _ = app.emit("focus-requested", pane_id);
            Ok(Value::Null)
        }
        Request::ZoomPane { pane_id, zoom } => {
            let pane = pane_id.unwrap_or_else(|| focused_pane(&state));
            let zoomed =
                crate::commands::zoom_pane(app.clone(), app.state(), pane.clone(), zoom)?;
            Ok(json!({ "paneId": pane, "zoomed": zoomed }))
        }
        Request::SwapPane { pane_id, direction } => {
            let pane = pane_id.unwrap_or_else(|| focused_pane(&state));
            if state.workspace.lock().unwrap().tab_of_pane(&pane).is_none() {
                return Err(format!("no pane {pane}"));
            }
            if !crate::commands::swap_pane(app.clone(), app.state(), pane.clone(), direction) {
                let side = match direction {
                    Direction::Left => "on its left",
                    Direction::Right => "on its right",
                    Direction::Up => "above it",
                    Direction::Down => "below it",
                };
                return Err(format!("{pane} has no pane {side} to swap with"));
            }
            Ok(Value::Null)
        }
        Request::MovePane { pane_id, target, side } => {
            let pane = pane_id.unwrap_or_else(|| focused_pane(&state));
            {
                let ws = state.workspace.lock().unwrap();
                let Some(tab) = ws.tab_of_pane(&pane) else {
                    return Err(format!("no pane {pane}"));
                };
                if !cmux_core::layout::contains(&tab.root, &target) {
                    return Err(match ws.tab_of_pane(&target) {
                        Some(_) => format!("{target} is in another tab than {pane}"),
                        None => format!("no pane {target}"),
                    });
                }
            }
            if pane == target {
                return Err(format!("{pane} cannot move onto itself"));
            }
            if !crate::commands::move_pane(app.clone(), app.state(), pane.clone(), target.clone(), side) {
                return Err(format!("{pane} is already there"));
            }
            Ok(Value::Null)
        }
        Request::MoveTab { tab_id, pane_id, to } => {
            let tab = layout_tab(&state, tab_id, pane_id)?;
            if !crate::commands::move_tab(app.clone(), app.state(), tab.clone(), to) {
                return Err(format!("tab {tab} is already in that place"));
            }
            Ok(Value::Null)
        }
        Request::RotatePanes { tab_id, pane_id, back } => {
            let tab = layout_tab(&state, tab_id, pane_id)?;
            if !crate::commands::rotate_panes(app.clone(), app.state(), tab.clone(), !back) {
                return Err(format!("tab {tab} has one pane: there is nothing to rotate"));
            }
            Ok(Value::Null)
        }
        Request::EqualizePanes { tab_id, pane_id } => {
            let tab = layout_tab(&state, tab_id, pane_id)?;
            if !crate::commands::equalize_panes(app.clone(), app.state(), tab.clone()) {
                return Err(format!("the panes of tab {tab} are already even"));
            }
            Ok(Value::Null)
        }
        Request::ApplyLayout { tab_id, pane_id, preset } => {
            let tab = layout_tab(&state, tab_id, pane_id)?;
            if !crate::commands::apply_layout(app.clone(), app.state(), tab.clone(), preset) {
                let name = serde_json::to_value(preset).map_err(|e| e.to_string())?;
                return Err(format!("tab {tab} is already laid out {}", name.as_str().unwrap_or_default()));
            }
            Ok(Value::Null)
        }
        Request::View { view } => {
            if let Some(view) = view {
                crate::commands::set_view(app.clone(), app.state(), view);
            }
            let view = state.workspace.lock().unwrap().view;
            Ok(json!({ "view": view }))
        }
        Request::SetCamera { x, y, zoom, width, height } => {
            crate::commands::set_camera(app.state(), x, y, zoom, width, height, None)?;
            // The board saves where it looks a moment after it moves, and
            // that save would land over this one. Told, it shows this
            // camera and drops the save; one it sent before it was told
            // carries the count from before and is dropped here. Not done
            // for the board's own set_camera: the echo would cancel its
            // next move.
            let (camera, sets) = {
                let ws = state.workspace.lock().unwrap();
                (ws.camera, ws.camera_sets)
            };
            let _ = app.emit("camera-set", json!({ "camera": camera, "sets": sets }));
            Ok(Value::Null)
        }
        Request::SetCardRect { pane_id, x, y, w, h } => {
            let placed = crate::commands::set_card_rect(app.clone(), app.state(), pane_id, x, y, w, h)?;
            serde_json::to_value(placed).map_err(|e| e.to_string())
        }
        Request::SetFramePosition { tab_id, x, y } => {
            let placed = crate::commands::set_frame_position(app.clone(), app.state(), tab_id, x, y)?;
            serde_json::to_value(placed).map_err(|e| e.to_string())
        }
        Request::SendInput { pane_id, data } => {
            let pane = pane_id.unwrap_or_else(|| focused_pane(&state));
            state.pty.write(&pane, data.as_bytes())?;
            // Deliberate typing into the pane, as the person's keys are.
            if cmux_core::handoff::is_typing(&data) {
                state.typed_at.lock().unwrap().insert(pane, std::time::Instant::now());
            }
            Ok(Value::Null)
        }
        Request::SendFile { pane_id, paths } => {
            let pane = pane_id.unwrap_or_else(|| focused_pane(&state));
            let sent = crate::send_files::files(&state, &pane, paths)?;
            // Typing into the pane, as `SendInput` is.
            state.typed_at.lock().unwrap().insert(pane.clone(), std::time::Instant::now());
            // Typed by the pane's terminal, as a drop is: xterm brackets
            // the paste only when the program asked for that.
            app.emit("paste-into-pane", json!({ "paneId": pane, "text": sent.text })).map_err(|e| e.to_string())?;
            Ok(json!({ "paneId": pane, "paths": sent.paths }))
        }
        Request::ReadScreen { pane_id, lines } => {
            let pane = pane_id.unwrap_or_else(|| focused_pane(&state));
            let read = read_screen_at(app, &pane, lines, Duration::from_secs(5))?;
            Ok(json!({ "paneId": pane, "text": read.text, "cursor": read.cursor }))
        }
        Request::Notify {
            pane_id,
            tty,
            title,
            body,
            job,
            kind,
        } => {
            let pane =
                resolve_pane(&state, pane_id, tty, job).unwrap_or_else(|| focused_pane(&state));
            notify::handle_notification(app, &pane, title, body, kind);
            Ok(json!({ "paneId": pane }))
        }
        Request::Quit { end_sessions } => {
            // Answer first: once the app exits, nobody is left to reply.
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if end_sessions {
                    tauri::async_runtime::block_on(crate::commands::quit_ending_sessions(app));
                } else {
                    app.exit(0);
                }
            });
            Ok(Value::Null)
        }
        Request::AgentSession {
            pane_id,
            tty,
            agent,
            session_id,
            job,
            event,
            source,
            notification_type,
            message,
            transcript_path,
            model,
            context_tokens,
            context_window,
            config_dir,
            reason,
            input_messages,
            turn_id,
            cwd,
        } => {
            use cmux_core::agents::{hook_fits, hook_harness, hook_record};
            let harness = hook_harness(&agent).ok_or_else(|| format!("unknown agent `{agent}`"))?;
            let record = match session_id.as_deref() {
                Some(id) => Some(hook_record(harness, id, job.as_deref()).ok_or("not a session id")?),
                None if harness == cmux_protocol::Harness::Claude => return Err("no session id".into()),
                None => None,
            };
            let status = event.as_deref().and_then(|e| {
                cmux_core::agents::hook_status(e, notification_type.as_deref(), message.as_deref())
            });
            // `PostToolUse` fires on every tool call of every session, and
            // matters only to a pane that is waiting on the human: with none
            // waiting, answer before resolving anything (that takes a `ps`).
            if event.as_deref() == Some("post-tool") {
                let waiting = state.meta.lock().unwrap().values().any(|m| {
                    m.agent_status == Some(cmux_protocol::AgentStatus::NeedsYou)
                });
                if !waiting {
                    return Ok(Value::Null);
                }
            }
            let pane = resolve_pane(&state, pane_id, tty, job)
                .ok_or("could not resolve the pane for this agent session")?;
            // A Claude Code session that ended is never recorded, whatever
            // the reason or the `mira` that sent it. When Claude exited it is
            // forgotten, so a restart does not bring it back — what tells
            // Windows, which lists no processes. Logged as the poller logs an
            // agent gone.
            let ended_claude = record
                .as_deref()
                .filter(|_| harness == cmux_protocol::Harness::Claude && event.as_deref() == Some("session-end"));
            if let Some(record) = ended_claude {
                let ended = state
                    .meta
                    .lock()
                    .unwrap()
                    .get_mut(&pane)
                    .is_some_and(|m| m.end_session(record, reason.as_deref()));
                if ended {
                    crate::tasks::record(
                        app,
                        cmux_protocol::TaskEventKind::TurnEnded { pane: pane.clone(), end: cmux_protocol::TurnEnd::Exited },
                    );
                    state.session_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
                    crate::commands::request_workspace_emit(app);
                }
                return Ok(json!({ "paneId": pane }));
            }
            // A Codex thread becomes the pane's record unless its Codex home
            // is known to lack it: a turn's end is reported for threads
            // Codex never saves too. That home is the pane's own CODEX_HOME,
            // which a `.zshrc` can set where the app's is not; a remote
            // pane's rollouts are on the remote, so there is nothing to
            // look in. Walked without the meta lock held.
            let record = match (record, session_id.as_deref()) {
                (Some(record), Some(id)) if harness == cmux_protocol::Harness::Codex => {
                    let (remote, pid) = state
                        .meta
                        .lock()
                        .unwrap()
                        .get(&pane)
                        .map(|m| (m.remote_host.is_some(), m.agent_pid))
                        .unwrap_or_default();
                    let home = (!remote)
                        .then(|| {
                            pid.and_then(|pid| cmux_core::proc_env::process_env_var(pid, "CODEX_HOME"))
                                .filter(|h| !h.is_empty())
                                .map(std::path::PathBuf::from)
                                .or_else(cmux_core::codex_integration::codex_dir)
                        })
                        .flatten();
                    cmux_core::agents::records_session(harness, id, home.as_deref()).then_some(record)
                }
                (record, _) => record,
            };
            let turn_ended = matches!(event.as_deref(), Some("stop" | "stop-failure"));
            let starts = event.as_deref() == Some("session-start");
            // The messages handed to Codex that this stop's turn carried
            // are finished, and delivered if the rollout did not say so
            // first (`handoff::turn_ended`; with no inputs, from an older
            // remote `mira`, the oldest ran).
            if harness == cmux_protocol::Harness::Codex && turn_ended {
                crate::handoff::turn_ended(app, &pane, turn_id.as_deref(), Some(&input_messages), crate::runs::now_ms());
            }
            // A Codex's notify can come after its rollout told the next
            // turn's start, when a queued message ran at once: it is about
            // the turn before, and must not make this one idle. A Codex
            // with no rollout followed (remote, Windows) has only this.
            let late = harness == cmux_protocol::Harness::Codex
                && state.codex_tails.lock().unwrap().get(&pane).is_some_and(|t| !t.notify_is_current(turn_id.as_deref()));
            let status = status.filter(|_| !late);
            // A start marks its session's exit as reported only if the hooks
            // it read had `SessionEnd`: not those of a config directory first
            // heard of now, which are repaired below, after Claude read them,
            // nor a relative one, never repaired: asked of the one reported.
            let marks = starts && cmux_core::claude_integration::hooks_were_ready(config_dir.as_deref(), &state.repaired_claude_dirs.lock().unwrap());
            // Only Claude Code's: the trail reads it as one of its own.
            let reported_transcript = transcript_path
                .filter(|_| harness == cmux_protocol::Harness::Claude)
                .map(std::path::PathBuf::from)
                .filter(|p| session_id.as_deref().is_some_and(|id| cmux_core::transcript::is_transcript_of(p, id)));
            // What an idle agent still waits on: the shells it left in the
            // background, read as its turn ends — before the status is
            // applied, and set with it, so that nothing sees it idle
            // without them (`agent wait` would take it for finished). In
            // between, the poller reads them (`intel`).
            let background = if turn_ended {
                let path = reported_transcript
                    .clone()
                    .or_else(|| state.meta.lock().unwrap().get(&pane).and_then(|m| m.agent_transcript.clone()));
                path.map(|p| state.trails.lock().unwrap().read(&p).map(|t| t.background().to_vec()).unwrap_or_default())
            } else {
                None
            };
            let turn = {
                let mut meta = state.meta.lock().unwrap();
                if !hook_fits(harness, meta.get(&pane).and_then(|m| m.harness())) {
                    return Err(format!("that pane runs no {}", harness.label()));
                }
                let entry = meta.entry(pane.clone()).or_default();
                let before = entry.status();
                if let Some(record) = record {
                    if harness == cmux_protocol::Harness::Claude {
                        entry.take_claude_session(record, marks);
                    } else {
                        entry.agent_session = Some(record);
                    }
                }
                // Claude Code's, which every hook of its says, so none means
                // the default directory: a record kept with another session's
                // would resume this one where it is not. A relative one is
                // not kept: it named a place from where Claude started.
                if harness == cmux_protocol::Harness::Claude {
                    entry.agent_config_dir = cmux_core::claude_integration::absolute_config_dir(config_dir);
                }
                // Where Claude started is the pane's directory, which its
                // shell, busy running it, never reports, and where a
                // restore resumes it. The CLI sends it only with a startup
                // or resume SessionStart: later hooks follow the agent's
                // `cd`. Saved and shown like the rest, below.
                if let Some(cwd) = cwd.as_deref().filter(|_| harness == cmux_protocol::Harness::Claude) {
                    entry.observe_agent_cwd(cwd);
                }
                if let Some(path) = reported_transcript {
                    entry.agent_transcript = Some(path);
                }
                entry.apply_agent_report(model, context_tokens, context_window);
                entry.apply_hook_status(event.as_deref(), status, message.clone(), crate::runs::now_ms());
                if let Some(background) = background {
                    entry.agent_background = cmux_core::trail::since_start(background, entry.agent_session_started_ms);
                }
                if event.as_deref().is_some_and(|e| cmux_core::agents::marks_session_start(e, source.as_deref())) {
                    entry.agent_session_started_ms = Some(crate::runs::now_ms());
                    entry.agent_background.clear();
                }
                // A Codex's turn end is recorded from its rollout
                // (`intel::codex_turn_ends`), which may have made it
                // Working: its notify's Idle would record the end twice.
                cmux_core::tasks::status_event(&pane, before, entry.status())
                    .filter(|_| harness != cmux_protocol::Harness::Codex)
            };
            // A permission prompt is about a tool call, which the transcript
            // has: read once, as the prompt comes, not on every poll, and
            // through the trail's cache, which reads only what was added.
            let permission = status == Some(cmux_protocol::AgentStatus::NeedsYou)
                && notification_type.as_deref() == Some("permission_prompt");
            let transcript = state.meta.lock().unwrap().get(&pane).and_then(|m| m.agent_transcript.clone());
            if let Some(path) = transcript.clone().filter(|_| permission) {
                let asking = state.trails.lock().unwrap().read(&path).and_then(|t| t.asking());
                if let Some(entry) = state.meta.lock().unwrap().get_mut(&pane) {
                    entry.agent_asking = asking;
                }
            }
            if permission {
                let asking = state.meta.lock().unwrap().get(&pane).and_then(|m| m.agent_asking.clone());
                let out = crate::telegram::Out::Asking { asking, message: message.clone() };
                crate::telegram::tell(&state, &pane, out);
            }
            if event.as_deref() == Some("stop") {
                // A Codex's last reply comes in its notify's payload; a
                // Claude Code's is read from its transcript, off this thread.
                let reply = message.filter(|_| harness == cmux_protocol::Harness::Codex);
                crate::telegram::tell(&state, &pane, crate::telegram::Out::TurnEnded { transcript, reply });
            }
            // A Claude Code config directory first seen live: its hooks are
            // brought up to date for the next session there, as a restart
            // does each one it resumes. Never a remote pane's, a path on the
            // remote. Off the hook's path; once a run.
            let local = state.meta.lock().unwrap().get(&pane).and_then(|m| m.local_config_dir().map(String::from));
            if let Some(dir) = local.filter(|_| starts && harness == cmux_protocol::Harness::Claude) {
                if state.repaired_claude_dirs.lock().unwrap().insert(dir.clone()) {
                    std::thread::spawn(move || crate::commands::repair_claude_hooks_in(&dir));
                }
            }
            if let Some(turn) = turn {
                crate::tasks::record(app, turn);
            }
            state
                .session_dirty
                .store(true, std::sync::atomic::Ordering::Relaxed);
            crate::commands::request_workspace_emit(app);
            Ok(json!({ "paneId": pane }))
        }
        Request::AgentNew {
            role,
            harness,
            title,
            task,
            target,
            pane_id,
            host,
            dir,
            on,
        } => {
            let remote = remote_of(host, dir, on)?;
            let from = sender(&state, pane_id.as_deref());
            let pane_id = crate::commands::open_agent_from(
                app.clone(),
                app.state(),
                role,
                task,
                pane_id,
                // Beside the pane it was asked from, in the tab you work in;
                // a tab of its own only when asked for one.
                target.as_deref() == Some("tab"),
                harness,
                title,
                from,
                remote,
                None,
            )?;
            Ok(json!({ "paneId": pane_id }))
        }
        Request::AgentList => {
            let agents = crate::commands::agent_infos(&state);
            Ok(json!({ "agents": agents }))
        }
        Request::AgentActivity { pane_id } => {
            let pane = pane_id.unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
            let activity = crate::commands::agent_activity(&state, &pane)?;
            Ok(serde_json::to_value(activity).map_err(|e| e.to_string())?)
        }
        Request::AgentEditor { pane_id, target } => {
            let pane = crate::agent_editor::open_agent_editor(
                app.clone(),
                app.state(),
                pane_id,
                target.as_deref() == Some("tab"),
            )?;
            Ok(json!({ "paneId": pane }))
        }
        Request::Settings { pane_id, target } => {
            let tab = match target.as_deref() {
                Some("tab") => true,
                Some("split") => false,
                _ => state.config.lock().unwrap().editor_opens_in == cmux_protocol::OpensIn::Tab,
            };
            let pane = crate::settings::open_settings(app.clone(), app.state(), pane_id, tab)?;
            Ok(json!({ "paneId": pane }))
        }
        Request::ComputerOpen { pane_id, target } => {
            let tab = match target.as_deref() {
                Some("tab") => true,
                Some("split") => false,
                _ => state.config.lock().unwrap().editor_opens_in == cmux_protocol::OpensIn::Tab,
            };
            let pane = crate::settings::open_computers(app.clone(), app.state(), pane_id, tab)?;
            Ok(json!({ "paneId": pane }))
        }
        Request::AgentSend { to, message, pane_id, force, now, card, title } => {
            let (pane, queued) = crate::handoff::send(app, &to, &message, pane_id, force, now, card, title)?;
            Ok(match queued {
                Some(q) => json!({ "paneId": pane, "queued": { "id": q.id, "ahead": q.ahead, "why": q.why } }),
                None => json!({ "paneId": pane }),
            })
        }
        Request::AgentSendQueued { to, pane_id } => {
            let pane = crate::handoff::find(&state, &to, pane_id)?;
            let pushed = crate::handoff::push_queued(&state, &pane, &to)?;
            Ok(json!({ "paneId": pane, "pushed": pushed }))
        }
        Request::AgentQueued { message_id: id } => {
            let q = crate::handoff::queued(&state, id);
            Ok(json!({
                "ahead": q.ahead,
                "deliveredMs": q.delivered,
                "handed": q.handed,
                "finishedMs": q.finished,
                "dropped": q.dropped,
                "failed": q.failed,
            }))
        }
        Request::AgentClear { name, pane_id, force } => {
            let pane = crate::handoff::clear(app, name.as_deref(), pane_id, force)?;
            Ok(json!({ "paneId": pane }))
        }
        Request::TelegramConnect { to, token, pane_id } => {
            let pane = crate::handoff::find(&state, &to, pane_id)?;
            if !state.meta.lock().unwrap().get(&pane).is_some_and(|m| m.is_agent()) {
                return Err(format!("{to} runs no agent"));
            }
            let (code, bot) = crate::telegram::connect(app, pane.clone(), token.0)?;
            Ok(json!({ "paneId": pane, "code": code, "bot": bot }))
        }
        Request::TelegramDisconnect { to, pane_id } => {
            let pane = crate::handoff::find(&state, &to, pane_id)?;
            crate::telegram::disconnect(&state, &pane)?;
            Ok(json!({ "paneId": pane }))
        }
        Request::TelegramStatus => Ok(json!({ "bridges": crate::telegram::status(&state) })),
        Request::AgentFind { name, pane_id } => {
            let pane = crate::handoff::find(&state, &name, pane_id)?;
            Ok(json!({ "paneId": pane }))
        }
        Request::TeamStart { team, task, pane_id, title, host, dir, on, cwd, skills } => {
            let remote = remote_of(host, dir, on)?;
            let from = sender(&state, pane_id.as_deref());
            let tab =
                crate::teams::start_team_from(app.clone(), app.state(), team, task, pane_id, title, from, remote, cwd, skills)?;
            Ok(json!({ "tabId": tab }))
        }
        Request::StartPlaces { pane_id, role, harness, team } => {
            Ok(json!(crate::commands::start_places_from(&state, pane_id, role, harness, team)?))
        }
        Request::TeamList => Ok(json!({ "teams": crate::teams::team_list(&state) })),
        Request::TeamCost { team, pane_id } => Ok(json!({ "weight": crate::teams::team_cost(app.state(), team, pane_id)? })),
        Request::TeamExport { team, pane_id } => Ok(json!({ "bundle": crate::teams::team_export(&state, &team, pane_id)? })),
        Request::TeamImport { bundle, repo, rename, yes, pane_id } => {
            let (plan, problem) = crate::teams::team_import(&state, &bundle, repo, rename.as_deref(), yes, pane_id)?;
            Ok(json!({ "plan": plan, "problem": problem }))
        }
        // Fetches, as ShopAdd does, on this connection's own thread.
        Request::ShopTeam { from, team, pane_id } => {
            Ok(json!({ "detail": crate::teams::shop_team(&state, &from, &team, pane_id)? }))
        }
        // Fetches, as ShopAdd does, on this connection's own thread.
        Request::TeamInstall { from, team, repo, rename, yes, pane_id } => {
            crate::teams::team_install(&state, &from, &team, repo, rename.as_deref(), yes, pane_id)
        }
        Request::TaskList { all, pane_id } => Ok(json!({ "cards": crate::tasks::list(&state, all, pane_id)? })),
        Request::Recap { hours } => Ok(json!({ "recap": crate::tasks::recap(&state, hours)? })),
        Request::Next { hours } => Ok(json!({ "next": crate::tasks::next(&state, hours)? })),
        Request::TaskAdd { title, to, pane_id, description } => {
            let from = sender(&state, pane_id.as_deref());
            Ok(json!({ "cardId": crate::tasks::add(app, &title, description, to, pane_id, from)? }))
        }
        Request::TaskMove { card, column, pane_id } => {
            let by = sender(&state, pane_id.as_deref());
            crate::tasks::move_card(app, &card, column, by, pane_id)?;
            Ok(Value::Null)
        }
        Request::AgentTrail { name, pane_id, turns } => {
            let pane = trail_pane(&state, name, pane_id)?;
            Ok(json!({ "trail": crate::commands::agent_trail(&state, &pane, turns, None) }))
        }
        Request::AgentTrailDetail { action_id, name, pane_id } => {
            let pane = trail_pane(&state, name, pane_id)?;
            Ok(json!({ "action": crate::commands::trail_detail(&state, &pane, &action_id)? }))
        }
        Request::AgentHistory { name, all, pane_id, card } => {
            Ok(json!({ "history": crate::tasks::history(&state, name, all, pane_id, card)? }))
        }
        Request::TeamAdd { role, name, task, pane_id, title } => {
            let from = sender(&state, pane_id.as_deref());
            let pane = crate::teams::team_add_from(app.clone(), app.state(), role, name, task, pane_id, title, from)?;
            Ok(json!({ "paneId": pane }))
        }
        Request::TeamRestart { members, pane_id, resume, force } => {
            let done = crate::teams::team_restart(app.clone(), app.state(), members, pane_id, resume, force)?;
            Ok(json!({ "members": done }))
        }
        Request::TeamSave { name, pane_id } => {
            Ok(json!({ "checkpoint": crate::checkpoints::team_save(&state, name, pane_id)? }))
        }
        Request::TeamResume { name } => Ok(json!({ "tabId": crate::checkpoints::team_resume(app, &name)? })),
        Request::AgentSave { name, save_as, pane_id } => {
            Ok(json!({ "checkpoint": crate::checkpoints::agent_save(&state, name.as_deref(), save_as, pane_id)? }))
        }
        Request::AgentResume { name, pane_id, tab } => {
            Ok(json!({ "paneId": crate::checkpoints::agent_resume(app, &name, pane_id, tab)? }))
        }
        Request::SaveList => Ok(json!({ "saves": crate::checkpoints::list() })),
        Request::TeamClear { pane_id, force } => {
            Ok(json!({ "members": crate::teams::team_clear(app.clone(), app.state(), pane_id, force)? }))
        }
        Request::AgentBoard { pane_id } => {
            crate::commands::set_wall_view(app.clone(), app.state(), pane_id, WallView::Tasks)?;
            Ok(json!({ "wall": true, "wallView": WallView::Tasks }))
        }
        Request::AgentWall { pane_id, mode: Some(mode) } => {
            crate::commands::show_wall_in(app, &state, pane_id, mode)?;
            Ok(json!({ "wall": true, "wallView": WallView::Agents, "wallMode": mode }))
        }
        Request::AgentWall { pane_id, mode: None } => {
            let on = crate::commands::toggle_agent_wall(app.clone(), app.state(), pane_id.clone())?;
            let mode = crate::commands::wall_mode(&state, pane_id.as_deref());
            Ok(json!({ "wall": on, "wallMode": mode }))
        }
        Request::Run {
            command,
            target,
            wait,
            timeout_secs,
        } => {
            let pane_id = match target.as_deref() {
                Some("tab") => {
                    crate::commands::new_tab(app.clone(), app.state(), Some(command)).pane_id
                }
                _ => {
                    let pane = focused_pane(&state);
                    crate::commands::split_pane(
                        app.clone(),
                        app.state(),
                        pane,
                        cmux_protocol::SplitDir::Row,
                        Some(command),
                    )?
                }
            };
            if !wait {
                return Ok(json!({ "paneId": pane_id }));
            }
            // Register before the frontend can possibly attach + finish.
            let rx = crate::runs::register_waiter(&state, &pane_id);
            let exit_code =
                crate::runs::wait_for_exit(&state, rx, &pane_id, timeout_secs.unwrap_or(600))?;
            let output = crate::runs::take_capture(&state, &pane_id);
            Ok(json!({ "paneId": pane_id, "exitCode": exit_code, "output": output }))
        }
        Request::ListRuns => {
            let runs = crate::runs::list(&state);
            Ok(json!({ "runs": runs }))
        }
        // Every connection has its own thread, so reading the files here
        // holds up no one else; the cache makes all but the first read
        // only what was appended.
        Request::Usage => {
            let seen = crate::commands::seen_claude_dirs(&state);
            Ok(json!({ "accounts": state.usage.lock().unwrap().accounts(&seen) }))
        }
        // A tool that hangs is killed after a few seconds, and only this
        // connection's thread waits on it.
        Request::Gpu => Ok(json!(cmux_core::gpu::read())),
        Request::UsageOpen { pane_id, target } => {
            let pane = crate::commands::open_usage(app.clone(), app.state(), pane_id, target == "tab")?;
            Ok(json!({ "paneId": pane }))
        }
        Request::GpuOpen { pane_id, target } => {
            let pane = crate::commands::open_gpu(app.clone(), app.state(), pane_id, target == "tab")?;
            Ok(json!({ "paneId": pane }))
        }
        Request::BrowserOpen { url, target } => {
            let pane_id = crate::commands::open_browser(
                app.clone(),
                app.state(),
                None,
                target.as_deref() == Some("tab"),
                url,
            )?;
            crate::browser::wait_for_first_load(app, &pane_id)?;
            state.browser_bridge.used(&pane_id);
            Ok(json!({ "paneId": pane_id }))
        }
        Request::GraphOpen { target, pane_id } => {
            let pane_id = crate::commands::open_graph(
                app.clone(),
                app.state(),
                pane_id,
                target.as_deref() == Some("tab"),
            )?;
            Ok(json!({ "paneId": pane_id }))
        }
        Request::MarkdownOpen { path, target, pane_id } => {
            let pane_id = crate::commands::open_markdown(
                app.clone(),
                app.state(),
                pane_id,
                path,
                target.as_deref() == Some("tab"),
            )?;
            Ok(json!({ "paneId": pane_id }))
        }
        Request::FileTreeOpen { dir, tab, pane_id } => {
            let pane_id = crate::commands::open_file_tree(app.clone(), app.state(), pane_id, tab, dir)?;
            Ok(json!({ "paneId": pane_id }))
        }
        Request::DiffWorktrees { pane_id } => {
            let pane = pane_id
                .filter(|id| state.meta.lock().unwrap().contains_key(id))
                .unwrap_or_else(|| focused_pane(&state));
            let worktrees = crate::commands::worktrees_for_source(&state, &pane)?;
            serde_json::to_value(worktrees).map_err(|e| e.to_string())
        }
        Request::DiffOpen {
            spec,
            target,
            pane_id,
            worktree,
            path,
        } => {
            let pane_id = crate::commands::open_diff(
                app.clone(),
                app.state(),
                pane_id,
                target.as_deref() == Some("tab"),
                spec,
                worktree,
                path,
            )?;
            Ok(json!({ "paneId": pane_id }))
        }
        Request::BrowserNavigate { pane_id, url } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let note = crate::browser::navigate(app, &pane, &url)?
                .and_then(|before| crate::browser::wait_for_new_page(app, &pane, before));
            Ok(json!({ "paneId": pane, "note": note }))
        }
        Request::BrowserSnapshot { pane_id } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result = crate::browser::execute(app, &pane, json!({ "op": "snapshot" }))?;
            parse_bridge_result(&pane, &result)
        }
        Request::BrowserScreenshot { pane_id } => {
            use base64::Engine;
            let pane = resolve_browser_pane(&state, pane_id)?;
            let png = crate::browser::screenshot(app, &pane)?;
            Ok(json!({ "paneId": pane, "png": base64::engine::general_purpose::STANDARD.encode(png) }))
        }
        Request::BrowserClick { pane_id, target } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result =
                crate::browser::execute(app, &pane, json!({ "op": "click", "target": target }))?;
            parse_bridge_result(&pane, &result)?;
            Ok(Value::Null)
        }
        Request::BrowserFill {
            pane_id,
            target,
            value,
        } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result = crate::browser::execute(
                app,
                &pane,
                json!({ "op": "fill", "target": target, "value": value }),
            )?;
            parse_bridge_result(&pane, &result)?;
            Ok(Value::Null)
        }
        Request::BrowserEval { pane_id, js } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result = crate::browser::execute(app, &pane, json!({ "op": "eval", "js": js }))?;
            parse_bridge_result(&pane, &result)
        }
        Request::BrowserHistory { pane_id, action } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let before = crate::browser::history(app, &pane, &action)?;
            // Back, forward and reload wait for the page they go to, as
            // navigate does.
            match crate::browser::wait_for_new_page(app, &pane, before) {
                Some(note) => Ok(json!({ "note": note })),
                None => Ok(Value::Null),
            }
        }
        Request::BrowserText { pane_id, selector } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result = crate::browser::execute(app, &pane, json!({ "op": "text", "selector": selector }))?;
            parse_bridge_result(&pane, &result)
        }
        Request::BrowserType { pane_id, target, text } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result =
                crate::browser::execute(app, &pane, json!({ "op": "type", "target": target, "text": text }))?;
            parse_bridge_result(&pane, &result)?;
            Ok(Value::Null)
        }
        Request::BrowserPress { pane_id, key, target } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result =
                crate::browser::execute(app, &pane, json!({ "op": "press", "key": key, "target": target }))?;
            parse_bridge_result(&pane, &result)?;
            Ok(Value::Null)
        }
        Request::BrowserConsole { pane_id, errors, clear } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result = crate::browser::execute(
                app,
                &pane,
                json!({ "op": "console", "errors": errors, "clear": clear }),
            )?;
            parse_bridge_result(&pane, &result)
        }
        Request::BrowserNetwork {
            pane_id,
            request,
            failed,
            url,
            clear,
        } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result = crate::browser::execute(
                app,
                &pane,
                json!({ "op": "network", "id": request, "failed": failed, "url": url, "clear": clear }),
            )?;
            parse_bridge_result(&pane, &result)
        }
        Request::BrowserStorage { pane_id } => {
            let pane = resolve_browser_pane(&state, pane_id)?;
            let result = crate::browser::execute(app, &pane, json!({ "op": "storage" }))?;
            let mut answer = parse_bridge_result(&pane, &result)?;
            // Each area answers on its own: cookies that cannot be read
            // still leave the page's storage to show, and the other way.
            let url = crate::browser::page_url(app, &pane).unwrap_or_default();
            answer["cookies"] = match crate::browser::cookies(app, &pane, &url) {
                Ok(cookies) => json!({ "entries": cookies }),
                Err(error) => json!({ "error": error }),
            };
            answer["url"] = json!(url);
            Ok(answer)
        }
        Request::BrowserWait {
            pane_id,
            selector,
            text,
            url,
            gone,
            timeout_secs,
        } => {
            use crate::browser::Until;
            let until = match (selector, text, url, gone) {
                (Some(s), None, None, None) => Until::Shown(s),
                (None, Some(t), None, None) => Until::Text(t),
                (None, None, Some(u), None) => Until::Url(u),
                (None, None, None, Some(g)) => Until::Gone(g),
                _ => return Err("wait for one thing: a selector, --text, --url or --gone".into()),
            };
            let pane = resolve_browser_pane(&state, pane_id)?;
            crate::browser::wait(app, &pane, &until, Duration::from_secs(timeout_secs.unwrap_or(10)))?;
            Ok(Value::Null)
        }
        Request::SshOpen { host, target, dir, on } => {
            // A saved computer opens as the palette's "SSH to a Computer"
            // does: a tab of its own, its shell in the computer's directory.
            let (host, dir, tab) = match (host, dir, on) {
                (Some(host), dir, None) => (host, dir, target.as_deref() == Some("tab")),
                (None, None, Some(on)) => {
                    let computer = cmux_core::config::computer_named(&crate::settings::saved_config()?, &on)?;
                    (computer.host, Some(computer.dir), true)
                }
                (_, _, Some(_)) => return Err("a saved computer stands for a host and a directory: give it, or them, not both".into()),
                (None, _, None) => return Err("ssh open needs a host, or a saved computer's name".into()),
            };
            let pane_id = crate::commands::open_ssh(app.clone(), app.state(), None, tab, host, dir)?;
            Ok(json!({ "paneId": pane_id }))
        }
        Request::SshHosts => Ok(json!({ "hosts": cmux_core::ssh::config_hosts() })),
        Request::ComputerList => Ok(json!({ "computers": cmux_core::config::computers_in(&crate::settings::saved_config()?) })),
        Request::ComputerAdd { name, host, dir } => {
            Ok(json!({ "computer": cmux_core::config::settings::add_computer(&name, &host, &dir)? }))
        }
        Request::ComputerUpdate { name, new_name, host, dir } => {
            let saved = cmux_core::config::computer_named(&crate::settings::saved_config()?, &name)?;
            let computer = cmux_core::config::settings::update_computer(
                &name,
                new_name.as_deref().unwrap_or(&saved.name),
                host.as_deref().unwrap_or(&saved.host),
                dir.as_deref().unwrap_or(&saved.dir),
            )?;
            Ok(json!({ "computer": computer }))
        }
        Request::ComputerRemove { name } => {
            cmux_core::config::settings::remove_computer(&name)?;
            Ok(Value::Null)
        }
        // Up to ssh::CHECK_TIMEOUT: on this connection's own thread, and
        // holding nothing of the app's, so no other request waits on it.
        Request::ComputerTest { name, host, dir } => {
            let (host, dir) = match (name, host, dir) {
                (Some(name), None, None) => {
                    let computer = cmux_core::config::computer_named(&crate::settings::saved_config()?, &name)?;
                    (computer.host, computer.dir)
                }
                (None, Some(host), Some(dir)) => (host, dir),
                _ => return Err("a computer to test is a saved one's name, or a host and a directory there: one, not both".into()),
            };
            #[cfg(windows)]
            return {
                let _ = (host, dir);
                Err("testing a computer is not done on Windows yet".into())
            };
            #[cfg(not(windows))]
            Ok(json!({ "check": cmux_core::ssh::check_computer(&host, &dir, env!("CARGO_PKG_VERSION"))? }))
        }
        Request::ShopList => Ok(json!({ "shops": cmux_core::config::shops_in(&crate::settings::saved_config()?) })),
        // A fetch over the network: on this connection's own thread, and
        // holding nothing of the app's, so no other request waits on it.
        Request::ShopAdd { url } => {
            let (shop, teams) = cmux_core::config::settings::add_shop(&url)?;
            Ok(json!({ "shop": shop, "url": url.trim(), "teams": teams }))
        }
        // Fetches, as ShopAdd does, on this connection's own thread.
        Request::TeamBrowse { shop } => {
            let shops = cmux_core::config::shops_in(&crate::settings::saved_config()?);
            let browsed = match shop {
                Some(name) => {
                    let Some(shop) = shops.iter().find(|s| s.name == name.trim()) else {
                        let names: Vec<&str> = shops.iter().map(|s| s.name.as_str()).collect();
                        return Err(format!("there is no shop `{}`: the shops are {}", name.trim(), names.join(", ")));
                    };
                    vec![cmux_core::shop::browse(shop)?]
                }
                None => shops
                    .iter()
                    .map(|shop| {
                        cmux_core::shop::browse(shop).unwrap_or_else(|error| cmux_protocol::BrowsedShop {
                            name: shop.name.clone(),
                            url: shop.url.clone(),
                            commit: None,
                            teams: Vec::new(),
                            error: Some(error),
                        })
                    })
                    .collect(),
            };
            Ok(json!({ "browsed": browsed }))
        }
        Request::ShopRemove { name } => {
            cmux_core::config::settings::remove_shop(&name)?;
            Ok(Value::Null)
        }
        Request::SshForward {
            pane_id,
            port,
            cancel,
        } => {
            let (pane, host) = resolve_remote_pane(&state, pane_id)?;
            cmux_core::ssh::forward(&host, port, cancel)?;
            Ok(json!({ "paneId": pane, "port": port, "cancelled": cancel }))
        }
        #[cfg(not(windows))]
        Request::SshForwardApp { pane_id } => {
            let (pane, host) = resolve_remote_pane(&state, pane_id)?;
            let socket = cmux_core::ssh::forward_socket(&host, &cmux_core::ipc::default_socket_path())?;
            Ok(json!({ "paneId": pane, "socket": socket }))
        }
        // A named pipe cannot be forwarded: Windows needs another way.
        #[cfg(windows)]
        Request::SshForwardApp { .. } => Err("forwarding the app over ssh is not done on Windows yet".into()),
        #[cfg(not(windows))]
        Request::SshMira { pane_id } => {
            let (pane, host) = resolve_remote_pane(&state, pane_id)?;
            let mira = cmux_core::ssh::ensure_mira(&host, env!("CARGO_PKG_VERSION"))?;
            Ok(json!({ "paneId": pane, "mira": mira }))
        }
        #[cfg(windows)]
        Request::SshMira { .. } => Err("a remote's mira is not done on Windows yet".into()),
        #[cfg(not(windows))]
        Request::SshPut { pane_id, path, text } => {
            let (pane, host) = resolve_remote_pane(&state, pane_id)?;
            cmux_core::ssh::put_file(&host, &path, text.as_bytes())?;
            Ok(json!({ "paneId": pane, "path": path }))
        }
        #[cfg(windows)]
        Request::SshPut { .. } => Err("sending a file over ssh is not done on Windows yet".into()),
    }
}

/// Default remote pane: the given one, or the active tab's remote pane, or
/// any remote pane. Returns (pane_id, host spec).
fn resolve_remote_pane(
    state: &AppState,
    pane_id: Option<String>,
) -> Result<(String, String), String> {
    let meta = state.meta.lock().unwrap();
    if let Some(id) = pane_id {
        let host = meta
            .get(&id)
            .and_then(|m| m.remote_host.clone())
            .ok_or_else(|| format!("pane {id} is not an SSH pane"))?;
        return Ok((id, host));
    }
    let remotes: Vec<(String, String)> = meta
        .iter()
        .filter_map(|(id, m)| Some((id.clone(), m.remote_host.clone()?)))
        .collect();
    drop(meta);
    if remotes.is_empty() {
        return Err("no SSH pane (open one with `mira ssh open <host>`)".into());
    }
    let ws = state.workspace.lock().unwrap();
    let active_panes = cmux_core::layout::pane_ids(&ws.active_tab().root);
    Ok(remotes
        .iter()
        .find(|(id, _)| active_panes.contains(id))
        .unwrap_or(&remotes[0])
        .clone())
}

/// Which pane a request came from. The `MIRA_PANE` the caller inherited is
/// checked against live panes, since a stale environment outlives its pane,
/// and then yields to the caller's terminal wherever there is one — see
/// `cmux_core::agents::hook_pane` for why an inherited id cannot be trusted.
fn resolve_pane(
    state: &AppState,
    pane_id: Option<String>,
    tty: Option<String>,
    job: Option<String>,
) -> Option<String> {
    let claimed = pane_id.filter(|id| {
        let ws = state.workspace.lock().unwrap();
        ws.tabs
            .iter()
            .any(|t| cmux_core::layout::contains(&t.root, id))
    });
    // A remote agent's hook runs on another computer: its tty and job are
    // that computer's, which this process table cannot see — a tty there
    // could even share a name with a pane's here. The pane it was told
    // decides, as on Windows.
    if let Some(id) = claimed.as_ref().filter(|id| state.meta.lock().unwrap().get(*id).is_some_and(|m| m.remote_host.is_some())) {
        return Some(id.clone());
    }
    let procs = if tty.is_some() || job.is_some() {
        cmux_core::agents::process_table()
    } else {
        Vec::new()
    };
    // Windows lists no processes here; a job id there would match nothing
    // and discard the claim, so it only counts where it can be resolved.
    let job = job.filter(|_| cfg!(unix));
    cmux_core::agents::hook_pane(
        &procs,
        &state.pty.pids(),
        claimed,
        tty.as_deref(),
        job.as_deref(),
    )
}

/// The browser pane a command goes to: the given one; else, of the active
/// tab's browser panes — or every tab's, when it has none — the one opened
/// or driven last, or failing that the first in layout order.
fn resolve_browser_pane(state: &AppState, pane_id: Option<String>) -> Result<String, String> {
    let pane = match pane_id {
        Some(id) => id,
        None => {
            let browsers: Vec<String> = {
                // One lock at a time: never meta and workspace together.
                let browser_ids: std::collections::HashSet<String> = state
                    .meta
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, m)| m.browser_url.is_some())
                    .map(|(id, _)| id.clone())
                    .collect();
                let ws = state.workspace.lock().unwrap();
                let is_browser = |p: &String| browser_ids.contains(p);
                let active: Vec<String> =
                    cmux_core::layout::pane_ids(&ws.active_tab().root).into_iter().filter(is_browser).collect();
                if active.is_empty() {
                    ws.tabs.iter().flat_map(|t| cmux_core::layout::pane_ids(&t.root)).filter(is_browser).collect()
                } else {
                    active
                }
            };
            state
                .browser_bridge
                .latest_of(&browsers)
                .ok_or("no browser pane (open one with `mira browser open <url>`)")?
        }
    };
    state.browser_bridge.used(&pane);
    Ok(pane)
}

/// Bridge results are JSON; error payloads become protocol errors.
fn parse_bridge_result(pane: &str, raw: &str) -> Result<Value, String> {
    let mut value: Value =
        serde_json::from_str(raw).map_err(|e| format!("bad bridge payload: {e}"))?;
    if let Some(err) = value.get("error").and_then(|e| e.as_str()) {
        return Err(err.to_string());
    }
    if let Some(obj) = value.as_object_mut() {
        obj.insert("paneId".into(), json!(pane));
    }
    Ok(value)
}

/// Round-trips to the webview: the frontend serializes the pane's buffer
/// and resolves the pending request, or the read gives up after `timeout`.
pub(crate) fn read_screen(app: &AppHandle, pane_id: &str, lines: Option<u32>, timeout: Duration) -> Result<String, String> {
    read_screen_at(app, pane_id, lines, timeout).map(|read| read.text)
}

/// [`read_screen`], with the terminal's cursor as (row, column) from 0, the
/// row indexing the text's lines — `None` when its row is not among them
/// (above a read of a few `lines`, or on a blank line trimmed off the end).
pub(crate) fn read_screen_at(
    app: &AppHandle,
    pane_id: &str,
    lines: Option<u32>,
    timeout: Duration,
) -> Result<crate::ScreenRead, String> {
    let state = app.state::<AppState>();
    // The webview's terminal buffer outlives the PTY, so exited command
    // panes and idle restored panes are still readable — that's exactly
    // when an agent wants the final output.
    let known = {
        let ws = state.workspace.lock().unwrap();
        ws.tabs
            .iter()
            .any(|t| cmux_core::layout::contains(&t.root, pane_id))
    };
    if !known {
        return Err(format!("no pane {pane_id}"));
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let request_id = state.next_screen_request.fetch_add(1, Ordering::Relaxed);
    state.screen_requests.lock().unwrap().insert(request_id, tx);

    let _ = app.emit(
        "read-screen-request",
        json!({ "requestId": request_id, "paneId": pane_id, "lines": lines }),
    );

    let result = rx
        .recv_timeout(timeout)
        .map_err(|_| "read-screen timed out (pane not mounted?)".to_string());
    state.screen_requests.lock().unwrap().remove(&request_id);
    result
}
