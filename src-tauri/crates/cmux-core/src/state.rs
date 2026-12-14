//! Workspace state: tabs, split trees, focus. This is the single source of
//! truth; the frontend renders `WorkspaceSnapshot`s and mutates only through
//! commands that call these methods.

use std::collections::HashMap;

use cmux_protocol::{
    BoardPoint, BoardRect, Camera, CardRect, Direction, Node, Preset, SplitDir, TabSnapshot, TaskLayout,
    View, WallMode, WallView, WorkspaceSnapshot,
};

use crate::{board, layout};

#[derive(Debug, Default, Clone)]
pub struct PaneMeta {
    pub cwd: Option<String>,
    /// True once the shell has reported its directory with OSC 7. That
    /// beats anything the intel poller can read from the OS and must not
    /// be overwritten by it: PowerShell's `cd` moves its own location but
    /// never the *process* working directory the poller sees, so on
    /// Windows the two disagree permanently.
    pub cwd_from_shell: bool,
    /// True while the pane's agent holds the directory Claude Code reported
    /// starting in: its shell, busy running it, prints no prompt. Kept
    /// apart from `cwd_from_shell`, which outlives the agent: this goes
    /// with it, so a shell that reports nothing is followed again. Never
    /// saved: across a restart nothing may be left to release it (Claude
    /// can exit while the app is down), and its resume reports it again.
    pub cwd_from_agent: bool,
    /// Set by OSC 0/2 title sequences.
    pub title: Option<String>,
    /// Command pane: the PTY runs this command directly instead of an
    /// interactive shell. Persists across respawns (keypress = rerun).
    pub command: Option<String>,
    /// Git branch + repo root of `cwd` (intel poller).
    pub branch: Option<String>,
    pub repo_root: Option<String>,
    /// Listening TCP ports of the pane's process tree (intel poller).
    pub ports: Vec<u16>,
    /// Browser pane: current URL of its child webview.
    pub browser_url: Option<String>,
    /// The AI agent session running in this pane, for resume-on-restore:
    /// "claude-fg:<session>" for a Claude Code in the pane and
    /// "claude-bg:<job>" for a daemon session it attaches (both from
    /// hooks), "codex:<thread>" for a Codex (from the rollout it holds
    /// open, found by the poller).
    pub agent_session: Option<String>,
    /// The `CLAUDE_CONFIG_DIR` a Claude Code session ran under, as its
    /// hooks report it with `agent_session`: where that session is kept,
    /// so its resume sets it again. None for the default `~/.claude`.
    pub agent_config_dir: Option<String>,
    /// True when `agent_session` is a Claude Code session whose exit is
    /// taken to be reported: its `SessionStart` hook came to this app,
    /// which sets up the `SessionEnd` hook. Not proof: a Claude that
    /// outlived an update in its holder read its hooks before there was a
    /// `SessionEnd`, and a `/clear`, `/compact` or `/resume` in it still
    /// marks it — it then comes back by itself once, and runs under the
    /// hook from then on. A session recorded before Mirador heard
    /// `SessionEnd` may have exited long ago, unseen where no process
    /// table shows it (Windows), so it is not resumed by itself there.
    pub agent_ends_reported: bool,
    /// True once the poller has seen that session's process in the pane
    /// this run. When it then disappears the session was exited, and is
    /// forgotten so a restart does not bring back a conversation you left.
    pub agent_live: bool,
    /// Typed into the pane's shell once it first prints, then cleared: how
    /// a restored pane resumes its agent session without a keypress.
    pub startup_input: Option<String>,
    /// The `agentRoles` entry this pane's agent was started with. Kept
    /// until the agent exits, and across restarts so a resume gets the
    /// role's model back.
    pub agent_role: Option<String>,
    /// The settings file holding the role's Claude Code to its MCP servers,
    /// plugins, skills and tools (`roles::write_settings`). Kept, like the
    /// role, so a resume passes it again.
    pub agent_settings: Option<String>,
    /// The file holding the role's prompt, and a team member's team
    /// section (`roles::write_prompt`, or a Codex role's
    /// `roles::write_codex_prompt`). Kept, like the settings, so a resume
    /// passes it again: a conversation keeps its prompt only until it is
    /// compacted.
    pub agent_prompt: Option<String>,
    /// Started as an agent (`mira agent new`, the wall, the palette), with
    /// or without a role. It makes the pane an agent from the moment it
    /// opens, before Claude has started and a hook has recorded a session —
    /// without it a role-less agent first appeared as a plain tab and moved
    /// to the agents a second later. Cleared, like the role, once Claude
    /// exits; not persisted, since a restart has the session to go by.
    pub agent_launched: bool,
    /// When this run started (or resumed) the pane's agent, until its
    /// `claude` is first seen running; see `agents::forget_agent`.
    pub agent_started_at: Option<std::time::Instant>,
    /// The Claude Code session's transcript, as its hooks report it: where
    /// its progress and its subagents are read from. Persisted: a restore
    /// tells by it whether the session is still there to resume.
    pub agent_transcript: Option<std::path::PathBuf>,
    /// The agent program the poller saw running in the pane — Claude Code,
    /// Codex, OpenCode, …: what makes a pane whose agent has no hooks an
    /// agent at all. Not persisted; a restart sees the process again.
    pub agent_harness: Option<cmux_protocol::Harness>,
    /// The pid of the agent process the poller saw on the pane's terminal.
    pub agent_pid: Option<u32>,
    /// When that process began, at the latest, by the file system's clock:
    /// what it wrote is no older. When Mirador started it (its
    /// `agent_started_at`, typed at a start or a restore), else when the
    /// poller first saw it, up to a tick late (one typed by hand). Not
    /// persisted, as the pid.
    pub agent_began_at: Option<std::time::SystemTime>,
    /// The Claude Code session's name, from its session file (what
    /// `claude agents` lists): one given with `--name` or `/rename`, or
    /// one Claude Code made up.
    pub agent_name: Option<String>,
    /// Busy or idle, as that file says: the status of an agent whose hooks
    /// have not reported one (or are not installed).
    pub agent_session_status: Option<cmux_protocol::AgentStatus>,
    /// The model the pane's agent runs on: the `--model` the poller saw it
    /// started with, until its own reports (Pi's extension, OpenCode's plugin) say which —
    /// those know of a model changed after the start, which no command
    /// line shows.
    pub agent_model: Option<String>,
    /// The size of its context, and how large that can grow, as its own
    /// reports last gave them; kept until the next report that has them.
    /// Not persisted: the next report says again.
    pub agent_context_tokens: Option<u64>,
    pub agent_context_window: Option<u64>,
    /// Its role's effort, when the role sets one.
    pub agent_effort: Option<String>,
    /// What the agent's hooks last said it is doing (not persisted: a
    /// restarted app has not heard from it yet). A NeedsYou the session file
    /// says is over is dropped (`apply_claude_session`).
    pub agent_status: Option<cmux_protocol::AgentStatus>,
    /// The last Notification message from the agent's hooks.
    pub agent_message: Option<String>,
    /// The tool call it waits on a permission for, read from its
    /// transcript when the prompt came; gone once it stops waiting.
    pub agent_asking: Option<cmux_protocol::Asking>,
    /// The shells it left running in the background, read from its
    /// transcript when its turn ended; gone once it is busy again.
    pub agent_background: Vec<cmux_protocol::BackgroundTask>,
    /// Unix millis of the session's latest start (or resume), as its
    /// `session-start` hook said: shells from before it died with the
    /// Claude Code that ran them.
    pub agent_session_started_ms: Option<u64>,
    /// Unix millis of the last `agent_status` change.
    pub agent_since_ms: Option<u64>,
    /// Unix millis of the hooks' last NeedsYou, while it stands. A second
    /// notice leaves `agent_since_ms` alone (the status did not change), so
    /// only this says which notice a session file is newer than.
    pub agent_needs_you_ms: Option<u64>,
    /// Agent-editor pane: the role, way and team files its directory sees,
    /// for editing.
    pub agent_editor: bool,
    /// Settings pane: mirador.json's settings, one global file, so at most
    /// one such pane is open.
    pub settings: bool,
    /// Usage pane: each harness's account and what it used, read from the
    /// harnesses' own files, so at most one such pane is open.
    pub usage: bool,
    /// GPU pane: this computer's GPUs, read again every few seconds while
    /// it shows; there is one computer, so at most one such pane is open.
    pub gpu: bool,
    /// Computers pane: the computers saved in mirador.json, one global
    /// file, so at most one such pane is open.
    pub computers: bool,
    /// Remote pane: the ssh host spec its PTY connects to (`ssh -tt <spec>`).
    pub remote_host: Option<String>,
    /// Remote agent pane: the command line its `ssh -tt` runs on
    /// `remote_host` instead of a login shell there, attaching to the
    /// agent's holder there (`mira attach <pane>`).
    pub remote_command: Option<String>,
    /// Remote pane: the directory it works in on `remote_host`, the one it
    /// was opened in there. A shell's `ssh -tt` starts there
    /// (`ssh::shell_in`); an agent's pane runs `remote_command`, and this
    /// is where a shell split from it starts when its shell's own is not
    /// known.
    pub remote_dir: Option<String>,
    /// Remote pane: the directory its shell last reported there with OSC
    /// 7, which bash and zsh do not by default. Never saved: a restored
    /// pane's shell is a new one.
    pub remote_cwd: Option<String>,
    /// Remote pane: the pid of its shell there, which its start prints
    /// (`ssh::shell_in`), so a split can ask the remote where it is. Never
    /// saved; a reconnect prints it again.
    pub remote_shell_pid: Option<u32>,
    /// Diff pane: the repository root its diff is taken in. Paired with
    /// `diff_spec` — both set, or neither.
    pub diff_repo: Option<String>,
    /// Diff pane: "worktree", "staged", or a revspec.
    pub diff_spec: Option<String>,
    /// Diff pane: the one file it shows, relative to `diff_repo` and
    /// `/`-separated; every changed file without it.
    pub diff_path: Option<String>,
    /// What's New pane: the version whose release notes it shows.
    pub whats_new: Option<String>,
    /// What's New pane: the version the user came from, when the pane
    /// covers every release after it up to `whats_new` rather than one.
    pub whats_new_since: Option<String>,
    /// Graph pane: the repository root whose commits it draws.
    pub graph_repo: Option<String>,
    /// Graph pane: the diff pane it opened, retargeted on the next click
    /// rather than piling up a pane per commit.
    pub graph_diff_pane: Option<String>,
    /// Markdown pane: the absolute path of the file it shows.
    pub markdown_path: Option<String>,
    /// File tree pane: the absolute directory it lists, a repository's
    /// root or a plain directory.
    pub tree_root: Option<String>,
}

impl PaneMeta {
    /// Runs a coding agent: one seen in its process table, or a Claude Code
    /// one that recorded a session or was started (with or without a role)
    /// and has not exited.
    pub fn is_agent(&self) -> bool {
        self.agent_harness.is_some() || self.claude_marked()
    }

    /// Where a shell split from this pane runs, when it is a remote pane, a
    /// shell or an agent: on its remote host, in the directory its shell
    /// last reported there (OSC 7), else the one it was opened in, else
    /// the home there. A split first asks the remote where the shell is
    /// ([`Self::remote_shell_to_ask`]) and uses that instead when it
    /// answers. None for a local pane.
    pub fn split_remote(&self) -> Option<(String, Option<String>)> {
        Some((self.remote_host.clone()?, self.remote_cwd.clone().or_else(|| self.remote_dir.clone())))
    }

    /// The host and pid of the remote shell a split should ask the
    /// directory of: a remote shell pane whose start printed its pid, and
    /// whose shell has not reported its directory itself, which costs
    /// nothing to use. Not an agent's pane, whose directory is its agent's.
    pub fn remote_shell_to_ask(&self) -> Option<(String, u32)> {
        if self.remote_cwd.is_some() || self.remote_command.is_some() {
            return None;
        }
        Some((self.remote_host.clone()?, self.remote_shell_pid?))
    }

    /// Forgets the remote shell the pane ran, once its process has ended:
    /// the pane stays, and so does the connection's master for a while, so
    /// a split of it would otherwise ask about a pid that may be another
    /// process's by then.
    pub fn forget_remote_shell(&mut self) {
        self.remote_cwd = None;
        self.remote_shell_pid = None;
    }

    /// What a new process in the pane's terminal does to it — a fresh
    /// shell, or a command — as against one reattached through its holder:
    /// it has reported no directory yet, so the poller follows it until it
    /// does, and for good when it never does (cmd). Says whether that
    /// changed the saved state: a latch it cleared, the shell's or the
    /// agent's.
    pub fn fresh_shell(&mut self) -> bool {
        let shell = std::mem::take(&mut self.cwd_from_shell);
        let agent = std::mem::take(&mut self.cwd_from_agent);
        shell || agent
    }

    /// Whether the pane's `cwd` is what its shell (OSC 7) or its agent
    /// (at its start) reported: then the OS's read of the shell's process,
    /// which on Windows never follows PowerShell's `cd`, is not taken.
    pub fn cwd_reported(&self) -> bool {
        self.cwd_from_shell || self.cwd_from_agent
    }

    /// Takes a directory the pane's shell reported with OSC 7, and says
    /// whether the pane's saved state changed. A local shell's is the
    /// pane's `cwd`, and latches it (`cwd_from_shell`, saved too, so its
    /// first report changes that even in the same directory). A remote
    /// shell's is a path on another computer: never the `cwd`, which is
    /// this computer's, only where its splits start (`remote_cwd`).
    pub fn observe_shell_cwd(&mut self, path: String) -> bool {
        if self.remote_host.is_some() {
            self.remote_cwd = Some(path);
            return false;
        }
        // From here on the poller leaves this pane's cwd alone, even
        // between prompts.
        let latched = std::mem::replace(&mut self.cwd_from_shell, true);
        if latched && self.cwd.as_deref() == Some(path.as_str()) {
            return false;
        }
        self.cwd = Some(path);
        true
    }

    /// Takes the directory the pane's agent reported starting in (Claude
    /// Code's SessionStart on a startup or a resume), and says whether the
    /// pane's saved state changed: the agent's shell, busy running it,
    /// prints no prompt to report its own. Only the start's: a later
    /// hook's follows the agent's `cd`, and a pane saved there would
    /// resume the conversation where it is not kept.
    /// A local pane's is its `cwd`, claimed for the agent
    /// (`cwd_from_agent`) until it goes; a remote pane's a path over
    /// there (`remote_cwd`), as with OSC 7. An empty or relative one says
    /// nothing and is ignored — on a remote, absolute starts with `/`.
    pub fn observe_agent_cwd(&mut self, path: &str) -> bool {
        if self.remote_host.is_some() {
            if path.starts_with('/') {
                self.remote_cwd = Some(path.to_string());
            }
            return false;
        }
        if !std::path::Path::new(path).is_absolute() {
            return false;
        }
        let claimed = std::mem::replace(&mut self.cwd_from_agent, true);
        if claimed && self.cwd.as_deref() == Some(path) {
            return false;
        }
        self.cwd = Some(path.to_string());
        true
    }

    /// Where an agent or a team started from this pane runs when the person
    /// picks its remote: the pane's host, in the directory it was opened in
    /// there, or the home (`~`) with none known. None for a local pane.
    pub fn start_remote(&self) -> Option<(String, String)> {
        Some((self.remote_host.clone()?, self.remote_dir.clone().unwrap_or_else(|| "~".into())))
    }

    /// What it runs. A `codex:` session is a Codex's, a `pi:` or an
    /// `opencode:` one a Pi's or an OpenCode's, an `antigravity:` one an
    /// agy's; otherwise the
    /// session, role and launch mark are Claude Code's, so an agent known
    /// only by them is a Claude Code one.
    pub fn harness(&self) -> Option<cmux_protocol::Harness> {
        use cmux_protocol::Harness;
        self.agent_harness.or_else(|| match self.agent_session.as_deref().map(crate::agents::session_harness) {
            // Its record says: a Codex's thread, a Pi's or an OpenCode's id.
            Some(h @ (Harness::Codex | Harness::Pi | Harness::OpenCode | Harness::Antigravity)) => Some(h),
            _ => self.claude_marked().then_some(Harness::Claude),
        })
    }

    fn claude_marked(&self) -> bool {
        self.agent_session.is_some() || self.agent_role.is_some() || self.agent_launched
    }

    /// Forgets everything that makes it an agent, and what it was doing —
    /// its claim on the pane's directory too, so the poller follows the
    /// shell again unless that reports its own (`cwd_from_shell`, kept).
    /// Every caller reports the change, so it is saved: `observe_agent`
    /// returns true when it calls this.
    pub fn clear_agent(&mut self) {
        self.cwd_from_agent = false;
        self.agent_live = false;
        self.agent_started_at = None;
        self.agent_session = None;
        self.agent_config_dir = None;
        self.agent_ends_reported = false;
        self.agent_role = None;
        self.agent_settings = None;
        self.agent_prompt = None;
        self.agent_launched = false;
        self.agent_harness = None;
        self.agent_transcript = None;
        self.agent_pid = None;
        self.agent_began_at = None;
        self.agent_name = None;
        self.agent_session_status = None;
        self.agent_model = None;
        self.agent_context_tokens = None;
        self.agent_context_window = None;
        self.agent_effort = None;
        self.agent_status = None;
        self.agent_message = None;
        self.agent_asking = None;
        self.agent_background.clear();
        self.agent_session_started_ms = None;
        self.agent_since_ms = None;
        self.agent_needs_you_ms = None;
    }

    /// Takes the session a Claude Code hook reported, `record` (as
    /// `agents::session_record` writes it), with whether the hook was its
    /// `SessionStart`. A session that starts is one whose end will be
    /// reported ([`Self::agent_ends_reported`]); any other hook naming a
    /// new session says nothing of it, and the mark belongs to the record
    /// it came with.
    pub fn take_claude_session(&mut self, record: String, starts: bool) {
        if starts {
            self.agent_ends_reported = true;
        } else if self.agent_session.as_deref() != Some(record.as_str()) {
            self.agent_ends_reported = false;
        }
        self.agent_session = Some(record);
    }

    /// Takes a SessionEnd hook's report that the session `record` (as
    /// `agents::session_record` writes it) ended for `reason`, and says
    /// whether that forgot the agent, as the poller forgets one it sees go.
    /// Only when Claude exited ([`crate::agents::session_end_exits`]), and
    /// from the session the pane has: on `/clear` or `/resume` it goes on
    /// in another, and with no reason — an older `mira`, which reports
    /// every end — it may have. Another session is newer, its hook first
    /// to arrive; none leaves nothing to forget.
    pub fn end_session(&mut self, record: &str, reason: Option<&str>) -> bool {
        if !crate::agents::session_end_exits(reason) || self.agent_session.as_deref() != Some(record) {
            return false;
        }
        self.clear_agent();
        true
    }

    /// The Claude Code config directory whose hooks this computer may
    /// repair for the pane: its `agent_config_dir`, unless the pane is
    /// remote, where that is a path on the other computer.
    pub fn local_config_dir(&self) -> Option<&str> {
        self.agent_config_dir.as_deref().filter(|_| self.remote_host.is_none())
    }

    /// Moves the pane's `cwd` to the folder its Claude Code conversation
    /// was started in, so the shell a restore starts there and the
    /// `claude --resume` it types runs where Claude Code keeps that
    /// conversation: under the project of the folder it was started in,
    /// and nowhere else. The saved `cwd` cannot be trusted for it: an old
    /// poller left `C:\WINDOWS` there, and an agent's hooks the folder it
    /// had `cd`'d into, so the resume asked to trust a folder nobody chose
    /// and found no conversation. The transcript says where: the hooks
    /// report its path (`agent_transcript`), it is kept in that project's
    /// folder, and its first entry that maps to it records the folder
    /// Claude was started in ([`started_in`]).
    ///
    /// Before the restore builds the pane's resume, which looks up its role
    /// where the pane works. Only for a pane the restore would type a resume
    /// into (`agents::restore_pane`: a local `claude-fg` session, not a
    /// command pane's), whose transcript is this session's, and
    /// not under a relative config directory (`inherited`, the
    /// `CLAUDE_CONFIG_DIR` the pane's shell inherits, when none is
    /// recorded), which the pane's `cwd` locates. A session whose
    /// transcript is gone — the restore starts a new conversation then —
    /// has nothing to read, and is not moved. A pane whose settings file is
    /// gone is moved all the same: whether the restore then drops its
    /// resume depends on its role, which is looked up after the move, and
    /// a plain shell opens as well in the folder the conversation is from.
    /// Not a held pane's, whose Claude is still running where it is: the
    /// caller's to leave out. Any doubt leaves the `cwd` as it is. Says
    /// whether it moved.
    pub fn resume_where_started(&mut self, inherited: Option<&str>) -> bool {
        let resumed = crate::agents::restore_pane(
            self.command.as_deref(),
            self.remote_host.is_some(),
            self.agent_session.as_deref(),
            crate::agents::ResumeFlags::default(),
            None,
            crate::agents::AUTO_RESUME,
        );
        let configured = self.agent_config_dir.as_deref().or(inherited.filter(|d| !d.is_empty()));
        if resumed.startup_input.is_none() || configured.is_some_and(|d| std::path::Path::new(d).is_relative()) {
            return false;
        }
        let Some(session) = self.agent_session.as_deref().and_then(|s| s.strip_prefix("claude-fg:")) else {
            return false;
        };
        let Some(transcript) =
            self.agent_transcript.as_deref().filter(|t| crate::transcript::is_transcript_of(t, session))
        else {
            return false;
        };
        let Some(folder) = started_in(transcript) else { return false };
        if self.cwd.as_deref() == Some(folder.as_str()) {
            return false;
        }
        self.cwd = Some(folder);
        true
    }

    /// Applies what the process table shows on the pane's terminal now —
    /// `running` is its agent, if any — and says whether anything a
    /// snapshot shows changed. `auto_resume` is
    /// [`crate::agents::AUTO_RESUME`], a parameter so both platforms are
    /// tested everywhere.
    ///
    /// An agent showing up makes the pane one, whatever started it. A
    /// different agent than the pane had means the old one exited, and its
    /// Claude session goes with it: left in place, the next launch would
    /// type `claude --resume` into a pane you had moved on to Codex in.
    /// No agent at all is [`crate::agents::forget_agent`]'s call.
    pub fn observe_agent(
        &mut self,
        running: Option<&crate::agents::RunningAgent>,
        auto_resume: bool,
    ) -> bool {
        let Some(run) = running else {
            if !self.is_agent() {
                return false;
            }
            let forget = crate::agents::forget_agent(
                false,
                self.agent_live,
                self.startup_input.is_some(),
                // Windows lists no processes: there "never seen" says
                // nothing, and the grace period must not run.
                self.agent_started_at
                    .filter(|_| auto_resume)
                    .map(|t| t.elapsed()),
            );
            if forget {
                self.clear_agent();
            }
            return forget;
        };
        let mut changed = false;
        if self.harness().is_some_and(|h| h != run.harness) {
            self.clear_agent();
            changed = true;
        }
        if self.agent_harness != Some(run.harness) {
            self.agent_harness = Some(run.harness);
            changed = true;
        }
        // The model it was started on; a role's is already there, and
        // agrees. Only for a process not seen before: one the same process
        // reported since (a Pi's or an OpenCode's model change) is newer than its command line.
        let started = self.agent_pid != Some(run.pid);
        if started {
            let now = std::time::SystemTime::now();
            let typed = self.agent_started_at.and_then(|t| now.checked_sub(t.elapsed()));
            self.agent_began_at = Some(typed.unwrap_or(now));
        }
        self.agent_live = true;
        self.agent_started_at = None;
        self.agent_pid = Some(run.pid);
        let model = crate::agents::model_flag(&run.args).filter(|_| started);
        if model.is_some() && self.agent_model != model {
            self.agent_model = model;
            changed = true;
        }
        changed
    }

    /// Takes what an agent's own report says of its model and context, and
    /// says whether anything changed. A figure the report does not have
    /// leaves the last one: a Pi just compacted does not know its context
    /// until its next reply, and an older extension sends none at all.
    pub fn apply_agent_report(
        &mut self,
        model: Option<String>,
        context_tokens: Option<u64>,
        context_window: Option<u64>,
    ) -> bool {
        let before = (self.agent_model.clone(), self.agent_context_tokens, self.agent_context_window);
        if model.is_some() {
            self.agent_model = model;
        }
        self.agent_context_tokens = context_tokens.or(self.agent_context_tokens);
        self.agent_context_window = context_window.or(self.agent_context_window);
        before != (self.agent_model.clone(), self.agent_context_tokens, self.agent_context_window)
    }

    /// Takes a Codex turn starting (`working`) or ending, as its rollout
    /// tells, and says whether the status changed. Codex has no hooks to
    /// say it is at work: its notify reports only a turn's end. Nor can it
    /// be NeedsYou — nothing of Codex reports a prompt — so a start never
    /// has one to leave alone.
    pub fn apply_codex_turn(&mut self, working: bool, now_ms: u64) -> bool {
        use cmux_protocol::AgentStatus::{Idle, Working};
        let status = if working { Working } else { Idle };
        if self.agent_status == Some(status) {
            return false;
        }
        self.agent_status = Some(status);
        self.agent_since_ms = Some(now_ms);
        self.agent_message = None;
        self.agent_asking = None;
        if working {
            self.agent_background.clear();
        }
        true
    }

    /// Takes what a Codex's `screen` shows, for one whose rollout is not
    /// followed (Windows, a local lookup that failed), and says whether
    /// the status changed. Its status line (`• Working (2s • esc to
    /// interrupt)`) makes it Working; its input box without that line
    /// makes a Working one Idle. Anything else — a menu, a screen still
    /// drawing — says nothing, and a NeedsYou is left alone. Its notify
    /// still makes it Idle at a turn's end.
    pub fn apply_codex_screen(&mut self, screen: &str, now_ms: u64) -> bool {
        use crate::handoff::{at_work_on_screen, showing_in, Showing};
        use cmux_protocol::AgentStatus::{NeedsYou, Working};
        let codex = Some(cmux_protocol::Harness::Codex);
        if self.agent_status == Some(NeedsYou) {
            return false;
        }
        if at_work_on_screen(screen, codex) {
            self.apply_codex_turn(true, now_ms)
        } else if self.agent_status == Some(Working) && showing_in(screen, codex) == Showing::Composer {
            self.apply_codex_turn(false, now_ms)
        } else {
            false
        }
    }

    /// Takes the name and status from the Claude Code session file found
    /// for this pane (`agents::find_claude_session`), and says whether
    /// anything changed. None found leaves the last ones: a file being
    /// rewritten can be missed for a tick.
    ///
    /// The file also ends a wait on the person that no hook ends. A dialog
    /// answered without a turn (Claude Code's own setup and review screens)
    /// fires nothing after its Notification, so the hooks' NeedsYou stood
    /// for good. Claude Code rewrites the file whenever it starts or stops
    /// waiting: written after the hooks' last NeedsYou, with nothing waited
    /// for, the wait is over, and the file's status shows again. A file
    /// read before a newer notice came is older than it, and leaves it. A
    /// file that does not say when it was written leaves the hooks' word
    /// standing.
    pub fn apply_claude_session(&mut self, found: Option<&crate::agents::ClaudeSession>) -> bool {
        let Some(found) = found else { return false };
        let mut changed =
            self.agent_name != found.name || self.agent_session_status != found.status;
        self.agent_name = found.name.clone();
        self.agent_session_status = found.status;
        let wait_over = self.agent_status == Some(cmux_protocol::AgentStatus::NeedsYou)
            && found.waiting_for.is_none()
            && found.status_updated_ms.zip(self.agent_needs_you_ms).is_some_and(|(file, hook)| file > hook);
        if wait_over {
            // With what the hook said it waited on, as a hook's own move
            // away from NeedsYou drops it.
            self.agent_status = None;
            self.agent_message = None;
            self.agent_asking = None;
            self.agent_needs_you_ms = None;
            self.agent_since_ms = found.status_updated_ms;
            changed = true;
        }
        changed
    }

    /// Applies the status a hook event says (`agents::hook_status`), at
    /// `now_ms`, with the hook's message. `None` leaves the status as it was.
    pub fn apply_hook_status(
        &mut self,
        event: Option<&str>,
        status: Option<cmux_protocol::AgentStatus>,
        message: Option<String>,
        now_ms: u64,
    ) {
        use cmux_protocol::AgentStatus::NeedsYou;
        let Some(status) = status else { return };
        // A turn's end is news even with the status unchanged: a
        // Codex reports only that, Idle again each turn, and
        // `agent wait` ends on a status newer than its start.
        let turn_ended = matches!(event, Some("stop" | "stop-failure"));
        if self.agent_status != Some(status) || turn_ended {
            self.agent_status = Some(status);
            self.agent_since_ms = Some(now_ms);
        }
        // Every notice counts, not only the first: a session file must be
        // newer than the latest to end the wait (`apply_claude_session`).
        self.agent_needs_you_ms = (status == NeedsYou).then_some(now_ms);
        // A message describes what the agent is blocked on; once
        // it moves on, the message is stale.
        self.agent_message = match status {
            NeedsYou => message,
            _ => None,
        };
        if status != NeedsYou {
            self.agent_asking = None;
        }
        if status != cmux_protocol::AgentStatus::Idle {
            self.agent_background.clear();
        }
    }

    /// Applies the poller's read of the pane's directory and its git
    /// branch (`repo root`, `branch`), and says whether anything changed.
    /// `from_os`: the directory was read from the OS, because neither the
    /// shell nor the agent had reported one when the poll began
    /// ([`Self::cwd_reported`]). If one has since, that stands, and so does
    /// the branch worked out for it: the poll was made for a directory that
    /// no longer counts, and the next one is made for the right one.
    pub fn observe_cwd(
        &mut self,
        cwd: Option<String>,
        from_os: bool,
        git: Option<(String, String)>,
    ) -> bool {
        if from_os && self.cwd_reported() {
            return false;
        }
        let mut changed = false;
        if let Some(cwd) = cwd {
            if self.cwd.as_deref() != Some(cwd.as_str()) {
                self.cwd = Some(cwd);
                changed = true;
            }
        }
        let (root, branch) = git.unzip();
        if self.branch != branch || self.repo_root != root {
            self.branch = branch;
            self.repo_root = root;
            changed = true;
        }
        changed
    }

    /// Whether its activity can be read: a Claude Code agent whose hooks
    /// reported its transcript, a Codex one whose rollout is known, or a
    /// Pi or an OpenCode that has reported its context
    /// ([`Self::reported_summary`]).
    /// The app finds a rollout (`lsof`), not the pane, so it says whether
    /// it has: `rollout_known`.
    pub fn has_activity(&self, rollout_known: bool) -> bool {
        match self.harness() {
            Some(cmux_protocol::Harness::Claude) => self.agent_transcript.is_some(),
            Some(cmux_protocol::Harness::Codex) => rollout_known,
            Some(
                cmux_protocol::Harness::Pi | cmux_protocol::Harness::OpenCode | cmux_protocol::Harness::Antigravity,
            ) => self.reported_summary().is_some(),
            _ => false,
        }
    }

    /// What the agent itself last reported of its model and context, as a
    /// summary: none until it has reported its context. Nothing else in it
    /// was counted, and it says so (`context_only`).
    pub fn reported_summary(&self) -> Option<cmux_protocol::TranscriptSummary> {
        Some(cmux_protocol::TranscriptSummary {
            model: self.agent_model.clone(),
            tokens: 0,
            context: self.agent_context_tokens?,
            context_window: self.agent_context_window,
            tool_calls: 0,
            cost_usd: None,
            unpriced: false,
            tasks: None,
            started_ms: None,
            last_ms: None,
            context_only: true,
        })
    }

    /// What the agent is doing: what its hooks said, else what Claude
    /// Code's session file says. An idle agent with background shells
    /// still listed is Background: its turn ended, but something it
    /// started runs on.
    pub fn status(&self) -> Option<cmux_protocol::AgentStatus> {
        use cmux_protocol::AgentStatus::{Background, Idle};
        match self.agent_status.or(self.agent_session_status) {
            Some(Idle) if !self.agent_background.is_empty() => Some(Background),
            status => status,
        }
    }
}

/// How much of a transcript [`started_in`] reads: its first entries, never
/// the whole of a conversation that may run to megabytes.
const TRANSCRIPT_HEAD: u64 = 64 * 1024;

/// The folder a Claude Code conversation was started in, from its
/// transcript: the `cwd` of the first entry whose `cwd` is absolute and
/// maps to the project folder the transcript is kept in
/// ([`claude_project_folder`]). Entries before it that map elsewhere — a
/// Git Bash `/c/...`, a folder the agent had `cd`'d into — are passed
/// over. That first one is where Claude was started; when it is no longer
/// a folder, None, and the pane keeps its saved one: the mapping is lossy
/// (`a_b` and `a-b` map alike), so a later entry that maps to the same
/// project may be a `cd`'d folder, and none is taken in its place. None
/// too when nothing maps in the first [`TRANSCRIPT_HEAD`] bytes, or the
/// file cannot be read. A line cut off there is not JSON and is passed
/// over.
fn started_in(transcript: &std::path::Path) -> Option<String> {
    use std::io::Read;
    use std::path::Path;
    let project = transcript.parent()?.file_name()?.to_str()?;
    let mut head = Vec::new();
    std::fs::File::open(transcript).ok()?.take(TRANSCRIPT_HEAD).read_to_end(&mut head).ok()?;
    let started = String::from_utf8_lossy(&head)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|entry| entry["cwd"].as_str().map(String::from))
        .find(|cwd| Path::new(cwd).is_absolute() && claude_project_folder(cwd) == project)?;
    Path::new(&started).is_dir().then_some(started)
}

/// The name Claude Code gives a folder's project under `projects`: every
/// character but an ASCII letter or digit made `-`, so `C:\Workspace` is
/// `C--Workspace`.
fn claude_project_folder(folder: &str) -> String {
    folder.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

#[derive(Debug)]
pub struct Tab {
    pub id: String,
    /// Explicit user rename; derived title otherwise.
    pub title: Option<String>,
    /// A name from `TAB_COLORS`, when the person marked the tab with one.
    pub color: Option<String>,
    pub root: Node,
    pub focused: String,
    /// One pane shown alone, filling the tab — how the sidebar shows an
    /// agent by itself. Not persisted; cleared by anything that is about
    /// the tab as a whole (see `zoom_pane`).
    pub zoomed: Option<String>,
    /// The team running in this tab, if one was started here: who is in
    /// which pane. Persisted, so a team is still a team after a restart.
    pub team: Option<cmux_protocol::TeamRun>,
    /// The tab shows its agents as the wall instead of its splits.
    /// Persisted.
    pub wall: bool,
    /// The side of the wall it shows. Kept while the wall is off, so the
    /// wall comes back on the side last shown. Persisted.
    pub wall_view: WallView,
    /// How the wall's Agents side lays its agents out. Kept while the wall
    /// is off, like `wall_view`. Persisted.
    pub wall_mode: WallMode,
    /// How the wall's Tasks side lays its board out. Kept while the wall is
    /// off, like `wall_view`. Persisted.
    pub task_layout: TaskLayout,
    /// Where the tab's frame sits on the board.
    pub frame: BoardPoint,
    /// Each pane's card on the board, relative to `frame`. Kept for every
    /// pane in either view, so the board is ready whenever it is shown.
    pub cards: board::Cards,
}

/// The colors a tab can be marked with, by name.
pub const TAB_COLORS: [&str; 6] = ["red", "orange", "yellow", "green", "blue", "purple"];

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Tab {
    fn new() -> (Self, String) {
        let pane = new_id();
        (Self::with_root(Node::Leaf { pane_id: pane.clone() }), pane)
    }

    /// A tab laid out as `root`, its first pane focused, its cards its
    /// splits. Its frame is placed by the workspace that takes it in.
    fn with_root(root: Node) -> Self {
        let focused = layout::pane_ids(&root).into_iter().next().unwrap_or_default();
        Self {
            id: new_id(),
            title: None,
            color: None,
            cards: board::default_cards(&root),
            root,
            focused,
            zoomed: None,
            team: None,
            wall: false,
            wall_view: WallView::default(),
            wall_mode: WallMode::default(),
            task_layout: TaskLayout::default(),
            frame: BoardPoint::default(),
        }
    }

    /// The tab's frame on the board.
    pub fn frame_rect(&self) -> BoardRect {
        board::frame_rect(self.frame, &self.cards)
    }

    /// The name the sidebar shows: an explicit rename, else the focused
    /// pane's OSC title, else the basename of its cwd, else what its card
    /// on the board would say — "Settings", a page's URL, "shell".
    pub fn resolved_title(&self, meta: &HashMap<String, PaneMeta>) -> String {
        let pane_meta = meta.get(&self.focused);
        self.title
            .clone()
            .or_else(|| pane_meta.and_then(|m| m.title.clone()))
            .unwrap_or_else(|| {
                pane_meta
                    .and_then(|m| m.cwd.as_deref())
                    .map(display_dir)
                    .unwrap_or_else(|| pane_title(pane_meta))
            })
    }
}

#[derive(Debug)]
pub struct Workspace {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub view: View,
    pub camera: Camera,
    /// The board's size on screen, in pixels, as the app last said: with
    /// the camera, where the board is being looked at. Not saved — unknown
    /// until the app has drawn the board.
    pub viewport: Option<(f64, f64)>,
    /// Cameras set from outside since launch ([`Self::set_camera`]).
    pub camera_sets: u64,
}

impl Default for Workspace {
    fn default() -> Self {
        let (tab, _) = Tab::new();
        Self {
            tabs: vec![tab],
            active: 0,
            view: View::default(),
            camera: Camera::default(),
            viewport: None,
            camera_sets: 0,
        }
    }
}

impl Workspace {
    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn focused_pane(&self) -> String {
        self.active_tab().focused.clone()
    }

    fn tab_of_pane_mut(&mut self, pane: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| layout::contains(&t.root, pane))
    }

    /// Gives a tab just taken in a frame of its own on the board, never on
    /// top of one already there: with the board shown, where it is being
    /// looked at (`board::frame_spot`) — a tab opened there is one to see —
    /// and otherwise right of every other, wherever it sits in the tab order.
    fn place_frame(&mut self, tab_id: &str) {
        let others = self.other_frames(tab_id);
        let looked_at = match (self.view, self.viewport) {
            (View::Board, Some((w, h))) => Some(BoardPoint {
                x: self.camera.x + w / self.camera.zoom / 2.0,
                y: self.camera.y + h / self.camera.zoom / 2.0,
            }),
            _ => None,
        };
        let Some(tab) = self.tab_mut(tab_id) else { return };
        tab.frame = match looked_at {
            Some(centre) => {
                let size = tab.frame_rect();
                board::frame_spot(size.w, size.h, centre, &others)
            }
            None => board::next_frame_origin(others),
        };
    }

    /// Creates a tab (with one fresh pane) after the active one and
    /// activates it. Returns (tab_id, pane_id).
    pub fn new_tab(&mut self) -> (String, String) {
        let pane = new_id();
        (self.new_tab_with(pane.clone()), pane)
    }

    /// [`Self::new_tab`], its pane's id chosen beforehand
    /// ([`Self::fresh_pane_ids`]): for a pane whose agent's files are sent
    /// before it opens. Returns the tab id.
    pub fn new_tab_with(&mut self, pane: String) -> String {
        let tab = Tab::with_root(Node::Leaf { pane_id: pane });
        let id = tab.id.clone();
        self.active = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(self.active, tab);
        self.place_frame(&id);
        id
    }

    /// Opens a team's tab after the active one, its panes laid out as
    /// `root`, the first focused. Returns the tab id.
    pub fn new_team_tab(&mut self, root: Node, team: cmux_protocol::TeamRun, title: &str) -> String {
        let tab = Tab {
            title: Some(title.to_string()),
            team: Some(team),
            ..Tab::with_root(root)
        };
        let id = tab.id.clone();
        self.active = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(self.active, tab);
        self.place_frame(&id);
        id
    }

    /// New pane ids, for a layout built before its tab exists.
    pub fn fresh_pane_ids(n: usize) -> Vec<String> {
        (0..n).map(|_| new_id()).collect()
    }

    /// The first pane, in tab and layout order, that `wanted` picks: one
    /// already showing what the app would otherwise open again.
    pub fn find_pane(&self, wanted: impl Fn(&str) -> bool) -> Option<String> {
        self.tabs.iter().flat_map(|t| layout::pane_ids(&t.root)).find(|p| wanted(p))
    }

    /// The tab holding `pane`, for reading.
    pub fn tab_of_pane(&self, pane: &str) -> Option<&Tab> {
        self.tabs.iter().find(|t| layout::contains(&t.root, pane))
    }

    /// The tab with this id, for changing its team.
    pub fn tab_mut(&mut self, id: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    /// Adds a tab at the end for an existing pane id, leaving the active tab
    /// alone: how a session holder no saved pane names gets a home.
    pub fn adopt_pane(&mut self, pane: &str) -> String {
        let tab = Tab::with_root(Node::Leaf {
            pane_id: pane.to_string(),
        });
        let id = tab.id.clone();
        self.tabs.push(tab);
        self.place_frame(&id);
        id
    }

    /// Removes a tab, returning the pane ids to kill. Always keeps at least
    /// one tab (a fresh one is created if the last was closed).
    pub fn close_tab(&mut self, tab_id: &str) -> Vec<String> {
        let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return Vec::new();
        };
        let closed = self.tabs.remove(idx);
        let panes = layout::pane_ids(&closed.root);
        if self.tabs.is_empty() {
            // Where the last frame was, which the board is showing.
            let (tab, _) = Tab::new();
            self.tabs.push(Tab {
                frame: closed.frame,
                ..tab
            });
            self.active = 0;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if idx < self.active {
            self.active -= 1;
        }
        panes
    }

    /// Activates a tab, showing all of it: going to a tab, by its row or
    /// a shortcut, is asking for the tab, so a zoomed pane is let go.
    pub fn set_active_tab(&mut self, tab_id: &str) -> bool {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == tab_id) {
            self.active = idx;
            self.tabs[idx].zoomed = None;
            true
        } else {
            false
        }
    }

    pub fn rename_tab(&mut self, tab_id: &str, title: &str) -> bool {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.title = if title.trim().is_empty() {
                None
            } else {
                Some(title.trim().to_string())
            };
            true
        } else {
            false
        }
    }

    /// Marks the tab with a color, or clears it with `None`. Only a name
    /// from `TAB_COLORS`: the page draws each in the theme's own shade, so
    /// a hex would ignore the theme.
    pub fn set_tab_color(&mut self, tab_id: &str, color: Option<&str>) -> bool {
        if color.is_some_and(|c| !TAB_COLORS.contains(&c)) {
            return false;
        }
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return false;
        };
        tab.color = color.map(str::to_string);
        true
    }

    /// Moves the tab to place `to` (from 0) in the tab order, the last place
    /// past the end. False when there is no such tab or it was there already.
    pub fn move_tab(&mut self, tab_id: &str, to: usize) -> bool {
        let Some(from) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return false;
        };
        let to = to.min(self.tabs.len() - 1);
        if to == from {
            return false;
        }
        let active_id = self.tabs[self.active].id.clone();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.tabs.iter().position(|t| t.id == active_id).unwrap();
        true
    }

    /// Splits the pane, focusing the new pane. Returns its id.
    pub fn split_pane(&mut self, pane: &str, dir: SplitDir) -> Option<String> {
        self.split_pane_as(pane, dir, new_id())
    }

    /// [`Self::split_pane`], the new pane's id chosen beforehand
    /// ([`Self::fresh_pane_ids`]): for a pane whose agent's files are sent
    /// before it opens.
    pub fn split_pane_as(&mut self, pane: &str, dir: SplitDir, new_pane: String) -> Option<String> {
        let tab = self.tab_of_pane_mut(pane)?;
        if layout::split(&mut tab.root, pane, dir, &new_pane) {
            tab.focused = new_pane.clone();
            tab.zoomed = None;
            match board::card_spot(&tab.cards, pane, dir) {
                Some(card) => {
                    tab.cards.insert(new_pane.clone(), card);
                }
                None => board::settle(&tab.root, &mut tab.cards),
            }
            let tab_id = tab.id.clone();
            self.push_frames_clear(&tab_id);
            Some(new_pane)
        } else {
            None
        }
    }

    /// Removes the pane (killing list returned). Focus moves to a sibling;
    /// an emptied tab is removed (workspace never ends up tabless).
    pub fn close_pane(&mut self, pane: &str) -> Vec<String> {
        let Some(tab) = self.tab_of_pane_mut(pane) else {
            return Vec::new();
        };
        let tab_id = tab.id.clone();
        match layout::remove(&mut tab.root, pane) {
            layout::RemoveOutcome::BecameEmpty => self.close_tab(&tab_id),
            layout::RemoveOutcome::Removed => {
                tab.zoomed = None;
                tab.cards.remove(pane);
                if tab.focused == pane {
                    tab.focused = layout::pane_ids(&tab.root)
                        .first()
                        .cloned()
                        .unwrap_or_default();
                }
                vec![pane.to_string()]
            }
            layout::RemoveOutcome::NotFound => Vec::new(),
        }
    }

    /// Focuses a pane, also activating its tab.
    pub fn focus_pane(&mut self, pane: &str) -> bool {
        let Some(idx) = self
            .tabs
            .iter()
            .position(|t| layout::contains(&t.root, pane))
        else {
            return false;
        };
        self.active = idx;
        let tab = &mut self.tabs[idx];
        // Focus elsewhere in a zoomed tab shows the tab again; clicking the
        // zoomed pane itself keeps it alone.
        if tab.zoomed.as_deref().is_some_and(|z| z != pane) {
            tab.zoomed = None;
        }
        tab.focused = pane.to_string();
        true
    }

    /// Shows `pane` alone, filling its tab, and focuses it (activating the
    /// tab). The other panes keep running and keep their size; they are
    /// only hidden.
    pub fn zoom_pane(&mut self, pane: &str) -> bool {
        if !self.focus_pane(pane) {
            return false;
        }
        // One agent alone is a way out of the wall, not a pane on it.
        let tab = &mut self.tabs[self.active];
        tab.zoomed = Some(pane.to_string());
        tab.wall = false;
        true
    }

    /// Shows the tab holding `pane` as the wall of its agents, or its
    /// splits again if it already is; the new state, or `None` when no tab
    /// holds `pane`. The wall shows every agent, so a zoomed one is let go.
    pub fn toggle_wall(&mut self, pane: &str) -> Option<bool> {
        let tab = self.tab_of_pane_mut(pane)?;
        tab.wall = !tab.wall;
        if tab.wall {
            tab.zoomed = None;
        }
        Some(tab.wall)
    }

    /// Shows the tab holding `pane` as its wall, on the `view` side; false
    /// when no tab holds `pane`. Like `toggle_wall`, it lets a zoom go.
    pub fn show_wall(&mut self, pane: &str, view: WallView) -> bool {
        let Some(tab) = self.tab_of_pane_mut(pane) else {
            return false;
        };
        tab.wall = true;
        tab.wall_view = view;
        tab.zoomed = None;
        true
    }

    /// Shows the tab holding `pane` as its wall's agents, laid out as
    /// `mode`; false when no tab holds `pane`. Unlike `toggle_wall`, it
    /// never turns the wall off.
    pub fn show_wall_in(&mut self, pane: &str, mode: WallMode) -> bool {
        self.set_wall_mode(pane, mode) && self.show_wall(pane, WallView::Agents)
    }

    /// Lays the Agents side of the wall of the tab holding `pane` out as
    /// `mode`; false when no tab holds `pane`. It does not turn the wall on.
    pub fn set_wall_mode(&mut self, pane: &str, mode: WallMode) -> bool {
        let Some(tab) = self.tab_of_pane_mut(pane) else {
            return false;
        };
        tab.wall_mode = mode;
        true
    }

    /// Lays the Tasks side of the wall of the tab holding `pane` out as
    /// `layout`; false when no tab holds `pane`. It does not turn the wall on.
    pub fn set_task_layout(&mut self, pane: &str, layout: TaskLayout) -> bool {
        let Some(tab) = self.tab_of_pane_mut(pane) else {
            return false;
        };
        tab.task_layout = layout;
        true
    }

    /// Shows the whole of the tab holding `pane` again.
    pub fn unzoom(&mut self, pane: &str) -> bool {
        match self.tab_of_pane_mut(pane) {
            Some(tab) if tab.zoomed.is_some() => {
                tab.zoomed = None;
                true
            }
            _ => false,
        }
    }

    /// Moves focus directionally within the active tab.
    pub fn focus_direction(&mut self, direction: Direction) -> Option<String> {
        let tab = &mut self.tabs[self.active];
        let next = layout::neighbor(&tab.root, &tab.focused, direction)?;
        tab.focused = next.clone();
        tab.zoomed = None;
        Some(next)
    }

    pub fn set_split_ratios(&mut self, tab_id: &str, path: &[usize], ratios: Vec<f32>) -> bool {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            layout::set_ratios(&mut tab.root, path, ratios)
        } else {
            false
        }
    }

    /// Swaps `pane` with its neighbor in `direction`; false when it has
    /// none there. Focus stays on the pane, wherever it went.
    pub fn swap_pane(&mut self, pane: &str, direction: Direction) -> bool {
        let Some(tab) = self.tab_of_pane_mut(pane) else {
            return false;
        };
        let Some(other) = layout::neighbor(&tab.root, pane, direction) else {
            return false;
        };
        layout::swap(&mut tab.root, pane, &other);
        tab.zoomed = None;
        true
    }

    /// Moves `pane` onto `target`, a pane of the same tab: in its place,
    /// swapping the two, when `side` is none, or docked beside it on `side`.
    /// The moved pane takes the focus. False when the panes are the same,
    /// in different tabs, or nothing changed. The tab keeps its panes, so
    /// its board cards stay as they are.
    pub fn move_pane(&mut self, pane: &str, target: &str, side: Option<Direction>) -> bool {
        let Some(tab) = self.tab_of_pane(pane) else {
            return false;
        };
        if !layout::contains(&tab.root, target) {
            return false;
        }
        let tab_id = tab.id.clone();
        let moved = self.rearrange(&tab_id, |root| match side {
            None => {
                layout::swap(root, pane, target);
            }
            Some(side) => {
                layout::dock(root, pane, target, side);
            }
        });
        if moved {
            self.focus_pane(pane);
        }
        moved
    }

    /// Moves every pane of the tab one place along its pane order,
    /// wrapping; false when nothing moved (one pane, or no such tab).
    pub fn rotate_panes(&mut self, tab_id: &str, forward: bool) -> bool {
        self.rearrange(tab_id, |root| layout::rotate(root, forward))
    }

    /// Gives every pane of the tab an equal share of its split; false when
    /// they already had one.
    pub fn equalize_panes(&mut self, tab_id: &str) -> bool {
        self.rearrange(tab_id, layout::equalize)
    }

    /// Lays the tab's panes out afresh as `preset`, in their current order;
    /// false when they already were.
    pub fn apply_layout(&mut self, tab_id: &str, preset: Preset) -> bool {
        self.rearrange(tab_id, |root| {
            if let Some(fresh) = layout::preset(&layout::pane_ids(root), preset) {
                *root = fresh;
            }
        })
    }

    /// Changes a tab's split tree, keeping its panes and its focus. A tab
    /// rearranged is asked for whole, so a zoom is let go — as a split
    /// lets it go — but only when the tree did change.
    fn rearrange(&mut self, tab_id: &str, change: impl FnOnce(&mut Node)) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) else {
            return false;
        };
        let before = tab.root.clone();
        change(&mut tab.root);
        if tab.root == before {
            return false;
        }
        tab.zoomed = None;
        true
    }

    /// Shows the workspace as tabs or as the board. False when it already was.
    pub fn set_view(&mut self, view: View) -> bool {
        std::mem::replace(&mut self.view, view) != view
    }

    /// The frames of every tab but `tab_id`'s.
    fn other_frames(&self, tab_id: &str) -> Vec<BoardRect> {
        self.tabs
            .iter()
            .filter(|t| t.id != tab_id)
            .map(Tab::frame_rect)
            .collect()
    }

    /// Keeps frames apart after `tab_id`'s frame grew: frames it reaches
    /// are pushed clear (`board::push_clear`). Every change that can grow a
    /// frame ends here, so no two frames — and so no two cards — overlap.
    pub(crate) fn push_frames_clear(&mut self, tab_id: &str) {
        let Some(grown) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        let mut frames: Vec<BoardRect> = self.tabs.iter().map(Tab::frame_rect).collect();
        board::push_clear(&mut frames, grown);
        for (tab, frame) in self.tabs.iter_mut().zip(frames) {
            tab.frame.x = frame.x;
        }
    }

    /// Moves or resizes `pane`'s card, if no other card of its frame is
    /// there (`board::card_fits`); its splits stay as they are. The card's
    /// place afterwards — unchanged when refused — or None for no such pane.
    pub fn set_card_rect(&mut self, pane: &str, rect: BoardRect) -> Option<BoardRect> {
        let tab_id = self.tab_of_pane(pane)?.id.clone();
        let tab = self.tab_mut(&tab_id)?;
        if board::card_fits(&tab.cards, pane, rect) {
            tab.cards.insert(pane.to_string(), rect);
        }
        let placed = tab.cards.get(pane).copied();
        self.push_frames_clear(&tab_id);
        placed
    }

    /// Moves a tab's frame, and its cards with it, if no other frame is
    /// there. Where the frame is afterwards, or None for no such tab.
    pub fn set_frame_position(&mut self, tab_id: &str, origin: BoardPoint) -> Option<BoardPoint> {
        let others = self.other_frames(tab_id);
        let tab = self.tab_mut(tab_id)?;
        if board::frame_fits(&tab.cards, origin, &others) {
            tab.frame = origin;
        }
        Some(tab.frame)
    }

    /// Packs every frame, and their cards with them, in tab order for a
    /// `width` × `height` viewport (`board::arrange`), from the frames'
    /// top-left as it is, so the board stays about where it was.
    pub fn arrange_frames(&mut self, width: f64, height: f64) {
        let frames: Vec<BoardRect> = self.tabs.iter().map(Tab::frame_rect).collect();
        let origin = BoardPoint {
            x: frames.iter().map(|f| f.x).fold(f64::INFINITY, f64::min),
            y: frames.iter().map(|f| f.y).fold(f64::INFINITY, f64::min),
        };
        let sizes: Vec<(f64, f64)> = frames.iter().map(|f| (f.w, f.h)).collect();
        let spots = board::arrange(&sizes, origin, width, height);
        for (tab, spot) in self.tabs.iter_mut().zip(spots) {
            tab.frame = spot;
        }
    }

    /// Whether `pane` is still in a tab. A pane leaves its tab before its
    /// `PaneMeta` is removed, so a writer that checks this under the
    /// workspace lock never brings a closed pane's meta back.
    pub fn has_pane(&self, pane: &str) -> bool {
        self.tabs
            .iter()
            .any(|t| layout::pane_ids(&t.root).iter().any(|p| p == pane))
    }

    pub fn all_pane_ids(&self) -> Vec<String> {
        self.tabs
            .iter()
            .flat_map(|t| layout::pane_ids(&t.root))
            .collect()
    }

    pub fn snapshot(&self, meta: &HashMap<String, PaneMeta>) -> WorkspaceSnapshot {
        WorkspaceSnapshot {
            tabs: self
                .tabs
                .iter()
                .map(|t| {
                    let cwd = meta.get(&t.focused).and_then(|m| m.cwd.clone());
                    TabSnapshot {
                        id: t.id.clone(),
                        title: t.resolved_title(meta),
                        cwd: cwd.clone().map(|c| abbreviate_home(&c)),
                        root: t.root.clone(),
                        focused_pane: t.focused.clone(),
                        color: t.color.clone(),
                        unread: 0,
                        last_notification: None,
                        team: t.team.clone(),
                        branch: meta.get(&t.focused).and_then(|m| m.branch.clone()),
                        pr: None,
                        ports: {
                            let mut ports: Vec<u16> = layout::pane_ids(&t.root)
                                .iter()
                                .filter_map(|p| meta.get(p))
                                .flat_map(|m| m.ports.iter().copied())
                                .collect();
                            ports.sort_unstable();
                            ports.dedup();
                            ports
                        },
                        zoomed_pane: t.zoomed.clone(),
                        wall: t.wall,
                        wall_view: t.wall_view,
                        wall_mode: t.wall_mode,
                        task_layout: t.task_layout,
                        // Filled from the agents, which the app adds
                        // (`wall::fill`).
                        wall_urgency: Vec::new(),
                        wall_pages: Vec::new(),
                        // Agents and all; `wall::fill` takes them out.
                        wall_tools: crate::wall::tools(&layout::pane_ids(&t.root), meta),
                        frame: t.frame_rect(),
                        cards: layout::pane_ids(&t.root)
                            .into_iter()
                            .filter_map(|pane| {
                                let rect = *t.cards.get(&pane)?;
                                let title = pane_title(meta.get(&pane));
                                Some(CardRect { pane_id: pane, title, rect })
                            })
                            .collect(),
                    }
                })
                .collect(),
            active_tab: self.tabs[self.active].id.clone(),
            unread_panes: Vec::new(),
            agent_panes: Vec::new(),
            browser_panes: Vec::new(),
            remote_panes: Vec::new(),
            diff_panes: Vec::new(),
            whats_new_panes: Vec::new(),
            graph_panes: Vec::new(),
            markdown_panes: Vec::new(),
            file_tree_panes: Vec::new(),
            agent_editor_panes: Vec::new(),
            settings_panes: Vec::new(),
            usage_panes: Vec::new(),
            gpu_panes: Vec::new(),
            computers_panes: Vec::new(),
            agents: Vec::new(),
            view: self.view,
            camera: self.camera,
            camera_sets: self.camera_sets,
        }
    }

    /// Sets where the board is looked at. `seen` is the board's own save,
    /// with how many cameras set from outside it had been told of; `None`
    /// is one set from outside, which counts. A board save made before the
    /// latest outside camera is dropped (false): it was sent before the
    /// board knew of it, and would land over it.
    pub fn set_camera(&mut self, camera: Camera, viewport: Option<(f64, f64)>, seen: Option<u64>) -> bool {
        match seen {
            Some(seen) if seen < self.camera_sets => return false,
            Some(_) => {}
            None => self.camera_sets += 1,
        }
        self.camera = camera;
        if let Some(viewport) = viewport {
            self.viewport = Some(viewport);
        }
        true
    }
}

/// ConPTY seeds a console's title with the shell's own image path
/// (`C:\Program Files\PowerShell\7\pwsh.exe`) and PowerShell never replaces
/// it, so honoring it pins every Windows tab to the same useless string for
/// the session. Fall back to the directory name in that case; a program
/// that sets a real title (`vim: main.rs`, `user@host:~/src`) still wins.
pub fn is_meaningful_title(title: &str) -> bool {
    !title.trim().to_ascii_lowercase().ends_with(".exe")
}

/// What a pane is, in a few words, for its card on the board: what it
/// shows for the panes that are not shells, else what its program titled
/// it, else where it works.
pub fn pane_title(meta: Option<&PaneMeta>) -> String {
    let Some(m) = meta else {
        return "shell".to_string();
    };
    let name = |path: &str| display_dir(path);
    if m.agent_editor {
        "Roles, ways & teams".to_string()
    } else if m.settings {
        "Settings".to_string()
    } else if m.usage {
        "Usage".to_string()
    } else if m.gpu {
        "GPU".to_string()
    } else if m.computers {
        "Computers".to_string()
    } else if let Some(version) = &m.whats_new {
        format!("What's new in {version}")
    } else if let Some(url) = &m.browser_url {
        url.clone()
    } else if let Some(repo) = &m.diff_repo {
        format!("Diff · {}", name(repo))
    } else if let Some(repo) = &m.graph_repo {
        format!("Graph · {}", name(repo))
    } else if let Some(path) = &m.markdown_path {
        name(path)
    } else if let Some(root) = &m.tree_root {
        format!("Files · {}", name(root))
    } else if let Some(title) = m.title.as_deref().filter(|t| is_meaningful_title(t)) {
        title.to_string()
    } else if let Some(cwd) = &m.cwd {
        name(cwd)
    } else {
        "shell".to_string()
    }
}

fn display_dir(path: &str) -> String {
    let home = crate::config::home_dir();
    if home.as_deref() == Some(path) {
        return "~".to_string();
    }
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

fn abbreviate_home(path: &str) -> String {
    if let Some(home) = crate::config::home_dir() {
        if let Some(rest) = path.strip_prefix(&home) {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

/// Whether two panes show the same files — what decides whether an open
/// graph or editor is shown again rather than another opened: the same
/// repository when both are in one, compared after resolving the paths so
/// that two spellings of one directory agree; the same directory when
/// neither is in one; and never when only one is, whatever its directory.
pub fn same_place(a_root: Option<&str>, a_cwd: Option<&str>, b_root: Option<&str>, b_cwd: Option<&str>) -> bool {
    let real = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| std::path::PathBuf::from(p));
    match (a_root, b_root) {
        (Some(a), Some(b)) => real(a) == real(b),
        (None, None) => matches!((a_cwd, b_cwd), (Some(a), Some(b)) if real(a) == real(b)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_takes_a_color_from_the_set_and_gives_it_back() {
        let mut ws = Workspace::default();
        let tab = ws.tabs[0].id.clone();
        assert!(ws.set_tab_color(&tab, Some("green")));
        assert_eq!(ws.snapshot(&HashMap::new()).tabs[0].color.as_deref(), Some("green"));
        assert!(ws.set_tab_color(&tab, None));
        assert_eq!(ws.tabs[0].color, None);
        // A name outside the set, or a hex, changes nothing.
        ws.set_tab_color(&tab, Some("blue"));
        assert!(!ws.set_tab_color(&tab, Some("magenta")));
        assert!(!ws.set_tab_color(&tab, Some("#ff0000")));
        assert_eq!(ws.tabs[0].color.as_deref(), Some("blue"));
        assert!(!ws.set_tab_color("no-such-tab", Some("red")));
    }

    fn running(harness: cmux_protocol::Harness, args: &str) -> crate::agents::RunningAgent {
        crate::agents::RunningAgent { harness, pid: 42, args: args.into() }
    }

    #[test]
    fn panes_show_the_same_files_by_repository_else_by_directory() {
        let root = std::env::temp_dir().join(format!("mira-same-place-{}", std::process::id()));
        let (repo, other, plain) = (root.join("repo"), root.join("other"), root.join("plain"));
        for d in [&repo, &other, &plain] {
            std::fs::create_dir_all(d).unwrap();
        }
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let spelled = s(&repo.join("..").join("repo").join("."));
        // One repository, spelled two ways; another one.
        assert!(same_place(Some(&s(&repo)), None, Some(&spelled), None));
        assert!(!same_place(Some(&s(&repo)), None, Some(&s(&other)), None));
        // Only one side in a repository: not the same, even in one directory.
        assert!(!same_place(Some(&s(&repo)), Some(&s(&repo)), None, Some(&s(&repo))));
        assert!(!same_place(None, Some(&s(&repo)), Some(&s(&repo)), Some(&s(&repo))));
        // Neither in one: the directory decides; none known is not the same.
        assert!(same_place(None, Some(&s(&plain)), None, Some(&s(&plain.join(".")))));
        assert!(!same_place(None, Some(&s(&plain)), None, Some(&s(&other))));
        assert!(!same_place(None, None, None, None));
        // A path that cannot be resolved is compared as written.
        assert!(same_place(Some("/no/such/repo"), None, Some("/no/such/repo"), None));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_the_first_pane_showing_something_in_tab_order() {
        let mut ws = Workspace::default();
        let (_, a) = ws.new_tab();
        let (_, b) = ws.new_tab();
        let c = ws.split_pane(&b, SplitDir::Row).unwrap();
        assert_eq!(ws.find_pane(|p| p == c || p == b), Some(b.clone()));
        assert_eq!(ws.find_pane(|p| p == c), Some(c));
        assert_eq!(ws.find_pane(|p| p == a), Some(a));
        assert_eq!(ws.find_pane(|_| false), None);
    }

    #[test]
    fn a_directory_the_shell_reported_mid_poll_is_not_overwritten() {
        let mut m = PaneMeta::default();
        let git = || Some(("/repo".to_string(), "main".to_string()));
        assert!(m.observe_cwd(Some("/repo".into()), true, git()));
        assert!(!m.observe_cwd(Some("/repo".into()), true, git()));
        // OSC 7 lands while the poll is reading the OS (on Windows, the
        // launch directory): the shell's directory and branch stay.
        m.cwd = Some("/elsewhere".into());
        m.cwd_from_shell = true;
        m.branch = None;
        m.repo_root = None;
        assert!(!m.observe_cwd(Some("/launch".into()), true, None));
        assert_eq!(m.cwd.as_deref(), Some("/elsewhere"));
        // A poll that began after it took the shell's directory, and works
        // out its branch.
        assert!(m.observe_cwd(Some("/elsewhere".into()), false, Some(("/elsewhere".into(), "dev".into()))));
        assert_eq!(m.branch.as_deref(), Some("dev"));
    }

    /// A pane latched to what its shell reported keeps it while that shell
    /// runs — reattached after a restart, say, where the OS still places
    /// it at its launch. A new process in its place is followed again.
    #[test]
    fn only_a_fresh_shell_is_followed_by_the_poller_again() {
        let latched = || {
            let mut m = PaneMeta::default();
            m.observe_shell_cwd("/work".into());
            m
        };
        let mut reattached = latched();
        assert!(!reattached.observe_cwd(Some("/launch".into()), true, None));
        assert_eq!(reattached.cwd.as_deref(), Some("/work"));

        let mut fresh = latched();
        assert!(fresh.fresh_shell(), "a latch cleared is a change to save");
        assert!(!fresh.fresh_shell(), "none left to clear");
        assert!(!fresh.cwd_from_shell);
        assert!(fresh.observe_cwd(Some("/launch".into()), true, None));
        assert_eq!(fresh.cwd.as_deref(), Some("/launch"));

        // An agent's claim goes with its shell too, and either alone is a
        // change to save.
        let work = std::env::temp_dir().join("work").to_string_lossy().into_owned();
        let mut both = latched();
        both.observe_agent_cwd(&work);
        assert!(both.fresh_shell());
        assert_eq!((both.cwd_from_shell, both.cwd_from_agent), (false, false));
        let mut agent_only = PaneMeta::default();
        agent_only.observe_agent_cwd(&work);
        assert!(agent_only.fresh_shell());
        assert!(!agent_only.cwd_reported());
    }

    #[test]
    fn a_session_file_names_the_agent_and_stands_in_for_hooks() {
        use cmux_protocol::{AgentStatus, Harness};
        let mut m = PaneMeta::default();
        m.observe_agent(Some(&running(Harness::Claude, "claude")), true);
        assert_eq!(m.agent_pid, Some(42));
        let file = crate::agents::ClaudeSession {
            pid: 42,
            name: Some("fix-login".into()),
            status: Some(AgentStatus::Working),
            ..Default::default()
        };
        assert!(m.apply_claude_session(Some(&file)));
        assert!(!m.apply_claude_session(Some(&file)));
        assert!(!m.apply_claude_session(None));
        assert_eq!(m.agent_name.as_deref(), Some("fix-login"));
        assert_eq!(m.status(), Some(AgentStatus::Working));
        // A hook's status is more precise (it knows about permission
        // prompts), and wins.
        m.agent_status = Some(AgentStatus::NeedsYou);
        assert_eq!(m.status(), Some(AgentStatus::NeedsYou));
        // Gone with the agent.
        m.clear_agent();
        assert_eq!((m.agent_name, m.agent_session_status, m.agent_pid), (None, None, None));
    }

    #[test]
    fn an_idle_agent_with_background_shells_is_background_until_they_end() {
        use cmux_protocol::AgentStatus::{Background, Idle, Working};
        let mut m = PaneMeta::default();
        hook(&mut m, "stop", None, None, 1_000);
        m.agent_background = vec![cmux_protocol::BackgroundTask {
            id: "b1".into(),
            summary: "Run the tests".into(),
            started_ms: Some(900),
        }];
        assert_eq!(m.status(), Some(Background));
        // The status kept is the hook's: only what is shown is derived.
        assert_eq!(m.agent_status, Some(Idle));
        // The last shell ends.
        m.agent_background.clear();
        assert_eq!(m.status(), Some(Idle));
        // A turn starts with one still listed: working, and the shells go.
        m.agent_background = vec![cmux_protocol::BackgroundTask {
            id: "b2".into(),
            summary: "Serve".into(),
            started_ms: None,
        }];
        hook(&mut m, "prompt-submit", None, None, 2_000);
        assert_eq!(m.status(), Some(Working));
        assert!(m.agent_background.is_empty());
    }

    /// What `mira claude-hook <event>` does to a pane's status, at `at`.
    fn hook(m: &mut PaneMeta, event: &str, notification_type: Option<&str>, message: Option<&str>, at: u64) {
        let status = crate::agents::hook_status(event, notification_type, message);
        m.apply_hook_status(Some(event), status, message.map(String::from), at);
    }

    /// A Claude Code session file saying idle, written at `updated`.
    fn idle_file(waiting_for: Option<&str>, updated: Option<u64>) -> crate::agents::ClaudeSession {
        crate::agents::ClaudeSession {
            pid: 42,
            status: Some(cmux_protocol::AgentStatus::Idle),
            waiting_for: waiting_for.map(String::from),
            status_updated_ms: updated,
            ..Default::default()
        }
    }

    const REVIEW: &str = "Auto mode setup is ready for review";

    #[test]
    fn a_session_file_ends_a_wait_on_the_person_that_no_hook_ends() {
        use cmux_protocol::AgentStatus;
        // A Notification hook said it needs the person at 1000.
        let asked = || {
            let mut m = PaneMeta::default();
            hook(&mut m, "notification", Some("elicitation_dialog"), Some(REVIEW), 1_000);
            m
        };

        // Rewritten after it, waiting on nothing: the dialog was answered,
        // and what the file says shows, from when it said so.
        let mut m = asked();
        assert_eq!(m.status(), Some(AgentStatus::NeedsYou));
        assert!(m.apply_claude_session(Some(&idle_file(None, Some(2_000)))));
        assert_eq!(m.status(), Some(AgentStatus::Idle));
        assert_eq!((m.agent_message, m.agent_since_ms), (None, Some(2_000)));

        // Still waiting on something: it needs the person yet.
        let mut m = asked();
        m.apply_claude_session(Some(&idle_file(Some("dialog open"), Some(2_000))));
        assert_eq!(m.status(), Some(AgentStatus::NeedsYou));

        // Written before the hook spoke: it says nothing about this wait.
        let mut m = asked();
        m.apply_claude_session(Some(&idle_file(None, Some(900))));
        assert_eq!(m.status(), Some(AgentStatus::NeedsYou));

        // An older Claude Code does not say when it wrote the file.
        let mut m = asked();
        m.apply_claude_session(Some(&idle_file(None, None)));
        assert_eq!(m.status(), Some(AgentStatus::NeedsYou));
        assert_eq!(m.agent_message.as_deref(), Some(REVIEW));

        // A hook's other statuses are its own to change.
        let mut m = PaneMeta::default();
        hook(&mut m, "prompt-submit", None, None, 1_000);
        m.apply_claude_session(Some(&idle_file(None, Some(2_000))));
        assert_eq!(m.status(), Some(AgentStatus::Working));
    }

    /// The poller reads the session files, then applies them: a notice can
    /// come in between. A second notice does not change the status, so it
    /// leaves `agent_since_ms` at the first; measured from that, a file
    /// read before the second ended it, and a message meant for the next
    /// prompt went into it.
    #[test]
    fn a_session_file_read_before_a_second_notice_leaves_that_notice_standing() {
        use cmux_protocol::{AgentStatus, Asking};
        let bash = "Claude needs your permission to use Bash";
        let mut m = PaneMeta::default();
        hook(&mut m, "notification", Some("elicitation_dialog"), Some(REVIEW), 1_000);
        // The first notice is answered; the poller reads the file it leaves...
        let read = idle_file(None, Some(2_000));
        // ...and a second notice comes before the poller applies it.
        hook(&mut m, "notification", Some("permission_prompt"), Some(bash), 3_000);
        let asking = Asking { tool: "Bash".into(), summary: "cargo test".into() };
        m.agent_asking = Some(asking.clone());
        m.apply_claude_session(Some(&read));
        assert_eq!(m.status(), Some(AgentStatus::NeedsYou));
        assert_eq!(m.agent_message.as_deref(), Some(bash));
        assert_eq!(m.agent_asking, Some(asking));
        // A file written after the second ends it.
        assert!(m.apply_claude_session(Some(&idle_file(None, Some(4_000)))));
        assert_eq!(m.status(), Some(AgentStatus::Idle));
        assert_eq!((m.agent_message, m.agent_asking), (None, None));
    }

    #[test]
    fn any_harness_seen_running_makes_an_agent() {
        use cmux_protocol::Harness;
        let mut m = PaneMeta::default();
        assert!(!m.observe_agent(None, true));
        assert!(!m.is_agent());

        let before = std::time::SystemTime::now();
        assert!(m.observe_agent(Some(&running(Harness::Codex, "codex -m gpt-5-codex")), true));
        assert!(m.is_agent());
        assert_eq!(m.harness(), Some(Harness::Codex));
        assert_eq!(m.agent_model.as_deref(), Some("gpt-5-codex"));
        // Typed by hand: it began by when it was first seen, what its
        // rollout holds from before not its own.
        let began = m.agent_began_at.expect("began");
        assert!(began >= before);
        // Seen again: nothing new, nor a later beginning.
        assert!(!m.observe_agent(Some(&running(Harness::Codex, "codex -m gpt-5-codex")), true));
        assert_eq!(m.agent_began_at, Some(began));
        // Exited: forgotten.
        assert!(m.observe_agent(None, true));
        assert!(!m.is_agent());
        assert_eq!((m.agent_model.as_deref(), m.agent_began_at), (None, None));

        // Started by Mirador some seconds before it is first seen: it began
        // by its start, which its first turn, begun with its task, may
        // have written before that sight.
        let ago = std::time::Duration::from_secs(5);
        m.agent_started_at = std::time::Instant::now().checked_sub(ago);
        let before = std::time::SystemTime::now();
        m.observe_agent(Some(&running(Harness::Codex, "codex")), true);
        let began = m.agent_began_at.expect("began");
        // Within a second of the start, either side: `began` is the system
        // clock less an `Instant`'s elapsed time, and the two differ in
        // resolution (a CI runner's clock is in µs), so it can land a hair
        // after `before - ago`. A stamp from the first sight would be
        // some five seconds later.
        let start = before - ago;
        let off = began.duration_since(start).or_else(|_| start.duration_since(began)).expect("ordered");
        assert!(off < std::time::Duration::from_secs(1), "{began:?} vs {before:?}");
    }

    #[test]
    fn a_codex_turn_makes_it_working_until_it_ends() {
        use cmux_protocol::AgentStatus::{Idle, Working};
        let mut m = PaneMeta::default();
        m.observe_agent(Some(&running(cmux_protocol::Harness::Codex, "codex")), true);
        assert_eq!(m.status(), None);

        assert!(m.apply_codex_turn(true, 100));
        assert_eq!((m.status(), m.agent_since_ms), (Some(Working), Some(100)));
        // Told again (a start read twice): no change, the same since.
        assert!(!m.apply_codex_turn(true, 200));
        assert_eq!(m.agent_since_ms, Some(100));

        assert!(m.apply_codex_turn(false, 300));
        assert_eq!((m.status(), m.agent_since_ms), (Some(Idle), Some(300)));
        // Its notify already said so: nothing new.
        assert!(!m.apply_codex_turn(false, 400));
        assert_eq!(m.agent_since_ms, Some(300));
    }

    #[test]
    fn a_codex_s_screen_makes_it_working_until_its_input_box_shows_alone() {
        use cmux_protocol::AgentStatus::{Idle, NeedsYou, Working};
        let working = "• I'll look at it.\n\n• Working (2s • esc to interrupt)\n\n\n› Ask Codex to do anything\n";
        let idle = "• Done.\n\n  Worked for 50s • 12:53\n\n\n› Ask Codex to do anything\n";
        let menu = "  Update available!\n› 1. Update now\n  2. Skip\n";
        let mut m = PaneMeta::default();

        // Idle on screen, and nothing said yet: nothing to change.
        assert!(!m.apply_codex_screen(idle, 100));
        assert_eq!(m.status(), None);
        assert!(m.apply_codex_screen(working, 200));
        assert_eq!((m.status(), m.agent_since_ms), (Some(Working), Some(200)));
        assert!(!m.apply_codex_screen(working, 300));
        // A menu, or a screen still drawing, says nothing.
        assert!(!m.apply_codex_screen(menu, 400));
        assert!(!m.apply_codex_screen("", 400));
        assert_eq!((m.status(), m.agent_since_ms), (Some(Working), Some(200)));
        assert!(m.apply_codex_screen(idle, 500));
        assert_eq!((m.status(), m.agent_since_ms), (Some(Idle), Some(500)));

        // Waiting on a person is not undone by its screen.
        m.agent_status = Some(NeedsYou);
        assert!(!m.apply_codex_screen(working, 600));
        assert!(!m.apply_codex_screen(idle, 600));
        assert_eq!(m.status(), Some(NeedsYou));
    }

    #[test]
    fn an_agent_s_report_sets_its_model_and_context_and_keeps_what_it_lacks() {
        use cmux_protocol::Harness;
        let mut m = PaneMeta::default();
        m.observe_agent(Some(&running(Harness::Pi, "pi --model sonnet")), true);
        assert_eq!(m.agent_model.as_deref(), Some("sonnet"));

        assert!(m.apply_agent_report(Some("gpt-6-luna".into()), Some(12_000), Some(400_000)));
        assert_eq!(m.agent_model.as_deref(), Some("gpt-6-luna"));
        assert_eq!((m.agent_context_tokens, m.agent_context_window), (Some(12_000), Some(400_000)));
        // Seen again, the same process: its command line is older news.
        assert!(!m.observe_agent(Some(&running(Harness::Pi, "pi --model sonnet")), true));
        assert_eq!(m.agent_model.as_deref(), Some("gpt-6-luna"));

        // A report without them (just compacted, an older extension).
        assert!(!m.apply_agent_report(None, None, None));
        assert_eq!(m.agent_model.as_deref(), Some("gpt-6-luna"));
        assert_eq!((m.agent_context_tokens, m.agent_context_window), (Some(12_000), Some(400_000)));
        assert!(m.apply_agent_report(None, Some(30_000), None));
        assert_eq!((m.agent_context_tokens, m.agent_context_window), (Some(30_000), Some(400_000)));

        // A new process goes by its own command line again.
        let mut again = running(Harness::Pi, "pi --model sonnet");
        again.pid += 1;
        assert!(m.observe_agent(Some(&again), true));
        assert_eq!(m.agent_model.as_deref(), Some("sonnet"));
        // Gone with the agent.
        m.clear_agent();
        assert_eq!((m.agent_context_tokens, m.agent_context_window), (None, None));
    }

    #[test]
    fn a_pi_or_an_opencode_has_activity_once_it_reports_its_context() {
        use cmux_protocol::Harness;
        for (harness, args) in [(Harness::Pi, "pi"), (Harness::OpenCode, "opencode")] {
            let mut m = PaneMeta::default();
            m.observe_agent(Some(&running(harness, args)), true);
            assert!(!m.has_activity(false), "{harness:?}");
            assert_eq!(m.reported_summary(), None);

            // A model alone is not a context.
            m.apply_agent_report(Some("qwen".into()), None, Some(32_768));
            assert!(!m.has_activity(false), "{harness:?}");

            m.apply_agent_report(None, Some(1_200), None);
            assert!(m.has_activity(false), "{harness:?}");
            let summary = m.reported_summary().unwrap();
            assert_eq!(summary.model.as_deref(), Some("qwen"));
            assert_eq!((summary.context, summary.context_window), (1_200, Some(32_768)));
            // What it never said is marked as not counted, not shown as 0.
            assert!(summary.context_only);
            assert_eq!((summary.tasks, summary.cost_usd, summary.started_ms), (None, None, None));
        }

        // Only theirs: a Codex's comes from its rollout, a Claude's from
        // its transcript.
        let codex = PaneMeta { agent_context_tokens: Some(1), ..PaneMeta::default() };
        assert!(!codex.has_activity(false));
    }

    #[test]
    fn a_hooked_claude_pane_is_a_claude_agent_before_it_is_seen() {
        use cmux_protocol::Harness;
        let mut m = PaneMeta { agent_session: Some("claude-fg:s1".into()), ..Default::default() };
        assert_eq!(m.harness(), Some(Harness::Claude));
        m.observe_agent(Some(&running(Harness::Claude, "claude")), true);
        assert_eq!(m.agent_session.as_deref(), Some("claude-fg:s1"));
    }

    #[test]
    fn a_recorded_codex_pane_stays_a_codex_with_its_thread() {
        use cmux_protocol::Harness;
        // As a restore leaves it, before its Codex is seen again.
        let mut m = PaneMeta { agent_session: Some("codex:t1".into()), agent_role: Some("coder".into()), ..Default::default() };
        assert_eq!(m.harness(), Some(Harness::Codex));
        m.observe_agent(Some(&running(Harness::Codex, "codex")), true);
        assert_eq!(m.agent_session.as_deref(), Some("codex:t1"));
        // Claude Code in its place is another agent: nothing to resume.
        assert!(m.observe_agent(Some(&running(Harness::Claude, "claude")), true));
        assert_eq!(m.agent_session, None);
    }

    /// A restored pane's harness comes from its record before anything is
    /// seen running: a Pi's or an OpenCode's id says which it was.
    #[test]
    fn a_pi_or_opencode_record_names_its_harness() {
        use cmux_protocol::Harness;
        let of = |record: &str| PaneMeta { agent_session: Some(record.into()), ..Default::default() }.harness();
        assert_eq!(of("pi:a1"), Some(Harness::Pi));
        assert_eq!(of("opencode:ses_a1"), Some(Harness::OpenCode));
        assert_eq!(of("codex:t1"), Some(Harness::Codex));
        assert_eq!(of("claude-fg:s1"), Some(Harness::Claude));
        // Seen running wins over the record.
        let seen = PaneMeta { agent_harness: Some(Harness::Codex), agent_session: Some("pi:a1".into()), ..Default::default() };
        assert_eq!(seen.harness(), Some(Harness::Codex));
    }

    /// Claude exiting forgets its session, and everything that made the
    /// pane its agent — only an exit, and only from the session the pane
    /// has: a newer one's hook may have come first.
    #[test]
    fn an_ended_session_is_forgotten_only_if_claude_exited_from_the_panes() {
        let agent = || PaneMeta {
            agent_session: Some("claude-fg:s2".into()),
            agent_config_dir: Some("/home/me/.claude-miro".into()),
            agent_role: Some("reviewer".into()),
            agent_settings: Some("/data/prompts/reviewer-1.settings.json".into()),
            agent_status: Some(cmux_protocol::AgentStatus::Idle),
            ..Default::default()
        };
        let mut m = agent();
        assert!(m.end_session("claude-fg:s2", Some("prompt_input_exit")));
        assert!(!m.is_agent());
        assert_eq!(m.status(), None);
        assert_eq!((m.agent_session, m.agent_config_dir, m.agent_role, m.agent_settings), (None, None, None, None));

        // Going on in another session, or an older `mira` that does not
        // say why: the record stays, role and all.
        for reason in [Some("clear"), Some("resume"), None] {
            let mut m = agent();
            assert!(!m.end_session("claude-fg:s2", reason), "{reason:?}");
            assert_eq!(m.agent_session.as_deref(), Some("claude-fg:s2"), "{reason:?}");
            assert_eq!(m.agent_role.as_deref(), Some("reviewer"), "{reason:?}");
        }

        let mut m = agent();
        assert!(!m.end_session("claude-fg:s1", Some("prompt_input_exit")), "an older session's end");
        assert_eq!(m.agent_session.as_deref(), Some("claude-fg:s2"));
        assert_eq!(m.agent_role.as_deref(), Some("reviewer"));

        let mut shell = PaneMeta { cwd: Some("/tmp".into()), ..Default::default() };
        assert!(!shell.end_session("claude-fg:s2", Some("prompt_input_exit")));
        assert_eq!(shell.cwd.as_deref(), Some("/tmp"));
    }

    /// A Claude Code session's exit is known to be reported once its
    /// `SessionStart` came here; another hook naming a new session carries
    /// no such news, and the mark goes with the session it came with.
    #[test]
    fn a_claude_session_is_marked_as_reporting_its_exit_by_its_start() {
        let mut m = PaneMeta::default();
        m.take_claude_session("claude-fg:s1".into(), false);
        assert!(!m.agent_ends_reported, "first heard of mid-session");
        m.take_claude_session("claude-fg:s1".into(), true);
        assert!(m.agent_ends_reported);
        m.take_claude_session("claude-fg:s1".into(), false);
        assert!(m.agent_ends_reported, "the same session's other hooks keep it");
        m.take_claude_session("claude-fg:s2".into(), false);
        assert_eq!((m.agent_session.as_deref(), m.agent_ends_reported), (Some("claude-fg:s2"), false));
        m.take_claude_session("claude-fg:s3".into(), true);
        assert_eq!((m.agent_session.as_deref(), m.agent_ends_reported), (Some("claude-fg:s3"), true));
        m.clear_agent();
        assert!(!m.agent_ends_reported);
    }

    /// A remote pane's config directory is a path on the remote: this
    /// computer never repairs hooks there.
    #[test]
    fn only_a_local_panes_config_dir_is_repaired_here() {
        let dir = std::env::temp_dir().join(".claude-miro").to_string_lossy().into_owned();
        let local = PaneMeta { agent_config_dir: Some(dir.clone()), ..Default::default() };
        assert_eq!(local.local_config_dir(), Some(dir.as_str()));
        let remote = PaneMeta { remote_host: Some("devbox".into()), ..local.clone() };
        assert_eq!(remote.local_config_dir(), None);
        assert_eq!(remote.agent_config_dir.as_deref(), Some(dir.as_str()), "still recorded");
        assert_eq!(PaneMeta::default().local_config_dir(), None);
    }

    /// A folder of its own for one test, made.
    fn test_folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mira-started-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The transcript of `s1`, as Claude Code keeps it: in a config
    /// directory of its own, under the project folder it names for
    /// `started`, its entries recording `cwds` in order after a first entry
    /// that records none, as a summary does.
    fn started_transcript(name: &str, started: &std::path::Path, cwds: &[&str]) -> std::path::PathBuf {
        let project = test_folder(&format!("{name}-config")).join("projects").join(claude_project_folder(&started.to_string_lossy()));
        std::fs::create_dir_all(&project).unwrap();
        let mut lines = String::from("{\"type\":\"summary\"}\n");
        for cwd in cwds {
            lines.push_str(&format!("{}\n", serde_json::json!({ "type": "user", "cwd": cwd })));
        }
        let transcript = project.join("s1.jsonl");
        std::fs::write(&transcript, lines).unwrap();
        transcript
    }

    /// A pane saved in `cwd` whose restore will type the resume of `s1`,
    /// its transcript where the hooks reported it.
    fn resuming_pane(cwd: &std::path::Path, transcript: &std::path::Path) -> PaneMeta {
        PaneMeta {
            cwd: Some(cwd.to_string_lossy().into_owned()),
            agent_session: Some("claude-fg:s1".into()),
            agent_role: Some("reviewer".into()),
            agent_transcript: Some(transcript.to_path_buf()),
            ..Default::default()
        }
    }

    /// A pane saved elsewhere resumes in the folder its conversation was
    /// started in: the first `cwd` its transcript records that names the
    /// transcript's project, past a Git Bash form and a folder the agent
    /// had `cd`'d into. Once there, it stays.
    #[test]
    fn a_resume_runs_where_its_conversation_was_started() {
        let started = test_folder("work");
        let moved_into = started.join("worktree");
        std::fs::create_dir_all(&moved_into).unwrap();
        let elsewhere = test_folder("elsewhere");
        let (started_str, moved_str) = (started.to_string_lossy(), moved_into.to_string_lossy());
        let transcript = started_transcript("started", &started, &["/c/work", &moved_str, &started_str, &moved_str]);

        let mut pane = resuming_pane(&elsewhere, &transcript);
        assert!(pane.resume_where_started(None));
        assert_eq!(pane.cwd.as_deref(), Some(&*started_str));
        assert_eq!(pane.agent_session.as_deref(), Some("claude-fg:s1"));
        // Already where it was started: nothing moves.
        assert!(!pane.resume_where_started(None));
        assert_eq!(pane.cwd.as_deref(), Some(&*started_str));
        // Under a config directory of its own, recorded as an absolute one.
        let config = transcript.parent().unwrap().parent().unwrap().parent().unwrap();
        let mut recorded = PaneMeta { agent_config_dir: Some(config.to_string_lossy().into_owned()), ..resuming_pane(&elsewhere, &transcript) };
        assert!(recorded.resume_where_started(None));
        assert_eq!(recorded.cwd.as_deref(), Some(&*started_str));
    }

    /// A pane whose hooks never reported its transcript (a session file
    /// from before they were kept) has nothing to go by, and stays.
    #[test]
    fn a_pane_with_no_transcript_saved_stays_where_it_was() {
        let started = test_folder("no-transcript");
        let elsewhere = test_folder("no-transcript-elsewhere");
        let transcript = started_transcript("no-transcript", &started, &[&started.to_string_lossy()]);
        let mut pane = PaneMeta { agent_transcript: None, ..resuming_pane(&elsewhere, &transcript) };
        assert!(!pane.resume_where_started(None));
        assert_eq!(pane.cwd.as_deref(), Some(&*elsewhere.to_string_lossy()));
    }

    /// Any doubt about where a conversation was started leaves the pane
    /// where it was saved.
    #[test]
    fn doubt_leaves_a_resumed_panes_folder_alone() {
        let started = test_folder("doubt");
        let moved_into = started.join("worktree");
        std::fs::create_dir_all(&moved_into).unwrap();
        let elsewhere = test_folder("doubt-elsewhere");
        let (started_str, moved_str) = (started.to_string_lossy(), moved_into.to_string_lossy());
        let stays = |mut pane: PaneMeta, inherited: Option<&str>, why: &str| {
            let before = pane.cwd.clone();
            assert!(!pane.resume_where_started(inherited), "{why}");
            assert_eq!(pane.cwd, before, "{why}");
        };

        // No entry names the project: a `cd`'d folder, a Git Bash form, a relative one.
        let none = started_transcript("doubt-none", &started, &[&moved_str, "/c/work", "work"]);
        stays(resuming_pane(&elsewhere, &none), None, "no qualifying entry");
        // Only within the first entries: one past them is not read.
        let far = started_transcript("doubt-far", &started, &[]);
        let padding = serde_json::json!({ "type": "summary", "text": "x".repeat(TRANSCRIPT_HEAD as usize) });
        std::fs::write(&far, format!("{padding}\n{}\n", serde_json::json!({ "cwd": started_str }))).unwrap();
        stays(resuming_pane(&elsewhere, &far), None, "past the head");
        // Not JSON at all.
        std::fs::write(&far, "\u{0}\u{1}not json\n").unwrap();
        stays(resuming_pane(&elsewhere, &far), None, "unreadable entries");
        // The transcript's name, but a folder.
        let odd = started_transcript("doubt-odd", &started, &[]);
        std::fs::remove_file(&odd).unwrap();
        std::fs::create_dir_all(&odd).unwrap();
        stays(resuming_pane(&elsewhere, &odd), None, "transcript not a file");
        // Another session's transcript: not this conversation's.
        let other = started_transcript("doubt-other", &started, &[&started_str]);
        let renamed = other.with_file_name("s2.jsonl");
        std::fs::rename(&other, &renamed).unwrap();
        stays(resuming_pane(&elsewhere, &renamed), None, "another session's transcript");

        let good = started_transcript("doubt-good", &started, &[&started_str]);
        // A command pane runs its own command, never a resume: not moved.
        stays(PaneMeta { command: Some("mira run claude".into()), ..resuming_pane(&elsewhere, &good) }, None, "command pane");
        // A relative config directory, recorded or inherited, is found from
        // the pane's cwd: moving it would lose it. An absolute one moves.
        stays(PaneMeta { agent_config_dir: Some("relative-config".into()), ..resuming_pane(&elsewhere, &good) }, None, "recorded relative");
        stays(resuming_pane(&elsewhere, &good), Some("relative-config"), "inherited relative");
        assert!(resuming_pane(&elsewhere, &good).resume_where_started(Some("")), "an empty one is none");
        // The folder it was started in is gone.
        std::fs::remove_dir_all(&started).unwrap();
        stays(resuming_pane(&elsewhere, &good), None, "folder gone");
        // The transcript is gone: the restore starts a new conversation
        // (`agents::claude_session_gone`), and there is nothing to read.
        let restarted = test_folder("doubt-gone-start");
        let gone = started_transcript("doubt-gone", &restarted, &[&restarted.to_string_lossy()]);
        std::fs::remove_file(&gone).unwrap();
        stays(resuming_pane(&elsewhere, &gone), None, "session gone");
    }

    /// The first entry that maps to the project is where Claude was
    /// started. When that folder is gone, the pane keeps its saved one: a
    /// later entry that maps to the same project may be a `cd`'d folder
    /// whose name only collides with it (`a_b`, `a-b`), and is never taken.
    #[test]
    fn a_gone_launch_folder_is_not_replaced_by_a_later_one() {
        let parent = test_folder("collide");
        let launched = parent.join("a_b");
        let collides = parent.join("a-b");
        std::fs::create_dir_all(&collides).unwrap();
        let elsewhere = test_folder("collide-elsewhere");
        let (launched_str, collides_str) = (launched.to_string_lossy(), collides.to_string_lossy());
        assert_eq!(claude_project_folder(&launched_str), claude_project_folder(&collides_str));

        // `a_b` was deleted; `a-b` exists and maps to the same project.
        let transcript = started_transcript("collide", &launched, &[&launched_str, &collides_str]);
        let mut pane = resuming_pane(&elsewhere, &transcript);
        assert!(!pane.resume_where_started(None));
        assert_eq!(pane.cwd.as_deref(), Some(&*elsewhere.to_string_lossy()));

        // The same with no collision: a gone launch folder, then itself again.
        let gone = parent.join("gone");
        let gone_str = gone.to_string_lossy();
        let transcript = started_transcript("collide-gone", &gone, &[&gone_str]);
        std::fs::create_dir_all(&gone).unwrap();
        assert!(resuming_pane(&elsewhere, &transcript).resume_where_started(None), "control: there, it moves");
        std::fs::remove_dir_all(&gone).unwrap();
        assert!(!resuming_pane(&elsewhere, &transcript).resume_where_started(None));
        // Gone launch folder first, an existing one that maps alike after it.
        let transcript = started_transcript("collide-later", &launched, &[&launched_str, &collides_str, &collides_str]);
        assert!(!resuming_pane(&elsewhere, &transcript).resume_where_started(None));
    }

    /// A pane whose settings file is gone is moved too, as one whose file
    /// is there: whether its resume is then typed, or it comes back a plain
    /// shell, is the restore's to decide after the move, by the role it
    /// finds there.
    #[test]
    fn a_pane_whose_settings_file_is_gone_is_moved_all_the_same() {
        let started = test_folder("settings");
        let elsewhere = test_folder("settings-elsewhere");
        let transcript = started_transcript("settings", &started, &[&started.to_string_lossy()]);
        let with_settings = |file: &std::path::Path| PaneMeta {
            agent_settings: Some(file.to_string_lossy().into_owned()),
            ..resuming_pane(&elsewhere, &transcript)
        };

        let mut gone = with_settings(&elsewhere.join("settings-gone.json"));
        assert!(gone.resume_where_started(None));
        assert_eq!(gone.cwd.as_deref(), Some(&*started.to_string_lossy()));

        let file = elsewhere.join("settings.json");
        std::fs::write(&file, "{}").unwrap();
        let mut there = with_settings(&file);
        assert!(there.resume_where_started(None));
        assert_eq!(there.cwd.as_deref(), Some(&*started.to_string_lossy()));
    }

    /// What the restore's role lookup gets once the folder is recovered:
    /// it reads the roles of the repository the pane's `cwd` is in, so a
    /// pane saved in another repository resumes with the role as the
    /// folder its conversation was started in defines it. Pins that the
    /// move changes the `cwd` the lookup reads; that `run` moves it before
    /// building the resume is its ordering, not tested here.
    #[test]
    fn a_recovered_folder_s_roles_are_the_ones_looked_up() {
        let started = test_folder("roles-started");
        let elsewhere = test_folder("roles-elsewhere");
        let role = |repo: &std::path::Path, model: &str| {
            let roles = repo.join(".mirador").join("roles");
            std::fs::create_dir_all(&roles).unwrap();
            std::fs::write(roles.join("reviewer.md"), format!("---\nmodel: {model}\n---\nReviews.")).unwrap();
        };
        role(&started, "opus");
        role(&elsewhere, "haiku");
        let model_where = |m: &PaneMeta| {
            let repo = crate::roles::repo_dir(std::path::Path::new(m.cwd.as_deref().unwrap()));
            let global = test_folder("roles-global");
            let catalog = crate::roles::catalog_in(repo.as_deref(), &global, &[]);
            catalog.roles.into_iter().find(|r| r.name == "reviewer").and_then(|r| r.model)
        };
        let transcript = started_transcript("roles", &started, &[&started.to_string_lossy()]);
        let mut pane = resuming_pane(&elsewhere, &transcript);
        assert_eq!(model_where(&pane).as_deref(), Some("haiku"));
        assert!(pane.resume_where_started(None));
        assert_eq!(model_where(&pane).as_deref(), Some("opus"));
    }

    /// Only a local Claude Code conversation's resume is moved: a remote
    /// pane's folder is over there, and a daemon job or another harness's
    /// session has no transcript of this kind.
    #[test]
    fn only_a_local_claude_resume_is_moved() {
        let started = test_folder("only");
        let elsewhere = test_folder("only-elsewhere");
        let transcript = started_transcript("only", &started, &[&started.to_string_lossy()]);
        let mut remote = PaneMeta { remote_host: Some("devbox".into()), ..resuming_pane(&elsewhere, &transcript) };
        assert!(!remote.resume_where_started(None));
        for session in ["claude-bg:s1", "codex:s1", "claude:s1"] {
            let mut m = PaneMeta { agent_session: Some(session.into()), ..resuming_pane(&elsewhere, &transcript) };
            assert!(!m.resume_where_started(None), "{session}");
            assert_eq!(m.cwd.as_deref(), Some(&*elsewhere.to_string_lossy()), "{session}");
        }
    }

    #[test]
    fn claude_names_a_project_folder_by_its_path() {
        assert_eq!(claude_project_folder(r"C:\Workspace"), "C--Workspace");
        assert_eq!(claude_project_folder(r"C:\Workspace\mirador-needsyou"), "C--Workspace-mirador-needsyou");
        assert_eq!(claude_project_folder(r"C:\My Projects\snake_case.d"), "C--My-Projects-snake-case-d");
        assert_eq!(claude_project_folder("/home/me/work"), "-home-me-work");
    }

    #[test]
    fn another_harness_replaces_the_claude_session() {
        use cmux_protocol::Harness;
        let mut m = PaneMeta {
            agent_session: Some("claude-fg:s1".into()),
            agent_config_dir: Some("/home/me/.claude-miro".into()),
            agent_role: Some("reviewer".into()),
            agent_model: Some("opus".into()),
            agent_effort: Some("high".into()),
            agent_status: Some(cmux_protocol::AgentStatus::Idle),
            ..Default::default()
        };
        assert!(m.observe_agent(Some(&running(Harness::OpenCode, "opencode")), true));
        assert_eq!(m.harness(), Some(Harness::OpenCode));
        // Nothing of the Claude agent is left to resume or show.
        assert_eq!(m.agent_session, None);
        assert_eq!(m.agent_config_dir, None);
        assert_eq!(m.agent_role, None);
        assert_eq!(m.agent_model, None);
        assert_eq!(m.agent_effort, None);
        assert_eq!(m.agent_status, None);
    }

    #[test]
    fn new_tab_inserts_after_active_and_activates() {
        let mut ws = Workspace::default();
        let first = ws.tabs[0].id.clone();
        let (second, _) = ws.new_tab();
        assert_eq!(ws.active_tab().id, second);
        ws.set_active_tab(&first);
        let (third, _) = ws.new_tab();
        assert_eq!(ws.tabs[1].id, third);
    }

    #[test]
    fn close_last_tab_recreates_one() {
        let mut ws = Workspace::default();
        let id = ws.tabs[0].id.clone();
        let killed = ws.close_tab(&id);
        assert_eq!(killed.len(), 1);
        assert_eq!(ws.tabs.len(), 1);
        assert_ne!(ws.tabs[0].id, id);
    }

    #[test]
    fn close_pane_collapses_and_refocuses() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let b = ws.split_pane(&a, SplitDir::Row).unwrap();
        assert_eq!(ws.focused_pane(), b);
        let killed = ws.close_pane(&b);
        assert_eq!(killed, vec![b]);
        assert_eq!(ws.focused_pane(), a);
    }

    #[test]
    fn close_last_pane_closes_tab() {
        let mut ws = Workspace::default();
        let (_, pane2) = ws.new_tab();
        assert_eq!(ws.tabs.len(), 2);
        let killed = ws.close_pane(&pane2);
        assert_eq!(killed, vec![pane2]);
        assert_eq!(ws.tabs.len(), 1);
    }

    #[test]
    fn a_zoomed_pane_shows_alone_until_the_tab_is_asked_for() {
        let mut ws = Workspace::default();
        let claude = ws.focused_pane();
        let server = ws.split_pane(&claude, SplitDir::Row).unwrap();
        let tab = ws.tabs[0].id.clone();
        let (_, other) = ws.new_tab();

        // Zooming activates the tab, focuses the pane, and shows it alone.
        assert!(ws.zoom_pane(&claude));
        assert_eq!(ws.active, 0);
        assert_eq!(ws.focused_pane(), claude);
        let zoomed = |ws: &Workspace| ws.snapshot(&HashMap::new()).tabs[0].zoomed_pane.clone();
        assert_eq!(zoomed(&ws), Some(claude.clone()));

        // Clicking the zoomed pane itself, or another tab, keeps it.
        assert!(ws.focus_pane(&claude));
        assert!(ws.focus_pane(&other));
        assert_eq!(zoomed(&ws), Some(claude.clone()));

        // Going to the tab shows all of it.
        ws.set_active_tab(&tab);
        assert_eq!(zoomed(&ws), None);

        // So does focusing another of its panes, splitting, or closing one.
        ws.zoom_pane(&claude);
        ws.focus_pane(&server);
        assert_eq!(zoomed(&ws), None);
        ws.zoom_pane(&claude);
        let third = ws.split_pane(&server, SplitDir::Column).unwrap();
        assert_eq!(zoomed(&ws), None);
        ws.zoom_pane(&claude);
        ws.close_pane(&third);
        assert_eq!(zoomed(&ws), None);
        ws.zoom_pane(&claude);
        assert!(ws.unzoom(&claude));
        assert_eq!(zoomed(&ws), None);
        assert!(!ws.unzoom(&claude), "nothing to let go of");
    }

    /// [a | [b over c]], the tab's id with it.
    fn three_panes() -> (Workspace, String, [String; 3]) {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let b = ws.split_pane(&a, SplitDir::Row).unwrap();
        let c = ws.split_pane(&b, SplitDir::Column).unwrap();
        let tab = ws.tabs[0].id.clone();
        (ws, tab, [a, b, c])
    }

    #[test]
    fn a_swapped_pane_keeps_the_focus_in_its_new_place() {
        let (mut ws, _, [a, b, c]) = three_panes();
        ws.focus_pane(&c);
        ws.zoom_pane(&c);
        assert!(ws.swap_pane(&c, Direction::Up));
        assert_eq!(layout::pane_ids(&ws.tabs[0].root), vec![a.clone(), c.clone(), b]);
        assert_eq!(ws.focused_pane(), c);
        assert_eq!(ws.tabs[0].zoomed, None, "the tab is shown whole again");
        assert_eq!(layout::neighbor(&ws.tabs[0].root, &c, Direction::Left), Some(a));
    }

    #[test]
    fn a_swap_with_no_neighbor_on_that_side_changes_nothing() {
        let (mut ws, _, [a, ..]) = three_panes();
        ws.zoom_pane(&a);
        let before = ws.tabs[0].root.clone();
        assert!(!ws.swap_pane(&a, Direction::Left));
        assert!(!ws.swap_pane("no-such-pane", Direction::Right));
        assert_eq!(ws.tabs[0].root, before);
        assert_eq!(ws.tabs[0].zoomed, Some(a), "a swap that did nothing keeps the zoom");
    }

    #[test]
    fn a_pane_moved_onto_another_swaps_with_it_and_takes_the_focus() {
        let (mut ws, _, [a, b, c]) = three_panes();
        ws.focus_pane(&b);
        ws.zoom_pane(&b);
        assert!(ws.move_pane(&a, &c, None));
        assert_eq!(layout::pane_ids(&ws.tabs[0].root), vec![c, b, a.clone()]);
        assert_eq!(ws.focused_pane(), a);
        assert_eq!(ws.tabs[0].zoomed, None);
    }

    #[test]
    fn a_pane_docked_beside_another_leaves_its_old_split() {
        let (mut ws, _, [a, b, c]) = three_panes();
        assert!(ws.move_pane(&c, &a, Some(Direction::Left)));
        let root = &ws.tabs[0].root;
        assert_eq!(layout::pane_ids(root), vec![c.clone(), a, b]);
        match root {
            Node::Split { dir, children, .. } => {
                assert_eq!(*dir, SplitDir::Row);
                assert_eq!(children.len(), 3, "b's column collapsed into the row");
            }
            _ => panic!("expected split"),
        }
        assert_eq!(ws.focused_pane(), c);
        assert_eq!(ws.tabs[0].cards.len(), 3, "every pane keeps its card");
    }

    #[test]
    fn a_move_across_tabs_onto_itself_or_to_no_change_does_nothing() {
        let (mut ws, _, [a, b, _]) = three_panes();
        let (_, other) = ws.new_tab();
        ws.focus_pane(&b);
        ws.zoom_pane(&b);
        let before = ws.tabs[0].root.clone();
        assert!(!ws.move_pane(&a, &other, None), "another tab");
        assert!(!ws.move_pane(&a, &other, Some(Direction::Left)), "another tab");
        assert!(!ws.move_pane(&a, &a, Some(Direction::Left)));
        assert!(!ws.move_pane(&a, "no-such-pane", None));
        assert!(!ws.move_pane("no-such-pane", &a, None));
        assert!(!ws.move_pane(&other, &other, None), "a lone pane");
        assert_eq!(ws.tabs[0].root, before);
        assert_eq!(ws.tabs[0].zoomed, Some(b), "a move that did nothing keeps the zoom");
    }

    #[test]
    fn a_moved_tab_keeps_the_active_one_and_a_move_in_place_is_none() {
        let mut ws = Workspace::default();
        let first = ws.tabs[0].id.clone();
        let (second, _) = ws.new_tab();
        assert!(ws.move_tab(&first, 9), "past the end goes last");
        assert_eq!(ws.tabs.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), vec![second.clone(), first.clone()]);
        assert_eq!(ws.tabs[ws.active].id, second);
        assert!(!ws.move_tab(&first, 1), "already there");
        assert!(!ws.move_tab(&first, 5), "already last");
        assert!(!ws.move_tab("no-such-tab", 0));
    }

    #[test]
    fn rotating_a_tab_moves_its_panes_and_keeps_the_focus() {
        let (mut ws, tab, [a, b, c]) = three_panes();
        ws.focus_pane(&a);
        ws.zoom_pane(&a);
        assert!(ws.rotate_panes(&tab, true));
        assert_eq!(layout::pane_ids(&ws.tabs[0].root), vec![c.clone(), a.clone(), b.clone()]);
        assert_eq!(ws.focused_pane(), a);
        assert_eq!(ws.tabs[0].zoomed, None);
        assert!(ws.rotate_panes(&tab, false));
        assert_eq!(layout::pane_ids(&ws.tabs[0].root), vec![a, b, c]);

        let (lone, _) = ws.new_tab();
        assert!(!ws.rotate_panes(&lone, true), "one pane has nowhere to go");
        assert!(!ws.rotate_panes("no-such-tab", true));
    }

    #[test]
    fn evening_a_tab_out_twice_changes_it_once() {
        let (mut ws, tab, [a, ..]) = three_panes();
        ws.set_split_ratios(&tab, &[], vec![0.8, 0.2]);
        ws.zoom_pane(&a);
        assert!(ws.equalize_panes(&tab));
        assert_eq!(ws.tabs[0].zoomed, None);
        assert!(!ws.equalize_panes(&tab), "already even");
    }

    #[test]
    fn a_layout_keeps_the_tabs_panes_their_order_and_its_focus() {
        let (mut ws, tab, [a, b, c]) = three_panes();
        ws.focus_pane(&b);
        ws.zoom_pane(&b);
        assert!(ws.apply_layout(&tab, Preset::SideBySide));
        let root = &ws.tabs[0].root;
        assert_eq!(layout::pane_ids(root), vec![a, b.clone(), c]);
        assert!(matches!(root, Node::Split { dir: SplitDir::Row, children, .. } if children.len() == 3));
        assert_eq!(ws.focused_pane(), b);
        assert_eq!(ws.tabs[0].zoomed, None);
        assert!(!ws.apply_layout(&tab, Preset::SideBySide), "already laid out so");
        assert!(!ws.apply_layout("no-such-tab", Preset::Grid));
    }

    #[test]
    fn a_tab_toggles_between_its_splits_and_its_wall() {
        let mut ws = Workspace::default();
        let claude = ws.focused_pane();
        let server = ws.split_pane(&claude, SplitDir::Row).unwrap();
        let (_, other) = ws.new_tab();
        let wall = |ws: &Workspace, i: usize| ws.snapshot(&HashMap::new()).tabs[i].wall;

        // Any pane of the tab toggles the whole tab, and no other.
        assert_eq!(ws.toggle_wall(&server), Some(true));
        assert!(wall(&ws, 0));
        assert!(!wall(&ws, 1));
        assert_eq!(ws.toggle_wall(&claude), Some(false));
        assert!(!wall(&ws, 0));
        assert_eq!(ws.toggle_wall(&other), Some(true));
        assert_eq!(ws.toggle_wall("nope"), None);

        // The wall shows every agent, so turning it on lets a zoom go...
        ws.zoom_pane(&claude);
        assert_eq!(ws.toggle_wall(&claude), Some(true));
        assert_eq!(ws.snapshot(&HashMap::new()).tabs[0].zoomed_pane, None);
        // ...and zooming one agent leaves the wall.
        assert!(ws.zoom_pane(&claude));
        assert!(!wall(&ws, 0));
    }

    #[test]
    fn the_wall_comes_back_on_the_side_last_shown() {
        let mut ws = Workspace::default();
        let claude = ws.focused_pane();
        let server = ws.split_pane(&claude, SplitDir::Row).unwrap();
        let side = |ws: &Workspace| ws.snapshot(&HashMap::new()).tabs[0].wall_view;
        assert_eq!(side(&ws), WallView::Agents);

        // Asked for one side, the wall comes on there, and lets a zoom go.
        ws.zoom_pane(&claude);
        assert!(ws.show_wall(&server, WallView::Tasks));
        let tab = &ws.snapshot(&HashMap::new()).tabs[0];
        assert!(tab.wall);
        assert_eq!(tab.wall_view, WallView::Tasks);
        assert_eq!(tab.zoomed_pane, None);
        assert!(!ws.show_wall("nope", WallView::Tasks));

        // Turned off and on again, it is still on that side.
        assert_eq!(ws.toggle_wall(&claude), Some(false));
        assert_eq!(side(&ws), WallView::Tasks);
        assert_eq!(ws.toggle_wall(&claude), Some(true));
        assert_eq!(side(&ws), WallView::Tasks);
        assert!(ws.show_wall(&claude, WallView::Agents));
        assert_eq!(side(&ws), WallView::Agents);
    }

    #[test]
    fn a_walls_layouts_are_its_tabs_own() {
        let mut ws = Workspace::default();
        let first = ws.focused_pane();
        ws.new_tab();
        let tab = |ws: &Workspace, i: usize| ws.snapshot(&HashMap::new()).tabs[i].clone();
        assert_eq!(tab(&ws, 0).wall_mode, WallMode::Focus);
        assert_eq!(tab(&ws, 0).task_layout, TaskLayout::Columns);

        // Set through one pane, only that pane's tab changes, and the wall
        // stays off.
        assert!(ws.set_wall_mode(&first, WallMode::Grid));
        assert!(ws.set_task_layout(&first, TaskLayout::Swimlanes));
        assert_eq!(tab(&ws, 0).wall_mode, WallMode::Grid);
        assert_eq!(tab(&ws, 0).task_layout, TaskLayout::Swimlanes);
        assert!(!tab(&ws, 0).wall);
        assert_eq!(tab(&ws, 1).wall_mode, WallMode::Focus);
        assert_eq!(tab(&ws, 1).task_layout, TaskLayout::Columns);

        assert!(!ws.set_wall_mode("nope", WallMode::Grid));
        assert!(!ws.set_task_layout("nope", TaskLayout::Swimlanes));
    }

    #[test]
    fn showing_the_wall_in_a_layout_turns_it_on_and_never_off() {
        let mut ws = Workspace::default();
        let pane = ws.focused_pane();
        // Off, on its Tasks side: shown, on the Agents side, in Grid.
        ws.show_wall(&pane, WallView::Tasks);
        ws.toggle_wall(&pane);
        assert!(ws.show_wall_in(&pane, WallMode::Grid));
        let tab = &ws.snapshot(&HashMap::new()).tabs[0];
        assert!(tab.wall);
        assert_eq!((tab.wall_view, tab.wall_mode), (WallView::Agents, WallMode::Grid));
        // Again, in Focus: still on.
        assert!(ws.show_wall_in(&pane, WallMode::Focus));
        let tab = &ws.snapshot(&HashMap::new()).tabs[0];
        assert!(tab.wall);
        assert_eq!(tab.wall_mode, WallMode::Focus);
        assert!(!ws.show_wall_in("nope", WallMode::Grid));
    }

    #[test]
    fn focus_pane_activates_owning_tab() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        ws.new_tab();
        assert_ne!(ws.focused_pane(), a);
        assert!(ws.focus_pane(&a));
        assert_eq!(ws.focused_pane(), a);
        assert_eq!(ws.active, 0);
    }

    #[test]
    fn conpty_image_path_titles_are_rejected() {
        // What ConPTY seeds every Windows console with.
        assert!(!is_meaningful_title(r"C:\Program Files\PowerShell\7\pwsh.exe"));
        assert!(!is_meaningful_title("C:\\Windows\\System32\\cmd.exe "));
        // What a program actually setting a title looks like.
        assert!(is_meaningful_title("vim: main.rs"));
        assert!(is_meaningful_title("yoan@box:~/src"));
    }

    #[test]
    fn an_adopted_pane_gets_a_tab_at_the_end_without_taking_focus() {
        let mut ws = Workspace::default();
        let (_, second) = ws.new_tab();
        let active = ws.active;
        ws.adopt_pane("orphan-1");
        assert_eq!(ws.active, active);
        assert_eq!(ws.focused_pane(), second);
        assert_eq!(ws.all_pane_ids().last().map(String::as_str), Some("orphan-1"));
    }

    /// Every pane of every tab has a card, and no frame covers another.
    fn assert_board_consistent(ws: &Workspace) {
        for t in &ws.tabs {
            let mut panes = layout::pane_ids(&t.root);
            let mut cards: Vec<String> = t.cards.keys().cloned().collect();
            panes.sort();
            cards.sort();
            assert_eq!(panes, cards, "tab {}", t.id);
        }
        let frames: Vec<BoardRect> = ws.tabs.iter().map(Tab::frame_rect).collect();
        for (i, a) in frames.iter().enumerate() {
            for b in &frames[i + 1..] {
                let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{a:?} covers {b:?}");
            }
        }
    }

    #[test]
    fn every_pane_has_a_card_however_panes_come_and_go() {
        let mut ws = Workspace::default();
        assert_board_consistent(&ws);
        let a = ws.focused_pane();
        let b = ws.split_pane(&a, SplitDir::Row).unwrap();
        ws.split_pane(&b, SplitDir::Column).unwrap();
        ws.new_tab();
        let first = ws.tabs[0].id.clone();
        ws.set_active_tab(&first);
        // Inserted in the tab order before the second tab, its frame still
        // goes right of every other.
        ws.new_tab();
        let panes = Workspace::fresh_pane_ids(2);
        let team = cmux_protocol::TeamRun { name: "t".into(), members: vec![], remote: None };
        ws.new_team_tab(crate::teams::layout(&panes, None), team, "t");
        ws.adopt_pane("orphan");
        assert_board_consistent(&ws);
        ws.close_pane(&b);
        assert!(!ws.tabs[0].cards.contains_key(&b));
        assert_board_consistent(&ws);
    }

    #[test]
    fn on_the_board_a_new_frame_goes_where_it_is_looked_at() {
        let mut ws = Workspace { view: View::Board, ..Default::default() };
        // Not drawn yet: where it would go in the tabs view.
        let (first, _) = ws.new_tab();
        let right = ws.tabs[0].frame_rect();
        assert_eq!(ws.tab_mut(&first).unwrap().frame.x, right.x + right.w + board::FRAME_GAP);
        // Looking at an empty stretch far below: there, centred.
        ws.viewport = Some((1000.0, 800.0));
        ws.camera = Camera { x: 0.0, y: 5000.0, zoom: 0.5 };
        let (id, _) = ws.new_tab();
        let frame = ws.tabs.iter().find(|t| t.id == id).unwrap().frame_rect();
        assert_eq!((frame.x + frame.w / 2.0, frame.y + frame.h / 2.0), (1000.0, 5800.0));
        assert_nothing_overlaps(&ws);
        // Again, same view: beside it, not on it.
        ws.new_tab();
        assert_nothing_overlaps(&ws);
    }

    #[test]
    fn a_new_frame_goes_right_of_the_rightmost() {
        let mut ws = Workspace::default();
        let first = ws.tabs[0].id.clone();
        ws.set_frame_position(&first, BoardPoint { x: 5000.0, y: 300.0 });
        let (second, _) = ws.new_tab();
        let tab = ws.tabs.iter().find(|t| t.id == second).unwrap();
        let right = ws.tabs[0].frame_rect();
        assert_eq!(tab.frame, BoardPoint { x: right.x + right.w + board::FRAME_GAP, y: 0.0 });
    }

    /// A pane split under an id chosen beforehand opens under that id.
    #[test]
    fn a_split_can_take_its_id_from_the_caller() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let id = Workspace::fresh_pane_ids(1).remove(0);
        assert_eq!(ws.split_pane_as(&a, SplitDir::Row, id.clone()), Some(id.clone()));
        assert!(layout::contains(&ws.tabs[0].root, &id));
        assert_eq!(ws.focused_pane(), id);
        assert!(ws.tabs[0].cards.contains_key(&id), "it has a card, as any split does");
    }

    /// A tab opened under a pane id chosen beforehand opens with that pane,
    /// and becomes the active one.
    #[test]
    fn a_new_tab_can_take_its_pane_id_from_the_caller() {
        let mut ws = Workspace::default();
        let id = Workspace::fresh_pane_ids(1).remove(0);
        let tab = ws.new_tab_with(id.clone());
        assert_eq!(ws.tabs[ws.active].id, tab);
        assert_eq!(layout::pane_ids(&ws.tabs[ws.active].root), vec![id.clone()]);
        assert_eq!(ws.focused_pane(), id);
    }

    #[test]
    fn a_split_adds_a_card_in_its_frame_and_moves_none() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        // Moved down and right: the frame has room above and left of it.
        let moved = BoardRect { x: 600.0, y: 400.0, w: 500.0, h: 250.0 };
        assert_eq!(ws.set_card_rect(&a, moved), Some(moved));
        let b = ws.split_pane(&a, SplitDir::Row).unwrap();
        let cards = &ws.tabs[0].cards;
        assert_eq!(cards[&a], moved, "the source stays where it was put");
        let inner = (board::FRAME_PADDING + board::CARD_GAP / 2.0, board::FRAME_HEADER + board::CARD_GAP / 2.0);
        assert_eq!(cards[&b], BoardRect { x: inner.0, y: inner.1, ..moved }, "the room it had");
        // The next one in what room is left, beside the last.
        let c = ws.split_pane(&a, SplitDir::Row).unwrap();
        assert_eq!(ws.tabs[0].cards[&c], BoardRect { x: inner.0 + moved.w + board::CARD_GAP, y: inner.1, ..moved });
        assert_nothing_overlaps(&ws);
        // And moving a card changes no split.
        let root = ws.tabs[0].root.clone();
        ws.set_card_rect(&b, BoardRect { x: 16.0, y: 36.0, w: 200.0, h: 200.0 });
        assert_eq!(ws.tabs[0].root, root);
        assert_eq!(ws.set_card_rect("gone", moved), None);
    }

    #[test]
    fn the_last_tab_closed_comes_back_where_its_frame_was() {
        let mut ws = Workspace::default();
        let id = ws.tabs[0].id.clone();
        ws.set_frame_position(&id, BoardPoint { x: 700.0, y: -40.0 });
        ws.close_tab(&id);
        assert_eq!(ws.tabs[0].frame, BoardPoint { x: 700.0, y: -40.0 });
        assert_board_consistent(&ws);
    }

    #[test]
    fn a_split_of_a_remote_pane_is_on_its_remote_in_its_directory() {
        let local = PaneMeta { cwd: Some("/home/me".into()), ..Default::default() };
        assert_eq!(local.split_remote(), None, "a local pane splits here");
        let shell = PaneMeta { remote_host: Some("box".into()), remote_dir: Some("~/work".into()), ..Default::default() };
        assert_eq!(shell.split_remote(), Some(("box".into(), Some("~/work".into()))));
        let agent = PaneMeta { remote_command: Some("'/m' attach p1".into()), ..shell.clone() };
        assert_eq!(agent.split_remote(), Some(("box".into(), Some("~/work".into()))), "a shell in the agent's directory");
        let home = PaneMeta { remote_host: Some("-p 2222 me@box".into()), ..Default::default() };
        assert_eq!(home.split_remote(), Some(("-p 2222 me@box".into(), None)), "the home there");
    }

    /// A remote shell's live directory: what it reported (OSC 7) wins, and
    /// is not asked for; without it the remote is asked about its pid, and
    /// with neither the split is where the pane was opened. An agent's pane
    /// is never asked about.
    #[test]
    fn a_split_of_a_remote_shell_follows_where_it_has_gone() {
        let opened = PaneMeta { remote_host: Some("box".into()), remote_dir: Some("~/work".into()), ..Default::default() };
        assert_eq!(opened.remote_shell_to_ask(), None, "no pid printed: nothing to ask");
        let with_pid = PaneMeta { remote_shell_pid: Some(42), ..opened.clone() };
        assert_eq!(with_pid.remote_shell_to_ask(), Some(("box".into(), 42)));
        assert_eq!(with_pid.split_remote(), Some(("box".into(), Some("~/work".into()))), "the asking is the split's");
        let reported = PaneMeta { remote_cwd: Some("/srv/app".into()), ..with_pid.clone() };
        assert_eq!(reported.remote_shell_to_ask(), None, "OSC 7 is free; asking is not");
        assert_eq!(reported.split_remote(), Some(("box".into(), Some("/srv/app".into()))));
        assert_eq!(reported.start_remote(), Some(("box".into(), "~/work".into())), "an agent starts where the pane was opened");
        let agent = PaneMeta { remote_command: Some("'/m' attach p1".into()), ..with_pid };
        assert_eq!(agent.remote_shell_to_ask(), None);
        assert_eq!(PaneMeta { remote_shell_pid: Some(42), ..Default::default() }.remote_shell_to_ask(), None, "a local pane");
        let mut ended = reported;
        ended.forget_remote_shell();
        assert_eq!((ended.remote_shell_to_ask(), ended.split_remote()), (None, Some(("box".into(), Some("~/work".into())))), "its shell gone: where it was opened");
    }

    /// OSC 7 from a local shell is the pane's cwd, and latches it; from a
    /// remote shell it is a path over there, kept apart from the cwd.
    #[test]
    fn a_remote_shells_osc7_is_not_the_panes_cwd() {
        let mut local = PaneMeta::default();
        assert!(local.observe_shell_cwd("/repo".into()));
        assert!(!local.observe_shell_cwd("/repo".into()), "unchanged");
        assert_eq!((local.cwd.as_deref(), local.cwd_from_shell, local.remote_cwd), (Some("/repo"), true, None));
        // Already there, by the poller's read: latching it is still a change
        // to what is saved, once.
        let mut polled = PaneMeta { cwd: Some("/repo".into()), ..Default::default() };
        assert!(polled.observe_shell_cwd("/repo".into()), "latched");
        assert!(polled.cwd_from_shell);
        assert!(!polled.observe_shell_cwd("/repo".into()), "unchanged");

        let mut remote = PaneMeta { cwd: Some("/Users/me".into()), remote_host: Some("box".into()), ..Default::default() };
        assert!(!remote.observe_shell_cwd("/srv/app".into()), "nothing saved changed");
        assert_eq!(remote.cwd.as_deref(), Some("/Users/me"));
        assert!(!remote.cwd_from_shell, "the poller still reads this computer's");
        assert_eq!(remote.remote_cwd.as_deref(), Some("/srv/app"));
    }

    /// The directory a Claude Code hook reports is an agent pane's own: it
    /// corrects a wrong one saved before, and the poller leaves it alone
    /// while the agent is there. The claim is the agent's, not the shell's:
    /// it goes with the agent, and a shell's own OSC 7 latch stays. On a
    /// remote it is a path over there. One empty or relative says nothing.
    #[test]
    fn the_directory_claude_reports_is_its_panes() {
        let work = std::env::temp_dir().join("work").to_string_lossy().into_owned();
        let home = std::env::temp_dir().join("home").to_string_lossy().into_owned();
        let mut agent = PaneMeta { cwd: Some(r"C:\WINDOWS".into()), ..Default::default() };
        for nothing in ["", "work", "./work"] {
            assert!(!agent.observe_agent_cwd(nothing), "{nothing:?}");
        }
        assert_eq!((agent.cwd.as_deref(), agent.cwd_reported()), (Some(r"C:\WINDOWS"), false));
        assert!(agent.observe_agent_cwd(&work));
        assert_eq!((agent.cwd.as_deref(), agent.cwd_from_agent, agent.cwd_from_shell), (Some(work.as_str()), true, false));
        assert!(!agent.observe_agent_cwd(&work), "unchanged");
        assert!(!agent.observe_cwd(Some(r"C:\WINDOWS".into()), true, None), "the poller leaves it alone");
        // The agent gone (/exit), a shell that reports nothing is followed
        // again: where it `cd`s, the OS says.
        agent.clear_agent();
        assert!(agent.observe_cwd(Some(home.clone()), true, None));
        assert_eq!(agent.cwd.as_deref(), Some(home.as_str()));

        // A shell that reports its own keeps its latch through an agent.
        let mut reporting = PaneMeta::default();
        reporting.observe_shell_cwd(home.clone());
        assert!(reporting.observe_agent_cwd(&work));
        reporting.clear_agent();
        assert!(!reporting.observe_cwd(Some(r"C:\WINDOWS".into()), true, None));
        assert!(reporting.cwd_from_shell);

        let local = std::env::temp_dir().to_string_lossy().into_owned();
        let mut remote = PaneMeta { cwd: Some(local.clone()), remote_host: Some("box".into()), ..Default::default() };
        assert!(!remote.observe_agent_cwd("/srv/app"), "nothing saved changed");
        assert_eq!((remote.cwd.as_deref(), remote.remote_cwd.as_deref()), (Some(local.as_str()), Some("/srv/app")));
        assert!(!remote.observe_agent_cwd("srv/other"));
        assert_eq!(remote.remote_cwd.as_deref(), Some("/srv/app"));
    }

    /// A directory Claude reports on a remote reaches a shell there: a
    /// split of its pane starts in it (`split_remote`, then the split's
    /// `remote_dir`, then `ssh::shell_in`). It is the agent's to report,
    /// so whatever it holds is one quoted word to `cd`, nothing expanded.
    /// One that is not absolute there — `-` for `$OLDPWD`, `~` for the
    /// home — never gets that far.
    #[test]
    fn a_directory_claude_reports_on_a_remote_reaches_its_shell_quoted() {
        let mut agent = PaneMeta {
            remote_host: Some("box".into()),
            remote_command: Some("claude".into()),
            remote_dir: Some("~/work".into()),
            ..Default::default()
        };
        agent.observe_agent_cwd("/srv/it's $(touch x)");
        let (host, dir) = agent.split_remote().unwrap();
        assert_eq!((host.as_str(), dir.as_deref()), ("box", Some("/srv/it's $(touch x)")));
        let start = crate::ssh::shell_in(&dir.unwrap());
        assert!(start.ends_with(r#"; cd '/srv/it'\''s $(touch x)'; exec "$SHELL" -l"#), "{start}");

        for not_absolute in ["-", "-rf", "~", "~/other"] {
            agent.observe_agent_cwd(not_absolute);
            assert_eq!(agent.split_remote().unwrap().1.as_deref(), Some("/srv/it's $(touch x)"), "{not_absolute}");
        }
    }

    #[test]
    fn an_agent_from_a_remote_pane_starts_in_its_directory_or_the_home() {
        assert_eq!(PaneMeta::default().start_remote(), None, "a local pane: no remote to offer");
        let shell = PaneMeta { remote_host: Some("box".into()), remote_dir: Some("~/work".into()), ..Default::default() };
        assert_eq!(shell.start_remote(), Some(("box".into(), "~/work".into())));
        let home = PaneMeta { remote_host: Some("box".into()), ..Default::default() };
        assert_eq!(home.start_remote(), Some(("box".into(), "~".into())), "the home with no directory");
    }

    /// A camera set from outside is the last word over a save the board
    /// sent before it heard of it; the board's next save, made after,
    /// counts again.
    #[test]
    fn a_board_save_from_before_an_outside_camera_is_dropped() {
        let mut ws = Workspace::default();
        let outside = Camera { x: -20000.0, y: -20000.0, zoom: 1.0 };
        let board = Camera { x: 2500.0, y: 42.0, zoom: 1.0 };
        assert!(ws.set_camera(board, None, Some(0)), "nothing set from outside yet");
        assert!(ws.set_camera(outside, Some((1000.0, 800.0)), None));
        assert_eq!((ws.camera_sets, ws.viewport), (1, Some((1000.0, 800.0))));
        assert!(!ws.set_camera(board, Some((1.0, 1.0)), Some(0)), "sent before the board knew");
        assert_eq!((ws.camera, ws.viewport), (outside, Some((1000.0, 800.0))), "untouched");
        assert!(ws.set_camera(board, None, Some(1)));
        assert_eq!(ws.camera, board);
        assert_eq!(ws.snapshot(&HashMap::new()).camera_sets, 1);
    }

    #[test]
    fn the_snapshot_carries_the_board() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let b = ws.split_pane(&a, SplitDir::Column).unwrap();
        assert!(ws.set_view(View::Board));
        assert!(!ws.set_view(View::Board), "already the board");
        ws.camera = Camera { x: -20.0, y: 10.0, zoom: 0.5 };
        let snap = ws.snapshot(&HashMap::new());
        assert_eq!(snap.view, View::Board);
        assert_eq!(snap.camera, ws.camera);
        let tab = &snap.tabs[0];
        let ids: Vec<&str> = tab.cards.iter().map(|c| c.pane_id.as_str()).collect();
        assert_eq!(ids, vec![a.as_str(), b.as_str()], "in the tab's pane order");
        assert_eq!(tab.frame, ws.tabs[0].frame_rect());
    }

    #[test]
    fn a_card_or_frame_dropped_on_a_taken_place_stays_put() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let b = ws.split_pane(&a, SplitDir::Row).unwrap();
        ws.new_tab();
        let was = ws.tabs[0].cards[&b];
        // Onto its neighbour: refused, and the answer says where it is.
        let onto_a = BoardRect { x: 100.0, ..was };
        assert_eq!(ws.set_card_rect(&b, onto_a), Some(was));
        // Free, below: moved.
        let below = BoardRect { y: 1000.0, ..was };
        assert_eq!(ws.set_card_rect(&b, below), Some(below));
        // A frame onto another frame: refused; clear of it: moved.
        let first = ws.tabs[0].id.clone();
        let at = ws.tabs[0].frame;
        assert_eq!(ws.set_frame_position(&first, BoardPoint { x: 2000.0, y: 100.0 }), Some(at));
        assert_eq!(ws.set_frame_position(&first, BoardPoint { x: 0.0, y: 3000.0 }), Some(BoardPoint { x: 0.0, y: 3000.0 }));
        assert_eq!(ws.set_frame_position("gone", at), None);
    }

    #[test]
    fn arranging_moves_frames_with_their_cards() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        ws.split_pane(&a, SplitDir::Row).unwrap();
        ws.new_tab();
        ws.new_tab();
        let ids: Vec<String> = ws.tabs.iter().map(|t| t.id.clone()).collect();
        // Strewn about, one far off. The first moves last, once the others
        // are out of its way.
        ws.set_frame_position(&ids[1], BoardPoint { x: 9000.0, y: 7000.0 });
        ws.set_frame_position(&ids[2], BoardPoint { x: 4000.0, y: -400.0 });
        ws.set_frame_position(&ids[0], BoardPoint { x: 300.0, y: 200.0 });
        assert_eq!(ws.tabs[0].frame, BoardPoint { x: 300.0, y: 200.0 });
        let cards = ws.tabs[0].cards.clone();
        ws.arrange_frames(1600.0, 1000.0);
        assert_eq!(ws.tabs[0].frame, BoardPoint { x: 300.0, y: -400.0 }, "from the frames' top-left");
        assert_eq!(ws.tabs[0].cards, cards, "cards stay put in their frame");
        assert_nothing_overlaps(&ws);
        let far = ws.tabs.iter().map(|t| t.frame.x.max(t.frame.y)).fold(f64::MIN, f64::max);
        assert!(far < 4000.0, "packed: {far}");
    }

    /// No two frames overlap, and no two cards anywhere on the board.
    fn assert_nothing_overlaps(ws: &Workspace) {
        let apart = |a: &BoardRect, b: &BoardRect| {
            a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
        };
        let frames: Vec<BoardRect> = ws.tabs.iter().map(Tab::frame_rect).collect();
        let cards: Vec<BoardRect> = ws
            .tabs
            .iter()
            .flat_map(|t| t.cards.values().map(move |c| BoardRect { x: t.frame.x + c.x, y: t.frame.y + c.y, ..*c }))
            .collect();
        for rects in [frames, cards] {
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    assert!(apart(a, b), "{a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_split_growing_its_frame_pushes_the_next_frame_clear() {
        let mut ws = Workspace::default();
        let a = ws.focused_pane();
        let (_, other) = ws.new_tab();
        // The split's card goes right of `a`, where the second frame was:
        // that frame moves on, and its card can't be stacked on.
        ws.split_pane(&a, SplitDir::Row);
        assert_nothing_overlaps(&ws);
        // Neither by a card of the first tab moved or resized onto it.
        let theirs = ws.tabs[1].frame.x + ws.tabs[1].cards[&other].x;
        let onto = BoardRect { x: theirs, y: 42.0, w: 400.0, h: 300.0 };
        ws.set_card_rect(&a, onto);
        assert_nothing_overlaps(&ws);
    }

    /// A tiny deterministic generator: no `rand` dependency for one test.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % n
        }
    }

    #[test]
    fn nothing_on_the_board_ever_overlaps() {
        let mut rng = Lcg(7);
        let mut ws = Workspace::default();
        for _ in 0..400 {
            let panes = ws.all_pane_ids();
            let pane = panes[rng.next(panes.len())].clone();
            let tab = ws.tabs[rng.next(ws.tabs.len())].id.clone();
            let n = |rng: &mut Lcg, max: usize| rng.next(max) as f64;
            match rng.next(7) {
                0 => {
                    ws.new_tab();
                }
                1 => {
                    ws.split_pane(&pane, SplitDir::Row);
                }
                2 => {
                    ws.split_pane(&pane, SplitDir::Column);
                }
                3 => {
                    ws.close_pane(&pane);
                }
                4 => {
                    let rect = board::card(n(&mut rng, 3000), n(&mut rng, 2000), 160.0 + n(&mut rng, 1500), 100.0 + n(&mut rng, 1000)).unwrap();
                    ws.set_card_rect(&pane, rect);
                }
                5 => {
                    ws.set_frame_position(&tab, BoardPoint { x: n(&mut rng, 20000), y: n(&mut rng, 8000) });
                }
                _ => {
                    ws.adopt_pane(&format!("held-{}", rng.next(1_000_000)));
                }
            }
            assert_nothing_overlaps(&ws);
        }
    }

    #[test]
    fn a_card_says_what_its_pane_is() {
        assert_eq!(pane_title(None), "shell");
        let meta = |m: PaneMeta| pane_title(Some(&m));
        assert_eq!(meta(PaneMeta { cwd: Some("/tmp/project".into()), ..Default::default() }), "project");
        assert_eq!(
            meta(PaneMeta { cwd: Some("/tmp/project".into()), title: Some("vim: main.rs".into()), ..Default::default() }),
            "vim: main.rs"
        );
        assert_eq!(meta(PaneMeta { title: Some(r"C:\pwsh.exe".into()), ..Default::default() }), "shell");
        assert_eq!(meta(PaneMeta { diff_repo: Some("/src/mirador".into()), ..Default::default() }), "Diff · mirador");
        assert_eq!(meta(PaneMeta { browser_url: Some("https://example.com/".into()), ..Default::default() }), "https://example.com/");
    }

    #[test]
    fn a_tab_with_no_cwd_says_what_its_pane_is() {
        let ws = Workspace::default();
        let pane = ws.focused_pane();
        let title = |m: PaneMeta| ws.active_tab().resolved_title(&HashMap::from([(pane.clone(), m)]));
        assert_eq!(title(PaneMeta { settings: true, ..Default::default() }), "Settings");
        assert_eq!(title(PaneMeta { usage: true, ..Default::default() }), "Usage");
        assert_eq!(title(PaneMeta { gpu: true, ..Default::default() }), "GPU");
        assert_eq!(title(PaneMeta { computers: true, ..Default::default() }), "Computers");
        assert_eq!(title(PaneMeta { browser_url: Some("https://example.com/".into()), ..Default::default() }), "https://example.com/");
        assert_eq!(title(PaneMeta::default()), "shell");
        assert_eq!(ws.active_tab().resolved_title(&HashMap::new()), "shell");
        // A cwd still names the tab, as before.
        assert_eq!(title(PaneMeta { settings: true, cwd: Some("/tmp/project".into()), ..Default::default() }), "project");
    }

    #[test]
    fn snapshot_titles_derive_from_cwd() {
        let ws = Workspace::default();
        let pane = ws.focused_pane();
        let mut meta = HashMap::new();
        meta.insert(
            pane,
            PaneMeta {
                cwd: Some("/tmp/project".to_string()),
                ..Default::default()
            },
        );
        let snap = ws.snapshot(&meta);
        assert_eq!(snap.tabs[0].title, "project");
    }
}
