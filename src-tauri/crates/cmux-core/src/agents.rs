//! Which Claude Code session belongs to which pane, and how a pane brings
//! it back after a restart.
//!
//! A hook reports its session with the `MIRA_PANE` it inherited, but that
//! variable is only as good as the process tree it came down. Claude Code
//! can host sessions in a background daemon (`claude --bg`, `claude
//! attach`); the daemon inherits `MIRA_PANE` from whichever pane first
//! started it and hands that to every session it ever runs, so with three
//! tabs attached to three daemon sessions all three claimed the first tab.
//! The terminal a hook runs on cannot be inherited that way, so on unix it
//! is what decides: the pane that owns the hook's tty, or — for a daemon
//! session, whose tty is the daemon's own — the pane whose tty runs
//! `claude attach <job>`.

use std::collections::HashMap;

use cmux_protocol::{AgentInfo, AgentRole, AgentStatus, Harness, NotifyKind};

/// One row of the process table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// Without `/dev/`; `None` for a process with no controlling terminal.
    pub tty: Option<String>,
    pub args: String,
}

/// What a `claude` process in a pane is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeProc {
    /// An interactive session running in the pane itself.
    Foreground,
    /// `claude attach <job>`: a view onto a session the daemon hosts.
    Attach(String),
}

/// The process table, on unix. Windows has no ttys to match on and keeps
/// trusting `MIRA_PANE`, so it gets an empty table.
pub fn process_table() -> Vec<Proc> {
    #[cfg(unix)]
    {
        let output = crate::proc::command("ps")
            .args(["-axww", "-o", "pid=,tty=,args="])
            .output();
        match output {
            Ok(o) => parse_ps(&String::from_utf8_lossy(&o.stdout)),
            Err(_) => Vec::new(),
        }
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

/// Parses `ps -o pid=,tty=,args=`. A tty of `??` (macOS) or `?` (Linux)
/// means none.
pub fn parse_ps(text: &str) -> Vec<Proc> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (pid, rest) = line.split_once(char::is_whitespace)?;
            let rest = rest.trim_start();
            let (tty, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            Some(Proc {
                pid: pid.parse().ok()?,
                tty: (!tty.contains('?')).then(|| tty.trim_start_matches("/dev/").to_string()),
                args: args.trim().to_string(),
            })
        })
        .collect()
}

/// The harness a command line runs, with the words after its program.
///
/// The program may sit behind its interpreter: an npm install runs as
/// `node …/codex`, a pip one as `python3 …/aider` or `python -m aider`.
/// Subcommands that serve rather than converse — `codex mcp-server`,
/// `opencode serve`, Claude Code's own daemon — are not agents: they run
/// for something else, and a pane holding one is not working on anything.
pub fn harness_of(args: &str) -> Option<(Harness, Vec<&str>)> {
    let mut words = args.split_whitespace().peekable();
    let mut program = words.next()?;
    let interpreter = program_name(program);
    if matches!(interpreter, "node" | "bun" | "deno") || interpreter.starts_with("python") {
        // Its own flags, then the script — or, for `python -m`, the module.
        loop {
            let word = words.next()?;
            if word == "-m" {
                program = words.next()?;
                break;
            }
            if !word.starts_with('-') {
                program = word;
                break;
            }
        }
    }
    let name = program_name(program);
    let (_, harness) = HARNESSES.iter().find(|(program, _)| *program == name)?;
    let rest: Vec<&str> = words.collect();
    let serving = rest.first().is_some_and(|sub| {
        matches!(
            *sub,
            "daemon" | "mcp" | "mcp-server" | "app-server" | "serve" | "server" | "web" | "acp"
        ) || sub.starts_with("bg-")
            // Kept to `agy`: other harnesses take a bare prompt, and
            // `codex update the readme` is one.
            || (*harness == Harness::Antigravity && ANTIGRAVITY_TOOLS.contains(sub))
    });
    (!serving).then_some((*harness, rest))
}

/// Each harness by the name of the program that runs it.
const HARNESSES: [(&str, Harness); 14] = [
    ("claude", Harness::Claude),
    ("codex", Harness::Codex),
    ("opencode", Harness::OpenCode),
    ("pi", Harness::Pi),
    ("gemini", Harness::Gemini),
    ("amp", Harness::Amp),
    ("cursor-agent", Harness::CursorAgent),
    ("copilot", Harness::Copilot),
    ("aider", Harness::Aider),
    ("goose", Harness::Goose),
    ("qwen", Harness::Qwen),
    ("crush", Harness::Crush),
    ("droid", Harness::Droid),
    ("agy", Harness::Antigravity),
];

/// `agy`'s subcommands that manage it rather than start a session.
const ANTIGRAVITY_TOOLS: [&str; 13] = [
    "agent",
    "agents",
    "changelog",
    "conversations",
    "help",
    "install",
    "mic-serve",
    "models",
    "plugin",
    "plugins",
    "remote-control",
    "update",
    "usage",
];

/// A program's name without its directory or extension: `codex` for
/// `…/bin/codex.js`, `claude` for `C:\…\claude.exe`.
fn program_name(path: &str) -> &str {
    let name = basename(path);
    [".exe", ".cmd", ".js", ".cjs", ".mjs"]
        .iter()
        .find_map(|ext| name.strip_suffix(ext))
        .unwrap_or(name)
}

/// Classifies a command line as a Claude Code session, if it is one. The
/// daemon's own processes (`claude daemon`, `claude bg-*`) are not.
pub fn classify(args: &str) -> Option<ClaudeProc> {
    let (Harness::Claude, rest) = harness_of(args)? else {
        return None;
    };
    let mut rest = rest.into_iter();
    match rest.next() {
        Some("attach") => rest
            .next()
            .filter(|job| is_safe_id(job))
            .map(|job| ClaudeProc::Attach(job.to_string())),
        _ => Some(ClaudeProc::Foreground),
    }
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether the shell `shell_pid` is running something: another process on
/// its terminal. Typing a command into it then would type into whatever
/// that is — an editor, a dev server — so a team member is only restarted
/// in a pane whose shell is idle. Unknown (no such process, no terminal)
/// is busy: better to refuse than to type blind.
pub fn shell_busy(procs: &[Proc], shell_pid: u32) -> bool {
    let Some(tty) = procs.iter().find(|p| p.pid == shell_pid).and_then(|p| p.tty.as_deref()) else {
        return true;
    };
    procs.iter().any(|p| p.pid != shell_pid && p.tty.as_deref() == Some(tty))
}

/// Pane → tty, from each pane's shell pid.
pub fn pane_ttys(procs: &[Proc], pane_pids: &[(String, u32)]) -> HashMap<String, String> {
    let tty_of: HashMap<u32, &str> = procs
        .iter()
        .filter_map(|p| Some((p.pid, p.tty.as_deref()?)))
        .collect();
    pane_pids
        .iter()
        .filter_map(|(pane, pid)| Some((pane.clone(), tty_of.get(pid)?.to_string())))
        .collect()
}

/// The pane a hook belongs to. `claimed` is the inherited `MIRA_PANE`
/// (already checked to name a live pane), `tty` the hook's terminal, and
/// `job` the daemon job id when the session runs in the background.
///
/// When a tty or job is known it decides, and finding no pane for it means
/// the hook belongs to none: the claim was inherited from somewhere else.
/// Only without either (Windows) does the claim stand.
pub fn hook_pane(
    procs: &[Proc],
    pane_pids: &[(String, u32)],
    claimed: Option<String>,
    tty: Option<&str>,
    job: Option<&str>,
) -> Option<String> {
    let ttys = pane_ttys(procs, pane_pids);
    let pane_on = |wanted: &str| {
        let wanted = wanted.trim_start_matches("/dev/");
        let mut panes: Vec<&String> = ttys
            .iter()
            .filter(|(_, t)| t.as_str() == wanted)
            .map(|(p, _)| p)
            .collect();
        panes.sort();
        panes.first().map(|p| p.to_string())
    };
    if let Some(job) = job {
        // Several panes may attach the same job; the lowest pid (the
        // longest-attached) wins so the answer is stable between hooks.
        let mut attaching: Vec<&Proc> = procs
            .iter()
            .filter(|p| classify(&p.args) == Some(ClaudeProc::Attach(job.to_string())))
            .collect();
        attaching.sort_by_key(|p| p.pid);
        return attaching
            .iter()
            .find_map(|p| p.tty.as_deref().and_then(pane_on));
    }
    if let Some(tty) = tty {
        return pane_on(tty);
    }
    claimed
}

/// An agent the process table shows in a pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningAgent {
    pub harness: Harness,
    pub pid: u32,
    /// Its command line.
    pub args: String,
}

/// Panes whose terminal is running an agent right now, each with the
/// oldest such process on it: the one that was typed in, not whatever it
/// started since (Codex's npm wrapper runs a native `codex` beneath it).
pub fn panes_running_agents(
    procs: &[Proc],
    pane_pids: &[(String, u32)],
) -> HashMap<String, RunningAgent> {
    let mut by_tty: HashMap<&str, (&Proc, Harness)> = HashMap::new();
    for p in procs {
        let Some(tty) = p.tty.as_deref() else { continue };
        let Some((harness, _)) = harness_of(&p.args) else { continue };
        let slot = by_tty.entry(tty).or_insert((p, harness));
        if p.pid < slot.0.pid {
            *slot = (p, harness);
        }
    }
    pane_ttys(procs, pane_pids)
        .into_iter()
        .filter_map(|(pane, tty)| {
            let (p, harness) = by_tty.get(tty.as_str())?;
            Some((pane, RunningAgent { harness: *harness, pid: p.pid, args: p.args.clone() }))
        })
        .collect()
}

/// What Claude Code says about one of its running sessions, in
/// `<config>/sessions/<pid>.json` — what `claude agents` lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClaudeSession {
    pub pid: u32,
    pub session_id: Option<String>,
    /// A background session's job.
    pub job_id: Option<String>,
    /// Its name: one given with `--name` or `/rename`, or else one Claude
    /// Code made up (from the folder at first, then from the conversation).
    pub name: Option<String>,
    /// `busy` or `idle`, as Claude Code last wrote it.
    pub status: Option<AgentStatus>,
    /// What it waits on the person for ("dialog open", "input needed", …),
    /// while it does: Claude Code leaves it out once it stops waiting.
    pub waiting_for: Option<String>,
    /// When Claude Code last wrote `status` or `waiting_for`, in Unix
    /// millis. An older Claude Code writes neither.
    pub status_updated_ms: Option<u64>,
}

/// One session file. Not a documented format: every field is optional,
/// and a name is put on one line, since it is drawn in a single row.
pub fn parse_claude_session(json: &str) -> Option<ClaudeSession> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let text = |key: &str| {
        v[key]
            .as_str()
            .map(one_line)
            .filter(|s| !s.is_empty())
    };
    Some(ClaudeSession {
        pid: u32::try_from(v["pid"].as_u64()?).ok()?,
        session_id: text("sessionId"),
        job_id: text("jobId"),
        name: text("name"),
        status: match v["status"].as_str() {
            Some("busy") => Some(AgentStatus::Working),
            Some("idle") => Some(AgentStatus::Idle),
            _ => None,
        },
        waiting_for: text("waitingFor"),
        status_updated_ms: v["statusUpdatedAt"].as_u64(),
    })
}

/// Every session file in `dir`.
pub fn claude_sessions(dir: &std::path::Path) -> Vec<ClaudeSession> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| parse_claude_session(&std::fs::read_to_string(e.path()).ok()?))
        .collect()
}

/// Where Claude Code keeps its session files. The transcript the hooks
/// reported (`<config>/projects/<project>/<session>.jsonl`) says which
/// config directory the session uses, whatever this app's own home is;
/// without one, the default `~/.claude`.
pub fn sessions_dir(transcript: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    match transcript.and_then(transcript_config_dir) {
        Some(config) => Some(config.join("sessions")),
        None => crate::claude_integration::claude_dir().map(|d| d.join("sessions")),
    }
}

/// The config directory a transcript lies under, when it is where Claude
/// Code writes one: `<config>/projects/<project>/<session>.jsonl`.
pub(crate) fn transcript_config_dir(transcript: &std::path::Path) -> Option<&std::path::Path> {
    let mut up = transcript.ancestors().skip(2);
    let projects = up.next()?;
    (projects.file_name()? == "projects").then(|| up.next())?
}

/// The config directory a Claude Code agent runs with, so the account it
/// is on: `env`, its process's `CLAUDE_CONFIG_DIR`, when set to anything;
/// else the one the transcript its hooks reported lies under; else None,
/// the default account. The process's is first: it is what Claude Code
/// was started with, and it is known before the first hook fires.
pub fn claude_config_dir(env: Option<&str>, transcript: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    match env.map(str::trim).filter(|e| !e.is_empty()) {
        Some(env) => crate::config::expand_tilde(env).map(Into::into),
        None => transcript.and_then(transcript_config_dir).map(Into::into),
    }
}

/// The session a pane's Claude Code is: the one its process is (`pid`),
/// else the one its hooks recorded (`agent_session`), else the background
/// job it attaches (`args`, its command line).
pub fn find_claude_session<'a>(
    sessions: &'a [ClaudeSession],
    pid: Option<u32>,
    agent_session: Option<&str>,
    args: Option<&str>,
) -> Option<&'a ClaudeSession> {
    if let Some(found) = pid.and_then(|pid| sessions.iter().find(|s| s.pid == pid)) {
        return Some(found);
    }
    let attached = match args.and_then(classify) {
        Some(ClaudeProc::Attach(job)) => Some(job),
        _ => None,
    };
    let (kind, id) = agent_session.and_then(|s| s.split_once(':')).unzip();
    let job = attached.as_deref().or(id.filter(|_| kind == Some("claude-bg")));
    let session = id.filter(|_| kind == Some("claude-fg"));
    sessions.iter().find(|s| {
        (job.is_some() && s.job_id.as_deref() == job)
            || (session.is_some() && s.session_id.as_deref() == session)
    })
}

/// How long an agent pane may go without its `claude` appearing in the
/// process table before it stops counting as an agent.
pub const START_GRACE: std::time::Duration = std::time::Duration::from_secs(20);

/// Whether the poller should forget a pane's agent: everything that makes
/// it one (session, role, the launch mark) and its status.
///
/// `running`: its `claude` is in the process table now. `seen`: it has been
/// this run. `typing`: a resume is still to be typed in. `waited`: how long
/// since it was started or resumed, when it was.
///
/// One that ran and stopped was exited. One that never showed up in the
/// grace period was never going to: a role pane restored with no
/// conversation to resume (nothing types `claude`), or a resume Claude
/// refused ("No conversation found") and exited before the poller looked.
/// Without this, such panes stayed agents for good — listed under Agents,
/// counted on their tab, with no Claude anywhere.
pub fn forget_agent(
    running: bool,
    seen: bool,
    typing: bool,
    waited: Option<std::time::Duration>,
) -> bool {
    if running || typing {
        return false;
    }
    seen || waited.is_some_and(|w| w >= START_GRACE)
}

/// What an agent's own terminal title says it is working on, for its tile:
/// Claude Code titles its terminal with its session's name or a summary of
/// the task, behind a status glyph it animates (`✳`, `✶`, `⠂`, …). The
/// glyph is dropped, and so is a title that says nothing the tile does not
/// already — empty, the harness's own name or program, or the agent's role
/// or session name (`shown`).
pub fn title_topic(title: &str, harness: Harness, shown: &[Option<&str>]) -> Option<String> {
    let topic = title
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim();
    let same = |other: &str| topic.eq_ignore_ascii_case(other);
    let program = HARNESSES.iter().find(|(_, h)| *h == harness).map(|(p, _)| *p);
    if topic.is_empty()
        || same(harness.label())
        || program.is_some_and(same)
        || shown.iter().flatten().any(|s| same(s))
    {
        return None;
    }
    Some(topic.to_string())
}

/// What an agent is called in the sidebar and on the wall — its team
/// name, its session's name, its role, else its harness — as `agentLabel`
/// in `bindings.ts` has it.
pub fn label(agent: &AgentInfo) -> &str {
    agent
        .member
        .as_deref()
        .or(agent.name.as_deref())
        .or(agent.role.as_deref())
        .unwrap_or(agent.harness.label())
}

/// The title a notification from a pane is shown with. An agent's names
/// the agent and its tab (`reviewer · api`): Claude Code titles every one
/// of its alerts just "Claude Code", which says nothing about which of
/// several agents wants you. Any other pane keeps the title it sent.
pub fn notification_title(agent: Option<&AgentInfo>, tab: &str, sent: Option<String>) -> Option<String> {
    match agent {
        Some(agent) => Some(format!("{} · {tab}", label(agent))),
        None => sent,
    }
}

/// The model an agent's command line asks for: `--model x`,
/// `--model=x`, or `-m x` (Codex, Gemini CLI, OpenCode). Only the words
/// after the program are read, so `python -m aider` names no model.
pub fn model_flag(args: &str) -> Option<String> {
    let (_, rest) = harness_of(args)?;
    let mut words = rest.into_iter();
    while let Some(word) = words.next() {
        if word == "--model" || word == "-m" {
            return words.next().map(String::from);
        }
        if let Some(model) = word.strip_prefix("--model=") {
            return Some(model.to_string());
        }
    }
    None
}

/// What a `mira claude-hook` event says the agent is doing now; `None`
/// leaves it as it was.
///
/// A Notification is either Claude blocked on the human (a permission
/// prompt, a question) or the reminder that it has been idle a while, which
/// changes nothing — it already stopped. Claude Code names the kind in
/// `notification_type`; without it the message is all there is.
/// Whether a hook says the agent's process (re)started its session: a
/// `session-start`, except the one Claude Code sends after compacting,
/// from the same process with its background shells still running. One
/// with no `source`, from an older `mira`, counts as a start.
pub fn marks_session_start(event: &str, source: Option<&str>) -> bool {
    event == "session-start" && source != Some("compact")
}

pub fn hook_status(
    event: &str,
    notification_type: Option<&str>,
    message: Option<&str>,
) -> Option<AgentStatus> {
    match event {
        "prompt-submit" | "post-tool" => Some(AgentStatus::Working),
        "stop" | "stop-failure" | "session-start" => Some(AgentStatus::Idle),
        "notification" => match notification_type {
            Some("permission_prompt" | "elicitation_dialog") => Some(AgentStatus::NeedsYou),
            Some(_) => None,
            None if message.is_some_and(|m| m.contains("waiting for your input")) => None,
            None => Some(AgentStatus::NeedsYou),
        },
        _ => None,
    }
}

/// What a `mira claude-hook` event's notification is about; `None` for
/// an event that raises none. A Notification is the agent needing the
/// person when [`hook_status`] says so, and otherwise a reminder.
pub fn hook_notify_kind(event: &str, notification_type: Option<&str>, message: Option<&str>) -> Option<NotifyKind> {
    match event {
        "notification" => Some(match hook_status(event, notification_type, message) {
            Some(AgentStatus::NeedsYou) => NotifyKind::NeedsYou,
            _ => NotifyKind::Reminder,
        }),
        "stop" => Some(NotifyKind::TurnEnded),
        "stop-failure" => Some(NotifyKind::Failed),
        _ => None,
    }
}

/// The directory a `mira claude-hook` event reports Claude Code started
/// in, for its pane; `None` for any other. Only a SessionStart from a
/// `startup` or a `resume` says it: that is where Claude was launched,
/// where its conversation is kept, and so where a restored pane must run
/// `claude --resume`. Every later hook's `cwd` follows the agent's own
/// `cd` — into a worktree, say — and a pane saved there resumed in a
/// directory whose project holds no such conversation. A `clear` or a
/// `compact` restarts nothing, and an unnamed source is not trusted.
pub fn claude_launch_cwd(event: &str, source: Option<&str>, cwd: Option<&str>) -> Option<String> {
    match (event, source) {
        ("session-start", Some("startup" | "resume")) => cwd.map(String::from),
        _ => None,
    }
}

/// Whether a `SessionEnd` hook's `reason` says the person ended Claude
/// Code, which `mira claude-hook session-end` then reports: at an idle
/// prompt, `/exit`, Ctrl+C twice and Ctrl+D twice all report
/// `prompt_input_exit`, and logging out reports `logout`. Not `other`:
/// closing the classic console window Claude ran in (`WM_CLOSE`) reported
/// it about a second later, and an end that is not the person's must not
/// forget a chat. Keeping the session on `other` is the cautious choice,
/// not a fix seen to work across a reboot. With `clear` and `resume` it
/// goes on in another session, whose hooks report that one; a reason not
/// known here is taken to go on too. Forgetting a Claude that is still
/// running would take its role, and so its limits, from its next resume;
/// not forgetting one that exited only brings its conversation back.
pub fn session_end_exits(reason: Option<&str>) -> bool {
    matches!(reason, Some("prompt_input_exit" | "logout"))
}

/// The harness an agent started without a role runs: Claude Code unless
/// asked for another, which must be one Mirador knows how to start plain —
/// Codex, Pi, OpenCode or Antigravity. A role names its own.
pub fn plain_harness(harness: Option<Harness>) -> Result<Harness, String> {
    match harness.unwrap_or(Harness::Claude) {
        h @ (Harness::Claude | Harness::Codex | Harness::Pi | Harness::OpenCode | Harness::Antigravity) => Ok(h),
        h => Err(format!("an agent without a role is Claude Code, Codex, Pi, OpenCode or Antigravity, not {}", h.label())),
    }
}

/// Refuses `plain`, a harness started without a role, for a remote: only
/// Claude Code is done there yet.
pub fn refuse_plain_on_remote(plain: Harness) -> Result<(), String> {
    if plain == Harness::Claude {
        return Ok(());
    }
    Err(format!("{} on a remote is not done yet: start Claude Code there", plain.label()))
}

/// The command line that starts an agent in a shell pane: Claude Code, or
/// the role's harness, with the role's model and prompt, and the task as
/// its first message; without a role, `plain` ([`plain_harness`]). `quote`
/// quotes one argument for the pane's shell.
///
/// The prompt is the role's whole prompt (its own, then its way of
/// working's). Claude Code reads it from `prompt_file` when there is one —
/// a prompt is paragraphs, and a file keeps them — and Codex takes it as
/// its `developer_instructions`, a TOML string whose newlines are escapes:
/// from `prompt_file`, which then holds the whole override
/// ([`codex_instructions`]) and is read with `$(…)` — so only for a shell
/// that takes it (`pty::shell::takes_command_substitution`) — or inline
/// without one.
/// `settings_file` holds a Claude Code role to its MCP servers, plugins,
/// skills and tools (`role_limits`).
///
/// `socket` is Mirador's own, with the permissions profile Codex would
/// otherwise run on ([`codex_base_profile`]): Codex's sandbox refuses every
/// Unix socket, so without it the `mira` a Codex agent runs cannot reach
/// the app. Codex is given that same profile plus the socket and nothing
/// else — its network goes through Codex's proxy, which lets out only what
/// the profile already allowed.
///
/// `notify` is the `notify` a Codex is given ([`codex_notify_argv`]): how
/// Mirador learns each turn's thread where it cannot read the process's
/// open files (Windows), the person's own notify still run after it.
///
/// The task is the first message: an argument of its own for Claude Code
/// and Codex; for Pi too, after `--`, the end of its options, so a task
/// starting with `-` is not read as one; and `--prompt` for OpenCode,
/// whose TUI takes no message otherwise; and `-i` for agy, which runs it
/// and stays interactive.
///
/// An Antigravity role's prompt is in [`AGY_PROMPT`], which this line
/// leaves out: agy takes no prompt on its command line, and how a variable
/// is set for one command depends on the shell, so [`with_launch_env`]
/// puts it on.
///
/// `session` is the conversation a Pi or an OpenCode works in, an id
/// Mirador picks ([`new_session`]) so that it can resume it later
/// ([`restore_command`]): each takes one to create, or to continue —
/// Pi's `--session-id`, OpenCode's `--session`. Other harnesses ignore it.
///
/// It is typed in, so every argument is put on one line and loses its
/// control characters: a newline would submit the line half-quoted, and a
/// stray `^C` would be read as a keystroke before the shell ever saw quotes.
#[allow(clippy::too_many_arguments)]
pub fn launch_command(
    role: Option<&AgentRole>,
    plain: Harness,
    prompt: Option<&str>,
    prompt_file: Option<&std::path::Path>,
    settings_file: Option<&std::path::Path>,
    task: Option<&str>,
    socket: Option<(&str, &std::path::Path)>,
    notify: Option<&[String]>,
    session: Option<&str>,
    quote: impl Fn(&str) -> String,
) -> String {
    let harness = role.map_or(plain, |r| r.harness);
    let mut line = String::new();
    // An OpenCode role's model and prompt are its config, which only a
    // server of its own reads: the shared one started with another.
    if let (Harness::OpenCode, Some(role)) = (harness, role) {
        let prompt = prompt.map(str::trim).filter(|p| !p.is_empty());
        line.push_str(&format!("OPENCODE_CONFIG_CONTENT={} ", quote(&opencode_config(role, prompt, prompt_file))));
    }
    line.push_str(match harness {
        Harness::Codex => "codex",
        Harness::Pi => "pi",
        Harness::OpenCode if role.is_some() => "opencode --standalone",
        Harness::OpenCode => "opencode",
        Harness::Antigravity => "agy",
        _ => "claude",
    });
    let arg = |line: &mut String, flag: &str, value: &str| {
        let value = one_line(value);
        if value.is_empty() {
            return;
        }
        if !flag.is_empty() {
            line.push(' ');
            line.push_str(flag);
        }
        line.push(' ');
        line.push_str(&quote(&value));
    };
    let prompt = prompt.map(str::trim).filter(|p| !p.is_empty());
    if let Some(role) = role.filter(|_| harness != Harness::OpenCode) {
        arg(&mut line, "--model", role.model.as_deref().unwrap_or(""));
        if let Some(effort) = &role.effort {
            match harness {
                Harness::Codex => arg(&mut line, "-c", &format!("model_reasoning_effort={}", toml_string(effort))),
                Harness::Pi => arg(&mut line, "--thinking", effort),
                _ => arg(&mut line, "--effort", effort),
            }
        }
        match harness {
            // Its `--append-system-prompt` takes text, or a file's path,
            // whose contents it reads.
            Harness::Pi => {
                match (prompt_file, prompt) {
                    (Some(file), _) => arg(&mut line, "--append-system-prompt", &file.to_string_lossy()),
                    (None, Some(prompt)) => arg(&mut line, "--append-system-prompt", prompt),
                    (None, None) => {}
                }
                arg(&mut line, "--name", &role.name);
            }
            // Its model and effort only: its prompt is in the environment.
            Harness::Antigravity => {}
            Harness::Codex => {
                arg(&mut line, "--profile", role.profile.as_deref().unwrap_or(""));
                // The file alone is enough: a resume passes the one the
                // pane started with, whose prompt is not at hand.
                match (prompt_file, prompt) {
                    // Read by the shell as one word: what is typed stays
                    // short whatever the prompt's length (`codex_instructions`).
                    // `command`, so a `cat` aliased to something else is
                    // not the one run.
                    (Some(file), _) => {
                        line.push_str(&format!(" -c \"$(command cat {})\"", quote(&file.to_string_lossy())))
                    }
                    (None, Some(prompt)) => arg(&mut line, "-c", &codex_instructions(prompt)),
                    (None, None) => {}
                }
            }
            _ => {
                match (prompt, prompt_file) {
                    (Some(_), Some(file)) => arg(&mut line, "--append-system-prompt-file", &file.to_string_lossy()),
                    (Some(prompt), None) => arg(&mut line, "--append-system-prompt", prompt),
                    (None, _) => {}
                }
                if let Some(file) = settings_file {
                    arg(&mut line, "--settings", &file.to_string_lossy());
                }
                arg(&mut line, "--name", &role.name);
            }
        }
    }
    // A plain Claude Code has settings too: the `mira` it may run unasked
    // (`role_limits::mira_rules`), and on a remote the hooks Mirador
    // writes for it there.
    if let (None, Harness::Claude, Some(file)) = (role, harness, settings_file) {
        arg(&mut line, "--settings", &file.to_string_lossy());
    }
    // Any Codex, a role's or plain, may reach the app.
    if let (Harness::Codex, Some((base, socket))) = (harness, socket) {
        arg(&mut line, "-c", "default_permissions=\"mirador\"");
        arg(&mut line, "-c", &format!("permissions.mirador.extends={}", toml_string(base)));
        let socket = toml_string(&socket.to_string_lossy());
        arg(&mut line, "-c", &format!("permissions.mirador.network.unix_sockets={{{socket}=\"allow\"}}"));
        // Network on, but only through the proxy: it lets out the domains
        // the base allows, and the socket above.
        arg(&mut line, "-c", "permissions.mirador.network.enabled=true");
        arg(&mut line, "-c", "features.network_proxy=true");
    }
    if let (Harness::Codex, Some(notify)) = (harness, notify) {
        arg(&mut line, "-c", &codex_notify_override(notify));
    }
    // Unquoted, as a resume types it ([`restore_command`]): only a plain
    // id is written at all.
    match (harness, session.filter(|id| is_safe_id(id))) {
        (Harness::Pi, Some(id)) => line.push_str(&format!(" --session-id {id}")),
        (Harness::OpenCode, Some(id)) => line.push_str(&format!(" --session {id}")),
        _ => {}
    }
    let message = match harness {
        Harness::OpenCode => "--prompt",
        // `-i` runs it, then stays interactive.
        Harness::Antigravity => "-i",
        Harness::Pi => "--",
        _ => "",
    };
    arg(&mut line, message, task.unwrap_or(""));
    line
}

/// `line`, a [`launch_command`] built from the same `role`, `plain` and
/// `prompt_file`, run with the variable its start needs, by `set_env`: the
/// shell's way to set one for one command ([`crate::pty::shell::env_for`]),
/// None where it has none. Only an Antigravity role needs one: agy has no
/// flag for a prompt, so its SessionStart hook reads the file
/// [`AGY_PROMPT`] names (`mira agy-hook`) and gives it to agy as a system
/// message. A shell that cannot set it — cmd, which has no way to put the
/// shell's own back after — refuses the start, rather than starting an agy
/// with none of its role's prompt.
pub fn with_launch_env(
    role: Option<&AgentRole>,
    plain: Harness,
    prompt_file: Option<&std::path::Path>,
    line: String,
    set_env: impl Fn(&str, &str, &str) -> Option<String>,
) -> Result<String, String> {
    let harness = role.map_or(plain, |r| r.harness);
    let (Harness::Antigravity, Some(_), Some(file)) = (harness, role, prompt_file) else {
        return Ok(line);
    };
    let file = file.to_string_lossy();
    set_env(AGY_PROMPT, &file, &line).ok_or_else(|| {
        format!(
            "an Antigravity role's prompt reaches agy in {AGY_PROMPT}, which this shell cannot set for one command \
             ({file}): cmd has no way to; set PowerShell or a POSIX shell as Mirador's shell"
        )
    })
}

/// The config an OpenCode role runs with, given in `OPENCODE_CONFIG_CONTENT`
/// on top of the person's own: its model, and an agent named after the
/// role, the default, whose prompt is the role's — from `prompt_file`
/// through OpenCode's `{file:…}`, so the line typed stays short, else
/// inline. Both checked against OpenCode 2.0.31's own resolved config.
pub fn opencode_config(role: &AgentRole, prompt: Option<&str>, prompt_file: Option<&std::path::Path>) -> String {
    let mut config = serde_json::Map::new();
    if let Some(model) = &role.model {
        config.insert("model".into(), model.as_str().into());
    }
    let prompt = prompt_file.map(|f| format!("{{file:{}}}", f.display())).or(prompt.map(str::to_string));
    if let Some(prompt) = prompt {
        let agent = serde_json::json!({ "mode": "primary", "prompt": prompt });
        config.insert("agent".into(), serde_json::json!({ role.name.as_str(): agent }));
        config.insert("default_agent".into(), role.name.as_str().into());
    }
    serde_json::Value::Object(config).to_string()
}

/// The permissions profile a Codex started in `cwd` runs on, read from the
/// person's Codex `config` (its text; `None` when there is no file): the
/// base Mirador's own profile extends, so allowing its socket loosens
/// nothing else. `None` means add nothing — a config that does not parse,
/// one on the older `sandbox_mode` (Codex then ignores profiles), or full
/// access (which no profile can extend, and which reaches the socket
/// anyway). With no profile named, it is Codex's own default: the
/// workspace one for a trusted project — `cwd`, or the repository it is
/// in — and read-only for any other, or when `cwd` is not known.
///
/// `profile` is the text of the role's `--profile`, `<name>.config.toml`
/// beside config.toml: what it says wins over config.toml, as it does in
/// Codex. One that does not parse is not guessed at either.
pub fn codex_base_profile(config: Option<&str>, cwd: Option<&std::path::Path>, profile: Option<&str>) -> Option<String> {
    let config: toml::Table = toml::from_str(config.unwrap_or_default()).ok()?;
    let profile: Option<toml::Table> = match profile {
        Some(text) => Some(toml::from_str(text).ok()?),
        None => None,
    };
    for table in profile.iter().chain([&config]) {
        if table.contains_key("sandbox_mode") {
            return None;
        }
        if let Some(profile) = table.get("default_permissions") {
            return profile.as_str().filter(|p| *p != ":danger-full-access").map(String::from);
        }
    }
    let Some(cwd) = cwd else { return Some(":read-only".into()) };
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let repo = cwd.ancestors().find(|d| d.join(".git").exists());
    let trusted = config.get("projects").and_then(|p| p.as_table()).is_some_and(|projects| {
        projects.iter().any(|(path, project)| {
            let path = std::path::Path::new(path);
            (path == cwd || Some(path) == repo) && project.get("trust_level").and_then(|t| t.as_str()) == Some("trusted")
        })
    });
    Some(if trusted { ":workspace" } else { ":read-only" }.to_string())
}

/// `text` as a TOML basic string on one line: every control character an
/// escape, so a multi-line prompt survives being typed into a shell.
fn toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => {}
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A Codex role's prompt as the `-c` override that sets it. Typed inline
/// it makes a line as long as the prompt, and a line over 1 KB typed into
/// a shell is not safe: a tty still in cooked mode — a shell yet to reach
/// its prompt — holds 1024 bytes of a line and drops the rest, and a
/// resize while a line editor works through that much input garbles it.
/// So where the shell can, it goes in a file the shell reads it from
/// ([`launch_command`]'s `prompt_file`).
pub fn codex_instructions(prompt: &str) -> String {
    format!("developer_instructions={}", toml_string(prompt.trim()))
}

/// The `notify` program a Codex runs after each turn, from the person's
/// Codex `config` and the role's `profile` file (their text), the profile
/// winning as it does in Codex. None when neither sets one, or what is
/// set is not a list of strings.
pub fn codex_user_notify(config: Option<&str>, profile: Option<&str>) -> Option<Vec<String>> {
    [profile, config].into_iter().flatten().find_map(|text| {
        let table: toml::Table = toml::from_str(text).ok()?;
        let argv: Vec<String> = table.get("notify")?.as_array()?.iter().map(|a| a.as_str().map(String::from)).collect::<Option<_>>()?;
        Some(argv).filter(|a| !a.is_empty())
    })
}

/// The `notify` Mirador gives a Codex: `mira codex-notify`, which records
/// the turn's thread for the pane, then runs `theirs` — the person's own
/// notify — after `--`. Theirs already being ours (a resumed Codex, a
/// config someone copied a launch into) is unwrapped, not nested.
pub fn codex_notify_argv(mira: &std::path::Path, theirs: Option<Vec<String>>) -> Vec<String> {
    let theirs = theirs.map(|t| codex_notify_inner(&t).unwrap_or(t)).unwrap_or_default();
    let mut argv = vec![mira.to_string_lossy().into_owned(), "codex-notify".into()];
    if !theirs.is_empty() {
        argv.push("--".into());
        argv.extend(theirs);
    }
    argv
}

/// The person's own notify inside one of ours ([`codex_notify_argv`]), at
/// any path and however deeply wrapped: empty for none. None when `argv`
/// is not ours.
pub fn codex_notify_inner(argv: &[String]) -> Option<Vec<String>> {
    let ours = |argv: &[String]| {
        argv.len() >= 2
            && argv[1] == "codex-notify"
            && std::path::Path::new(&argv[0]).file_stem().is_some_and(|s| s == "mira")
    };
    if !ours(argv) {
        return None;
    }
    let mut theirs = argv.to_vec();
    while ours(&theirs) {
        theirs = theirs.iter().skip(2).skip_while(|a| *a == "--").cloned().collect();
    }
    Some(theirs)
}

/// What `mira codex-notify` was given: the person's notify after an
/// optional `--`, then Codex's JSON last.
pub fn split_codex_notify(args: &[String]) -> (&[String], Option<&str>) {
    let Some((json, theirs)) = args.split_last() else { return (&[], None) };
    let theirs = theirs.strip_prefix(&["--".to_string()][..]).unwrap_or(theirs);
    (theirs, Some(json.as_str()))
}

/// `argv` as Codex's `-c notify=[…]`. Each item is a TOML literal string
/// where it can be: no double quotes for Windows PowerShell 5.1 to strip
/// from a native command's argument, and a Windows path's backslashes as
/// they are. One holding `'` or a control character is a basic string.
pub fn codex_notify_override(argv: &[String]) -> String {
    let items: Vec<String> = argv
        .iter()
        .map(|a| if a.contains('\'') || a.chars().any(char::is_control) { toml_string(a) } else { format!("'{a}'") })
        .collect();
    format!("notify=[{}]", items.join(","))
}

/// The program `harness` runs, which is also how a role file names it.
pub fn program_of(harness: Harness) -> &'static str {
    HARNESSES.iter().find(|(_, h)| *h == harness).map(|(p, _)| *p).expect("every harness has a program")
}

/// The harness a role names, by its program (`codex`, `cursor-agent`) or
/// as Mirador spells it (`openCode`, `cursorAgent`), in any case.
pub fn harness_named(name: &str) -> Option<Harness> {
    let name = name.trim().to_ascii_lowercase();
    HARNESSES
        .iter()
        .find(|(program, harness)| {
            *program == name
                || serde_json::to_value(harness)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_ascii_lowercase))
                    .is_some_and(|spelled| spelled == name)
        })
        .map(|(_, harness)| *harness)
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The `agent_session` value recorded for a hook: `claude-fg:<session>` for
/// a session in the pane, `claude-bg:<job>` for one the daemon hosts.
///
/// Not `claude:<session>`: that is what versions before this wrote, using
/// the inherited pane id, so a daemon session could be filed under any pane
/// as a plain session id. Auto-resuming one of those could start a second
/// process on a conversation the daemon is still running — see
/// [`legacy_resume_command`].
pub fn session_record(session_id: &str, job: Option<&str>) -> Option<String> {
    match job {
        Some(job) if is_safe_id(job) => Some(format!("claude-bg:{job}")),
        Some(_) => None,
        None if is_safe_id(session_id) => Some(format!("claude-fg:{session_id}")),
        None => None,
    }
}

/// The `agent_session` value for a Codex holding `rollout` open:
/// `codex:<thread>`, the id `codex resume` takes.
pub fn codex_record(rollout: &std::path::Path) -> Option<String> {
    crate::codex_trail::rollout_id(rollout).map(|id| format!("codex:{id}"))
}

/// A new conversation id for `harness`, where Mirador picks it up front
/// rather than learning it: a UUID for Pi (which takes any id of letters,
/// digits, `-`, `_` and `.`, starting and ending with a letter or digit),
/// and for OpenCode the same hex after `ses_`, the prefix it requires.
/// None for a harness that names its own.
pub fn new_session(harness: Harness) -> Option<String> {
    let id = uuid::Uuid::new_v4();
    match harness {
        Harness::Pi => Some(id.to_string()),
        Harness::OpenCode => Some(format!("ses_{}", id.simple())),
        _ => None,
    }
}

/// The `agent_session` value for a Pi or an OpenCode started on the
/// conversation `id`: `pi:<id>`, `opencode:<id>`.
pub fn session_of(harness: Harness, id: &str) -> Option<String> {
    match harness {
        Harness::Pi => Some(format!("pi:{id}")),
        Harness::OpenCode => Some(format!("opencode:{id}")),
        _ => None,
    }
}

/// The harness a hook event comes from, by its program's name: one whose
/// events Mirador takes — Claude Code (`mira claude-hook`), and Codex, Pi,
/// OpenCode or Antigravity (`mira agent-hook`, `mira agy-hook`).
pub fn hook_harness(agent: &str) -> Option<Harness> {
    harness_named(agent).filter(|h| {
        matches!(h, Harness::Claude | Harness::Codex | Harness::Pi | Harness::OpenCode | Harness::Antigravity)
    })
}

/// The `agent_session` value a hook of `harness` records for its session
/// `id`: Claude Code's [`session_record`], `codex:<thread>`, `pi:<id>`,
/// `opencode:<id>`, `antigravity:<id>`. None for an id that is not one:
/// it is typed into a shell on restore.
pub fn hook_record(harness: Harness, id: &str, job: Option<&str>) -> Option<String> {
    match harness {
        Harness::Claude => session_record(id, job),
        Harness::Codex => crate::codex_trail::thread_id(id).map(|thread| format!("codex:{thread}")),
        Harness::Pi | Harness::OpenCode if is_safe_id(id) => session_of(harness, id),
        Harness::Antigravity if is_safe_id(id) => Some(format!("antigravity:{id}")),
        _ => None,
    }
}

/// Whether a hook's session `id` may become its pane's record. Any
/// harness's may, and a Codex's too unless the Codex home it can be
/// looked for in, `codex_home`, is known to lack it
/// ([`crate::codex_trail::thread_gone`]): a `notify` also comes for
/// threads Codex never saves, and a pane that recorded one came back
/// typing a `codex resume` Codex answered with "No saved session found".
/// A thread that may not leaves the pane's record as it was.
///
/// Only a known absence refuses. A home with no `sessions` may not be the
/// one the pane's Codex uses, and `None` — no home here to look in, the
/// pane's Codex running on a remote, whose rollouts are on the remote —
/// tells nothing either: both record, as every thread did before.
pub fn records_session(harness: Harness, id: &str, codex_home: Option<&std::path::Path>) -> bool {
    harness != Harness::Codex || codex_home.is_none_or(|home| !crate::codex_trail::thread_gone(home, id))
}

/// Whether a hook of `harness` may write into a pane running `running`.
/// Claude Code's may into any — its hooks are how a pane is known to run
/// it. Any other's only into a pane known to run that harness: its record
/// in another pane would type its resume into it on the next launch.
pub fn hook_fits(harness: Harness, running: Option<Harness>) -> bool {
    harness == Harness::Claude || running == Some(harness)
}

/// The harness an `agent_session` record resumes: Codex, Pi, OpenCode or
/// Antigravity by its prefix, Claude Code for any other (`claude-fg:`, `claude-bg:`, an
/// older `claude:`).
pub fn session_harness(agent_session: &str) -> Harness {
    match agent_session.split_once(':').map(|(agent, _)| agent) {
        Some("codex") => Harness::Codex,
        Some("pi") => Harness::Pi,
        Some("opencode") => Harness::OpenCode,
        Some("antigravity") => Harness::Antigravity,
        _ => Harness::Claude,
    }
}

/// A role's flags for a resumed Claude Code, each already quoted for the
/// shell: its `--model`, `--effort`, settings file and prompt file. A
/// resumed conversation keeps none of the first three — they are the
/// process's — and its prompt only until it is compacted (Claude Code's
/// `--system-prompt-snapshot`), so a role's pane passes them all again or
/// comes back on the default model, with every tool, and later without
/// its role.
///
/// For a Codex, `launch` is the whole line that would start it fresh
/// ([`launch_command`], with no task): its role's model, effort, profile
/// and prompt file, and Mirador's socket permissions. Codex keeps none of
/// them in a thread, so a resumed member without them would lose its role
/// and could not reach `mira`. A Pi's or an OpenCode's is the same line
/// for it, which neither keeps in a conversation either.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResumeFlags<'a> {
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub settings: Option<&'a str>,
    pub prompt: Option<&'a str>,
    pub launch: Option<&'a str>,
    /// The line that starts it afresh after its conversation is lost, where
    /// that is not `launch`: an Antigravity role's, run with its prompt's
    /// variable ([`with_launch_env`]), which a resume leaves out. `launch`
    /// when None.
    pub relaunch: Option<&'a str>,
}

/// What to type into a restored pane to bring its session back. The id is
/// typed into a shell, so anything but a plain id is refused rather than
/// quoted — the session file is not trusted to hold only what we wrote.
/// A daemon session keeps running on whatever it had, and attaching takes
/// none of `flags`; a lost one starts fresh on them instead (see
/// [`restore_pane`]).
pub fn restore_command(agent_session: &str, flags: ResumeFlags) -> Option<String> {
    let (agent, id) = agent_session.split_once(':')?;
    if !is_safe_id(id) {
        return None;
    }
    match agent {
        "claude-fg" => Some(format!("claude --resume {id}{}", claude_flags(flags))),
        "claude-bg" => Some(format!("claude attach {id}")),
        "codex" => crate::checkpoints::resume_line("codex", "resume", id, flags.launch.unwrap_or("codex")),
        // Learned from its hook, as a Codex's thread is: agy cannot be
        // started on an id of ours.
        "antigravity" => agy_resume_line(id, flags.launch.unwrap_or("agy")),
        // Started on an id Mirador chose, which each continues when given
        // it again: the launch line, the same id at its end.
        "pi" => Some(format!("{} --session-id {id}", flags.launch.unwrap_or("pi"))),
        "opencode" => Some(format!("{} --session {id}", flags.launch.unwrap_or("opencode"))),
        _ => None,
    }
}

/// A role's flags as a Claude Code takes them, each after a space: what a
/// resume passes again, and a new start in its place.
fn claude_flags(flags: ResumeFlags) -> String {
    let pairs = [
        ("--model", flags.model),
        ("--effort", flags.effort),
        ("--settings", flags.settings),
        ("--append-system-prompt-file", flags.prompt),
    ];
    pairs.iter().filter_map(|(flag, value)| value.map(|v| format!(" {flag} {v}"))).collect()
}

/// A `claude:<session>` record from an older version. It may have been
/// misattributed, so it is never typed in on its own: the pane comes back
/// idle offering this command on a keypress, as it always did, and the
/// next hook replaces the record with one that can be trusted.
pub fn legacy_resume_command(agent_session: &str) -> Option<String> {
    let id = agent_session.strip_prefix("claude:")?;
    is_safe_id(id).then(|| format!("claude --resume {id}"))
}

/// Whether a restored Codex, Pi, OpenCode or Antigravity pane may resume by
/// itself. Only where the poller can see one exit (it reads the process
/// table) is an exited session forgotten; without that, auto-resume would
/// bring back on every launch a conversation you closed long ago. Windows
/// lists no processes here, so those panes wait for a keypress as they
/// always did.
/// A Claude Code pane resumes by itself everywhere once its session's
/// `SessionEnd` hook is known to report it exiting
/// (`PaneMeta::agent_ends_reported`); one recorded before that waits for a
/// keypress on Windows too, as it always did.
pub const AUTO_RESUME: bool = cfg!(unix);

/// How a pane comes back from the session file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Restored {
    /// Command pane: runs this, idle until a keypress.
    pub command: Option<String>,
    /// Shell pane: types this in once the shell first prints.
    pub startup_input: Option<String>,
}

/// What a restored pane says, before the line that starts its agent
/// fresh, when the harness has lost the conversation the pane was on:
/// its resume would exit at once — Codex's with "No saved session
/// found", Claude Code's with "No conversation found with session ID" —
/// and on Windows be offered again on every keypress. Plain words: cmd
/// echoes it unquoted ([`crate::pty::shell::say_first`]).
pub fn conversation_gone(harness: Harness) -> String {
    format!("The previous {} conversation was not found, starting a new one.", harness.label())
}

/// Whether Claude Code is known to have lost the session `id`: its hooks
/// reported `transcript`, a file named after the session under
/// `<config>/projects/<project>/`, that `projects` directory is there,
/// and the file is not. Claude Code writes it on the session's first
/// message, after the hook that recorded the session, so one that never
/// had a turn has none either, and cannot be resumed. With no transcript
/// known (a session file from before they were kept), or one not where
/// Claude Code writes it, it tells nothing.
pub fn claude_session_gone(transcript: Option<&std::path::Path>, id: &str) -> bool {
    let Some(transcript) = transcript.filter(|t| t.file_stem().is_some_and(|stem| stem == id)) else { return false };
    transcript_config_dir(transcript).is_some_and(|config| config.join("projects").is_dir()) && !transcript.exists()
}

/// Whether Claude Code's daemon is known to have lost the job `job`: the
/// hooks reported `transcript` for its session, which says the config
/// directory it runs under, that directory's `jobs` is there, and the
/// job's own directory in it (its `CLAUDE_JOB_DIR`, see [`job_from_dir`])
/// is not. Its attach would then exit at once with "No session matching"
/// and, on Windows, be offered again on every keypress. With no
/// transcript known, one not where Claude Code writes it, or no `jobs`
/// directory (perhaps not this computer's), it tells nothing.
pub fn claude_job_gone(transcript: Option<&std::path::Path>, job: &str) -> bool {
    let Some(jobs) = transcript.and_then(transcript_config_dir).map(|config| config.join("jobs")) else { return false };
    jobs.is_dir() && !jobs.join(job).exists()
}

/// The harness known to have lost the conversation `record` (a pane's
/// `agent_session`) names, so that resuming it would fail at once; None
/// while it keeps it, or cannot tell. `transcript` is the one the pane's
/// hooks reported.
///
/// - A Codex thread with no rollout left under the Codex home. That home is
///   the one the app's own environment names (CODEX_HOME, else ~/.codex),
///   not necessarily the pane shell's — a CODEX_HOME set in .zshrc never
///   reaches an app opened from the Finder — so `thread_gone` tells only
///   of a home Codex has written sessions in.
/// - A Claude Code session whose transcript, as its hooks reported it, is
///   not there; with none reported, it cannot tell.
/// - A daemon job whose directory is gone from that config's jobs/.
/// - An agy conversation, kept as `<id>.db` under ~/.gemini.
pub fn lost_conversation(record: Option<&str>, transcript: Option<&std::path::Path>) -> Option<Harness> {
    let (kind, id) = record?.split_once(':')?;
    let (harness, gone) = match kind {
        "codex" => (
            Harness::Codex,
            crate::codex_integration::codex_dir().is_some_and(|home| crate::codex_trail::thread_gone(&home, id)),
        ),
        "antigravity" => (
            Harness::Antigravity,
            crate::config::home_dir()
                .is_some_and(|home| crate::antigravity_integration::conversation_gone(std::path::Path::new(&home), id)),
        ),
        "claude-fg" => (Harness::Claude, claude_session_gone(transcript, id)),
        "claude-bg" => (Harness::Claude, claude_job_gone(transcript, id)),
        _ => return None,
    };
    gone.then_some(harness)
}

/// Decides how a saved pane is restored, given its saved `command`, whether
/// it is remote, its `agent_session`, its role's `flags` (see
/// [`restore_command`]), what to say first when the harness has lost the
/// conversation of a `codex:`, `antigravity:`, `claude-fg:` or `claude-bg:` record (None
/// while it keeps it, or cannot tell; [`conversation_gone`] as the pane's
/// shell says it), whether a Claude Code session's exit gets reported
/// (`PaneMeta::agent_ends_reported`), and [`AUTO_RESUME`] (parameters so neither the real
/// config directories nor the platform decide what tests see).
pub fn restore_pane(
    command: Option<&str>,
    remote: bool,
    agent_session: Option<&str>,
    flags: ResumeFlags,
    gone_notice: Option<&str>,
    ends_reported: bool,
    auto_resume: bool,
) -> Restored {
    // A resume this app put there, saved back as a command pane — by an
    // older version (on Windows, every Claude Code one), or by a platform
    // without auto-resume. It is derived again from `agent_session` below,
    // or the pane would come back as a command pane on every launch after
    // the session is gone.
    let command = command.filter(|c| {
        !resumes_claude(c)
            && !c.starts_with("codex resume ")
            && !c.starts_with("agy --conversation ")
            && !says_conversation_gone(c)
            && !resumes_by_id(c)
    });
    let keep = Restored {
        command: command.map(str::to_string),
        startup_input: None,
    };
    // A real command pane (`mira run claude …`) or an SSH pane keeps its own.
    let Some(session) = agent_session.filter(|_| command.is_none() && !remote) else {
        return keep;
    };
    // Lost: started fresh on the same flags, saying so — a daemon's job
    // too, in the pane, since its attach has nothing to attach to. A Pi's
    // or an OpenCode's start on their id needs no such thing.
    let input = restore_command(session, flags).map(|resume| match (gone_notice, session.split_once(':')) {
        (Some(notice), Some(("codex", _))) => format!("{notice}{}", flags.launch.unwrap_or("codex")),
        (Some(notice), Some(("antigravity", _))) => format!("{notice}{}", flags.relaunch.or(flags.launch).unwrap_or("agy")),
        (Some(notice), Some(("claude-fg" | "claude-bg", _))) => format!("{notice}claude{}", claude_flags(flags)),
        _ => resume,
    });
    if let Some(input) = input {
        // A Claude Code's hooks report it exiting, on every platform, once
        // it started under them; another harness's exit only the process
        // table shows.
        if auto_resume || (ends_reported && session_harness(session) == Harness::Claude) {
            Restored { command: None, startup_input: Some(input) }
        } else {
            Restored { command: Some(input), startup_input: None }
        }
    } else {
        // An older version's record, possibly misattributed: offered on a
        // keypress like any restored command pane, never typed in.
        Restored {
            command: legacy_resume_command(session),
            startup_input: None,
        }
    }
}

/// `line`, a restored Claude Code pane's typed resume or the command it
/// runs on a keypress, run in the pane's config directory: `in_dir` sets
/// it for a line (`shell::with_env` with the directory). Only a line that
/// starts the app's own Claude Code is changed: its resume or daemon
/// attach whole, and its new start after `notice`, the shell's words for a
/// lost Claude Code conversation, which stays first: set before the
/// `echo`, a POSIX shell would give the variable to the echo alone. Any
/// other line comes back as it is.
pub fn with_claude_config_dir(line: &str, notice: &str, in_dir: impl Fn(&str) -> String) -> String {
    if resumes_claude(line) {
        return in_dir(line);
    }
    match line.strip_prefix(notice) {
        Some(start) => format!("{notice}{}", in_dir(start)),
        None => line.to_string(),
    }
}

/// Whether `command` is a Claude Code resume this app writes: a session's
/// (`claude --resume`) or a daemon job's (`claude attach`).
fn resumes_claude(command: &str) -> bool {
    command.starts_with("claude --resume ") || command.starts_with("claude attach ")
}

/// Whether `command` is a new start after a lost conversation, in any
/// shell's words (`echo '…'; codex`, cmd's `echo … & claude`).
fn says_conversation_gone(command: &str) -> bool {
    command.strip_prefix("echo ").is_some_and(|rest| {
        let rest = rest.trim_start_matches('\'');
        [Harness::Claude, Harness::Codex, Harness::Antigravity].into_iter().any(|h| rest.starts_with(&conversation_gone(h)))
    })
}

/// Whether `command` is a Pi's or an OpenCode's resume, as
/// [`restore_command`] makes one: its launch line ending in the id it was
/// started on.
/// An OpenCode role's line starts with its config (`OPENCODE_CONFIG_CONTENT=…
/// opencode --standalone`).
fn resumes_by_id(command: &str) -> bool {
    (command.starts_with("pi ") && command.contains(" --session-id "))
        || ((command.starts_with("opencode ") || command.starts_with("OPENCODE_CONFIG_CONTENT="))
            && command.contains(" --session "))
}

/// The variable naming an Antigravity role's prompt file, which `mira
/// agy-hook` reads at the session's start.
pub const AGY_PROMPT: &str = "MIRA_AGY_PROMPT";

/// `launch`, a line starting agy fresh, made to resume the conversation
/// `id`: `--conversation <id>` after `agy`, its flags kept. A resume is
/// built from the line without [`with_launch_env`]'s variable — the prompt
/// was given at the conversation's start and stays in it, and given again
/// it would be added again. None when `launch` does not start agy. `id`
/// is checked by the caller.
pub(crate) fn agy_resume_line(id: &str, launch: &str) -> Option<String> {
    crate::checkpoints::resume_line("agy", "--conversation", id, launch)
}

/// The job id from a `CLAUDE_JOB_DIR` (`…/jobs/<job>`).
pub fn job_from_dir(dir: &str) -> Option<String> {
    let job = basename(dir.trim_end_matches(['/', '\\']));
    is_safe_id(job).then(|| job.to_string())
}

/// Whether `id` is a session id plain enough to type into any shell as it
/// is: letters, digits, `-`, and `_` (OpenCode's ids start `ses_`).
pub(crate) fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The process table that showed the bug: a daemon started from pane A,
    /// whose sessions all carry A's `MIRA_PANE`; pane A attaches job
    /// c5b63b09, pane B attaches 1234abcd, pane C runs claude itself.
    const PS: &str = "\
  101 ttys002  -/bin/zsh
  102 ttys004  -/bin/zsh
  103 ttys006  -/bin/zsh
  200 ??       /Users/u/.local/bin/claude daemon run --origin transient
  201 ttys009  claude bg-spare --bg-spare /tmp/cc/spare.sock
  202 ttys010  claude bg-spare --bg-spare /tmp/cc/other.sock
  300 ttys002  /Users/u/.local/bin/claude attach c5b63b09
  301 ttys004  claude attach 1234abcd
  302 ttys006  claude --resume 228fb346-0d12-4618-824c-a0bc432bc2ab
  400 ttys009  /bin/sh -c mira claude-hook stop
";

    fn panes() -> Vec<(String, u32)> {
        vec![("A".into(), 101), ("B".into(), 102), ("C".into(), 103)]
    }

    #[test]
    fn parses_ps_rows() {
        let procs = parse_ps(PS);
        assert_eq!(procs.len(), 10);
        assert_eq!(procs[3].tty, None);
        assert_eq!(procs[6].tty.as_deref(), Some("ttys002"));
        assert_eq!(procs[6].args, "/Users/u/.local/bin/claude attach c5b63b09");
    }

    #[test]
    fn classifies_claude_processes() {
        assert_eq!(classify("claude"), Some(ClaudeProc::Foreground));
        assert_eq!(classify("/a/b/claude --resume x"), Some(ClaudeProc::Foreground));
        assert_eq!(
            classify("node /usr/local/bin/claude attach ab12"),
            Some(ClaudeProc::Attach("ab12".into()))
        );
        assert_eq!(classify("claude daemon run"), None);
        assert_eq!(classify("claude bg-spare --bg-spare x"), None);
        assert_eq!(classify("claude attach ;rm"), None);
        assert_eq!(classify("-/bin/zsh"), None);
        assert_eq!(classify("vim claude"), None);
    }

    #[test]
    fn daemon_hook_lands_on_the_attaching_pane_not_the_inherited_one() {
        let procs = parse_ps(PS);
        // A daemon session for job 1234abcd still claims pane A, and runs on
        // the daemon's tty, which no pane owns.
        let pane = hook_pane(&procs, &panes(), Some("A".into()), Some("ttys009"), Some("1234abcd"));
        assert_eq!(pane.as_deref(), Some("B"));
    }

    #[test]
    fn unattached_daemon_session_belongs_to_no_pane() {
        let procs = parse_ps(PS);
        let pane = hook_pane(&procs, &panes(), Some("A".into()), Some("ttys009"), Some("ffff0000"));
        assert_eq!(pane, None);
    }

    #[test]
    fn foreground_hook_uses_its_tty_over_the_claim() {
        let procs = parse_ps(PS);
        let pane = hook_pane(&procs, &panes(), Some("A".into()), Some("/dev/ttys006"), None);
        assert_eq!(pane.as_deref(), Some("C"));
    }

    #[test]
    fn a_tty_no_pane_owns_rejects_the_claim() {
        let procs = parse_ps(PS);
        let pane = hook_pane(&procs, &panes(), Some("A".into()), Some("ttys010"), None);
        assert_eq!(pane, None);
    }

    #[test]
    fn without_tty_or_job_the_claim_stands() {
        // Windows: no ttys, an empty process table.
        let pane = hook_pane(&[], &panes(), Some("B".into()), None, None);
        assert_eq!(pane.as_deref(), Some("B"));
    }

    #[test]
    fn finds_panes_running_agents() {
        let procs = parse_ps(PS);
        let mut panes4 = panes();
        panes4.push(("D".into(), 999)); // a pane whose shell is gone
        let running = panes_running_agents(&procs, &panes4);
        let mut found: Vec<&str> = running.keys().map(String::as_str).collect();
        found.sort();
        assert_eq!(found, ["A", "B", "C"]);
        assert_eq!(running["C"].harness, Harness::Claude);
        assert_eq!(running["C"].args, "claude --resume 228fb346-0d12-4618-824c-a0bc432bc2ab");

        let idle = parse_ps("  101 ttys002  -/bin/zsh\n  200 ??  claude daemon run\n");
        assert!(panes_running_agents(&idle, &panes()).is_empty());
    }

    #[test]
    fn finds_other_harnesses_by_the_process_typed_in() {
        // Codex's npm wrapper runs the native binary beneath it, on the same
        // tty; the wrapper is the one that counts. OpenCode's server on
        // its own is not an agent.
        let procs = parse_ps(
            "  101 ttys002  -/bin/zsh
  102 ttys004  -/bin/zsh
  103 ttys006  -/bin/zsh
  300 ttys002  node /opt/homebrew/bin/codex -m gpt-5-codex
  301 ttys002  /opt/homebrew/lib/node_modules/@openai/codex/vendor/aarch64-apple-darwin/codex/codex -m gpt-5-codex
  302 ttys004  node /Users/u/.npm/bin/pi --provider anthropic --model claude-opus-5-5
  303 ttys006  opencode serve --port 4096
",
        );
        let running = panes_running_agents(&procs, &panes());
        assert_eq!(running["A"].harness, Harness::Codex);
        assert!(running["A"].args.starts_with("node "));
        assert_eq!(running["B"].harness, Harness::Pi);
        assert!(!running.contains_key("C"));
    }

    #[test]
    fn names_the_harness_of_a_command_line() {
        let harness = |args: &str| harness_of(args).map(|(h, _)| h);
        assert_eq!(harness("claude"), Some(Harness::Claude));
        assert_eq!(harness("codex"), Some(Harness::Codex));
        assert_eq!(harness("node --no-warnings /usr/local/bin/codex.js exec fix it"), Some(Harness::Codex));
        assert_eq!(harness("/Users/u/.opencode/bin/opencode"), Some(Harness::OpenCode));
        assert_eq!(harness("bun /x/opencode run hi"), Some(Harness::OpenCode));
        assert_eq!(harness("pi"), Some(Harness::Pi));
        assert_eq!(harness("node /opt/homebrew/bin/gemini -m gemini-2.5-pro"), Some(Harness::Gemini));
        assert_eq!(harness("/Users/u/.local/pipx/venvs/aider-chat/bin/python /Users/u/.local/bin/aider"), Some(Harness::Aider));
        assert_eq!(harness("python3.12 -m aider --model sonnet"), Some(Harness::Aider));
        assert_eq!(harness("cursor-agent"), Some(Harness::CursorAgent));
        assert_eq!(harness("C:\\Users\\u\\bin\\codex.exe"), Some(Harness::Codex));
        assert_eq!(harness("agy"), Some(Harness::Antigravity));
        assert_eq!(harness("/Users/u/.local/bin/agy -p fix the build --model gemini-3-pro"), Some(Harness::Antigravity));
        assert_eq!(harness("C:\\Users\\u\\.local\\bin\\agy.exe"), Some(Harness::Antigravity));
        assert_eq!(harness("codex update the readme"), Some(Harness::Codex));
        // Serving something else, not working on anything.
        assert_eq!(harness("codex mcp-server"), None);
        assert_eq!(harness("codex app-server"), None);
        assert_eq!(harness("opencode serve"), None);
        assert_eq!(harness("claude mcp serve"), None);
        assert_eq!(harness("agy acp"), None);
        assert_eq!(harness("agy usage"), None);
        assert_eq!(harness("agy remote-control start"), None);
        assert_eq!(harness("agy mcp list"), None);
        assert_eq!(harness("/Users/u/.local/bin/agy models"), None);
        // Not an agent, or an agent's name as an argument.
        assert_eq!(harness("node /x/vite.js"), None);
        assert_eq!(harness("vim codex"), None);
        assert_eq!(harness("python3 -c print(1)"), None);
        assert_eq!(harness("node"), None);
        assert_eq!(harness("pip install aider"), None);
    }

    /// A Codex notify's thread becomes the pane's record unless the Codex
    /// home it would be saved in has no rollout of it; a thread it never
    /// saved leaves the record as it was (the socket replaces a record only
    /// with one this allows). With no home to look in (a remote pane) or a
    /// home with no `sessions`, nothing is known, and it is recorded. Other
    /// harnesses' sessions are recorded as before, with nothing looked up.
    #[test]
    fn a_codex_thread_is_recorded_unless_known_unsaved() {
        let root = std::env::temp_dir().join(format!("mira-records-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("codex");
        let saved = "01a230aa-2cc5-7ce1-8596-f1d59df7d66c";
        let resaved = "01a23111-0000-7000-8000-000000000001";
        let unsaved = "01a2320b-55dc-7813-8ab9-8e9653bade75";
        let day = home.join("sessions/2026/12/01");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join(format!("rollout-2026-12-01T09-13-08-{saved}.jsonl")), "").unwrap();
        std::fs::write(day.join(format!("rollout-2026-12-01T10-00-00-{resaved}_01a23122-0000-7000-8000-000000000002.jsonl")), "").unwrap();

        assert!(records_session(Harness::Codex, saved, Some(&home)));
        assert!(records_session(Harness::Codex, resaved, Some(&home)), "one of several rollouts of a thread");
        assert!(!records_session(Harness::Codex, unsaved, Some(&home)));
        assert!(records_session(Harness::Codex, unsaved, None), "on a remote: nothing to look in here");
        let bare = root.join("bare");
        std::fs::create_dir_all(&bare).unwrap();
        assert!(records_session(Harness::Codex, unsaved, Some(&bare)), "no sessions: maybe not its home");

        // What the pane keeps, as the socket applies it: an unsaved
        // thread's report leaves the saved one; a saved one replaces it.
        let mut record = Some(format!("codex:{saved}"));
        for (id, expected) in [(unsaved, saved), (resaved, resaved)] {
            let report = hook_record(Harness::Codex, id, None).filter(|_| records_session(Harness::Codex, id, Some(&home)));
            if report.is_some() {
                record = report;
            }
            assert_eq!(record, Some(format!("codex:{expected}")), "after {id}");
        }

        for harness in [Harness::Claude, Harness::Pi, Harness::OpenCode] {
            assert!(records_session(harness, "abc-1", Some(&home)), "{harness:?}");
            assert!(records_session(harness, "abc-1", None), "{harness:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A rollout Codex names after its thread and one of several rollouts
    /// of it (`_<rollout>`), compressed or not, records the thread, never
    /// the rollout's own id: `codex resume` takes the thread.
    #[test]
    fn a_rollout_records_its_thread_not_its_own_id() {
        let thread = "01a230aa-2cc5-7ce1-8596-f1d59df7d66c";
        let rollout = "01a2320b-55dc-7813-8ab9-8e9653bade75";
        let day = std::env::temp_dir().join("sessions").join("2026").join("12").join("01");
        for name in [
            format!("rollout-2026-12-01T09-13-08-{thread}.jsonl"),
            format!("rollout-2026-12-01T09-13-08-{thread}.jsonl.zst"),
            format!("rollout-2026-12-01T09-13-08-{thread}_{rollout}.jsonl"),
            format!("rollout-2026-12-01T09-13-08-{thread}_{rollout}.jsonl.zst"),
        ] {
            assert_eq!(codex_record(&day.join(&name)), Some(format!("codex:{thread}")), "{name}");
        }
    }

    #[test]
    fn records_and_restores_sessions() {
        assert_eq!(session_record("abc-1", None).as_deref(), Some("claude-fg:abc-1"));
        assert_eq!(session_record("abc-1", Some("c5b63b09")).as_deref(), Some("claude-bg:c5b63b09"));
        assert_eq!(session_record("x y", None), None);

        assert_eq!(restore_command("claude-fg:abc-1", ResumeFlags::default()).as_deref(), Some("claude --resume abc-1"));
        assert_eq!(restore_command("claude-bg:c5b63b09", ResumeFlags::default()).as_deref(), Some("claude attach c5b63b09"));
        assert_eq!(restore_command("claude-fg:abc; rm -rf ~", ResumeFlags::default()), None);
        assert_eq!(restore_command("claude-bg:$(id)", ResumeFlags::default()), None);
        assert_eq!(restore_command("other:abc", ResumeFlags::default()), None);
        assert_eq!(restore_command("claude-fg:", ResumeFlags::default()), None);
        // Older records are never auto-typed, only offered on a keypress.
        assert_eq!(restore_command("claude:abc-1", ResumeFlags::default()), None);
        // A role's model, effort, limits and prompt come back with its
        // conversation; an attach takes none of them.
        let role = ResumeFlags {
            model: Some("'opus'"),
            effort: Some("'max'"),
            settings: Some("'/p/r.settings.json'"),
            prompt: Some("'/p/r.md'"),
            launch: None,
            relaunch: None,
        };
        assert_eq!(
            restore_command("claude-fg:abc-1", ResumeFlags { model: Some("'opus'"), ..Default::default() }).as_deref(),
            Some("claude --resume abc-1 --model 'opus'")
        );
        assert_eq!(
            restore_command("claude-fg:abc-1", role).as_deref(),
            Some(
                "claude --resume abc-1 --model 'opus' --effort 'max' --settings '/p/r.settings.json' \
                 --append-system-prompt-file '/p/r.md'"
            )
        );
        assert_eq!(
            restore_command("claude-fg:abc-1", ResumeFlags { effort: Some("'high'"), ..Default::default() }).as_deref(),
            Some("claude --resume abc-1 --effort 'high'")
        );
        assert_eq!(
            restore_command("claude-bg:c5b63b09", role).as_deref(),
            Some("claude attach c5b63b09")
        );
        assert_eq!(legacy_resume_command("claude:abc-1").as_deref(), Some("claude --resume abc-1"));
        assert_eq!(legacy_resume_command("claude:a;b"), None);
        assert_eq!(legacy_resume_command("claude-fg:abc-1"), None);
    }

    /// Claude Code going on in another session (`/clear`, `/resume`) is
    /// not an exit, nor is an end it reports as `other` (its console window
    /// closed, say), nor a reason it may add one day.
    #[test]
    fn only_an_exit_ends_a_claude_session() {
        for reason in ["prompt_input_exit", "logout"] {
            assert!(session_end_exits(Some(reason)), "{reason}");
        }
        for reason in [Some("other"), Some("clear"), Some("resume"), Some("compact"), None] {
            assert!(!session_end_exits(reason), "{reason:?}");
        }
    }

    /// The JSON a CLI older than `config_dir`, `reason` and `cwd` sends
    /// still reads: its session in the default directory, no directory of
    /// its start, and an end of it with no reason, which forgets nothing.
    #[test]
    fn an_older_clis_session_report_still_reads() {
        for event in ["stop", "session-end"] {
            let old = format!(r#"{{"cmd":"agent_session","agent":"claude","session_id":"abc-1","event":"{event}"}}"#);
            let cmux_protocol::Request::AgentSession { session_id, config_dir, reason, cwd, .. } =
                serde_json::from_str(&old).unwrap()
            else {
                panic!("not an agent session");
            };
            assert_eq!((session_id.as_deref(), config_dir, reason, cwd), (Some("abc-1"), None, None, None));
        }
    }

    /// Typed into the shell on every platform once its `SessionEnd` hook
    /// is known to report it exiting, so an exited one is not brought back,
    /// and exiting a resumed one leaves a prompt.
    #[test]
    fn restores_a_claude_pane_whose_exit_is_reported_typed_on_every_platform() {
        let typed = |s: &str| Restored { command: None, startup_input: Some(s.into()) };
        for auto in [true, false] {
            assert_eq!(restore_pane(None, false, Some("claude-fg:a1"), ResumeFlags::default(), None, true, auto), typed("claude --resume a1"));
            assert_eq!(restore_pane(None, false, Some("claude-bg:j9"), ResumeFlags::default(), None, true, auto), typed("claude attach j9"));
            // What an older Windows version saved back as a command pane is
            // derived again, typed now; once the session is gone the pane is
            // a plain shell.
            assert_eq!(
                restore_pane(Some("claude --resume a1"), false, Some("claude-fg:a1"), ResumeFlags::default(), None, true, auto),
                typed("claude --resume a1")
            );
            assert_eq!(
                restore_pane(Some("claude attach j9"), false, Some("claude-bg:j9"), ResumeFlags::default(), None, true, auto),
                typed("claude attach j9")
            );
            assert_eq!(restore_pane(Some("claude attach j9"), false, None, ResumeFlags::default(), None, true, auto), Restored::default());
            assert_eq!(restore_pane(Some("claude --resume a1"), false, None, ResumeFlags::default(), None, true, auto), Restored::default());
        }
    }

    /// A Claude Code session recorded before its exit was reported may have
    /// ended long ago: typed in only where the process table shows its
    /// exit (unix), idle on Windows, where a keypress resumes it.
    #[test]
    fn restores_a_claude_pane_whose_exit_is_not_reported_by_platform() {
        let typed = |s: &str| Restored { command: None, startup_input: Some(s.into()) };
        let idle = |s: &str| Restored { command: Some(s.into()), startup_input: None };

        assert_eq!(restore_pane(None, false, Some("claude-fg:a1"), ResumeFlags::default(), None, false, true), typed("claude --resume a1"));
        assert_eq!(restore_pane(None, false, Some("claude-bg:j9"), ResumeFlags::default(), None, false, true), typed("claude attach j9"));
        assert_eq!(restore_pane(None, false, Some("claude-fg:a1"), ResumeFlags::default(), None, false, false), idle("claude --resume a1"));
        assert_eq!(restore_pane(None, false, Some("claude-bg:j9"), ResumeFlags::default(), None, false, false), idle("claude attach j9"));
        // The command Windows saved back is derived again, not kept: once the
        // session is gone the pane is a plain shell.
        assert_eq!(
            restore_pane(Some("claude attach j9"), false, Some("claude-bg:j9"), ResumeFlags::default(), None, false, false),
            idle("claude attach j9")
        );
        assert_eq!(restore_pane(Some("claude attach j9"), false, None, ResumeFlags::default(), None, false, false), Restored::default());
        assert_eq!(restore_pane(Some("claude --resume a1"), false, None, ResumeFlags::default(), None, false, true), Restored::default());
        // The mark is Claude Code's alone: a Codex on Windows still waits.
        assert_eq!(
            restore_pane(None, false, Some("codex:t1"), ResumeFlags::default(), None, true, false),
            idle("codex resume t1")
        );
    }

    #[test]
    fn restore_leaves_other_panes_alone() {
        // Legacy records are offered on a keypress on every platform.
        for auto in [true, false] {
            assert_eq!(
                restore_pane(Some("claude --resume old"), false, Some("claude:old"), ResumeFlags::default(), None, false, auto),
                Restored { command: Some("claude --resume old".into()), startup_input: None }
            );
        }
        // A real command pane and an SSH pane keep what they had.
        assert_eq!(
            restore_pane(Some("npm test"), false, Some("claude-fg:a1"), ResumeFlags::default(), None, false, true),
            Restored { command: Some("npm test".into()), startup_input: None }
        );
        assert_eq!(restore_pane(None, true, Some("claude-fg:a1"), ResumeFlags::default(), None, false, true), Restored::default());
        // A plain shell, and a record that is not ours.
        assert_eq!(restore_pane(None, false, None, ResumeFlags::default(), None, false, true), Restored::default());
        assert_eq!(restore_pane(None, false, Some("claude-fg:a;b"), ResumeFlags::default(), None, false, true), Restored::default());
    }

    #[test]
    fn job_id_from_its_directory() {
        assert_eq!(job_from_dir("/Users/u/.claude/jobs/c5b63b09").as_deref(), Some("c5b63b09"));
        assert_eq!(job_from_dir("/Users/u/.claude/jobs/c5b63b09/").as_deref(), Some("c5b63b09"));
        assert_eq!(job_from_dir("/tmp/jobs/a b"), None);
        assert_eq!(job_from_dir(""), None);
    }

    #[test]
    fn restores_a_role_pane_on_its_model() {
        assert_eq!(
            restore_pane(None, false, Some("claude-fg:a1"), ResumeFlags { model: Some("'opus'"), ..Default::default() }, None, false, true),
            Restored { command: None, startup_input: Some("claude --resume a1 --model 'opus'".into()) }
        );
        assert_eq!(
            restore_pane(
                None,
                false,
                Some("claude-fg:a1"),
                ResumeFlags { model: Some("'opus'"), effort: Some("'xhigh'"), prompt: Some("'/p/r.md'"), ..Default::default() },
                None,
                false,
                true
            ),
            Restored {
                command: None,
                startup_input: Some("claude --resume a1 --model 'opus' --effort 'xhigh' --append-system-prompt-file '/p/r.md'".into())
            }
        );
    }

    const THREAD: &str = "019a3f2e-7b1c-7d20-9e4f-0123456789ab";

    #[test]
    fn records_a_codex_thread_from_its_rollout() {
        let rollout = std::env::temp_dir().join(format!("sessions/2026/11/03/rollout-2026-11-03T09-00-00-{THREAD}.jsonl"));
        assert_eq!(codex_record(&rollout), Some(format!("codex:{THREAD}")));
        assert_eq!(codex_record(&std::env::temp_dir().join("sessions/rollout-2026-11-03T09-00-00-a.jsonl")), None);
    }

    #[test]
    fn a_hook_records_its_harness_s_session_and_only_in_its_harness_s_pane() {
        use Harness::*;
        assert_eq!(["claude", "codex", "pi", "opencode"].map(hook_harness), [Some(Claude), Some(Codex), Some(Pi), Some(OpenCode)]);
        assert_eq!(["agy", "antigravity"].map(hook_harness), [Some(Antigravity), Some(Antigravity)]);
        assert_eq!((hook_harness("gemini"), hook_harness("aider"), hook_harness("")), (None, None, None), "no hooks of theirs");

        assert_eq!(hook_record(Claude, "s1", None).as_deref(), Some("claude-fg:s1"));
        assert_eq!(hook_record(Claude, "s1", Some("j1")).as_deref(), Some("claude-bg:j1"));
        assert_eq!(hook_record(Codex, &THREAD.to_uppercase(), None), Some(format!("codex:{THREAD}")));
        assert_eq!(hook_record(Codex, "s1", None), None, "a thread is a UUID");
        assert_eq!(hook_record(Pi, "a1-b2", None).as_deref(), Some("pi:a1-b2"));
        assert_eq!(hook_record(OpenCode, "ses_a1", None).as_deref(), Some("opencode:ses_a1"));
        assert_eq!(hook_record(Antigravity, "ec33ebf9-0cba", None).as_deref(), Some("antigravity:ec33ebf9-0cba"));
        // Every record is typed into a shell on restore.
        for id in ["a1; rm -rf ~", "$(x)", "", "a b"] {
            assert_eq!([Pi, OpenCode, Codex, Antigravity].map(|h| hook_record(h, id, None)), [None, None, None, None], "{id:?}");
        }
        assert_eq!(hook_record(Gemini, "a1", None), None);

        assert!(hook_fits(Claude, None) && hook_fits(Claude, Some(Codex)), "Claude Code's hooks mark the pane");
        for h in [Codex, Pi, OpenCode, Antigravity] {
            assert!(hook_fits(h, Some(h)), "{h:?}");
            assert!(!hook_fits(h, None) && !hook_fits(h, Some(Claude)), "{h:?}");
        }
        assert!(!hook_fits(Pi, Some(OpenCode)));
    }

    #[test]
    fn restores_pi_and_opencode_on_the_id_they_were_started_on() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let typed = |s: &str| Restored { command: None, startup_input: Some(s.into()) };
        // Ids Mirador picks: any UUID for Pi, `ses_` for OpenCode, which
        // refuses an id without it; both plain enough to type.
        let pi_id = new_session(Harness::Pi).unwrap();
        let oc_id = new_session(Harness::OpenCode).unwrap();
        assert!(uuid::Uuid::parse_str(&pi_id).is_ok(), "{pi_id}");
        assert!(oc_id.starts_with("ses_") && oc_id.len() == 36, "{oc_id}");
        assert!(is_safe_id(&pi_id) && is_safe_id(&oc_id));
        assert_eq!((new_session(Harness::Claude), new_session(Harness::Codex)), (None, None));
        assert_eq!(session_of(Harness::Pi, "a1").as_deref(), Some("pi:a1"));
        assert_eq!(session_of(Harness::OpenCode, "ses_a1").as_deref(), Some("opencode:ses_a1"));
        for (record, harness) in
            [("pi:a1", Harness::Pi), ("opencode:ses_a1", Harness::OpenCode), ("codex:t", Harness::Codex), ("claude-fg:s", Harness::Claude)]
        {
            assert_eq!(session_harness(record), harness, "{record}");
        }

        // Launched on its id, which goes before the task: Pi's ends its
        // options at `--`.
        let role = AgentRole { name: "dev".into(), harness: Harness::Pi, model: Some("sonnet".into()), ..Default::default() };
        let file = std::path::Path::new("/p/dev.md");
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, Some("You build."), Some(file), None, Some("go"), None, None, Some("a1"), q),
            "pi --model 'sonnet' --append-system-prompt '/p/dev.md' --name 'dev' --session-id a1 -- 'go'"
        );
        assert_eq!(launch_command(None, Harness::OpenCode, None, None, None, Some("go"), None, None, Some("ses_a1"), q), "opencode --session ses_a1 --prompt 'go'");
        // An id that is not a plain one is never typed; and Claude Code
        // and Codex name their own.
        assert_eq!(launch_command(None, Harness::Pi, None, None, None, None, None, None, Some("a1; rm -rf ~"), q), "pi");
        assert_eq!(launch_command(None, Harness::Codex, None, None, None, None, None, None, Some("a1"), q), "codex");

        // Restored: the launch line with no task, on the same id — the
        // line a launch with no task types.
        let fresh = launch_command(Some(&role), Harness::Claude, None, Some(file), None, None, None, None, None, q);
        let flags = ResumeFlags { launch: Some(&fresh), ..Default::default() };
        let resume = restore_command("pi:a1", flags).unwrap();
        assert_eq!(resume, launch_command(Some(&role), Harness::Claude, None, Some(file), None, None, None, None, Some("a1"), q));
        assert_eq!(restore_pane(None, false, Some("pi:a1"), flags, None, false, true), typed(&resume));
        // Windows sees neither exit: offered on a keypress, as before.
        let idle = |s: &str| Restored { command: Some(s.into()), startup_input: None };
        assert_eq!(restore_pane(None, false, Some("pi:a1"), flags, None, false, false), idle(&resume));
        assert_eq!(restore_pane(None, false, Some("opencode:ses_a1"), ResumeFlags::default(), None, false, false), idle("opencode --session ses_a1"));
        assert_eq!(restore_command("opencode:ses_a1", ResumeFlags::default()).as_deref(), Some("opencode --session ses_a1"));
        let oc_role = AgentRole { name: "helper".into(), harness: Harness::OpenCode, ..Default::default() };
        let oc_fresh = launch_command(Some(&oc_role), Harness::Claude, None, Some(file), None, None, None, None, None, q);
        let oc_resume = restore_command("opencode:ses_a1", ResumeFlags { launch: Some(&oc_fresh), ..Default::default() }).unwrap();
        assert!(oc_resume.starts_with("OPENCODE_CONFIG_CONTENT=") && oc_resume.ends_with(" opencode --standalone --session ses_a1"), "{oc_resume}");
        // A resume saved back as a command pane is derived again, not kept
        // once the record is gone (cleared).
        for resume in [resume.as_str(), oc_resume.as_str(), "opencode --session ses_a1"] {
            assert_eq!(restore_pane(Some(resume), false, None, flags, None, false, false), Restored::default(), "{resume}");
        }
        assert_eq!(restore_command("pi:$(id)", flags), None);
    }

    #[test]
    fn restores_a_codex_pane_with_the_flags_it_was_launched_with() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let record = format!("codex:{THREAD}");
        let typed = |s: String| Restored { command: None, startup_input: Some(s) };
        let idle = |s: String| Restored { command: Some(s), startup_input: None };
        // Plain: nothing but the resume.
        assert_eq!(restore_command(&record, ResumeFlags::default()), Some(format!("codex resume {THREAD}")));
        assert_eq!(restore_pane(None, false, Some(&record), ResumeFlags::default(), None, false, true), typed(format!("codex resume {THREAD}")));
        // A role's model, effort, prompt file and Mirador's socket come
        // back, from the same line a launch types.
        let role = AgentRole {
            name: "coder".into(),
            harness: Harness::Codex,
            model: Some("gpt-5".into()),
            effort: Some("high".into()),
            ..Default::default()
        };
        let socket = Some((":workspace", std::path::Path::new("/tmp/mira.sock")));
        let file = std::path::Path::new("/data/prompts/coder-1.toml");
        let launch = launch_command(Some(&role), Harness::Codex, None, Some(file), None, None, socket, None, None, q);
        let flags = ResumeFlags { launch: Some(&launch), ..Default::default() };
        let resume = format!(
            "codex resume {THREAD} --model 'gpt-5' -c 'model_reasoning_effort=\"high\"' \
             -c \"$(command cat '/data/prompts/coder-1.toml')\" -c 'default_permissions=\"mirador\"' \
             -c 'permissions.mirador.extends=\":workspace\"' \
             -c 'permissions.mirador.network.unix_sockets={{\"/tmp/mira.sock\"=\"allow\"}}' \
             -c 'permissions.mirador.network.enabled=true' -c 'features.network_proxy=true'"
        );
        assert_eq!(restore_pane(None, false, Some(&record), flags, None, false, true), typed(resume.clone()));
        // Windows: offered on a keypress; and what it saved back is derived
        // again, not kept once the thread is gone.
        assert_eq!(restore_pane(None, false, Some(&record), flags, None, false, false), idle(resume.clone()));
        assert_eq!(restore_pane(Some(&resume), false, Some(&record), flags, None, false, false), idle(resume.clone()));
        assert_eq!(restore_pane(Some(&resume), false, None, flags, None, false, false), Restored::default());
        // Claude's flags are not a Codex's.
        let claude = ResumeFlags { model: Some("'opus'"), prompt: Some("'/p/r.md'"), ..Default::default() };
        assert_eq!(restore_command(&record, claude), Some(format!("codex resume {THREAD}")));
        // A line that would not start Codex resumes nothing.
        assert_eq!(restore_command(&record, ResumeFlags { launch: Some("claude --model x"), ..Default::default() }), None);
        // An id that is not one is never typed.
        for bad in ["codex:abc; rm -rf ~", "codex:$(id)", "codex:", "codex:a b"] {
            assert_eq!(restore_command(bad, flags), None, "{bad}");
            assert_eq!(restore_pane(None, false, Some(bad), flags, None, false, true), Restored::default(), "{bad}");
        }
    }

    #[test]
    fn a_codex_pane_whose_thread_is_gone_starts_a_new_one_on_the_same_flags() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let record = format!("codex:{THREAD}");
        let role = AgentRole { name: "coder".into(), harness: Harness::Codex, model: Some("gpt-5".into()), ..Default::default() };
        let socket = Some((":workspace", std::path::Path::new("/tmp/mira.sock")));
        let launch = launch_command(Some(&role), Harness::Codex, None, None, None, None, socket, None, None, q);
        let flags = ResumeFlags { launch: Some(&launch), ..Default::default() };
        // As the pane's shell says it: any but cmd, and cmd.
        let notice = "echo 'The previous Codex conversation was not found, starting a new one.'; ";
        let cmd_notice = "echo The previous Codex conversation was not found, starting a new one. & ";
        let gone = Some(notice);
        let fresh = format!("{notice}{launch}");
        assert!(launch.starts_with("codex --model 'gpt-5' ") && launch.contains("permissions.mirador"), "{launch}");

        // Typed in on unix, offered on a keypress on Windows, as a resume is.
        assert_eq!(restore_pane(None, false, Some(&record), flags, gone, false, true), Restored { command: None, startup_input: Some(fresh.clone()) });
        assert_eq!(restore_pane(None, false, Some(&record), flags, gone, false, false), Restored { command: Some(fresh.clone()), startup_input: None });
        // A plain Codex pane: plain `codex`.
        assert_eq!(
            restore_pane(None, false, Some(&record), ResumeFlags::default(), gone, false, true).startup_input,
            Some(format!("{notice}codex"))
        );
        assert_eq!(
            restore_pane(None, false, Some(&record), flags, Some(cmd_notice), false, false).command,
            Some(format!("{cmd_notice}{launch}"))
        );
        // A thread Codex keeps resumes, as before.
        assert!(restore_pane(None, false, Some(&record), flags, None, false, true).startup_input.unwrap().starts_with(&format!("codex resume {THREAD} ")));
        // A remote pane never resumes.
        assert_eq!(restore_pane(None, true, Some(&record), flags, gone, false, true), Restored::default());
        assert_eq!(restore_pane(None, false, Some("codex:a b"), flags, gone, false, true), Restored::default());

        // Windows saved the fresh line back as a command pane. Its new
        // Codex recorded a new thread: the next launch resumes that one,
        // not another fresh start; with no record, a plain shell.
        let next = "019a3f2e-7b1c-7d20-9e4f-ffffffffffff";
        assert_eq!(
            restore_pane(Some(&fresh), false, Some(&format!("codex:{next}")), flags, None, false, false).command,
            Some(format!("codex resume {next}{}", launch.strip_prefix("codex").unwrap()))
        );
        for saved in [fresh.clone(), format!("{cmd_notice}{launch}")] {
            assert_eq!(restore_pane(Some(&saved), false, None, flags, None, false, false), Restored::default(), "{saved}");
        }
    }

    #[test]
    fn restores_an_antigravity_pane_in_its_conversation() {
        let id = "ec33ebf9-0cba-4100-8142-c61503f6c587";
        let record = format!("antigravity:{id}");
        assert_eq!(session_harness(&record), Harness::Antigravity);
        assert_eq!(restore_command(&record, ResumeFlags::default()), Some(format!("agy --conversation {id}")));
        let launch = "agy --model 'x'";
        let flags = ResumeFlags { launch: Some(launch), ..Default::default() };
        let resume = format!("agy --conversation {id} --model 'x'");
        assert_eq!(restore_command(&record, flags), Some(resume.clone()));
        assert_eq!(restore_command("antigravity:$(id)", flags), None);
        assert_eq!(launch_command(None, Harness::Antigravity, None, None, None, None, None, None, None, |s| s.to_string()), "agy");

        // Typed in on unix, offered on a keypress on Windows.
        assert_eq!(restore_pane(None, false, Some(&record), flags, None, false, true), Restored { command: None, startup_input: Some(resume.clone()) });
        assert_eq!(restore_pane(None, false, Some(&record), flags, None, false, false), Restored { command: Some(resume.clone()), startup_input: None });
        // Saved back as a command pane: derived again, never kept.
        assert_eq!(restore_pane(Some(&resume), false, None, flags, None, false, false), Restored::default());

        // Lost: a fresh agy on the same flags, saying so.
        let notice = "echo 'The previous Antigravity conversation was not found, starting a new one.'; ";
        let fresh = format!("{notice}{launch}");
        assert_eq!(restore_pane(None, false, Some(&record), flags, Some(notice), false, true).startup_input, Some(fresh.clone()));
        assert_eq!(
            restore_pane(None, false, Some(&record), ResumeFlags::default(), Some(notice), false, true).startup_input,
            Some(format!("{notice}agy"))
        );
        assert_eq!(restore_pane(Some(&fresh), false, None, flags, None, false, false), Restored::default());
    }

    /// Plain, agy gets its task as `-i`, which runs it and stays
    /// interactive. A role adds its model and effort, and its prompt file
    /// in the environment, for our SessionStart hook to read.
    #[test]
    fn starts_agy_plain_and_from_a_role() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        assert_eq!(plain_harness(Some(Harness::Antigravity)), Ok(Harness::Antigravity));
        assert_eq!(launch_command(None, Harness::Antigravity, None, None, None, Some("-v fix it's"), None, None, None, q), r"agy -i '-v fix it'\''s'");
        assert_eq!(launch_command(None, Harness::Antigravity, None, None, None, None, None, None, None, q), "agy");

        let role = AgentRole {
            name: "scout".into(),
            harness: Harness::Antigravity,
            model: Some("gemini-4-hydrogen-high".into()),
            effort: Some("high".into()),
            ..Default::default()
        };
        let file = std::env::temp_dir().join("prompts/scout.md");
        let settings = std::env::temp_dir().join("s.json");
        let line = launch_command(Some(&role), Harness::Claude, Some("You scout."), Some(&file), Some(&settings), Some("go"), None, None, None, q);
        assert_eq!(line, "agy --model 'gemini-4-hydrogen-high' --effort 'high' -i 'go'");
        // The variable is the shell's to set, by its own form.
        let posix = |name: &str, value: &str, line: &str| Some(format!("{name}={} {line}", q(value)));
        assert_eq!(
            with_launch_env(Some(&role), Harness::Claude, Some(&file), line.clone(), posix),
            Ok(format!("{AGY_PROMPT}={} {line}", q(&file.to_string_lossy())))
        );
        // A shell that cannot set it refuses the start, naming why.
        let err = with_launch_env(Some(&role), Harness::Claude, Some(&file), line.clone(), |_, _, _| None).unwrap_err();
        assert!(err.contains(AGY_PROMPT) && err.contains("PowerShell"), "{err}");
        // No prompt file, no variable: the prompt is never put inline.
        let bare = launch_command(Some(&role), Harness::Claude, Some("You scout."), None, None, None, None, None, None, q);
        assert_eq!(bare, "agy --model 'gemini-4-hydrogen-high' --effort 'high'");
        let never = |_: &str, _: &str, _: &str| -> Option<String> { panic!("no variable to set") };
        assert_eq!(with_launch_env(Some(&role), Harness::Claude, None, bare.clone(), never), Ok(bare));
        // Nor for any other harness, or a plain agy.
        let codex = AgentRole { harness: Harness::Codex, ..role.clone() };
        assert_eq!(with_launch_env(Some(&codex), Harness::Claude, Some(&file), "codex".into(), never), Ok("codex".into()));
        assert_eq!(with_launch_env(None, Harness::Antigravity, Some(&file), "agy".into(), never), Ok("agy".into()));
    }

    /// A role's agy resumes on its flags, without its prompt's variable:
    /// the prompt is already in the conversation.
    #[test]
    fn restores_an_antigravity_role_on_its_flags_without_its_prompt() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let id = "ec33ebf9-0cba-4100-8142-c61503f6c587";
        let record = format!("antigravity:{id}");
        let role = AgentRole { name: "scout".into(), harness: Harness::Antigravity, model: Some("m".into()), ..Default::default() };
        let file = std::env::temp_dir().join("Mirador data/prompts/scout.md");
        let bare = launch_command(Some(&role), Harness::Claude, None, Some(&file), None, None, None, None, None, q);
        let posix = |name: &str, value: &str, line: &str| Some(format!("{name}={} {line}", q(value)));
        let launch = with_launch_env(Some(&role), Harness::Claude, Some(&file), bare.clone(), posix).unwrap();
        let env = format!("{AGY_PROMPT}={} ", q(&file.to_string_lossy()));
        assert_eq!(launch, format!("{env}agy --model 'm'"));
        let resume = format!("agy --conversation {id} --model 'm'");
        // The restore's own: the resume on the bare line, the variable (in
        // any shell's form) only on the fresh start after a lost one.
        let ps = format!(
            "& {{ $was = $env:{AGY_PROMPT}; $env:{AGY_PROMPT} = 'C:\\James'' Files\\scout.md'; try {{ {bare} }} finally {{ $env:{AGY_PROMPT} = $was }} }}"
        );
        let split = ResumeFlags { launch: Some(&bare), relaunch: Some(&ps), ..Default::default() };
        assert_eq!(restore_command(&record, split), Some(resume.clone()));
        assert_eq!(restore_pane(None, false, Some(&record), split, None, false, true).startup_input, Some(resume.clone()));
        let notice = "echo 'The previous Antigravity conversation was not found, starting a new one.'; ";
        assert_eq!(restore_pane(None, false, Some(&record), split, Some(notice), false, false).command, Some(format!("{notice}{ps}")));
        // Saved back as a command pane by Windows: derived again, not kept.
        assert_eq!(restore_pane(Some(&resume), false, None, split, None, false, false), Restored::default());
        // A lost conversation starts fresh, which needs the prompt again.
        let posix = ResumeFlags { launch: Some(&bare), relaunch: Some(&launch), ..Default::default() };
        assert_eq!(restore_pane(None, false, Some(&record), posix, Some(notice), false, true).startup_input, Some(format!("{notice}{launch}")));
        // Where the shell cannot set it (no relaunch), on the bare line, as
        // when the prompt file is gone.
        let cmd = ResumeFlags { launch: Some(&bare), ..Default::default() };
        assert_eq!(restore_pane(None, false, Some(&record), cmd, Some(notice), false, true).startup_input, Some(format!("{notice}{bare}")));
        // Not agy's line: nothing to resume with.
        assert_eq!(agy_resume_line(id, "claude"), None);
        assert_eq!(agy_resume_line(id, "agyx"), None);
    }

    #[test]
    fn knows_when_claude_code_has_lost_a_session() {
        let root = std::env::temp_dir().join(format!("mira-claude-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let transcript = root.join(".claude-work/projects/-u-w/s1.jsonl");
        let known = Some(transcript.as_path());
        // Its `projects` not there: perhaps not this computer's, so nothing known.
        assert!(!claude_session_gone(known, "s1"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        assert!(claude_session_gone(known, "s1"), "no transcript, so no conversation to resume");
        std::fs::write(&transcript, "").unwrap();
        assert!(!claude_session_gone(known, "s1"));
        std::fs::remove_file(&transcript).unwrap();
        // No transcript known: a session file from before they were kept.
        assert!(!claude_session_gone(None, "s1"));
        // A transcript of another session, or not where Claude Code writes one.
        assert!(!claude_session_gone(known, "s2"));
        assert!(!claude_session_gone(Some(&root.join(".claude-work/s1.jsonl")), "s1"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn knows_when_claude_codes_daemon_has_lost_a_job() {
        let root = std::env::temp_dir().join(format!("mira-claude-job-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let config = root.join(".claude-work");
        let transcript = config.join("projects/-u-w/s1.jsonl");
        let known = Some(transcript.as_path());
        // No `jobs` directory: perhaps not this computer's, so nothing known.
        assert!(!claude_job_gone(known, "j9"));
        std::fs::create_dir_all(config.join("jobs")).unwrap();
        assert!(claude_job_gone(known, "j9"), "no job directory, so nothing to attach to");
        std::fs::create_dir_all(config.join("jobs/j9")).unwrap();
        assert!(!claude_job_gone(known, "j9"));
        // No transcript known, or one not where Claude Code writes it.
        assert!(!claude_job_gone(None, "j8"));
        assert!(!claude_job_gone(Some(&config.join("s1.jsonl")), "j8"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_claude_daemon_pane_whose_job_is_gone_starts_a_new_session_on_the_same_flags() {
        let flags = ResumeFlags { model: Some("'opus'"), effort: Some("'max'"), ..Default::default() };
        let notice = "echo 'The previous Claude Code conversation was not found, starting a new one.'; ";
        let fresh = format!("{notice}claude --model 'opus' --effort 'max'");

        // Typed in where its exit is seen or reported, offered on a
        // keypress where neither, as a resume is.
        assert_eq!(restore_pane(None, false, Some("claude-bg:j9"), flags, Some(notice), false, true), Restored { command: None, startup_input: Some(fresh.clone()) });
        assert_eq!(restore_pane(None, false, Some("claude-bg:j9"), flags, Some(notice), true, false), Restored { command: None, startup_input: Some(fresh.clone()) });
        assert_eq!(restore_pane(None, false, Some("claude-bg:j9"), flags, Some(notice), false, false), Restored { command: Some(fresh.clone()), startup_input: None });
        // Kept, or not known lost: attached as before, with no flags.
        assert_eq!(restore_pane(None, false, Some("claude-bg:j9"), flags, None, false, true).startup_input.as_deref(), Some("claude attach j9"));
        // Saved back as a command pane: the next launch takes the new record.
        assert_eq!(restore_pane(Some(&fresh), false, Some("claude-bg:j10"), flags, None, false, false).command.as_deref(), Some("claude attach j10"));
        assert_eq!(restore_pane(Some(&fresh), false, Some("claude-bg:j10"), flags, None, true, false).startup_input.as_deref(), Some("claude attach j10"));
    }

    #[test]
    fn a_claude_pane_whose_session_is_gone_starts_a_new_one_on_the_same_flags() {
        let flags = ResumeFlags {
            model: Some("'opus'"),
            effort: Some("'max'"),
            settings: Some("'/p/r.settings.json'"),
            prompt: Some("'/p/r.md'"),
            launch: None,
            relaunch: None,
        };
        let role = " --model 'opus' --effort 'max' --settings '/p/r.settings.json' --append-system-prompt-file '/p/r.md'";
        assert_eq!(conversation_gone(Harness::Claude), "The previous Claude Code conversation was not found, starting a new one.");
        let notice = "echo 'The previous Claude Code conversation was not found, starting a new one.'; ";
        let cmd_notice = "echo The previous Claude Code conversation was not found, starting a new one. & ";
        let fresh = format!("{notice}claude{role}");

        // Typed in where its exit is seen or reported, offered on a
        // keypress where neither, as a resume is.
        assert_eq!(restore_pane(None, false, Some("claude-fg:s1"), flags, Some(notice), false, true), Restored { command: None, startup_input: Some(fresh.clone()) });
        assert_eq!(restore_pane(None, false, Some("claude-fg:s1"), flags, Some(notice), true, false), Restored { command: None, startup_input: Some(fresh.clone()) });
        assert_eq!(restore_pane(None, false, Some("claude-fg:s1"), flags, Some(notice), false, false), Restored { command: Some(fresh.clone()), startup_input: None });
        // Kept, or not known lost: resumed as before.
        assert_eq!(restore_pane(None, false, Some("claude-fg:s1"), flags, None, false, true).startup_input, Some(format!("claude --resume s1{role}")));
        // An older record is left as it was.
        assert_eq!(restore_pane(None, false, Some("claude:old"), flags, Some(notice), false, true).command.as_deref(), Some("claude --resume old"));

        // Saved back as a command pane, in either shell's words: once the
        // new session is recorded, the next launch resumes it.
        for saved in [fresh.clone(), format!("{cmd_notice}claude{role}")] {
            assert_eq!(restore_pane(Some(&saved), false, Some("claude-fg:s2"), flags, None, false, false).command, Some(format!("claude --resume s2{role}")), "{saved}");
            assert_eq!(restore_pane(Some(&saved), false, Some("claude-fg:s2"), flags, None, true, false).startup_input, Some(format!("claude --resume s2{role}")), "{saved}");
            assert_eq!(restore_pane(Some(&saved), false, None, flags, None, false, false), Restored::default(), "{saved}");
        }
    }

    /// A restored Claude Code runs in its config directory whether its
    /// resume is typed or waits for a keypress: the resume and a daemon
    /// job's attach whole, a new start after a lost session with the
    /// notice first, so a POSIX shell does not give the variable to the
    /// echo alone.
    #[test]
    fn a_claude_line_runs_in_its_config_directory() {
        let notice = format!("echo '{}'; ", conversation_gone(Harness::Claude));
        let in_dir = |line: &str| format!("DIR {line}");
        let run = |line: &str| with_claude_config_dir(line, &notice, in_dir);
        // The lines as the restore writes them, so a change to their text
        // shows here.
        let flags = ResumeFlags {
            model: Some("opus"),
            ..Default::default()
        };
        let resume = restore_command("claude-fg:s1", flags).unwrap();
        assert_eq!(run(&resume), "DIR claude --resume s1 --model opus");
        let attach = restore_command("claude-bg:j9", ResumeFlags::default()).unwrap();
        assert_eq!(run(&attach), "DIR claude attach j9");
        let (session, gone) = (Some("claude-fg:s1"), Some(notice.as_str()));
        let restored = restore_pane(None, false, session, flags, gone, true, true);
        let fresh = restored.startup_input.unwrap();
        assert_eq!(run(&fresh), format!("{notice}DIR claude --model opus"));
    }

    /// Any other line a pane runs is not Claude Code's to set a directory
    /// for: a real command pane, another harness's resume or new start.
    #[test]
    fn any_other_line_runs_as_it_is() {
        let notice = format!("echo '{}'; ", conversation_gone(Harness::Claude));
        let in_dir = |line: &str| format!("DIR {line}");
        let codex_gone = format!("echo '{}'; codex", conversation_gone(Harness::Codex));
        for line in ["npm test", "codex resume t1", &codex_gone, "claude"] {
            assert_eq!(with_claude_config_dir(line, &notice, in_dir), line);
        }
    }

    #[test]
    fn reads_the_model_flag() {
        assert_eq!(model_flag("claude --model opus --resume x").as_deref(), Some("opus"));
        assert_eq!(model_flag("node /a/claude --model=claude-sonnet-5-5").as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!(model_flag("claude --resume x"), None);
        assert_eq!(model_flag("claude --model"), None);
        assert_eq!(model_flag("codex -m gpt-5-codex").as_deref(), Some("gpt-5-codex"));
        assert_eq!(model_flag("opencode -m anthropic/claude-opus-5-5").as_deref(), Some("anthropic/claude-opus-5-5"));
        // `python -m` names the program, not a model.
        assert_eq!(model_flag("python3 -m aider"), None);
        assert_eq!(model_flag("python3 -m aider --model sonnet").as_deref(), Some("sonnet"));
        assert_eq!(model_flag("vim --model x"), None);
    }

    #[test]
    fn only_a_session_start_not_from_compacting_marks_a_start() {
        for source in [Some("startup"), Some("resume"), Some("clear"), None] {
            assert!(marks_session_start("session-start", source), "{source:?}");
        }
        assert!(!marks_session_start("session-start", Some("compact")), "the same process, its shells still running");
        assert!(!marks_session_start("stop", None));
    }

    #[test]
    fn hook_events_set_the_status() {
        use AgentStatus::*;
        assert_eq!(hook_status("prompt-submit", None, None), Some(Working));
        assert_eq!(hook_status("post-tool", None, None), Some(Working));
        assert_eq!(hook_status("stop", None, None), Some(Idle));
        // A turn that ended on an API error is over too.
        assert_eq!(hook_status("stop-failure", None, None), Some(Idle));
        assert_eq!(hook_status("session-start", None, None), Some(Idle));
        assert_eq!(hook_status("notification", Some("permission_prompt"), Some("Claude needs your permission to use Bash")), Some(NeedsYou));
        assert_eq!(hook_status("notification", Some("elicitation_dialog"), None), Some(NeedsYou));
        // Idle reminders and auth notices change nothing.
        assert_eq!(hook_status("notification", Some("idle_prompt"), Some("Claude is waiting for your input")), None);
        assert_eq!(hook_status("notification", Some("auth_success"), None), None);
        // Without a type, the message decides.
        assert_eq!(hook_status("notification", None, Some("Claude is waiting for your input")), None);
        assert_eq!(hook_status("notification", None, Some("Claude needs your permission to use Edit")), Some(NeedsYou));
        assert_eq!(hook_status("something-new", None, None), None);
        // A Pi's model change carries figures, not news of what it does.
        assert_eq!(hook_status("model-change", None, None), None);
        // Nor an OpenCode's step's end, which ends no turn.
        assert_eq!(hook_status("usage", None, None), None);
    }

    #[test]
    fn hook_events_name_what_their_notification_is_about() {
        use NotifyKind::*;
        assert_eq!(hook_notify_kind("notification", Some("permission_prompt"), None), Some(NeedsYou));
        assert_eq!(hook_notify_kind("notification", None, Some("Claude needs your permission to use Edit")), Some(NeedsYou));
        assert_eq!(hook_notify_kind("notification", Some("idle_prompt"), Some("Claude is waiting for your input")), Some(Reminder));
        assert_eq!(hook_notify_kind("stop", None, None), Some(TurnEnded));
        assert_eq!(hook_notify_kind("stop-failure", None, None), Some(Failed));
        assert_eq!(hook_notify_kind("prompt-submit", None, None), None);
        assert_eq!(hook_notify_kind("session-start", None, None), None);
    }

    #[test]
    fn claude_reports_its_directory_only_when_it_starts() {
        let dir = std::env::temp_dir().join("work").display().to_string();
        let at = Some(dir.as_str());
        assert_eq!(claude_launch_cwd("session-start", Some("startup"), at), Some(dir.clone()));
        assert_eq!(claude_launch_cwd("session-start", Some("resume"), at), Some(dir.clone()));
        assert_eq!(claude_launch_cwd("session-start", Some("startup"), None), None);
    }

    #[test]
    fn claude_moving_after_its_start_leaves_the_pane_where_it_started() {
        let dir = std::env::temp_dir().join("worktree").display().to_string();
        let at = Some(dir.as_str());
        // A clear or a compact restarts nothing; a source not named is not trusted.
        for source in [Some("clear"), Some("compact"), None] {
            assert_eq!(claude_launch_cwd("session-start", source, at), None, "{source:?}");
        }
        // Later hooks carry where the agent has `cd`-ed to since.
        for event in ["stop", "prompt-submit", "notification", "post-tool"] {
            assert_eq!(claude_launch_cwd(event, None, at), None, "{event}");
            assert_eq!(claude_launch_cwd(event, Some("startup"), at), None, "{event}");
        }
    }

    #[test]
    fn a_shell_is_busy_while_anything_else_is_on_its_terminal() {
        let procs = parse_ps(PS);
        let alone = parse_ps("  101 ttys009  -/bin/zsh\n  102 ttys010  -/bin/zsh\n  103 ttys010  vim notes.md\n");
        assert!(!shell_busy(&alone, 101));
        assert!(shell_busy(&alone, 102));
        // No such process: refuse rather than type blind.
        assert!(shell_busy(&alone, 999));
        // The PS fixture's shell with `claude` on its terminal is busy.
        let shell = procs.iter().find(|p| p.args.ends_with("zsh") && procs.iter().any(|q| q.pid != p.pid && q.tty == p.tty)).unwrap();
        assert!(shell_busy(&procs, shell.pid));
    }

    #[test]
    fn builds_the_launch_command() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        assert_eq!(launch_command(None, Harness::Claude, None, None, None, None, None, None, None, q), "claude");
        assert_eq!(launch_command(None, Harness::Claude, None, None, None, Some("fix the flaky test"), None, None, None, q), "claude 'fix the flaky test'");
        // A plain Claude Code has settings of its own: the `mira` it may
        // run unasked, here, and on a remote its hooks too.
        let local = std::env::temp_dir().join("prompts").join("claude-1.settings.json");
        assert_eq!(
            launch_command(None, Harness::Claude, None, None, Some(&local), None, None, None, None, q),
            format!("claude --settings {}", q(&local.to_string_lossy()))
        );
        let settings = std::path::Path::new("/h/.mirador/run/p.settings.json");
        assert_eq!(
            launch_command(None, Harness::Claude, None, None, Some(settings), Some("go"), None, None, None, q),
            "claude --settings '/h/.mirador/run/p.settings.json' 'go'"
        );
        assert_eq!(launch_command(None, Harness::Codex, None, None, Some(settings), None, None, None, None, q), "codex");
        let role = AgentRole {
            name: "reviewer".into(),
            model: Some("opus".into()),
            ..Default::default()
        };
        let prompt = "You review.\nNever edit files; it's read-only.";
        // A prompt file is what Claude Code gets, when there is one.
        let file = std::path::Path::new("/data/prompts/p1.md");
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, Some(prompt), Some(file), None, Some("look at\r\nmain\u{3}"), None, None, None, q),
            r"claude --model 'opus' --append-system-prompt-file '/data/prompts/p1.md' --name 'reviewer' 'look at main'"
        );
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, Some(prompt), None, None, None, None, None, None, q),
            r"claude --model 'opus' --append-system-prompt 'You review. Never edit files; it'\''s read-only.' --name 'reviewer'"
        );
        // A role that limits its tools says where its settings are.
        let settings = std::path::Path::new("/data/prompts/reviewer-2.settings.json");
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, None, None, Some(settings), None, None, None, None, q),
            r"claude --model 'opus' --settings '/data/prompts/reviewer-2.settings.json' --name 'reviewer'"
        );
        let bare = AgentRole { name: "plain".into(), ..Default::default() };
        assert_eq!(launch_command(Some(&bare), Harness::Claude, Some("  "), Some(file), None, Some("  "), None, None, None, q), "claude --name 'plain'");
        // Its effort comes right after its model.
        let deep = AgentRole { effort: Some("max".into()), ..role.clone() };
        assert_eq!(
            launch_command(Some(&deep), Harness::Claude, None, None, None, Some("go"), None, None, None, q),
            "claude --model 'opus' --effort 'max' --name 'reviewer' 'go'"
        );
    }

    /// Pi takes its first message as an argument, after `--` so a task
    /// that starts with `-` is not an option; OpenCode's TUI as
    /// `--prompt`. With no task, either starts bare.
    #[test]
    fn starts_plain_pi_and_opencode_with_the_task_as_their_first_message() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        assert_eq!(plain_harness(Some(Harness::Pi)), Ok(Harness::Pi));
        assert_eq!(plain_harness(Some(Harness::OpenCode)), Ok(Harness::OpenCode));
        assert_eq!(launch_command(None, Harness::Pi, None, None, None, Some("fix it's\nbug"), None, None, None, q), r"pi -- 'fix it'\''s bug'");
        assert_eq!(launch_command(None, Harness::Pi, None, None, None, Some("-v fix it"), None, None, None, q), "pi -- '-v fix it'");
        assert_eq!(launch_command(None, Harness::OpenCode, None, None, None, Some("do x"), None, None, None, q), "opencode --prompt 'do x'");
        assert_eq!(launch_command(None, Harness::Pi, None, None, None, None, None, None, None, q), "pi");
        assert_eq!(launch_command(None, Harness::OpenCode, None, None, None, Some(" "), None, None, None, q), "opencode");
    }

    /// A Pi role: its model, its effort as `--thinking`, its prompt file
    /// through `--append-system-prompt` (which reads a file's contents),
    /// its name, then the task after `--`.
    #[test]
    fn starts_a_pi_role_with_its_model_thinking_and_prompt_file() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let role = AgentRole {
            name: "dev".into(),
            harness: Harness::Pi,
            model: Some("sonnet".into()),
            effort: Some("high".into()),
            ..Default::default()
        };
        let file = std::path::Path::new("/p/dev.md");
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, Some("You build."), Some(file), None, Some("go"), None, None, None, q),
            "pi --model 'sonnet' --thinking 'high' --append-system-prompt '/p/dev.md' --name 'dev' -- 'go'"
        );
        let bare = AgentRole { model: None, effort: None, ..role };
        assert_eq!(
            launch_command(Some(&bare), Harness::Claude, Some("You build."), None, None, None, None, None, None, q),
            "pi --append-system-prompt 'You build.' --name 'dev'"
        );
    }

    /// An OpenCode role's model and prompt go in the config its own
    /// server reads (`--standalone`): an agent named after the role, the
    /// default, its prompt read from the file. Without a prompt, only the
    /// model.
    #[test]
    fn starts_an_opencode_role_on_a_server_of_its_own_with_its_config() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let role = AgentRole {
            name: "dev".into(),
            harness: Harness::OpenCode,
            model: Some("anthropic/claude-haiku-5-5".into()),
            ..Default::default()
        };
        let file = std::path::Path::new("/Library/Application Support/p/dev.md");
        let config = opencode_config(&role, Some("You build."), Some(file));
        let config: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert_eq!(
            config,
            serde_json::json!({
                "model": "anthropic/claude-haiku-5-5",
                "agent": { "dev": { "mode": "primary", "prompt": "{file:/Library/Application Support/p/dev.md}" } },
                "default_agent": "dev"
            })
        );
        let line = launch_command(Some(&role), Harness::Claude, Some("You build."), Some(file), None, Some("go"), None, None, None, q);
        assert_eq!(line, format!("OPENCODE_CONFIG_CONTENT={} opencode --standalone --prompt 'go'", q(&config.to_string())));
        let unprompted = opencode_config(&role, None, None);
        assert_eq!(unprompted, r#"{"model":"anthropic/claude-haiku-5-5"}"#);
        // A plain OpenCode shares the person's server, as they run it.
        assert_eq!(launch_command(None, Harness::OpenCode, None, None, None, Some("go"), None, None, None, q), "opencode --prompt 'go'");
    }

    #[test]
    fn starts_plain_codex_when_asked_and_refuses_harnesses_it_cannot_start() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        assert_eq!(plain_harness(None), Ok(Harness::Claude));
        assert_eq!(plain_harness(Some(Harness::Codex)), Ok(Harness::Codex));
        assert!(plain_harness(Some(Harness::Gemini)).unwrap_err().contains("Claude Code, Codex, Pi, OpenCode or Antigravity"));
        assert_eq!(launch_command(None, Harness::Codex, None, None, None, Some("go"), None, None, None, q), "codex 'go'");
        // It may reach the app as a Codex role may.
        let socket = Some((":read-only", std::path::Path::new("/tmp/mira.sock")));
        assert!(launch_command(None, Harness::Codex, None, None, None, None, socket, None, None, q)
            .starts_with("codex -c 'default_permissions=\"mirador\"'"));
        // A role's harness wins over the plain one.
        let claude = AgentRole { name: "reviewer".into(), ..Default::default() };
        assert_eq!(launch_command(Some(&claude), Harness::Codex, None, None, None, None, None, None, None, q), "claude --name 'reviewer'");
    }

    #[test]
    fn starts_a_codex_role_with_its_prompt_as_instructions() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let role = AgentRole { name: "dev".into(), harness: Harness::Codex, model: Some("gpt-5".into()), ..Default::default() };
        // Without a file, inline; the escapes are TOML's.
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, Some("Line \"one\"\r\n\tC:\\path"), None, None, Some("go"), None, None, None, q),
            r#"codex --model 'gpt-5' -c 'developer_instructions="Line \"one\"\n\tC:\\path"' 'go'"#
        );
        // With one, the shell reads the override from it, as one word.
        let file = std::path::Path::new("/data/prompts/dev-1.toml");
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, Some("You build."), Some(file), None, Some("go"), None, None, None, q),
            r#"codex --model 'gpt-5' -c "$(command cat '/data/prompts/dev-1.toml')" 'go'"#
        );
        // The override reads back as the prompt.
        let prompt = "a \"b\"\nc\\d\u{7}  e";
        let value: toml::Table = toml::from_str(&codex_instructions(prompt)).unwrap();
        assert_eq!(value["developer_instructions"].as_str(), Some(prompt));
        assert_eq!(launch_command(Some(&role), Harness::Claude, None, None, None, None, None, None, None, q), "codex --model 'gpt-5'");
        let deep = AgentRole { effort: Some("xhigh".into()), ..role.clone() };
        assert_eq!(
            launch_command(Some(&deep), Harness::Claude, Some("You build."), None, None, None, None, None, None, q),
            r#"codex --model 'gpt-5' -c 'model_reasoning_effort="xhigh"' -c 'developer_instructions="You build."'"#
        );
        // A long prompt makes no long line: a line over 1 KB typed into a
        // shell is cut or garbled (`codex_instructions`).
        let long = "Review every step. ".repeat(270);
        let file = std::path::Path::new("/Users/someone/Library/Application Support/Mirador/prompts/dev-0123456789abcdef.toml");
        let socket = Some((":workspace", std::path::Path::new("/var/folders/xy/abcdefghijklmnop/T/mira-501.sock")));
        let line = launch_command(Some(&deep), Harness::Claude, Some(&long), Some(file), None, None, socket, None, None, q);
        assert!(long.len() > 5000 && line.len() < 700, "{} bytes: {line}", line.len());
        // Its profile is the person's own, named as it is.
        let yolo = AgentRole { profile: Some("gpt-6".into()), ..role.clone() };
        assert_eq!(launch_command(Some(&yolo), Harness::Claude, None, None, None, Some("go"), None, None, None, q), "codex --model 'gpt-5' --profile 'gpt-6' 'go'");
    }

    #[test]
    fn gives_codex_miradors_notify_in_front_of_the_persons_own() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let mira = std::path::Path::new("/Applications/Mirador.app/Contents/MacOS/mira");
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Theirs, from the profile before the config.
        let config = "notify = [\"notify-send\", \"Codex\"]";
        assert_eq!(codex_user_notify(Some(config), None), Some(argv(&["notify-send", "Codex"])));
        assert_eq!(codex_user_notify(Some(config), Some("notify = [\"say\"]")), Some(argv(&["say"])));
        assert_eq!(codex_user_notify(Some(config), Some("model = \"gpt-5\"")), Some(argv(&["notify-send", "Codex"])));
        assert_eq!(codex_user_notify(Some("notify = \"notify-send\""), None), None, "not a list");
        assert_eq!(codex_user_notify(Some("notify = []"), None), None);
        assert_eq!(codex_user_notify(None, None), None);
        // Ours, with theirs after `--`, or alone.
        let mine = "/Applications/Mirador.app/Contents/MacOS/mira";
        assert_eq!(codex_notify_argv(mira, None), argv(&[mine, "codex-notify"]));
        let theirs = Some(argv(&["notify-send", "Codex"]));
        assert_eq!(codex_notify_argv(mira, theirs.clone()), argv(&[mine, "codex-notify", "--", "notify-send", "Codex"]));
        // Theirs already ours, from any mira: unwrapped, never nested.
        let old = argv(&["/old/place/mira.exe", "codex-notify", "--", "notify-send", "Codex"]);
        assert_eq!(codex_notify_argv(mira, Some(old)), argv(&[mine, "codex-notify", "--", "notify-send", "Codex"]));
        assert_eq!(codex_notify_argv(mira, Some(argv(&[mine, "codex-notify"]))), argv(&[mine, "codex-notify"]));
        // What `mira codex-notify` gets back: theirs, then the payload.
        let given = argv(&["--", "notify-send", "Codex", "{}"]);
        assert_eq!(split_codex_notify(&given), (&given[1..3], Some("{}")));
        let alone = argv(&["{}"]);
        assert_eq!(split_codex_notify(&alone), (&[][..], Some("{}")));
        assert_eq!(split_codex_notify(&[]), (&[][..], None));
        // As a `-c`: literal strings, no double quote for PowerShell 5.1 to
        // strip, a Windows path as it is; a quote falls back to escapes.
        let windows = argv(&[r"C:\Program Files\Mirador\mira.exe", "codex-notify"]);
        assert_eq!(codex_notify_override(&windows), r"notify=['C:\Program Files\Mirador\mira.exe','codex-notify']");
        assert_eq!(codex_notify_override(&argv(&["it's"])), r#"notify=["it's"]"#);
        for list in [windows, argv(&["it's", "a\\b"])] {
            assert_eq!(codex_user_notify(Some(&codex_notify_override(&list)), None), Some(list), "reads back");
        }
        // On every Codex's line, a role's or plain, after the socket; never
        // on Claude Code's.
        let ours = codex_notify_argv(mira, theirs);
        let socket = Some((":read-only", std::path::Path::new("/tmp/mira.sock")));
        let line = launch_command(None, Harness::Codex, None, None, None, Some("go"), socket, Some(&ours), None, q);
        assert!(
            line.ends_with(&format!(
                "-c 'features.network_proxy=true' -c 'notify=['\\''{mine}'\\'','\\''codex-notify'\\'','\\''--'\\'','\\''notify-send'\\'','\\''Codex'\\'']' 'go'"
            )),
            "{line}"
        );
        let claude = AgentRole { name: "reviewer".into(), ..Default::default() };
        assert_eq!(launch_command(Some(&claude), Harness::Claude, None, None, None, None, None, Some(&ours), None, q), "claude --name 'reviewer'");
    }

    #[test]
    fn lets_a_codex_role_reach_miradors_socket_and_nothing_else() {
        let q = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
        let role = AgentRole { name: "dev".into(), harness: Harness::Codex, model: Some("gpt-5".into()), ..Default::default() };
        let socket = Some((":read-only", std::path::Path::new("/var/folders/x/T/mira-501.sock")));
        // The base is what the person's Codex would run on, made no looser.
        assert_eq!(
            launch_command(Some(&role), Harness::Claude, Some("You review."), None, None, None, socket, None, None, q),
            "codex --model 'gpt-5' -c 'developer_instructions=\"You review.\"' \
             -c 'default_permissions=\"mirador\"' -c 'permissions.mirador.extends=\":read-only\"' \
             -c 'permissions.mirador.network.unix_sockets={\"/var/folders/x/T/mira-501.sock\"=\"allow\"}' \
             -c 'permissions.mirador.network.enabled=true' -c 'features.network_proxy=true'"
        );
        // Claude Code is started as before.
        let claude = AgentRole { name: "reviewer".into(), ..Default::default() };
        assert_eq!(launch_command(Some(&claude), Harness::Claude, None, None, None, None, socket, None, None, q), "claude --name 'reviewer'");
    }

    #[test]
    fn extends_the_codex_profile_the_person_runs_on() {
        let dir = std::env::temp_dir().join(format!("mira-codex-base-{}", std::process::id()));
        let project = dir.join("repo/sub");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(dir.join("repo/.git")).unwrap();
        let repo = dir.join("repo").canonicalize().unwrap();
        let base = |config: Option<&str>| codex_base_profile(config, Some(&project), None);

        // Their own profile, built-in or theirs: Codex reads its definition.
        assert_eq!(base(Some("default_permissions = \":read-only\"")).as_deref(), Some(":read-only"));
        assert_eq!(base(Some("default_permissions = \"strict\"\n[permissions.strict]\nextends = \":read-only\"")).as_deref(), Some("strict"));
        // None named: Codex's default, by whether the repository is trusted.
        let trusted = format!("[projects.{:?}]\ntrust_level = \"trusted\"", repo.to_string_lossy());
        assert_eq!(base(Some(&trusted)).as_deref(), Some(":workspace"));
        assert_eq!(base(Some(&trusted.replace("trusted\"", "untrusted\""))).as_deref(), Some(":read-only"));
        assert_eq!(base(None).as_deref(), Some(":read-only"));
        assert_eq!(codex_base_profile(Some(&trusted), None, None).as_deref(), Some(":read-only"), "nowhere known");
        // Nothing added where it cannot be done without guessing.
        assert_eq!(base(Some("default_permissions = ")), None, "a config that does not parse");
        assert_eq!(base(Some("sandbox_mode = \"read-only\"")), None, "profiles are ignored then");
        assert_eq!(base(Some("default_permissions = \":danger-full-access\"")), None);

        // The role's Codex profile, its own file, wins over config.toml.
        let in_profile = |config: &str, profile: &str| codex_base_profile(Some(config), Some(&project), Some(profile));
        let top = "default_permissions = \":read-only\"";
        assert_eq!(in_profile(top, "sandbox_mode = \"danger-full-access\""), None, "its sandbox_mode");
        assert_eq!(in_profile(top, "default_permissions = \"locked\"").as_deref(), Some("locked"));
        assert_eq!(in_profile(&trusted, "model = \"gpt-6\"").as_deref(), Some(":workspace"), "silent on it");
        assert_eq!(in_profile(top, "model = "), None, "a profile that does not parse");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_a_harness_as_people_write_it() {
        assert_eq!(harness_named("codex"), Some(Harness::Codex));
        assert_eq!(harness_named(" Claude "), Some(Harness::Claude));
        assert_eq!(harness_named("openCode"), Some(Harness::OpenCode));
        assert_eq!(harness_named("cursor-agent"), Some(Harness::CursorAgent));
        assert_eq!(harness_named("cursorAgent"), Some(Harness::CursorAgent));
        assert_eq!(harness_named("vim"), None);
    }

    #[test]
    fn forgets_an_agent_that_exited_or_never_started() {
        use std::time::Duration;
        let long = Some(START_GRACE + Duration::from_secs(1));
        let short = Some(Duration::from_secs(3));
        // Running: never forgotten, however long ago it started.
        assert!(!forget_agent(true, true, false, long));
        // Ran, then stopped: exited.
        assert!(forget_agent(false, true, false, None));
        // A resume still to be typed: not yet.
        assert!(!forget_agent(false, false, true, long));
        // Never seen: given the grace period, then let go.
        assert!(!forget_agent(false, false, false, short));
        assert!(forget_agent(false, false, false, long));
        // Never seen and never started by us (a hook-recorded session the
        // poller has not caught yet): left alone.
        assert!(!forget_agent(false, false, false, None));
    }

    #[test]
    fn reads_claude_code_session_files() {
        let s = parse_claude_session(
            r#"{"pid":79027,"sessionId":"c299bda0","name":"Default path\nfor panes","nameSource":"auto","jobId":"c5b63b09","status":"busy","kind":"bg"}"#,
        )
        .unwrap();
        assert_eq!(s.pid, 79027);
        assert_eq!(s.name.as_deref(), Some("Default path for panes"));
        assert_eq!(s.job_id.as_deref(), Some("c5b63b09"));
        assert_eq!(s.status, Some(AgentStatus::Working));
        let idle = parse_claude_session(r#"{"pid":1,"status":"idle","name":"  "}"#).unwrap();
        assert_eq!((idle.status, idle.name), (Some(AgentStatus::Idle), None));
        assert_eq!(parse_claude_session(r#"{"pid":1,"status":"thinking"}"#).unwrap().status, None);
        assert_eq!(parse_claude_session(r#"{"name":"no pid"}"#), None);
        assert_eq!(parse_claude_session("not json"), None);
    }

    #[test]
    fn reads_what_a_session_waits_for_and_when_that_last_changed() {
        let waiting = parse_claude_session(
            r#"{"pid":36824,"status":"busy","waitingFor":"dialog open","statusUpdatedAt":1796044292000}"#,
        )
        .unwrap();
        assert_eq!(waiting.waiting_for.as_deref(), Some("dialog open"));
        assert_eq!(waiting.status_updated_ms, Some(1_796_044_292_000));
        let done = parse_claude_session(r#"{"pid":36824,"status":"idle","statusUpdatedAt":1796044344002}"#).unwrap();
        assert_eq!((done.waiting_for, done.status_updated_ms), (None, Some(1_796_044_344_002)));
        // An older Claude Code writes neither.
        let old = parse_claude_session(r#"{"pid":1,"status":"idle"}"#).unwrap();
        assert_eq!((old.waiting_for, old.status_updated_ms), (None, None));
    }

    #[test]
    fn finds_the_session_of_a_pane() {
        let sessions = [
            ClaudeSession { pid: 10, session_id: Some("s-fg".into()), name: Some("fg".into()), ..Default::default() },
            ClaudeSession { pid: 20, session_id: Some("s-bg".into()), job_id: Some("job9".into()), name: Some("bg".into()), ..Default::default() },
        ];
        let name = |found: Option<&ClaudeSession>| found.and_then(|s| s.name.clone());
        // Its own process decides first.
        assert_eq!(name(find_claude_session(&sessions, Some(10), Some("claude-fg:s-bg"), None)).as_deref(), Some("fg"));
        // Then what the hooks recorded.
        assert_eq!(name(find_claude_session(&sessions, Some(99), Some("claude-fg:s-fg"), None)).as_deref(), Some("fg"));
        assert_eq!(name(find_claude_session(&sessions, None, Some("claude-bg:job9"), None)).as_deref(), Some("bg"));
        // An attach with no hooks, by its job.
        assert_eq!(name(find_claude_session(&sessions, Some(99), None, Some("claude attach job9"))).as_deref(), Some("bg"));
        // A job id is not a session id.
        assert_eq!(find_claude_session(&sessions, None, Some("claude-fg:job9"), None), None);
        assert_eq!(find_claude_session(&sessions, None, None, None), None);
    }

    #[test]
    fn an_agents_config_dir_is_its_processs_else_its_transcripts() {
        let root = std::env::temp_dir();
        let work = root.join(".claude-work");
        let transcript = root.join(".claude-mine/projects/-repo/s1.jsonl");
        let work_env = work.display().to_string();
        assert_eq!(claude_config_dir(Some(&work_env), Some(&transcript)), Some(work.clone()));
        assert_eq!(claude_config_dir(None, Some(&transcript)), Some(root.join(".claude-mine")));
        assert_eq!(claude_config_dir(Some(""), Some(&transcript)), Some(root.join(".claude-mine")));
        // Nothing to go by, or a transcript not where Claude Code writes
        // one: the default account.
        assert_eq!(claude_config_dir(Some(" "), None), None);
        assert_eq!(claude_config_dir(None, Some(&root.join("abc.jsonl"))), None);
    }

    #[test]
    fn finds_the_sessions_directory() {
        use std::path::Path;
        let t = Path::new("/Users/u/.claude/projects/-Users-u-w/abc.jsonl");
        assert_eq!(sessions_dir(Some(t)).as_deref(), Some(Path::new("/Users/u/.claude/sessions")));
        let custom = Path::new("/cfg/projects/p/abc.jsonl");
        assert_eq!(sessions_dir(Some(custom)).as_deref(), Some(Path::new("/cfg/sessions")));
        // Not a transcript where Claude Code keeps them: the default.
        let odd = sessions_dir(Some(Path::new("/tmp/abc.jsonl")));
        assert_eq!(odd, crate::claude_integration::claude_dir().map(|d| d.join("sessions")));
    }

    #[test]
    fn a_title_names_what_the_agent_is_on() {
        let claude = Harness::Claude;
        assert_eq!(title_topic("✳ Agent wall tile column logic", claude, &[]).as_deref(), Some("Agent wall tile column logic"));
        assert_eq!(title_topic("⠂ Fix the flaky test", claude, &[Some("coder")]).as_deref(), Some("Fix the flaky test"));
        // The role, the session's name, the harness's, or nothing: no label.
        assert_eq!(title_topic("✳ reviewer", claude, &[Some("reviewer")]), None);
        assert_eq!(title_topic("✳ Fix login", claude, &[None, Some("fix login")]), None);
        assert_eq!(title_topic("✳ Claude Code", claude, &[]), None);
        assert_eq!(title_topic("  ✶  ", claude, &[]), None);
        assert_eq!(title_topic("OpenCode", Harness::OpenCode, &[]), None);
        assert_eq!(title_topic("codex", Harness::Codex, &[]), None);
        // Another agent's name is not this one's role, and is kept.
        assert_eq!(title_topic("✳ planner", claude, &[Some("reviewer")]).as_deref(), Some("planner"));
    }

    fn agent() -> AgentInfo {
        AgentInfo {
            pane_id: "p".into(),
            tab_id: "t".into(),
            harness: Harness::Claude,
            role: None,
            member: None,
            has_activity: false,
            integration_missing: false,
            name: None,
            model: None,
            effort: None,
            status: None,
            message: None,
            asking: None,
            background: Vec::new(),
            topic: None,
            since_ms: None,
            cwd: None,
            branch: None,
            remote_host: None,
            queued: 0,
            account: None,
            claude_config_dir: None,
        }
    }

    #[test]
    fn an_agent_is_labelled_by_member_then_session_then_role_then_harness() {
        let mut a = agent();
        assert_eq!(label(&a), "Claude Code");
        a.role = Some("dev".into());
        assert_eq!(label(&a), "dev");
        a.name = Some("fix-login".into());
        assert_eq!(label(&a), "fix-login");
        a.member = Some("reviewer".into());
        assert_eq!(label(&a), "reviewer");
    }

    #[test]
    fn an_agents_notification_names_the_agent_and_its_tab() {
        let mut a = agent();
        a.member = Some("reviewer".into());
        // Claude Code's own alerts, titled with nothing but its name.
        assert_eq!(
            notification_title(Some(&a), "api", Some("Claude Code".into())).as_deref(),
            Some("reviewer · api")
        );
        assert_eq!(notification_title(Some(&agent()), "docs", None).as_deref(), Some("Claude Code · docs"));
    }

    #[test]
    fn any_other_panes_notification_keeps_its_title() {
        assert_eq!(notification_title(None, "api", Some("Build done".into())).as_deref(), Some("Build done"));
        assert_eq!(notification_title(None, "api", None), None);
    }
}
