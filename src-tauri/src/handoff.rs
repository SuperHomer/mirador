//! Handoffs in the app: finding a teammate by name in the sender's tab,
//! and typing a message into its terminal. The rules — what may be typed
//! into, and how — are `cmux_core::handoff`'s.

use cmux_core::handoff::{Candidate, Readiness};

use crate::AppState;

/// Where `pane`'s agent is (`cmux_core::handoff::readiness`). One being
/// ended to be started again is starting.
fn readiness(state: &AppState, pane: &str) -> Readiness {
    let meta = state.meta.lock().unwrap();
    let m = meta.get(pane);
    if m.is_some_and(|m| m.is_ending()) {
        return Readiness::Starting;
    }
    cmux_core::handoff::readiness(
        m.is_some_and(|m| m.is_agent()),
        m.is_some_and(|m| m.agent_live),
        m.and_then(|m| m.agent_started_at).map(|t| t.elapsed()),
        // No process on a remote is ever seen from here, as none is
        // on Windows.
        cmux_core::agents::AUTO_RESUME && !m.is_some_and(|m| m.remote_host.is_some()),
    )
}

/// Waits, once the checks that refuse at once have passed, for the agent
/// in `pane` while it is starting — launched, resumed or restored, its
/// terminal running but its command not yet run, so that what is typed
/// would reach its shell — for no longer than the app waits for any agent
/// (`cmux_core::agents::START_GRACE`). Never asleep holding the lock. An
/// agent forgotten meanwhile is one the app gave up on.
fn wait_started(state: &AppState, pane: &str) -> Result<(), String> {
    loop {
        match readiness(state, pane) {
            Readiness::Ready => return Ok(()),
            Readiness::Starting => std::thread::sleep(std::time::Duration::from_millis(250)),
            Readiness::NeverStarted | Readiness::NotAgent => {
                return Err(format!("its agent has not started yet (pane {pane})"))
            }
        }
    }
}

/// Waits for the terminal of a remote agent's pane opened moments ago —
/// by `agent new`, `team add` or a restart — to attach, for no longer than
/// the app waits for any agent to start (`cmux_core::agents::START_GRACE`).
/// The agent is started over ssh before the app shows its pane, so its
/// hooks can report it running while the pane's own `mira attach` is still
/// to come: a message sent then was refused for a pane about to be back.
/// One between attaches for any other reason — reconnecting, restored and
/// waiting for a key, done — is not waited for: nothing says it is coming.
/// Never asleep holding the lock.
fn wait_attached(state: &AppState, pane: &str) {
    while !state.pty.is_running(pane) {
        let restored = state.restored_panes.lock().unwrap().contains(pane);
        let opening = state.meta.lock().unwrap().get(pane).is_some_and(|m| {
            m.remote_command.is_some()
                && m.remote_host.is_some()
                && m.agent_started_at.is_some_and(|t| t.elapsed() < cmux_core::agents::START_GRACE)
        });
        if restored || !opening {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// How long a Claude Code or Codex agent, once running, is given to show
/// its input box. It draws one within a second or two of starting, and
/// `wait_started` has waited for it to start already; a screen still
/// without one is on something of its own (a welcome, a login) that
/// waiting does not change, so the caller hears so in seconds, not in the
/// 20 a start is given.
const INPUT_BOX_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Why what is typed must not go into `pane` now, by what its screen shows
/// (`cmux_core::handoff::showing_in`): a menu, which the Enter after it would
/// answer; or, for a harness whose input box Mirador knows, no input box
/// within [`INPUT_BOX_WAIT`] — the paste might dismiss a welcome screen
/// and the Enter land on the menu that replaces it. No read outlives that
/// wait: each is given only the time left. A screen that cannot be read at
/// all — its terminal not mounted, the read timed out — counts as ready:
/// refusing then would refuse every send to a tab never shown.
fn screen_refusal(app: &tauri::AppHandle, pane: &str, harness: Option<cmux_protocol::Harness>) -> Option<String> {
    use cmux_core::handoff::Showing;
    use cmux_protocol::Harness;
    use std::time::{Duration, Instant};
    let knows_input_box =
        matches!(harness, Some(Harness::Claude | Harness::Codex | Harness::Pi | Harness::OpenCode | Harness::Antigravity));
    let no_input_box =
        || Some("shows no input box yet: it may still be starting, or waiting on a screen of its own — look at its pane".into());
    let deadline = Instant::now() + INPUT_BOX_WAIT;
    // Once a screen with neither was read, a read cut short by the
    // deadline is the wait running out, not an unreadable screen.
    let mut seen_neither = false;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if seen_neither && left.is_zero() {
            return no_input_box();
        }
        let screen = match crate::server::read_screen(app, pane, None, left.min(Duration::from_secs(5))) {
            Ok(screen) => screen,
            Err(_) if seen_neither => return no_input_box(),
            Err(_) => return None,
        };
        match cmux_core::handoff::showing_in(&screen, harness) {
            Showing::Choice(row) => return Some(format!("is showing a choice, `{row}`: answer it in its pane")),
            Showing::Composer => return None,
            Showing::Neither if !knows_input_box => return None,
            Showing::Neither => {
                seen_neither = true;
                std::thread::sleep(left.min(Duration::from_millis(250)));
            }
        }
    }
}

/// The agents of `caller`'s tab, by every name they go by.
fn candidates(state: &AppState, caller: &str) -> Result<Vec<Candidate>, String> {
    let ws = state.workspace.lock().unwrap();
    let tab = ws.tab_of_pane(caller).ok_or_else(|| format!("no pane {caller}"))?;
    Ok(agents_of(tab, &state.meta.lock().unwrap()))
}

/// The agents of the tab running the team called `team`: none when no
/// tab runs one, and an error when two do, since a name could then mean
/// either.
fn team_candidates(state: &AppState, team: &str) -> Result<Option<Vec<Candidate>>, String> {
    let ws = state.workspace.lock().unwrap();
    let tabs: Vec<&cmux_core::state::Tab> =
        ws.tabs.iter().filter(|t| t.team.as_ref().is_some_and(|run| run.name == team)).collect();
    match tabs.as_slice() {
        [] => Ok(None),
        [tab] => Ok(Some(agents_of(tab, &state.meta.lock().unwrap()))),
        many => {
            let ids: Vec<&str> = many.iter().map(|t| t.id.as_str()).collect();
            Err(format!("team `{team}` is running in more than one tab ({}): name the pane by its id", ids.join(", ")))
        }
    }
}

/// The names of the teams running now, for an error that names a team
/// that is not one of them.
fn running_teams(state: &AppState) -> String {
    let ws = state.workspace.lock().unwrap();
    let names: Vec<&str> = ws.tabs.iter().filter_map(|t| Some(t.team.as_ref()?.name.as_str())).collect();
    if names.is_empty() {
        " — there are none".into()
    } else {
        format!(" (there are: {})", names.join(", "))
    }
}

fn agents_of(tab: &cmux_core::state::Tab, meta: &std::collections::HashMap<String, cmux_core::state::PaneMeta>) -> Vec<Candidate> {
    cmux_core::layout::pane_ids(&tab.root)
        .into_iter()
        .filter_map(|pane| {
            let m = meta.get(&pane).filter(|m| m.is_agent())?;
            let member = tab
                .team
                .as_ref()
                .and_then(|t| t.members.iter().find(|s| s.pane == pane))
                .map(|s| s.name.clone());
            Some(Candidate { member, session: m.agent_name.clone(), role: m.agent_role.clone(), pane })
        })
        .collect()
}

/// The pane `name` means from `caller`'s tab: a teammate by name, the
/// agent `<name>` of the tab running team `<team>` as `<team>/<name>`, or
/// any pane by its id.
pub fn find(state: &AppState, name: &str, caller: Option<String>) -> Result<String, String> {
    if state.workspace.lock().unwrap().all_pane_ids().iter().any(|p| p == name) {
        return Ok(name.to_string());
    }
    let caller = caller.unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane());
    let here = || cmux_core::handoff::resolve(name, &candidates(state, &caller)?, None);
    let Some((team, member)) = name.trim().split_once('/') else {
        return here();
    };
    let team = team.trim();
    match team_candidates(state, team)? {
        Some(there) => cmux_core::handoff::resolve(member, &there, Some(team)),
        // A session's name is free text and may hold a `/` of its own:
        // what reached a teammate before still does.
        None => here().map_err(|_| format!("no team `{team}` is running{}", running_teams(state))),
    }
}

/// Types `message` into `to`'s terminal, said to be from the caller when
/// the caller is an agent, and logs it on `card` — a card written by hand
/// — when given one, else on a card of its own titled `title` (or from the
/// message). Returns the recipient's pane, and whether the message was
/// queued instead (`Queued`).
///
/// Unless `force`, a message waits in the pane's queue, to be typed by
/// [`deliver`], when the person is in the way there — a draft in the input
/// box, or keys typed within `cmux_core::handoff::TYPING_QUIET` — when a
/// Codex agent's screen shows it at work on a turn, or other messages
/// already wait for it. Pasted into a draft, it would be merged into it
/// and sent with it (#244); into Codex's running turn, Codex takes it as a
/// steer and may drop what it was doing (#246). `force` types it now, into
/// either. `now` types it into a working agent's turn, not the person's
/// draft, and presses a working Claude Code's send-now key after it: see
/// [`send_now_keys`].
///
/// A running Codex with a thread recorded, here or on a remote, is not
/// typed into at all:
/// the message is handed to it with `codex queue` ([`hand_to_codex`]),
/// which runs it at once when Codex is idle and as a turn of its own
/// after a running one, and leaves a draft alone — so no screen is read,
/// and neither the person nor the turn holds it. It is still returned as
/// `Queued` until the turn carrying it starts. Not with `now`: `codex
/// queue` never steers a turn, and a steer is what `now` asks for, so
/// that is still typed. Where `codex queue` fails — no thread yet before
/// the first turn, an older Codex without it — the message is typed.
#[allow(clippy::too_many_arguments)]
pub fn send(
    app: &tauri::AppHandle,
    to: &str,
    message: &str,
    caller: Option<String>,
    force: bool,
    now: bool,
    card: Option<String>,
    title: Option<String>,
) -> Result<(String, Option<Queued>), String> {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    let card = card.map(|id| crate::tasks::written(state, &id).map(|c| c.id)).transpose()?;
    let pane = find(state, to, caller.clone())?;
    if caller.as_deref() == Some(pane.as_str()) {
        return Err("that is the pane this runs in: an agent cannot message itself".into());
    }
    let status = |state: &AppState| {
        let meta = state.meta.lock().unwrap();
        let m = meta
            .get(&pane)
            .filter(|m| m.is_agent())
            .ok_or_else(|| format!("{to} runs no agent: a message would run in its shell as a command"))?;
        Ok::<_, String>((m.status(), m.harness()))
    };
    let (first, harness) = status(state)?;
    cmux_core::handoff::can_receive(first, force).map_err(|e| format!("{to}: {e}"))?;
    let send_now = if now { Some(send_now_keys(state, &pane, to, harness)?) } else { None };
    wait_attached(state, &pane);
    if !state.pty.is_running(&pane) {
        // A remote agent's pane with no terminal is between attaches:
        // reconnecting, waiting for a key, or done. The app cannot tell.
        let remote = state.meta.lock().unwrap().get(&pane).filter(|m| m.remote_command.is_some()).and_then(|m| m.remote_host.clone());
        return Err(match remote {
            Some(host) => format!("{to} on {host} is not attached right now: send again once its pane is back"),
            None => format!("{to}'s terminal has not started yet: show its tab once, then send again"),
        });
    }
    wait_started(state, &pane).map_err(|e| format!("{to}: {e}"))?;
    // As it is once up, not as it was before the wait: still an agent, and
    // perhaps already asking a person something.
    let (status, harness) = status(state)?;
    cmux_core::handoff::can_receive(status, force).map_err(|e| format!("{to}: {e}"))?;
    let to_tab = state.workspace.lock().unwrap().tab_of_pane(&pane).map(|t| t.id.clone());
    let from = caller.as_deref().and_then(|c| sender_in(state, c, to_tab.as_deref()));
    let (paste, enter) = cmux_core::handoff::keystrokes(message, from.as_deref(), harness, cmux_core::handoff::CODEX_READS_KEYS)?;
    let sent = cmux_core::handoff::message_text(message, from.as_deref())?;
    let id = state.next_queued.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut message = Message {
        id,
        message: message.to_string(),
        from,
        card,
        title,
        sent,
        paste,
        enter,
        pushed: false,
        to: To::Type,
    };
    // Behind messages still to be typed, it waits its turn, and the
    // deliverer hands it over then: messages never overtake each other.
    match (now, codex_queue(state, &pane, &message.sent)) {
        (false, Some(queue)) if !to_type(state, &pane) => {
            let ahead = {
                let mut queues = state.queued.lock().unwrap();
                let queue = queues.entry(pane.clone()).or_default();
                message.to = To::Handed;
                state.handed.lock().unwrap().entry(pane.clone()).or_default().hand(id, &message.sent);
                queue.push_back(message);
                queue.len() - 1
            };
            if hand_to_codex(&pane, &queue) {
                crate::commands::broadcast_workspace(app);
                let why = "handed to Codex: it runs as its own turn".into();
                return Ok((pane, Some(Queued { id, ahead, why })));
            }
            unhand(state, &pane, id);
            message = take_back(state, &pane, id).ok_or_else(|| format!("{to} was closed before the message went in"))?;
            message.to = To::Type;
        }
        (false, Some(_)) => message.to = To::Hand,
        _ => {}
    }
    // Not read when forced: the answer would not change, and a read can
    // take seconds.
    if !force {
        if let Some(why) = screen_refusal(app, &pane, harness) {
            return Err(format!("{to} {why}, or send with --force"));
        }
        // At work is Codex's screen alone (#246): Codex takes a message
        // typed mid-turn as a steer, which is what `now` asks for. A
        // working Claude Code still gets it now, and holds it in its input
        // box until its current step ends, or `now` presses its send-now
        // key; and it runs no Stop hook when the person interrupts it with
        // Esc, so a status left at Working would hold every message to
        // that agent.
        let (draft, typed, at_work) = person_in(app, state, &pane, harness);
        let mut queues = state.queued.lock().unwrap();
        let ahead = queues.get(&pane).map_or(0, |q| q.len());
        // Queued, a message sent now goes in once the agent is idle, when
        // nothing holds it: it needs no send-now key then.
        if let Some(why) = cmux_core::handoff::queue_reason(draft, typed, at_work, now, ahead) {
            let queued = Queued { id, ahead, why };
            let queue = queues.entry(pane.clone()).or_default();
            let first = queue.iter().all(|m| m.to == To::Handed);
            queue.push_back(message);
            // One deliverer a pane, for as long as its queue holds a
            // message to type: it ends, under this lock, when none is left.
            if first {
                let (app, pane) = (app.clone(), pane.clone());
                std::thread::spawn(move || deliver(app, pane));
            }
            drop(queues);
            // Its pane shows how many wait (`AgentInfo::queued`).
            crate::commands::broadcast_workspace(app);
            return Ok((pane, Some(queued)));
        }
    }
    // Only a Claude Code at work has the message to push in: an idle one
    // takes it with the Enter. Its status from before the Enter, which
    // starts a turn of an idle one.
    let send_now = send_now.flatten().filter(|_| status == Some(cmux_protocol::AgentStatus::Working));
    let logged = || given(app, &pane, &message);
    if !type_message(app, &pane, harness, &message.paste, &message.enter, send_now.as_deref(), &logged)? {
        not_submitted(app, &pane);
        return Err(format!("{to}: {NOT_SUBMITTED}"));
    }
    Ok((pane, None))
}

/// Logs a message as given to `pane`'s agent: once it is typed, or, handed
/// to Codex, once the turn carrying it starts.
fn given(app: &tauri::AppHandle, pane: &str, m: &Message) {
    let from = m.from.clone().unwrap_or_else(|| "you".into());
    crate::tasks::given(app, cmux_protocol::TaskSource::AgentSend, from, pane, &m.message, m.card.clone(), m.title.clone());
}

/// How long `codex queue` has to answer: it takes under a second, and a
/// send must never hang on whatever `codex` turns out to be.
const QUEUE_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a `codex queue` on a remote has: an ssh session, often on a
/// connection already open, and a login shell there, before the same run.
const REMOTE_QUEUE_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Where a pane's Codex runs, known to be running: here, as process `pid`,
/// whose environment `codex queue` runs with, or on a remote `host`.
#[derive(Clone)]
enum CodexAt {
    Here(u32),
    On(String),
}

/// Where `pane`'s Codex runs, if it is known to be running. Here, the
/// process table says (`agent_live`, its pid). On a remote, the pane is
/// attached to the holder its agent runs under: the run script `exec`s
/// Codex, so the holder, and the attach, end when Codex does. Never one
/// that is not running: a message queued for a thread no Codex has open
/// would run on its next `codex resume`, unasked.
fn codex_running(state: &AppState, pane: &str) -> Option<CodexAt> {
    let attached = state.pty.is_running(pane);
    let meta = state.meta.lock().unwrap();
    let m = meta.get(pane).filter(|m| m.harness() == Some(cmux_protocol::Harness::Codex))?;
    match &m.remote_host {
        None => m.agent_pid.filter(|_| m.agent_live).map(CodexAt::Here),
        Some(host) => (attached && m.remote_command.is_some()).then(|| CodexAt::On(host.clone())),
    }
}

/// How `sent` would reach `pane` with no typing: a running Codex
/// ([`codex_running`]) whose thread is recorded, and the arguments for its
/// `codex queue`. None for anything else, which is typed.
fn codex_queue(state: &AppState, pane: &str, sent: &str) -> Option<(CodexAt, Vec<String>)> {
    let at = codex_running(state, pane)?;
    let session = state.meta.lock().unwrap().get(pane)?.agent_session.clone();
    Some((at, cmux_core::handoff::codex_queue_args(session.as_deref(), sent)?))
}

/// Runs `codex queue` for `pane` ([`codex_queue`]) as its Codex would.
/// Here: its `CODEX_HOME`, where the queue is — a `.zshrc` can set one the
/// app does not have — and the `codex` on its PATH, with that PATH, since
/// an npm `codex` needs the `node` beside it; the app's own when they
/// cannot be read. On a remote, over ssh, under the login shell's
/// (`cmux_core::ssh::codex_queue`). Whether it took the message; why not
/// goes to the log, and the message is typed instead. A run killed at its
/// limit after it wrote the queue is typed too, so that message runs
/// twice: rare, since `codex queue` answers in under a second, and a
/// message lost is worse.
fn hand_to_codex(pane: &str, (at, args): &(CodexAt, Vec<String>)) -> bool {
    let queued = match at {
        CodexAt::Here(pid) => {
            let path = cmux_core::proc_env::process_env_var(*pid, "PATH");
            let program = path
                .as_deref()
                .and_then(|p| cmux_core::external_editor::find_on_path("codex", std::ffi::OsStr::new(p), &[""]))
                .unwrap_or_else(|| "codex".into());
            let env: Vec<(&str, String)> = [("PATH", path), ("CODEX_HOME", cmux_core::proc_env::process_env_var(*pid, "CODEX_HOME"))]
                .into_iter()
                .filter_map(|(k, v)| Some((k, v?)))
                .collect();
            cmux_core::handoff::run_codex_queue(&program, args, &env, QUEUE_LIMIT)
        }
        CodexAt::On(host) => cmux_core::ssh::codex_queue(host, args, REMOTE_QUEUE_LIMIT),
    };
    match queued {
        Ok(()) => true,
        Err(why) => {
            eprintln!("mirador: typing the message to {pane} instead of queueing it: {why}");
            false
        }
    }
}

/// Whether `pane`'s queue holds a message still to be typed: one handed to
/// Codex waits for no one.
fn to_type(state: &AppState, pane: &str) -> bool {
    state.queued.lock().unwrap().get(pane).is_some_and(|q| q.iter().any(|m| m.to != To::Handed))
}

/// Takes message `id` back out of `pane`'s queue, which goes when emptied:
/// a message `codex queue` would not take.
fn take_back(state: &AppState, pane: &str, id: u64) -> Option<Message> {
    let mut queues = state.queued.lock().unwrap();
    let queue = queues.get_mut(pane)?;
    let message = queue.remove(queue.iter().position(|m| m.id == id)?);
    if queue.is_empty() {
        queues.remove(pane);
    }
    message
}

/// How a message handed to Codex ended, for `send --wait`.
#[derive(Clone, Copy)]
pub enum HandedEnd {
    /// The turn that carried it ended, at (ms since the epoch).
    Finished(u64),
    /// Its Codex stopped first.
    Dropped,
}

/// Forgets message `id` as handed to `pane`'s Codex: `codex queue` did not
/// take it, and it is typed instead.
/// Kept when emptied, as every pane's is, for the turns it remembers
/// ended: only [`drop_handed`] removes it, with its Codex.
fn unhand(state: &AppState, pane: &str, id: u64) {
    if let Some(turns) = state.handed.lock().unwrap().get_mut(pane) {
        turns.unhand(id);
    }
}

/// Message `id`, if still in `pane`'s queue, out of it, logged as given and
/// delivered `at` — unless it already was.
fn delivered_at(app: &tauri::AppHandle, state: &AppState, pane: &str, id: u64, at: u64) {
    let Some(message) = take_back(state, pane, id) else { return };
    state.delivered.lock().unwrap().entry(id).or_insert(at);
    crate::commands::broadcast_workspace(app);
    given(app, pane, &message);
}

/// A turn of `pane`'s Codex started on `prompt`, the rollout says: the
/// message it carries, if one was handed to it
/// ([`cmux_core::handoff::HandedTurns::start`]), is delivered now, and leaves
/// the count of those waiting.
pub fn turn_started(app: &tauri::AppHandle, pane: &str, prompt: &str, turn: Option<&str>) {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    let started = state.handed.lock().unwrap().get_mut(pane).and_then(|t| t.start(prompt, turn));
    if let Some(id) = started {
        delivered_at(app, state, pane, id, crate::runs::now_ms());
    }
}

/// Turn `turn` of `pane`'s Codex ended, its user messages `inputs` (a
/// notify's; None from the rollout): the messages it carried
/// ([`cmux_core::handoff::HandedTurns::end`]) are finished `at`, and
/// delivered then too if their start was never seen (a remote Codex, whose
/// rollout is not read here).
pub fn turn_ended(app: &tauri::AppHandle, pane: &str, turn: Option<&str>, inputs: Option<&[String]>, at: u64) {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    // Its end recorded under the same lock it leaves the tracker under, so
    // `queued` never sees it as neither: it would take it for typed.
    let ended = {
        let mut handed = state.handed.lock().unwrap();
        let Some(turns) = handed.get_mut(pane) else { return };
        let ended = turns.end(turn, inputs);
        let mut ends = state.handed_ends.lock().unwrap();
        for &id in &ended {
            ends.insert(id, HandedEnd::Finished(at));
        }
        ended
    };
    for id in ended {
        delivered_at(app, state, pane, id, at);
    }
}

/// Drops what was handed to `pane`'s Codex, now gone: each message dropped,
/// for `send --wait` to say so.
fn drop_turns(state: &AppState, pane: &str) {
    let mut handed = state.handed.lock().unwrap();
    let Some(mut turns) = handed.remove(pane) else { return };
    let mut ends = state.handed_ends.lock().unwrap();
    for id in turns.drop_all() {
        ends.insert(id, HandedEnd::Dropped);
    }
}

/// Drops the messages handed to a Codex that no longer runs in its pane:
/// what it never ran it will not now, as [`deliver`] drops the queue
/// of a pane that runs no agent. Here, once the process table no longer
/// shows it ([`codex_running`]). On a remote, only once the pane is closed
/// or runs no Codex: a detach is often a reconnect, and the Codex there
/// goes on running what it was handed.
pub fn drop_handed(app: &tauri::AppHandle) {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    let panes: Vec<String> = state.handed.lock().unwrap().keys().cloned().collect();
    let gone: Vec<String> = panes
        .into_iter()
        .filter(|pane| {
            let open = state.workspace.lock().unwrap().has_pane(pane);
            let remote_codex = state
                .meta
                .lock()
                .unwrap()
                .get(pane)
                .filter(|m| m.harness() == Some(cmux_protocol::Harness::Codex))
                .map(|m| m.remote_host.is_some());
            match remote_codex {
                Some(true) => !open,
                _ => codex_running(state, pane).is_none(),
            }
        })
        .collect();
    if gone.is_empty() {
        return;
    }
    let mut queues = state.queued.lock().unwrap();
    for pane in &gone {
        let Some(queue) = queues.get_mut(pane) else { continue };
        queue.retain(|m| m.to != To::Handed);
        if queue.is_empty() {
            queues.remove(pane);
        }
    }
    drop(queues);
    for pane in &gone {
        drop_turns(state, pane);
    }
    crate::commands::broadcast_workspace(app);
}

/// The keys `send --now` presses after a message to `pane`'s agent, refused
/// before anything is typed when it has none: Claude Code's send-now
/// (`Some`); none for Codex, which takes a message typed into its turn as
/// a steer (`None`). The person's own binding is read from the
/// `keybindings.json` of the config directory the agent runs with — its
/// account's (`CLAUDE_CONFIG_DIR`, or where its transcript lies), else
/// `~/.claude`. An agent on a remote runs with the file on that machine,
/// which the app does not read: there it is Claude Code's default.
fn send_now_keys(state: &AppState, pane: &str, to: &str, harness: Option<cmux_protocol::Harness>) -> Result<Option<Vec<u8>>, String> {
    use cmux_protocol::Harness;
    match harness {
        Some(Harness::Claude) => {
            let (remote, pid, transcript) = {
                let meta = state.meta.lock().unwrap();
                let m = meta.get(pane);
                (m.is_some_and(|m| m.remote_host.is_some()), m.and_then(|m| m.agent_pid), m.and_then(|m| m.agent_transcript.clone()))
            };
            let dir = (!remote)
                .then(|| state.agent_accounts.lock().unwrap().config_dir(pid, transcript.as_deref()))
                .map(|account| account.or_else(cmux_core::claude_integration::claude_dir));
            let file = dir.flatten().and_then(|dir| std::fs::read_to_string(dir.join("keybindings.json")).ok());
            cmux_core::handoff::send_now_keys(file.as_deref()).map(Some).map_err(|e| format!("{to}: {e}"))
        }
        Some(Harness::Codex) => Ok(None),
        Some(other) => Err(format!("{to} runs {}, which has no send-now: send without --now", other.label())),
        None => Err(format!("{to}'s harness is not known, so it has no send-now: send without --now")),
    }
}

/// A message `send` queued: its id, how many were ahead of it, and why it
/// waits.
pub struct Queued {
    pub id: u64,
    pub ahead: usize,
    pub why: String,
}

/// A message waiting in a pane's queue, with what `send` logs it with.
pub struct Message {
    id: u64,
    message: String,
    from: Option<String>,
    card: Option<String>,
    title: Option<String>,
    /// The text as the agent receives it, header included: what a turn
    /// started by `codex queue` has for its prompt.
    sent: String,
    paste: Vec<u8>,
    enter: Vec<u8>,
    /// The person asked for it now ([`push_queued`]).
    pushed: bool,
    to: To,
}

/// How a queued message is to reach its agent.
#[derive(Clone, Copy, PartialEq, Eq)]
enum To {
    /// Typed by the deliverer.
    Type,
    /// Queued behind messages to type, for a Codex `codex queue` could
    /// take it: the deliverer tries that first, once, else types it.
    Hand,
    /// The deliverer is running `codex queue` for it.
    Handing,
    /// Handed to Codex by `codex queue`: it waits for its turn to start
    /// ([`prompt_seen`]), not to be typed.
    Handed,
}

/// Has [`deliver`] type the messages queued for `pane` now, past what
/// holds them — the person's draft or typing, the agent at work — but
/// never past a person's question: an agent waiting on one, or a screen
/// showing a choice, still holds them. A working Claude Code is pressed
/// its send-now after each (as `send --now`). Only the messages queued
/// now: one sent after waits its turn as before. The mark is on the
/// messages, under the queue's lock, so the deliverer sees it on its next
/// look and it goes with them. How many there are; refused when none.
pub fn push_queued(state: &AppState, pane: &str, to: &str) -> Result<usize, String> {
    let mut queues = state.queued.lock().unwrap();
    let Some(queue) = queues.get_mut(pane).filter(|q| !q.is_empty()) else {
        return Err(format!("{to} has no messages queued"));
    };
    let waiting: Vec<&mut Message> = queue.iter_mut().filter(|m| m.to != To::Handed).collect();
    if waiting.is_empty() {
        return Err(format!(
            "{to}'s queued messages are already with Codex: each runs as its own turn after the one at work, \
             or after the person's next prompt if that turn was interrupted, and none can go in sooner"
        ));
    }
    let count = waiting.len();
    for message in waiting {
        message.pushed = true;
    }
    Ok(count)
}

/// The person's click on an agent's queued messages: [`push_queued`].
#[tauri::command]
pub fn send_queued_now(state: tauri::State<'_, AppState>, pane_id: String) -> Result<usize, String> {
    push_queued(&state, &pane_id, "this agent")
}

/// Whether the person is in `pane`'s way: a draft in its agent's input
/// box (`draft`), and keys typed into it within `TYPING_QUIET`; and, from
/// the same read, whether its screen shows the agent at work
/// (`cmux_core::handoff::at_work_on_screen`). A screen that cannot be read
/// has no draft and shows no work, as `screen_refusal` counts it ready.
fn person_in(app: &tauri::AppHandle, state: &AppState, pane: &str, harness: Option<cmux_protocol::Harness>) -> (bool, bool, bool) {
    let read = crate::server::read_screen_at(app, pane, None, std::time::Duration::from_secs(2)).ok();
    let draft = read.as_ref().is_some_and(|read| draft(state, pane, read, harness));
    let at_work = read.as_ref().is_some_and(|read| cmux_core::handoff::at_work_on_screen(&read.text, harness));
    (draft, typed_lately(state, pane), at_work)
}

/// Whether `screen` shows a person's draft in `pane`'s input box
/// (`cmux_core::handoff::has_draft`, by the cursor and dimness) — only in a pane
/// someone has typed into. A draft comes from typing, and the check rests
/// on where Claude Code and Codex park their cursor: should one park it
/// elsewhere, every box would read as a draft and no message would ever
/// go in. Never typed into, a pane has no person's draft, whatever its
/// cursor says. The limit of that: `typed_at` is in memory, so after a
/// relaunch a draft typed before the quit, its pane's process kept
/// (`persistSessions`), is not seen, and a message would be merged into
/// it — until the person types there again.
fn draft(state: &AppState, pane: &str, read: &crate::ScreenRead, harness: Option<cmux_protocol::Harness>) -> bool {
    if stuck(state, pane, &read.text) {
        return true;
    }
    let typed_in = state.typed_at.lock().unwrap().contains_key(pane);
    typed_in && read.cursor.is_some_and(|at| cmux_core::handoff::has_draft(&read.text, at, &read.after_cursor, harness))
}

/// Whether a message typed into `pane` and left in its input box is still
/// there on `screen`: a draft, whoever typed it, which the next message
/// must not be pasted into (#244). Forgotten once a read shows the box
/// without it — sent by a key, or cleared. Where the box has no glyph
/// (Pi, OpenCode, agy) that is the whole screen as it was, so any redraw
/// of it forgets the message, stuck or not
/// (`cmux_core::handoff::still_in_box`).
fn stuck(state: &AppState, pane: &str, screen: &str) -> bool {
    let mut stuck = state.stuck.lock().unwrap();
    let Some((before, pasted)) = stuck.get(pane) else { return false };
    if cmux_core::handoff::still_in_box(before, pasted, screen) {
        return true;
    }
    stuck.remove(pane);
    false
}

/// Whether the person typed into `pane` within `TYPING_QUIET`.
fn typed_lately(state: &AppState, pane: &str) -> bool {
    state.typed_at.lock().unwrap().get(pane).is_some_and(|t| t.elapsed() < cmux_core::handoff::TYPING_QUIET)
}

/// Types the messages queued for `pane`, oldest first, each once the
/// agent is ready for it and the person is not in the way: about every
/// 500 ms it looks, and types the head of the queue when the agent is
/// neither working nor waiting on a person, its screen shows its input
/// box, empty, and nothing was typed there within `TYPING_QUIET`. Not
/// while it works — as its hooks say, or for Codex its screen: the
/// person's own prompt, just sent, may be that turn, and a message typed
/// into it would not be a prompt of its own — nor would
/// `send --wait` tell its turn from theirs. The limit of the hooks: Claude
/// Code runs no Stop hook when the person interrupts it with Esc, so its
/// status stays Working, and a message queued for it (behind a draft)
/// waits until its next turn ends. One message a look, so the
/// next waits for the box to be empty again. Ends with the queue: emptied,
/// or dropped once the pane is closed or runs no agent. No lock is held
/// across a read or a sleep.
fn deliver(app: tauri::AppHandle, pane: String) {
    use cmux_protocol::AgentStatus;
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    let _dropped_on_panic = DropQueueOnPanic { state, pane: &pane };
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let open = state.workspace.lock().unwrap().all_pane_ids().contains(&pane);
        let agent = state.meta.lock().unwrap().get(&pane).filter(|m| m.is_agent()).map(|m| (m.status(), m.harness()));
        let Some((status, harness)) = agent.filter(|_| open) else {
            state.queued.lock().unwrap().remove(&pane);
            state.stuck.lock().unwrap().remove(&pane);
            drop_turns(state, &pane);
            crate::commands::broadcast_workspace(&app);
            return;
        };
        // The head is the oldest message to type: those handed to Codex
        // wait for their turn, not for this. None left, the deliverer ends.
        let head = {
            let mut queues = state.queued.lock().unwrap();
            let head = queues.get(&pane).and_then(|q| q.iter().find(|m| m.to != To::Handed)).map(|m| (m.id, m.pushed, m.to));
            if head.is_none() && queues.get(&pane).is_some_and(|q| q.is_empty()) {
                queues.remove(&pane);
            }
            head
        };
        let Some((id, pushed, to)) = head else { return };
        if to == To::Hand && hand_queued(&app, state, &pane, id) {
            continue;
        }
        // Pushed, the head goes past the agent's work and the person's
        // draft; never past a question asked of the person.
        let working = status == Some(AgentStatus::Working);
        if status == Some(AgentStatus::NeedsYou) || (working && !pushed) || !state.pty.is_running(&pane) {
            continue;
        }
        // Started again in place, its shell would take the message: the
        // screen may still show the input box of the one before.
        if readiness(state, &pane) == Readiness::Starting {
            continue;
        }
        let Ok(read) = crate::server::read_screen_at(&app, &pane, None, std::time::Duration::from_secs(2)) else {
            continue;
        };
        if cmux_core::handoff::showing_in(&read.text, harness) != cmux_core::handoff::Showing::Composer
            || (cmux_core::handoff::at_work_on_screen(&read.text, harness) && !pushed)
        {
            continue;
        }
        if !pushed && (draft(state, &pane, &read, harness) || typed_lately(state, &pane)) {
            continue;
        }
        // A send-now that cannot be pressed still leaves the message in:
        // the person asked for it, and it goes in after the step.
        let send_now = (pushed && working && harness == Some(cmux_protocol::Harness::Claude))
            .then(|| send_now_keys(state, &pane, &pane, harness).ok().flatten())
            .flatten();
        let keys = {
            let queues = state.queued.lock().unwrap();
            queues.get(&pane).and_then(|q| q.iter().find(|m| m.id == id)).map(|m| (m.paste.clone(), m.enter.clone()))
        };
        let Some((paste, enter)) = keys else { continue };
        let logged = || {
            // Copied out, and logged once the queue's lock is let go.
            let parts = state.queued.lock().unwrap().get(&pane).and_then(|q| q.iter().find(|m| m.id == id)).map(|m| {
                (m.from.clone().unwrap_or_else(|| "you".into()), m.message.clone(), m.card.clone(), m.title.clone())
            });
            if let Some((from, text, card, title)) = parts {
                crate::tasks::given(&app, cmux_protocol::TaskSource::AgentSend, from, &pane, &text, card, title);
            }
        };
        let Ok(went_in) = type_message(&app, &pane, harness, &paste, &enter, send_now.as_deref(), &logged) else { continue };
        take_back(state, &pane, id);
        if !went_in {
            // Not typed again: it is in the box. Out of the queue, failed.
            state.not_submitted.lock().unwrap().insert(id);
            not_submitted(&app, &pane);
            crate::commands::broadcast_workspace(&app);
            continue;
        }
        state.delivered.lock().unwrap().insert(id, crate::runs::now_ms());
        crate::commands::broadcast_workspace(&app);
    }
}

/// Hands message `id`, queued for `pane` behind others, to its Codex now
/// that its turn has come ([`hand_to_codex`]), once: one `codex queue`
/// would not take is typed like any other. Handing during the run, so a
/// turn it starts at once is matched to it ([`prompt_seen`]) while it is
/// still this deliverer's.
fn hand_queued(app: &tauri::AppHandle, state: &AppState, pane: &str, id: u64) -> bool {
    let mark = |f: &dyn Fn(&mut Message)| {
        let mut queues = state.queued.lock().unwrap();
        queues.get_mut(pane).and_then(|q| q.iter_mut().find(|m| m.id == id)).map(|m| {
            f(m);
            m.sent.clone()
        })
    };
    let Some(sent) = mark(&|m| m.to = To::Handing) else { return false };
    state.handed.lock().unwrap().entry(pane.to_string()).or_default().hand(id, &sent);
    let handed = codex_queue(state, pane, &sent).is_some_and(|queue| hand_to_codex(pane, &queue));
    if !handed {
        unhand(state, pane, id);
    }
    mark(&|m| m.to = if handed { To::Handed } else { To::Type });
    if handed {
        crate::commands::broadcast_workspace(app);
    }
    handed
}

/// Drops `pane`'s queue if its deliverer panics. Left behind, a queue no
/// deliverer works would hold every later message for the pane, since a
/// send spawns one only for a queue it starts; dropped, `send --wait`
/// says so as for a closed pane, and the next send starts afresh. Only on
/// a panic: a deliverer that ends normally has removed its queue itself,
/// and by the time this ran a new send could own a new one.
struct DropQueueOnPanic<'a> {
    state: &'a AppState,
    pane: &'a str,
}

impl Drop for DropQueueOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.state.queued.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(self.pane);
        }
    }
}

/// Where a message `send` queued is: still queued, `ahead` of it; typed,
/// or begun by its Codex, at `delivered` (ms since the epoch); or neither
/// — dropped with its pane's queue. And for one handed to Codex, whether
/// the turn carrying it has ended, or its Codex stopped first.
pub fn queued(state: &AppState, id: u64) -> QueuedNow {
    let (ahead, handed_now) = state
        .queued
        .lock()
        .unwrap()
        .values()
        .find_map(|q| q.iter().position(|m| m.id == id).map(|at| (Some(at), matches!(q[at].to, To::Handing | To::Handed))))
        .unwrap_or((None, false));
    // Held, then its end: a message leaves the tracker with its end
    // already recorded (`turn_ended`), so one of the two sees it.
    let held = state.handed.lock().unwrap().values().any(|t| t.holds(id));
    let end = state.handed_ends.lock().unwrap().get(&id).copied();
    QueuedNow {
        ahead,
        delivered: state.delivered.lock().unwrap().get(&id).copied(),
        handed: handed_now || held || end.is_some(),
        finished: match end {
            Some(HandedEnd::Finished(at)) => Some(at),
            _ => None,
        },
        dropped: matches!(end, Some(HandedEnd::Dropped)),
        failed: state.not_submitted.lock().unwrap().contains(&id).then(|| NOT_SUBMITTED.to_string()),
    }
}

/// Where a message `send` queued is ([`queued`]).
pub struct QueuedNow {
    pub ahead: Option<usize>,
    pub delivered: Option<u64>,
    /// Handed to Codex: `send --wait` waits for `finished`, the end of the
    /// turn that carried it, not for the agent's status.
    pub handed: bool,
    pub finished: Option<u64>,
    /// Handed, and dropped with its Codex before its turn ended.
    pub dropped: bool,
    /// Typed, and left in the input box: why it failed.
    pub failed: Option<String>,
}

/// Types a message into `pane`: `paste`, then `enter` on a write of its
/// own once the paste has landed, the person's keys held in between
/// (`Typing`). Every harness is typed into, agy too: its programmatic
/// inputs (`agy -p` with stream-json, `agy acp`) run an agent of their
/// own, headless, and cannot reach the TUI in the pane (#303).
///
/// The message is logged (`logged`, its card made) as the Enter goes, not
/// after: an agent may react at once — a permission prompt, its turn's
/// status — and the board places what it does on the card the message
/// made, which has to be there first.
///
/// Then it checks the message went in ([`submitted`]), and presses Enter
/// once more if it did not: whether it did, `Ok(false)` being typed but
/// left in the input box, never reported as sent; its card then waits on
/// the person, as the pane's ring does. A screen that cannot be read
/// proves nothing either way, and counts as sent, as before.
fn type_message(
    app: &tauri::AppHandle,
    pane: &str,
    harness: Option<cmux_protocol::Harness>,
    paste: &[u8],
    enter: &[u8],
    send_now: Option<&[u8]>,
    logged: &dyn Fn(),
) -> Result<bool, String> {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    // Held from before the screen is read: Codex's read can take seconds,
    // and a key pressed then would land under the paste.
    let typing = Typing::start(state, pane);
    let read = || crate::server::read_screen(app, pane, None, std::time::Duration::from_secs(2)).ok();
    let before = read();
    let status = || state.meta.lock().unwrap().get(pane).and_then(|m| m.status());
    let status_before = status();
    state.pty.write(pane, paste)?;
    if let Some(before) = before.clone().filter(|_| harness == Some(cmux_protocol::Harness::Codex)) {
        // Characters, not bytes: Codex handles one key per character.
        let chars = std::str::from_utf8(paste).map_or(paste.len(), |s| s.chars().count());
        wait_pasted(app, pane, before, chars);
    }
    // Enter on its own read: a TUI that gets it with the paste can take it
    // as part of the paste and leave the message unsent.
    std::thread::sleep(cmux_core::handoff::enter_delay(harness));
    let pasted = before.as_ref().and_then(|_| read());
    state.pty.write(pane, enter)?;
    logged();
    if let Some(keys) = send_now {
        // On a read of its own too, once the Enter has queued the message.
        std::thread::sleep(cmux_core::handoff::enter_delay(harness));
        state.pty.write(pane, keys)?;
    }
    let went_in = match (before, pasted) {
        (Some(before), Some(pasted)) => {
            let looked = || submitted(pane, harness, &read, &before, &pasted, status_before, &status);
            let went_in = looked() || {
                std::thread::sleep(cmux_core::handoff::enter_delay(harness));
                state.pty.write(pane, enter)?;
                looked()
            };
            if !went_in {
                state.stuck.lock().unwrap().insert(pane.to_string(), (before, pasted));
            }
            went_in
        }
        _ => {
            eprintln!("mirador: {pane}'s screen could not be read, so whether the message typed there went in is not known");
            true
        }
    };
    drop(typing);
    if !went_in {
        crate::tasks::record(app, cmux_protocol::TaskEventKind::TurnEnded { pane: pane.to_string(), end: cmux_protocol::TurnEnd::NeedsYou });
    }
    Ok(went_in)
}

/// How long a message typed, then Enter, has to leave its input box. A
/// TUI redraws its box within a frame or two of an Enter, and Codex's
/// paste-burst hold on an Enter is over by `enter_delay`, so this is
/// room for a busy machine or a remote's round trip, kept short because
/// the person's keys are held for it.
const SUBMIT_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether a message typed into `pane`, then Enter, went in within
/// [`SUBMIT_WAIT`]: out of its box, or a turn started — Codex at work on
/// its screen (`cmux_core::handoff::typed_went_in`) — or its hooks report
/// a status it did not have before the Enter, Working or, for a message
/// that raised a permission prompt at once, waiting on a person. A screen
/// that cannot be read now counts as gone in: proof of nothing, as when
/// typing began.
fn submitted(
    pane: &str,
    harness: Option<cmux_protocol::Harness>,
    read: &dyn Fn() -> Option<String>,
    before: &str,
    pasted: &str,
    status_before: Option<cmux_protocol::AgentStatus>,
    status: &dyn Fn() -> Option<cmux_protocol::AgentStatus>,
) -> bool {
    use cmux_protocol::AgentStatus::{NeedsYou, Working};
    let deadline = std::time::Instant::now() + SUBMIT_WAIT;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(150));
        let status = status();
        if status != status_before && matches!(status, Some(Working | NeedsYou)) {
            return true;
        }
        let Some(now) = read() else {
            eprintln!("mirador: {pane}'s screen could not be read after a message was typed there");
            return true;
        };
        if cmux_core::handoff::typed_went_in(before, pasted, &now, harness) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
    }
}

/// Raises the attention ring on `pane` for a message typed there and left
/// in its input box, as a failed turn does (`NotifyKind::Failed`, which a
/// team's tab lets through too).
fn not_submitted(app: &tauri::AppHandle, pane: &str) {
    crate::notify::handle_notification(
        app,
        pane,
        None,
        NOT_SUBMITTED.to_string(),
        Some(cmux_protocol::NotifyKind::Failed),
    );
}

/// What a message typed and left in the input box is reported as.
const NOT_SUBMITTED: &str = "typed but not submitted: the message is still in its input box";

/// Holds the person's keystrokes to `pane` while a message is typed into
/// it (`cmux_core::handoff::KeyHold`), and types them once it is dropped —
/// on every way out, an error's included: a hold left behind would swallow
/// the person's keyboard.
struct Typing<'a> {
    state: &'a AppState,
    pane: String,
}

impl<'a> Typing<'a> {
    fn start(state: &'a AppState, pane: &str) -> Self {
        state.key_hold.lock().unwrap().hold(pane);
        Typing { state, pane: pane.to_string() }
    }
}

impl Drop for Typing<'_> {
    fn drop(&mut self) {
        // Written under the lock, so a key typed meanwhile waits behind them.
        let mut hold = self.state.key_hold.lock().unwrap_or_else(|e| e.into_inner());
        let kept = hold.release(&self.pane);
        if !kept.is_empty() {
            let _ = self.state.pty.write(&self.pane, &kept);
        }
    }
}

/// Reads `pane`'s screen until the paste of `chars` characters written
/// after `before` was read shows there (`cmux_core::handoff::PasteWatch`,
/// which says why). A screen that cannot be read, or a Codex that never
/// shows the paste, must not hang the send, so this returns anyway once
/// the read fails or the budget runs out, and the Enter goes as it would
/// have. The budget grows with the paste (`cmux_core::handoff::paste_wait`,
/// beside the measurement it comes from).
fn wait_pasted(app: &tauri::AppHandle, pane: &str, before: String, chars: usize) {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + cmux_core::handoff::paste_wait(chars);
    let mut watch = cmux_core::handoff::PasteWatch::new(before);
    loop {
        std::thread::sleep(Duration::from_millis(150));
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let Ok(screen) = crate::server::read_screen(app, pane, None, left) else { return };
        if watch.landed(&screen) {
            return;
        }
    }
}

/// An agent [`undisturbed`] let through.
pub struct Undisturbed {
    pub status: Option<cmux_protocol::AgentStatus>,
    pub harness: Option<cmux_protocol::Harness>,
    /// Its screen shows it at work, which for Codex may be all that says
    /// so. Not read when forced.
    pub at_work: bool,
}

/// Whether `pane`'s agent runs, and nobody would be cut short by a command
/// to it: what `team clear` and `team restart --resume` both ask first.
/// Refused, as they report it and why, for a pane running no agent, one
/// whose terminal has not started, and unless `force` one waiting on a
/// person, showing a menu or no input box (`screen_refusal`), or with the
/// person's draft or recent typing. `own` is [`clear_pane`]'s; `verb` is
/// the command, for its words.
pub fn undisturbed(
    app: &tauri::AppHandle,
    pane: &str,
    own: bool,
    force: bool,
    verb: &str,
) -> Result<Undisturbed, (&'static str, String)> {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    let agent = |state: &AppState| {
        let meta = state.meta.lock().unwrap();
        let m = meta.get(pane).filter(|m| m.is_agent()).ok_or(("not running", "it runs no agent".to_string()))?;
        Ok((m.status(), m.harness()))
    };
    agent(state)?;
    wait_attached(state, pane);
    if !state.pty.is_running(pane) {
        // As for a send: a remote agent's pane between attaches.
        let remote = state.meta.lock().unwrap().get(pane).filter(|m| m.remote_command.is_some()).and_then(|m| m.remote_host.clone());
        return Err((
            "not running",
            match remote {
                Some(host) => format!("it is not attached on {host} right now: {verb} again once its pane is back"),
                None => format!("its terminal has not started yet: show its tab once, then {verb} again"),
            },
        ));
    }
    wait_started(state, pane).map_err(|e| ("not running", e))?;
    // As it is once up, not as it was before the wait.
    let (status, harness) = agent(state)?;
    cmux_core::handoff::can_receive(status, force).map_err(|e| ("needs you", e))?;
    let mut at_work = false;
    if !force {
        if let Some(why) = screen_refusal(app, pane, harness) {
            return Err(("needs you", format!("it {why}, or {verb} with --force")));
        }
        let (draft, typed, working) = person_in(app, state, pane, harness);
        if let Some(why) = cmux_core::handoff::person_busy(draft, typed && !own) {
            return Err(("needs you", format!("{why}, or {verb} with --force")));
        }
        at_work = working;
    }
    Ok(Undisturbed { status, harness, at_work })
}

/// Starts the agent in `pane` on a new conversation, by typing its
/// harness's command for that. Refused, with what `team clear` reports
/// and why, for a pane running no agent, one whose terminal has not
/// started, one waiting on a person, showing a menu or no input box unless
/// `force` (`screen_refusal`), and a harness with no such command. A working agent is not refused: the
/// line waits for its turn to end, which is how a lead clears itself last.
///
/// `own` says the pane is the caller's: there, keys typed lately are the
/// person typing this very command (`! mira team clear` in the lead's
/// pane), not someone about to send a message, so they do not refuse it.
/// A draft still does: the line would be merged into it.
pub fn clear_pane(app: &tauri::AppHandle, pane: &str, own: bool, force: bool) -> Result<(), (&'static str, String)> {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    let harness = undisturbed(app, pane, own, force, "clear")?.harness;
    let line = cmux_core::handoff::clear_line(harness).map_err(|e| ("no harness", e))?;
    let typing = Typing::start(state, pane);
    state.pty.write(pane, line.as_bytes()).map_err(|e| ("not running", e))?;
    // Enter on its own read, as `send` does.
    std::thread::sleep(cmux_core::handoff::enter_delay(harness));
    state.pty.write(pane, b"\r").map_err(|e| ("not running", e))?;
    drop(typing);
    // A Pi's or an OpenCode's `/new` moves it to a conversation of its own
    // making, whose id is not cheap to learn: Pi writes the new session's
    // file only on its first message, in a directory every Pi in that
    // project shares, and OpenCode keeps its ids in its server's store. The
    // one Mirador started it on is the cleared one, and a restart must not
    // bring that back: the record goes, and the pane comes back with
    // nothing to resume. An agy's `/clear` the same, until the hook of its
    // new conversation's start records that one. Only this clear is known: a `/new` or a session
    // switch typed in the pane itself leaves the record on the old
    // conversation, which a restart or a save then brings back.
    if cmux_core::handoff::clear_drops_record(harness) {
        if let Some(m) = state.meta.lock().unwrap().get_mut(pane) {
            m.agent_session = None;
        }
        state.session_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Ok(())
}

/// `clear_pane` for the agent `name` means from the caller's tab, as
/// `send` finds it, or the caller itself. Returns its pane.
pub fn clear(app: &tauri::AppHandle, name: Option<&str>, caller: Option<String>, force: bool) -> Result<String, String> {
    use tauri::Manager;
    let state = &*app.state::<AppState>();
    let pane = match name {
        Some(name) => find(state, name, caller.clone())?,
        None => caller.clone().unwrap_or_else(|| state.workspace.lock().unwrap().focused_pane()),
    };
    let label = name.unwrap_or(&pane).to_string();
    clear_pane(app, &pane, caller.as_deref() == Some(pane.as_str()), force).map_err(|(_, why)| format!("{label}: {why}"))?;
    Ok(pane)
}

/// What the agent in `pane` calls itself in a message; none when it is no
/// agent — a person, then.
pub fn sender(state: &AppState, pane: &str) -> Option<String> {
    candidates(state, pane)
        .ok()?
        .into_iter()
        .find(|x| x.pane == pane)
        .and_then(|x| cmux_core::handoff::sender_name(&x))
}

/// [`sender`], as an agent in tab `seen_from` can reply to it: its name
/// from its own tab; from another, `<team>/<name>` when its tab runs a
/// team only it runs, else its pane id — a bare name would find nobody
/// there, or someone else. None when it is no agent.
pub fn sender_in(state: &AppState, pane: &str, seen_from: Option<&str>) -> Option<String> {
    let name = sender(state, pane);
    let ws = state.workspace.lock().unwrap();
    let tab = ws.tab_of_pane(pane);
    if seen_from.is_none() || tab.map(|t| t.id.as_str()) == seen_from {
        return name;
    }
    if !state.meta.lock().unwrap().get(pane).is_some_and(|m| m.is_agent()) {
        return None;
    }
    let team = tab.and_then(|t| t.team.as_ref()).map(|run| run.name.as_str());
    let only = |team: &str| ws.tabs.iter().filter(|t| t.team.as_ref().is_some_and(|r| r.name == team)).count() == 1;
    Some(match (team, name) {
        (Some(team), Some(name)) if only(team) => format!("{team}/{name}"),
        _ => pane.to_string(),
    })
}
