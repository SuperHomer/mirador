//! `mira` CLI — drives the running app over its automation socket.
//! `notify` also works without the socket (prints an OSC 777 escape, so it
//! reaches Mirador through any nesting, including SSH).

use std::io::Write;

use clap::{CommandFactory, Parser, Subcommand};
use cmux_protocol::{Direction, Preset, Request, ResponseEnvelope, SplitDir, View};

#[derive(Parser)]
#[command(name = "mira", version, about = "Automation client for the Mirador terminal")]
struct Cli {
    /// Print raw JSON responses.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List tabs and panes (workspace snapshot).
    ListTabs,
    /// Open a new tab, optionally running a command in it.
    NewTab {
        #[arg(short, long)]
        command: Option<String>,
    },
    /// Split a pane (the focused one unless --pane is given).
    ///
    /// The new shell opens where the pane it splits is: a split of a local
    /// pane in its current directory, a split of an SSH pane on the same
    /// remote, in the directory its shell is in now when the app can know
    /// it, else the one the pane was opened in, else the home there.
    Split {
        /// row or column: which way the pane is split, the new one beside
        /// it or below it.
        #[arg(long, default_value = "row")]
        dir: String,
        #[arg(long)]
        pane: Option<String>,
        /// Run this instead of a shell. It runs here, on this computer,
        /// even when split from an SSH pane.
        #[arg(short, long)]
        command: Option<String>,
    },
    /// Close a pane.
    ClosePane { pane: String },
    /// Close a tab and every pane in it.
    CloseTab { tab: String },
    /// Focus a pane (activates its tab).
    Focus { pane: String },
    /// Show a pane alone, filling its tab (activates it); again, or with
    /// --off, shows the whole tab. PANE defaults to the focused pane.
    Zoom {
        pane: Option<String>,
        #[arg(long)]
        off: bool,
    },
    /// Swap a pane with its neighbor on one side; the focus goes with it.
    /// PANE defaults to the focused pane.
    Swap {
        pane: Option<String>,
        /// left, right, up or down.
        #[arg(long)]
        dir: String,
    },
    /// Move a pane onto another of its tab: with --side, beside it on that
    /// side; without, the two trade places. The focus goes with it. PANE
    /// defaults to the focused pane.
    MovePane {
        pane: Option<String>,
        /// The pane it moves onto.
        #[arg(long)]
        onto: String,
        /// left, right, up or down.
        #[arg(long)]
        side: Option<String>,
    },
    /// Move a tab to place N in the tab bar, 1 being the first, as the
    /// tab shortcuts count; past the last, it goes last.
    MoveTab {
        /// The tab; else the one this runs in, else the active one.
        #[arg(long)]
        tab: Option<String>,
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        to: u64,
    },
    /// Move every pane of a tab one place along, the last one first; with
    /// --back, the other way.
    Rotate {
        #[arg(long)]
        back: bool,
        /// The tab; else the one this runs in, else the active one.
        #[arg(long)]
        tab: Option<String>,
    },
    /// Give every pane of a tab an equal share of its split.
    Equalize {
        /// The tab; else the one this runs in, else the active one.
        #[arg(long)]
        tab: Option<String>,
    },
    /// Lay a tab's panes out afresh, in their order: side-by-side, stacked,
    /// grid, or main-stack (the first pane large, the rest stacked beside).
    Layout {
        preset: String,
        /// The tab; else the one this runs in, else the active one.
        #[arg(long)]
        tab: Option<String>,
    },
    /// Show the workspace as `tabs` or as the `board`; without either,
    /// print which one is shown.
    View { view: Option<String> },
    /// Type input into a pane's shell.
    SendInput {
        /// Text to send (use --enter to append a newline).
        data: String,
        #[arg(long)]
        pane: Option<String>,
        /// Append a newline (press Enter).
        #[arg(long)]
        enter: bool,
    },
    /// Type files' paths into a pane, as dropping them on it does; into an
    /// SSH pane, the paths of copies sent to its remote first.
    SendFile {
        #[arg(required = true)]
        files: Vec<String>,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Read a pane's screen contents as plain text.
    ReadScreen {
        #[arg(long)]
        pane: Option<String>,
        /// Trailing buffer lines to read (default: visible screen).
        #[arg(long)]
        lines: Option<u32>,
    },
    /// Run a command in a visible command pane (split of the focused pane,
    /// or a new tab with --tab). Humans watch the same execution the agent
    /// reads; Ctrl-C in the pane interrupts it for both.
    Run {
        /// Open the command in a new tab instead of a split.
        #[arg(long)]
        tab: bool,
        /// Block until the command exits: prints its clean output and
        /// exits with the command's exit code.
        #[arg(long)]
        wait: bool,
        /// With --wait: don't reprint the output (you're watching the
        /// pane); still adopts the exit code.
        #[arg(short, long)]
        quiet: bool,
        /// Seconds to wait before giving up (default 600).
        #[arg(long)]
        timeout: Option<u64>,
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
    /// Command-pane run history (what ran, when, exit codes).
    Runs,
    /// Each harness's account: plan or API key, its limits, and the tokens
    /// it used in the last 5 hours and 7 days. Read from local files only.
    /// With --tab or --split, shows the usage pane instead of printing.
    Usage {
        /// Open the usage pane in a new tab.
        #[arg(long, conflicts_with = "split")]
        tab: bool,
        /// Open the usage pane as a split of this pane.
        #[arg(long)]
        split: bool,
    },
    /// This computer's GPUs: how busy each is, its memory and temperature,
    /// and the processes holding it. From nvidia-smi, else ioreg on a Mac.
    /// With --tab or --split, shows the GPU pane instead of printing.
    Gpu {
        /// Open the GPU pane in a new tab.
        #[arg(long, conflicts_with = "split")]
        tab: bool,
        /// Open the GPU pane as a split of this pane.
        #[arg(long)]
        split: bool,
    },
    /// Drive the built-in browser pane (agents verify web changes here).
    Browser {
        #[command(subcommand)]
        action: BrowserAction,
    },
    /// Open a diff pane: a reviewable view of what changed, with a file
    /// tree — the repository comes from the pane you run it in.
    Diff {
        /// A commit ("0e47a2c"), a range ("main...HEAD"), or nothing for
        /// the uncommitted changes.
        spec: Option<String>,
        /// Diff the index against HEAD instead of the working tree.
        #[arg(long)]
        staged: bool,
        /// Open in a new tab instead of a split.
        #[arg(long)]
        tab: bool,
        /// Review another checkout of this repository, by branch name
        /// ("feature/login") or path. Defaults to the calling pane's.
        #[arg(long, value_name = "BRANCH|PATH")]
        worktree: Option<String>,
        /// Show only this file's changes. A deleted file has them too, so
        /// it need not exist.
        #[arg(long, value_name = "FILE")]
        path: Option<String>,
        /// List this repository's worktrees instead of opening a pane.
        #[arg(long, conflicts_with_all = ["spec", "staged", "tab", "worktree", "path"])]
        list_worktrees: bool,
    },
    /// Open the commit graph for this pane's repository.
    Graph {
        /// Open in a new tab instead of a split.
        #[arg(long)]
        tab: bool,
    },
    /// Open a markdown file in a pane that follows it as it changes.
    Md {
        /// The file; a relative path is taken from this directory.
        file: String,
        /// Open in a new tab instead of a split: the file's pane, if one is
        /// open, else a new tab.
        #[arg(long)]
        tab: bool,
    },
    /// Open a file tree of this pane's repository, with git's status on
    /// each file: of its directory outside one.
    Tree {
        /// Another directory to show instead (its repository's root, if in
        /// one); a relative path is taken from this directory.
        dir: Option<String>,
        /// Open in a new tab instead of a split: the tree's pane, if one is
        /// open on that root, else a new tab.
        #[arg(long)]
        tab: bool,
    },
    /// Show the settings pane, mirador.json's settings, or open it: where
    /// `editorOpensIn` says, or as --tab or --split say.
    Settings {
        /// Open in a new tab.
        #[arg(long, conflicts_with = "split")]
        tab: bool,
        /// Open as a split of this pane.
        #[arg(long)]
        split: bool,
    },
    /// Agents: start Claude Code, Codex, Pi, OpenCode or Antigravity, with a role or
    /// plain; list and watch every agent, Gemini CLI and the rest included.
    Agent {
        #[command(subcommand)]
        action: AgentAction,
    },
    /// Teams: roles started together in a tab of their own, each told who
    /// its teammates are, and kept track of — list them, add a member,
    /// restart the ones that exited.
    Team {
        #[command(subcommand)]
        action: TeamAction,
    },
    /// Tasks: what agents were given and where each stands, as a board.
    Task {
        #[command(subcommand)]
        action: TaskAction,
    },
    /// What agents finished while you were away, and what waits on you,
    /// tab by tab.
    Recap {
        /// How far back to look, in hours.
        #[arg(long)]
        hours: Option<u64>,
    },
    /// What to do next: agents waiting on you, turns that failed,
    /// follow-ups agents left, cards to send.
    Next {
        /// How far back a failed turn counts, in hours.
        #[arg(long)]
        hours: Option<u64>,
    },
    /// Telegram: talk to an agent from your phone, through a bot of
    /// your own, and hear when its turn ends or it asks permission.
    Telegram {
        #[command(subcommand)]
        action: TelegramAction,
    },
    /// Remote workspaces over SSH.
    Ssh {
        #[command(subcommand)]
        action: SshAction,
    },
    /// Computers agents can work on over SSH, saved in mirador.json.
    Computer {
        #[command(subcommand)]
        action: ComputerAction,
    },
    /// Team shops: git repositories of teams, saved in mirador.json.
    Shop {
        #[command(subcommand)]
        action: ShopAction,
    },
    /// Send a notification (prints OSC 777; works from inside any pane,
    /// even over SSH). Use --socket to target the app directly instead.
    Notify {
        #[arg(short, long)]
        title: Option<String>,
        #[arg(long)]
        socket: bool,
        #[arg(trailing_var_arg = true, required = true)]
        body: Vec<String>,
    },
    /// Claude Code hook handler (wired up by `mira hooks setup`); reads
    /// the hook payload from stdin.
    #[command(hide = true)]
    ClaudeHook { event: String },
    /// A hook handler for Codex, Pi, OpenCode and Antigravity (wired up by
    /// `mira hooks setup`): reports an event, in `claude-hook`'s words
    /// (`session-start`, `prompt-submit`, `stop`, `notification`).
    #[command(hide = true)]
    AgentHook {
        /// `codex`, `pi`, `opencode` or `agy`.
        agent: String,
        event: String,
        /// Its session (a Codex's thread), when the harness says.
        #[arg(long)]
        session: Option<String>,
        /// The model it runs on, when the harness says.
        #[arg(long)]
        model: Option<String>,
        /// The size of its context, in tokens, when the harness says.
        #[arg(long)]
        context_tokens: Option<u64>,
        /// How large its context can grow, when the harness says.
        #[arg(long)]
        context_window: Option<u64>,
    },
    /// Antigravity hook handler (wired up by `mira hooks setup`): reads
    /// agy's hook payload from stdin, reports it as `agent-hook` does, and
    /// always answers `{}`, the empty result agy requires.
    #[command(hide = true)]
    AgyHook,
    /// Codex notify handler (given to every Codex Mirador starts): reports
    /// the turn's end for the pane, its thread with it, after starting the
    /// user's own notify, given after `--`, with the same JSON.
    #[command(hide = true)]
    CodexNotify {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Claude Code status line wrapper: keeps the plan's limits Claude Code
    /// pipes to its status line, then runs the user's own status line
    /// command, if any, on the same input.
    #[command(hide = true)]
    ClaudeStatusline {
        /// The status line command to run after, with the same stdin.
        #[arg(long)]
        run: Option<String>,
    },
    /// Install or remove the Claude Code integration: the hooks that light
    /// up Mirador tabs, the `/mira-diff` slash command, a `mira` skill that
    /// teaches Claude this CLI, and a wrapper in front of your status line
    /// that keeps your plan's limits, your own status line still shown.
    /// And for each of Codex, Pi, OpenCode and Antigravity that is
    /// installed, what lights its tab when a turn ends: Codex, a notify in
    /// ~/.codex/config.toml (your own still runs); Pi, an extension at
    /// ~/.pi/agent/extensions/mira.ts; OpenCode, a plugin in
    /// ~/.config/opencode/plugins/mira/; Antigravity, a hook named `mira`
    /// in ~/.gemini/config/hooks.json. `remove` puts each back.
    Hooks {
        /// "setup" or "remove"
        action: String,
    },
    /// Quit Mirador. With `persistSessions` on, terminals keep running for
    /// the next launch unless --end-sessions ends them first.
    Quit {
        #[arg(long)]
        end_sessions: bool,
    },
    /// Put `mira` on your PATH: a symlink in ~/.local/bin on macOS and
    /// Linux; on Windows, the install directory joins your user PATH.
    Install,
    /// Print a shell completion script: zsh, bash, fish, powershell or elvish.
    Completions { shell: clap_complete::Shell },
    /// Session holder: owns one pane's terminal so it outlives the app.
    /// Started by Mirador, not by hand — see docs/design/session-persistence.md.
    #[command(name = "__hold", hide = true)]
    Hold {
        #[arg(long)]
        pane: String,
        #[arg(long)]
        socket: std::path::PathBuf,
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long, default_value_t = 80)]
        cols: u16,
        #[arg(long, default_value_t = 24)]
        rows: u16,
        /// Run this command line instead of an interactive shell.
        #[arg(long, conflicts_with = "ssh")]
        command: Option<String>,
        /// Run `ssh -tt <HOST>` instead of an interactive shell.
        #[arg(long)]
        ssh: Option<String>,
        /// With --ssh: run this command line on the host, not a login shell
        /// there.
        #[arg(long, requires = "ssh")]
        ssh_command: Option<String>,
    },
    /// Start a holder for a pane, detached, and return once it answers:
    /// what Mirador runs on a remote, so an agent there outlives the ssh
    /// connection that started it.
    #[command(name = "__hold-start", hide = true)]
    HoldStart {
        #[arg(long)]
        pane: String,
        #[arg(long)]
        command: String,
    },
    /// End a pane's holder and what it runs, waiting for it to go: what
    /// Mirador runs on a remote when an agent's pane there is closed.
    #[command(name = "__hold-end", hide = true)]
    HoldEnd {
        #[arg(long)]
        pane: String,
    },
    /// Attach this terminal to a pane's held session on this computer;
    /// closing the terminal leaves the session running.
    Attach { pane: String },
}

#[derive(Subcommand)]
enum TeamAction {
    /// Start a team (`.mirador/teams/<team>.md`, or yours) in a tab of its
    /// own. TASK goes to its lead as its first message.
    #[command(group(clap::ArgGroup::new("remote").args(["host", "on"])))]
    Start {
        team: String,
        /// The title of the task's card, instead of its first line.
        #[arg(long)]
        title: Option<String>,
        /// Run every member on a computer you reach by ssh (an alias from
        /// ~/.ssh/config, or a destination); the team and its roles are
        /// still this computer's.
        #[arg(long, requires = "dir")]
        host: Option<String>,
        /// With --host: the directory there the team works in. With --on:
        /// a directory there other than the computer's own.
        #[arg(long, requires = "remote")]
        dir: Option<String>,
        /// Run every member on a saved computer (`mira computer add`, or
        /// the Computers pane): its host, instead of --host, and its
        /// directory unless --dir gives another.
        #[arg(long, conflicts_with = "host")]
        on: Option<String>,
        /// Start the team in this folder instead of this pane's directory:
        /// the team is the one it sees, and every member works there.
        #[arg(long, conflicts_with_all = ["host", "dir", "on"])]
        cwd: Option<String>,
        /// When the team brings skills its roles use: `add` sets them up
        /// in the project's .claude/skills/ (replacing files of theirs
        /// that differ), `skip` starts without them, and a member whose role
        /// names a skill you have nowhere else won't start. Asked, with what
        /// each would change, when needed and not given; an add is
        /// remembered, a skip once each skill is in the project or your
        /// own skills.
        #[arg(long, value_parser = ["add", "skip"])]
        skills: Option<String>,
        #[arg(trailing_var_arg = true)]
        task: Vec<String>,
    },
    /// Running teams and where each member is: running, exited, or closed.
    /// With --defined, the teams this directory can start instead.
    List {
        #[arg(long)]
        defined: bool,
    },
    /// Add a member to this tab's team, beside this pane. TASK is its
    /// first message.
    Add {
        role: String,
        /// What to call it; the role's name, numbered if taken, otherwise.
        #[arg(long)]
        name: Option<String>,
        /// The title of the task's card, instead of its first line.
        #[arg(long)]
        title: Option<String>,
        #[arg(trailing_var_arg = true)]
        task: Vec<String>,
    },
    /// Start again this tab's members whose agent exited or whose pane was
    /// closed — the ones named, or all of them. A member's shell must be
    /// idle: a command is typed into it. With --resume, the running ones
    /// too, each back in its conversation: how a team picks up an updated
    /// Claude Code. An edited role's model and limits apply at once; its
    /// prompt, for Claude Code and Codex, once the conversation is compacted.
    Restart {
        members: Vec<String>,
        /// End the running members and start each again in its pane, on
        /// its conversation. One at work, or waiting on a person, is left
        /// alone.
        #[arg(long)]
        resume: bool,
        /// With --resume: those too, cutting a turn short and dropping a
        /// prompt or a draft.
        #[arg(long, requires = "resume")]
        force: bool,
    },
    /// Start every running member of this tab's team on a new
    /// conversation, as `agent clear` does one — the lead last, so a lead
    /// running this is cleared once its turn ends.
    Clear {
        /// Answer a prompt a member is waiting on anyway.
        #[arg(long)]
        force: bool,
    },
    /// Save this tab's team — each member's conversation — as NAME (the
    /// team's name by default), to resume after the computer was turned
    /// off. Nothing is saved unless every member can be.
    Save { name: Option<String> },
    /// Open a team save in a tab of its own, each member back in its
    /// conversation.
    Resume { name: String },
    /// Every save, team's and agent's, newest first.
    Saves,
    /// What a team this directory sees tells its members, in estimated
    /// tokens, and the least that costs each turn: a lower bound, with
    /// what it leaves out.
    Cost { team: String },
    /// Write a team this directory sees, with the roles and ways of
    /// working it needs, to one file to hand to someone else. What ships
    /// with Mirador is named, not copied.
    Export {
        team: String,
        /// Where to write it; ./<TEAM>.mirador-team.json otherwise, which
        /// must not exist yet.
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Install a team from a shop: SHOP/TEAM for a listed shop, or a git
    /// URL and TEAM for one not added. First what it would write and what
    /// each of its roles may use, as `team import` shows; with --yes, the
    /// files, and a pin of the commit beside the team file.
    Install {
        from: String,
        team: Option<String>,
        /// Into this repository's .mirador instead, shared through git. A
        /// repository's role cannot allow tools or pick a Codex profile.
        #[arg(long)]
        repo: bool,
        /// Install every file as <PREFIX>-<name>, beside files of the
        /// same names.
        #[arg(long)]
        rename: Option<String>,
        /// Write the files.
        #[arg(long)]
        yes: bool,
    },
    /// What a shop's team is, before you install it: SHOP/TEAM, or a git
    /// URL and TEAM, as for install. First what each member may do (the
    /// commands it runs without asking, its MCP servers, plugins and
    /// skills), then its members, what its prompts cost, how it works,
    /// its README and what install would write.
    Show { from: String, team: Option<String> },
    /// The teams of a shop, or of every shop (`mira shop list`), each
    /// fetched now: per team its version, license, description and
    /// members.
    Browse { shop: Option<String> },
    /// Publish a team this directory sees into SHOP_DIR, your clone of a
    /// fork of a shop: its files written as `shop check` wants them, on a
    /// branch publish/<TEAM>-<VERSION>, committed. Then the branch is
    /// pushed and a pull request opened (gh on GitHub, glab on GitLab).
    Publish {
        team: String,
        shop_dir: std::path::PathBuf,
        /// What an update raises of the team's version.
        #[arg(long, default_value = "patch", value_parser = ["major", "minor", "patch"])]
        bump: String,
        /// What the team is for, as the shop lists it: needed the first time.
        #[arg(long)]
        description: Option<String>,
        /// Commit only: print the push to run.
        #[arg(long)]
        no_push: bool,
    },
    /// Install a team from a file `team export` wrote, into your config
    /// directory: first what it would write, and what each of its roles
    /// may use; with --yes, the files. Nothing already there is
    /// overwritten.
    Import {
        file: String,
        /// Into this repository's .mirador instead, shared through git. A
        /// repository's role cannot allow tools or pick a Codex profile.
        #[arg(long)]
        repo: bool,
        /// Install every file as <PREFIX>-<name>, beside files of the
        /// same names.
        #[arg(long)]
        rename: Option<String>,
        /// Write the files.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum TaskAction {
    /// The board of this tab — its team's, in a team's tab — by column:
    /// each card's agent, age and title. Every tab's with --all.
    List {
        #[arg(long)]
        all: bool,
    },
    /// Write a card in To do, and print its id: on this tab's board, or with
    /// --to on the board of that agent's tab. It moves only when moved:
    /// `task move`, `task done`.
    Add {
        // Not trailing_var_arg: `--to` after the title is an option, not
        // more title.
        #[arg(required = true)]
        title: Vec<String>,
        /// The agent it is for: a teammate's name in this tab, or
        /// `<team>/<name>` in another tab's team, as `agent send` takes it.
        #[arg(long)]
        to: Option<String>,
        /// More about it than the title says.
        #[arg(long)]
        description: Option<String>,
    },
    /// Put a card written with `task add` in a column: todo, doing,
    /// needs-you or done. ID may be the start of one card's id. A card
    /// Mirador made follows its agent and is not moved by hand.
    Move { id: String, column: String },
    /// Put a card written with `task add` in Done.
    Done { id: String },
}

#[derive(Subcommand)]
enum TelegramAction {
    /// Bridge your bot (from @BotFather) to an agent: a name in this tab,
    /// `<team>/<name>`, or a pane id. The token is read from
    /// MIRA_TELEGRAM_TOKEN, else from stdin — never as an argument. Prints
    /// the code to send the bot, in a private chat, to pair with it.
    Connect {
        agent: String,
        /// Refused: a token given here would be in `ps` and your history.
        #[arg(hide = true)]
        extra: Vec<String>,
    },
    /// End an agent's Telegram bridge.
    Disconnect { agent: String },
    /// Every Telegram bridge: its agent, its pane, and whether a chat has
    /// paired with it yet.
    Status,
}

#[derive(Subcommand)]
enum AgentAction {
    /// Start an agent in a pane beside this one: Claude Code, or a role's
    /// harness, model and prompt (its own, then its way of working's).
    /// TASK becomes its first message.
    #[command(group(clap::ArgGroup::new("remote").args(["host", "on"])))]
    New {
        /// A role this directory sees (`mira agent roles` lists them).
        #[arg(short, long)]
        role: Option<String>,
        /// Without a role: start Codex, Pi, OpenCode or Antigravity (`agy`)
        /// instead of Claude Code. Only Claude Code runs on a remote.
        #[arg(long, value_parser = ["claude", "codex", "pi", "opencode", "agy", "antigravity"], conflicts_with = "role")]
        harness: Option<String>,
        /// Open a new tab instead of splitting this pane.
        #[arg(long)]
        tab: bool,
        /// The title of the task's card, instead of its first line.
        #[arg(long)]
        title: Option<String>,
        /// Run it on a computer you reach by ssh (an alias from
        /// ~/.ssh/config, or a destination): Claude Code, plain or as a role
        /// of this computer's; not Codex, Pi, OpenCode or Antigravity yet.
        #[arg(long, requires = "dir")]
        host: Option<String>,
        /// With --host: the directory there it works in. With --on: a
        /// directory there other than the computer's own.
        #[arg(long, requires = "remote")]
        dir: Option<String>,
        /// Run it on a saved computer (`mira computer add`, or the
        /// Computers pane): its host, instead of --host, and its directory
        /// unless --dir gives another.
        #[arg(long, conflicts_with = "host")]
        on: Option<String>,
        #[arg(trailing_var_arg = true)]
        task: Vec<String>,
    },
    /// Every agent pane: harness, role, model, and what it is doing.
    List,
    /// A Claude Code agent's task progress and its subagents (this pane's
    /// agent, or the focused pane's).
    Activity {
        /// The agent's pane, instead of this one.
        #[arg(long)]
        pane: Option<String>,
    },
    /// Type a message into another agent's terminal, as its next prompt.
    /// TO is a teammate's name in this tab — a team member's, a session's,
    /// a role's — or `<team>/<name>` for an agent of another tab's running
    /// team, or a pane id. It says who it is from when this pane is an
    /// agent. Refused for a pane running no agent, and for an agent
    /// waiting on a person (a permission prompt) unless --force.
    Send {
        to: String,
        // Not trailing_var_arg: `--card`, `--wait` after the message are
        // options, not more message.
        #[arg(required = true)]
        message: Vec<String>,
        /// Type it now: answer a prompt the agent is waiting on anyway,
        /// and type into the person's draft or a Codex agent's running
        /// turn rather than queue it.
        #[arg(long)]
        force: bool,
        /// Into the agent's turn at work, not after it: for Claude Code,
        /// press its send-now key after the message, so it goes in at once
        /// rather than after the current step; for Codex, type it into the
        /// running turn as a steer rather than queue it. Refused for other
        /// harnesses. Never answers a permission prompt, as --force does.
        #[arg(long)]
        now: bool,
        /// The card the message is for, written with `task add` (its id,
        /// or the start of it): logged on that card, not on a new one.
        #[arg(long)]
        card: Option<String>,
        /// The title of the message's card, instead of its first line.
        #[arg(long, conflicts_with = "card")]
        title: Option<String>,
        /// Then wait for it to finish, as `agent wait` does.
        #[arg(long)]
        wait: bool,
        /// With --wait: give up after this many seconds.
        #[arg(long, default_value_t = 1800)]
        timeout: u64,
    },
    /// Type the messages `agent send` queued for an agent now, rather than
    /// once its input box is empty and it is free: past the person's draft
    /// and the agent's turn — a working Claude Code is pressed its send-now
    /// after each — but never answering a permission prompt. NAME as
    /// `agent send` takes it. Refused when none are queued.
    #[command(name = "send-queued")]
    SendQueued { name: String },
    /// Start an agent on a new conversation, as typing /clear into it does
    /// (/new for Codex, Pi and OpenCode, /clear for Antigravity): NAME as
    /// `agent send` takes it, else this pane's agent. Its role's prompt is kept. A working agent
    /// starts over once its turn ends; one waiting on a person is refused
    /// unless --force.
    Clear {
        name: Option<String>,
        /// The agent's pane, instead of a name.
        #[arg(long, conflicts_with = "name")]
        pane: Option<String>,
        /// Answer a prompt the agent is waiting on anyway.
        #[arg(long)]
        force: bool,
    },
    /// Save an agent's conversation to resume after a restart: NAME as
    /// `agent send` takes it, else this pane's agent. Saved as what it
    /// goes by, or --as.
    Save {
        name: Option<String>,
        /// The agent's pane, instead of a name.
        #[arg(long, conflicts_with = "name")]
        pane: Option<String>,
        /// The save's name.
        #[arg(long = "as")]
        save_as: Option<String>,
    },
    /// Open one agent's save beside this pane, back in its conversation.
    Resume {
        name: String,
        /// Open a new tab instead of splitting this pane.
        #[arg(long)]
        tab: bool,
    },
    /// Wait until an agent has worked and stopped: exit 0 when it is idle,
    /// 2 when it stopped to ask a person, 3 when it exited, 124 on timeout.
    /// NAME as `agent send` takes it, `<team>/<name>` included. Needs
    /// Claude Code's hooks (`mira hooks setup`) to see it stop.
    Wait {
        name: String,
        #[arg(long, default_value_t = 1800)]
        timeout: u64,
    },
    /// Open the editor for the role, way of working and team files this
    /// directory sees — the repository's `.mirador`, and yours — beside
    /// this pane.
    Edit {
        /// Open a new tab instead of splitting this pane.
        #[arg(long)]
        tab: bool,
    },
    /// The roles `agent new --role` accepts here — this repository's
    /// `.mirador/roles`, then yours — and the ways of working they follow.
    Roles,
    /// The tasks given in this tab and how each turn ended, oldest first:
    /// of the agent NAME (a teammate's name, or a pane id) when given, of
    /// every tab with --all.
    History {
        name: Option<String>,
        /// The agent's pane, instead of a name.
        #[arg(long, conflicts_with = "name")]
        pane: Option<String>,
        #[arg(long, conflicts_with_all = ["name", "pane"])]
        all: bool,
        /// One card's history instead: its id, or the start of it.
        #[arg(long, conflicts_with_all = ["name", "pane", "all"])]
        card: Option<String>,
    },
    /// What an agent did, turn by turn, read from its own transcript
    /// (Claude Code) or session file (Codex): each turn's prompt, then a
    /// line per action — when, how long, ✓ or ✗, the tool and what it was
    /// about. Of the agent NAME (a teammate's name, or a pane id), else
    /// of this pane.
    Trail {
        name: Option<String>,
        /// The agent's pane, instead of a name.
        #[arg(long, conflicts_with = "name")]
        pane: Option<String>,
        /// How many of its latest turns.
        #[arg(long, default_value_t = 3)]
        turns: u32,
        /// One action's full input and output instead, by the id shown
        /// at the end of its line.
        #[arg(long)]
        detail: Option<String>,
    },
    /// Show this tab as the agent wall on its Tasks side, the task board:
    /// its agents' cards in To do, Doing, Needs you and Done, and every
    /// tab's at a switch.
    Board {
        /// Ignored. The board was a pane of its own, which this opened in
        /// a new tab, until it became the wall's Tasks side; scripts
        /// written for v0.1.33 still pass it.
        #[arg(long, hide = true)]
        tab: bool,
    },
    /// Show this tab as the agent wall, its agents' terminals in place of
    /// its splits; again to show the splits. With --focus or --grid, show
    /// the wall in that layout (turning it on, never off).
    Wall {
        /// One agent large, the others down a rail.
        #[arg(long, conflicts_with = "grid")]
        focus: bool,
        /// Every agent at full size, a page at a time.
        #[arg(long)]
        grid: bool,
    },
}

#[derive(Subcommand)]
enum SshAction {
    /// Open a remote pane running `ssh -tt <host>`. HOST is an ssh alias
    /// (from ~/.ssh/config) or a full destination, optionally with ssh
    /// options: "-p 2222 user@box". Or --on a saved computer, as the
    /// palette's "SSH to a Computer" opens it.
    Open {
        /// Hyphens allowed so a full spec like "-p 2222 user@box" works.
        #[arg(allow_hyphen_values = true, required_unless_present = "on")]
        host: Option<String>,
        /// Open in a new tab instead of a split.
        #[arg(long)]
        tab: bool,
        /// The directory there its shell starts in, as a saved computer's
        /// does; the home without it. Quote a ~ ('~/work') so this shell
        /// does not expand it to this computer's home.
        #[arg(long, allow_hyphen_values = true)]
        dir: Option<String>,
        /// A saved computer (`mira computer add`, or the Computers pane):
        /// a tab of its own on its host, its shell in its directory,
        /// instead of HOST and --dir.
        #[arg(long, conflicts_with_all = ["host", "dir"])]
        on: Option<String>,
    },
    /// List host aliases from ~/.ssh/config.
    Hosts,
    /// Forward localhost:PORT to the remote's localhost:PORT (so the
    /// browser pane can reach a remote dev server), or with --app this
    /// app's socket.
    Forward {
        #[arg(required_unless_present = "app")]
        port: Option<u16>,
        /// Forward this app's socket to the computer instead, and print its
        /// path there: a `mira` there reaches the app with MIRA_SOCKET set
        /// to it.
        #[arg(long, conflicts_with = "port")]
        app: bool,
        /// The SSH pane whose computer it goes to; the active tab's SSH pane,
        /// or any, otherwise.
        #[arg(long)]
        pane: Option<String>,
    },
    /// Cancel a forward established with `ssh forward`.
    Unforward {
        port: u16,
        #[arg(long)]
        pane: Option<String>,
    },
}

#[derive(Subcommand)]
enum ShopAction {
    /// The shops, the official one first: name and URL, one per line.
    List,
    /// Fetch the shop at URL, a git remote (https://, ssh:// or
    /// user@host:path), and save it under the name its shop.json gives.
    Add { url: String },
    /// Remove a saved shop. The official one is always listed.
    Remove { name: String },
    /// Show the shop pane, or open it: each shop's teams, and for one
    /// what it may do, its members, cost, flow, README and install. Where
    /// `editorOpensIn` says, or as --tab or --split say.
    Open {
        /// Open in a new tab.
        #[arg(long, conflicts_with = "split")]
        tab: bool,
        /// Open as a split of this pane.
        #[arg(long)]
        split: bool,
    },
    /// Check a shop's working copy by the format, as its CI does: every
    /// problem, one per line, and exit 1; or one line saying it is fine.
    /// Needs no Mirador running.
    Check {
        /// The shop's folder.
        #[arg(default_value = ".")]
        dir: std::path::PathBuf,
        /// Write index.json from the team folders, when it is the only
        /// problem.
        #[arg(long)]
        write: bool,
        /// A git ref to compare with, as a pull request's base
        /// (origin/main): a team changed since must raise its version.
        #[arg(long, value_name = "REF")]
        base: Option<String>,
    },
    /// Write a new shop with no team in DIR, which passes `shop check`:
    /// shop.json, index.json, teams/, a README and a GitHub workflow
    /// that checks each pull request. Needs no Mirador running.
    New {
        dir: std::path::PathBuf,
        /// The shop's name; the folder's by default.
        #[arg(long)]
        name: Option<String>,
        /// One line; "Teams for Mirador" by default.
        #[arg(long)]
        description: Option<String>,
        /// An SPDX id covering its teams; MIT by default.
        #[arg(long)]
        license: Option<String>,
        /// Who runs the shop.
        #[arg(long)]
        maintainer: Option<String>,
    },
}

#[derive(Subcommand)]
enum ComputerAction {
    /// The saved computers: name, host and directory, one per line.
    List,
    /// Save a computer: NAME for an ssh host and the directory there where
    /// the work is.
    Add {
        name: String,
        /// An alias from ~/.ssh/config, or a destination: "-p 2222 me@box".
        #[arg(long, allow_hyphen_values = true)]
        host: String,
        /// The directory there where the work is. Quote a ~ ('~/work') so
        /// this shell does not expand it to this computer's home.
        #[arg(long, allow_hyphen_values = true)]
        dir: String,
    },
    /// Change a saved computer: each of --name, --host and --dir given
    /// replaces its own.
    Update {
        name: String,
        /// Its new name.
        #[arg(long = "name", required_unless_present_any = ["host", "dir"])]
        new_name: Option<String>,
        /// Its ssh host: an alias from ~/.ssh/config, or a destination.
        #[arg(long, allow_hyphen_values = true)]
        host: Option<String>,
        /// The directory there where the work is. Quote a ~ ('~/work') so
        /// this shell does not expand it to this computer's home.
        #[arg(long, allow_hyphen_values = true)]
        dir: Option<String>,
    },
    /// Remove a saved computer.
    Remove { name: String },
    /// Show the computers pane, or open it: where `editorOpensIn` says, or
    /// as --tab or --split say.
    Open {
        /// Open in a new tab.
        #[arg(long, conflicts_with = "split")]
        tab: bool,
        /// Open as a split of this pane.
        #[arg(long)]
        split: bool,
    },
    /// Test a computer for agents, as starting one there would meet it: a
    /// saved one by NAME, or --host and --dir before saving it. Exits 0
    /// when agents can run there.
    Test {
        #[arg(required_unless_present = "host", conflicts_with = "host")]
        name: Option<String>,
        /// An ssh host to test: an alias from ~/.ssh/config, or a destination.
        #[arg(long, requires = "dir", allow_hyphen_values = true)]
        host: Option<String>,
        /// The directory there where the work is. Quote a ~ ('~/work') so
        /// this shell does not expand it to this computer's home.
        #[arg(long, requires = "host", allow_hyphen_values = true)]
        dir: Option<String>,
    },
}

#[derive(Subcommand)]
enum BrowserAction {
    /// Open a browser pane (split of the focused pane, or --tab).
    Open {
        url: String,
        #[arg(long)]
        tab: bool,
    },
    /// Navigate the browser pane to a URL.
    Navigate {
        url: String,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Accessibility-style snapshot of the page (elements with stable ids).
    Snapshot {
        #[arg(long)]
        pane: Option<String>,
    },
    /// A PNG of the page, written to a file whose path it prints: the
    /// part of the page the pane shows, at screen resolution — what a
    /// person would see there, even while the pane is hidden. Without
    /// --out, a new file in the temp directory.
    Screenshot {
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Click an element by snapshot id or CSS selector.
    Click {
        target: String,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Fill an input (snapshot id or CSS selector) with a value: sets it at
    /// once, with one input and change event. To type it key by key, for
    /// pages that listen to keys, use `type`.
    Fill {
        target: String,
        value: String,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Evaluate JavaScript in the page; prints the JSON result.
    Eval {
        js: String,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Go back in the browser pane's history.
    Back {
        #[arg(long)]
        pane: Option<String>,
    },
    /// Go forward in the browser pane's history.
    Forward {
        #[arg(long)]
        pane: Option<String>,
    },
    /// Reload the browser pane's page (its console log starts empty).
    Reload {
        #[arg(long)]
        pane: Option<String>,
    },
    /// The visible text of an element (a CSS selector), or of the whole
    /// page: what a person reads there, as the browser lays it out. Long
    /// text stops at 100,000 characters, saying how many more there were.
    Text {
        selector: Option<String>,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Type text into an element key by key (keydown, keypress, input,
    /// keyup per character) — for pages that react to keys: autocomplete,
    /// validation on keyup. It types at the cursor, replacing a selection,
    /// as a person would; a field or editable element not already focused
    /// gets the cursor at the end of its text, so typing there appends. `fill` sets a value
    /// at once. No change event until the field loses focus (`press Tab`),
    /// as in a browser. The events are synthetic (isTrusted is false),
    /// which a few pages ignore.
    Type {
        target: String,
        text: String,
        #[arg(long)]
        pane: Option<String>,
    },
    /// Press a key or chord on the focused element, or on --target (focused
    /// first, the cursor at the end of a field's or editable's text): Enter,
    /// Tab, Escape, Backspace, Delete, Space, arrows, Home, End, PageUp,
    /// PageDown, a letter or digit, with Shift+, Control+, Alt+, Meta+
    /// ("Shift+Tab", "Meta+A"). Enter in a form's field submits the form,
    /// as a browser does. Synthetic events (isTrusted is false).
    Press {
        key: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        pane: Option<String>,
    },
    /// The page's console output and errors (uncaught, unhandled
    /// rejections, failed loads), oldest first. Per page: a navigation
    /// starts empty. Exits 0 whatever it shows — it only reads.
    Console {
        /// Only errors.
        #[arg(long)]
        errors: bool,
        /// Empty the log after printing it.
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        pane: Option<String>,
    },
    /// The page's fetch and XHR requests, oldest first: method, status
    /// (or why it failed), time taken, URL. Per page, like the console:
    /// a navigation starts empty. Exits 0 whatever it shows. With an id
    /// from that list, the one request in full: headers and bodies.
    Network {
        /// One request, by its id in the list.
        #[arg(conflicts_with_all = ["failed", "url", "clear"])]
        id: Option<u64>,
        /// Only requests that failed: no response, or a status of 400 and up.
        #[arg(long)]
        failed: bool,
        /// Only requests whose URL contains this.
        #[arg(long, value_name = "PART")]
        url: Option<String>,
        /// Empty the log after printing it.
        #[arg(long)]
        clear: bool,
        #[arg(long)]
        pane: Option<String>,
    },
    /// What the page keeps, as a browser's developer tools show it: the
    /// cookies sent to it (HttpOnly ones too), its localStorage and its
    /// sessionStorage. Long values are cut: a cookie's at 2,000
    /// characters, a stored one's at 1,000.
    Storage {
        #[arg(long)]
        pane: Option<String>,
    },
    /// Wait until the page shows a CSS selector, some text, a URL, or no
    /// longer shows a selector — instead of sleeping.
    #[command(group(clap::ArgGroup::new("until").required(true).args(["selector", "text", "url", "gone"])))]
    Wait {
        /// Until an element matching this CSS selector is shown.
        selector: Option<String>,
        /// Until the page's visible text contains this.
        #[arg(long)]
        text: Option<String>,
        /// Until the loaded page's URL contains this.
        #[arg(long)]
        url: Option<String>,
        /// Until nothing matching this CSS selector is shown (a spinner).
        #[arg(long, value_name = "SELECTOR")]
        gone: Option<String>,
        /// Seconds before giving up.
        #[arg(long, default_value_t = 10)]
        timeout: u64,
        #[arg(long)]
        pane: Option<String>,
    },
}

/// Writes `mira`'s completion script for `shell`. clap_complete offers
/// hidden subcommands too, so it is given a copy of the CLI without them:
/// the holder and the hook handlers are Mirador's to run, not a person's.
/// It is written from a buffer because clap_complete panics on a failed
/// write, which a closed pipe (`| head`) is.
fn completions(shell: clap_complete::Shell) -> Result<(), String> {
    let cli = Cli::command();
    let mut public = clap::Command::new("mira")
        .about(cli.get_about().cloned().unwrap_or_default())
        .version(cli.get_version().map(|_| env!("CARGO_PKG_VERSION")))
        .args(cli.get_arguments().cloned())
        .subcommands(cli.get_subcommands().filter(|c| !c.is_hide_set()).cloned());
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut public, "mira", &mut script);
    std::io::stdout().write_all(&script).map_err(|e| e.to_string())
}

fn main() {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("mira: {e}");
            std::process::exit(1);
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let mut quiet_output = false;
    // What to say when a command succeeds with nothing to show, where
    // silence could read as "did nothing": `wait` met, an empty console.
    let mut empty_note: Option<String> = None;
    let req = match cli.command {
        Command::ListTabs => Request::ListTabs,
        Command::NewTab { command } => Request::NewTab { command },
        Command::Split { dir, pane, command } => Request::SplitPane {
            pane_id: pane,
            dir: parse_dir(&dir)?,
            command,
        },
        Command::ClosePane { pane } => Request::ClosePane { pane_id: pane },
        Command::CloseTab { tab } => Request::CloseTab { tab_id: tab },
        Command::Focus { pane } => Request::FocusPane { pane_id: pane },
        Command::Zoom { pane, off } => Request::ZoomPane {
            pane_id: pane,
            zoom: off.then_some(false),
        },
        Command::Swap { pane, dir } => Request::SwapPane {
            pane_id: pane,
            direction: parse_direction(&dir)?,
        },
        Command::MovePane { pane, onto, side } => Request::MovePane {
            pane_id: pane,
            target: onto,
            side: side.as_deref().map(parse_direction).transpose()?,
        },
        Command::MoveTab { tab, to } => Request::MoveTab {
            tab_id: tab,
            pane_id: own_pane(),
            to: (to - 1) as usize,
        },
        Command::Rotate { back, tab } => Request::RotatePanes {
            tab_id: tab,
            pane_id: own_pane(),
            back,
        },
        Command::Equalize { tab } => Request::EqualizePanes {
            tab_id: tab,
            pane_id: own_pane(),
        },
        Command::Layout { preset, tab } => Request::ApplyLayout {
            tab_id: tab,
            pane_id: own_pane(),
            preset: parse_preset(&preset)?,
        },
        Command::View { view } => Request::View {
            view: view.as_deref().map(parse_view).transpose()?,
        },
        Command::SendInput { data, pane, enter } => Request::SendInput {
            pane_id: pane,
            data: if enter { format!("{data}\n") } else { data },
        },
        Command::SendFile { files, pane } => Request::SendFile {
            pane_id: pane,
            // The app runs elsewhere than this shell: it needs paths that
            // do not depend on where `mira` was run.
            paths: files
                .iter()
                .map(|f| match std::path::Path::new(f).exists() {
                    true => std::path::absolute(f).map(|p| p.to_string_lossy().into_owned()).map_err(|e| format!("{f}: {e}")),
                    false => Err(format!("no file {f}")),
                })
                .collect::<Result<_, _>>()?,
        },
        Command::ReadScreen { pane, lines } => Request::ReadScreen {
            pane_id: pane,
            lines,
        },
        Command::Run {
            tab,
            wait,
            quiet,
            timeout,
            command,
        } => {
            quiet_output = quiet;
            Request::Run {
                command: command.join(" "),
                target: tab.then(|| "tab".to_string()),
                wait,
                timeout_secs: timeout,
            }
        }
        Command::Runs => Request::ListRuns,
        Command::Usage { tab: false, split: false } => Request::Usage,
        Command::Usage { tab, .. } => Request::UsageOpen {
            pane_id: own_pane(),
            target: if tab { "tab" } else { "split" }.to_string(),
        },
        Command::Gpu { tab: false, split: false } => Request::Gpu,
        Command::Gpu { tab, .. } => Request::GpuOpen {
            pane_id: own_pane(),
            target: if tab { "tab" } else { "split" }.to_string(),
        },
        Command::Diff {
            spec,
            staged,
            tab,
            worktree,
            path,
            list_worktrees,
        } => {
            if staged && spec.is_some() {
                return Err("--staged takes no revision".into());
            }
            if list_worktrees {
                // A listing only has to find a repository, and falling back
                // to the focused pane cannot write to the wrong one.
                Request::DiffWorktrees {
                    pane_id: own_pane(),
                }
            } else {
                // Without a pane we cannot tell which repository is meant.
                // The app would fall back to whichever pane is focused,
                // which from another terminal silently diffs someone else's
                // work — so refuse instead of guessing.
                let pane_id = own_pane().ok_or(
                    "`mira diff` must run inside a Mirador pane: it takes the \
                     repository from the pane it was called in, and this shell \
                     is not one (MIRA_PANE is unset; `sudo` and detached \
                     sessions drop it too). From the app, the command palette's \
                     \"New Diff Pane\" does the same thing.",
                )?;
                Request::DiffOpen {
                    spec: if staged {
                        Some("staged".to_string())
                    } else {
                        spec
                    },
                    target: tab.then(|| "tab".to_string()),
                    pane_id: Some(pane_id),
                    worktree,
                    // Absolute, as for `mira md`: the app runs elsewhere
                    // than this shell. It says whether it is in the repository.
                    path: path
                        .map(|p| std::path::absolute(&p).map_err(|e| format!("{p}: {e}")))
                        .transpose()?
                        .map(|p| p.to_string_lossy().into_owned()),
                }
            }
        }
        Command::Graph { tab } => {
            // Same rule as `mira diff`: the repository comes from the pane
            // this ran in, so from another terminal there is nothing to
            // guess from and guessing would show someone else's history.
            let pane_id = own_pane().ok_or(
                "`mira graph` must run inside a Mirador pane: it takes the \
                 repository from the pane it was called in, and this shell \
                 is not one (MIRA_PANE is unset). From the app, the command \
                 palette's \"Git: Commit Graph\" does the same thing.",
            )?;
            Request::GraphOpen {
                target: tab.then(|| "tab".to_string()),
                pane_id: Some(pane_id),
            }
        }
        Command::Md { file, tab } => {
            // The app runs elsewhere than this shell, so it gets a path that
            // does not depend on where `mira` ran.
            let path = std::path::absolute(&file).map_err(|e| format!("{file}: {e}"))?;
            if !path.is_file() {
                return Err(format!("no file {file}"));
            }
            Request::MarkdownOpen {
                path: path.to_string_lossy().into_owned(),
                target: tab.then(|| "tab".to_string()),
                pane_id: own_pane(),
            }
        }
        Command::Tree { dir, tab } => {
            // As for `mira md`: the app runs elsewhere than this shell.
            let dir = match dir {
                Some(dir) => {
                    let path = std::path::absolute(&dir).map_err(|e| format!("{dir}: {e}"))?;
                    if !path.is_dir() {
                        return Err(format!("no directory {dir}"));
                    }
                    Some(path.to_string_lossy().into_owned())
                }
                // The app takes the calling pane's.
                None => None,
            };
            Request::FileTreeOpen { dir, tab, pane_id: own_pane() }
        }
        Command::Settings { tab, split } => Request::Settings {
            pane_id: own_pane(),
            target: if tab {
                Some("tab".to_string())
            } else {
                split.then(|| "split".to_string())
            },
        },
        Command::Agent { action } => match action {
            AgentAction::New { role, harness, tab, title, host, dir, on, task } => Request::AgentNew {
                role,
                title,
                host,
                dir,
                on,
                harness: harness.map(|h| match h.as_str() {
                    "codex" => cmux_protocol::Harness::Codex,
                    "pi" => cmux_protocol::Harness::Pi,
                    "opencode" => cmux_protocol::Harness::OpenCode,
                    "agy" | "antigravity" => cmux_protocol::Harness::Antigravity,
                    _ => cmux_protocol::Harness::Claude,
                }),
                task: (!task.is_empty()).then(|| task.join(" ")),
                target: Some(if tab { "tab" } else { "split" }.to_string()),
                pane_id: own_pane(),
            },
            AgentAction::List => Request::AgentList,
            AgentAction::Activity { pane } => Request::AgentActivity {
                pane_id: pane.or_else(own_pane),
            },
            AgentAction::Roles => return agent_roles(cli.json),
            AgentAction::Edit { tab } => Request::AgentEditor {
                pane_id: own_pane(),
                target: tab.then(|| "tab".to_string()),
            },
            AgentAction::Send { to, message, force, now, card, title, wait, timeout } => {
                let started = now_ms();
                let resp = send_request(Request::AgentSend {
                    to: to.clone(),
                    message: message.join(" "),
                    pane_id: own_pane(),
                    force,
                    now,
                    card,
                    title,
                })?;
                let queued = resp.data.as_ref().map(|d| d["queued"].clone()).filter(|q| q.is_object());
                if !resp.ok || (!wait && (cli.json || queued.is_none())) {
                    return render(resp, cli.json, false, None);
                }
                if let Some(q) = &queued {
                    println!("queued for {to}: {}", q["why"].as_str().unwrap_or_default());
                }
                if !wait {
                    return Ok(());
                }
                let pane = resp.data.as_ref().and_then(|d| d["paneId"].as_str()).unwrap_or_default().to_string();
                let Some(id) = queued.and_then(|q| q["id"].as_u64()) else {
                    return agent_wait(&to, &pane, started, timeout);
                };
                return wait_queued(&to, &pane, id, started, timeout);
            }
            AgentAction::SendQueued { name } => Request::AgentSendQueued { to: name, pane_id: own_pane() },
            AgentAction::Clear { name, pane, force } => Request::AgentClear {
                name: name.or(pane),
                pane_id: own_pane(),
                force,
            },
            AgentAction::Save { name, pane, save_as } => Request::AgentSave {
                name: name.or(pane),
                save_as,
                pane_id: own_pane(),
            },
            AgentAction::Resume { name, tab } => Request::AgentResume { name, pane_id: own_pane(), tab },
            AgentAction::Wait { name, timeout } => {
                let started = now_ms();
                let resp = send_request(Request::AgentFind { name: name.clone(), pane_id: own_pane() })?;
                if !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let pane = resp.data.as_ref().and_then(|d| d["paneId"].as_str()).unwrap_or_default().to_string();
                return agent_wait(&name, &pane, started, timeout);
            }
            AgentAction::History { name, pane, all, card } => Request::AgentHistory {
                name: name.or(pane),
                all,
                pane_id: own_pane(),
                card,
            },
            AgentAction::Trail { name, pane, turns, detail } => match detail {
                Some(action_id) => Request::AgentTrailDetail { action_id, name: name.or(pane), pane_id: own_pane() },
                None => Request::AgentTrail { name: name.or(pane), pane_id: own_pane(), turns: Some(turns) },
            },
            AgentAction::Board { tab: _ } => {
                let resp = send_request(Request::AgentBoard { pane_id: own_pane() })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                println!("wall on: tasks");
                return Ok(());
            }
            AgentAction::Wall { focus, grid } => {
                let mode = if grid {
                    Some(cmux_protocol::WallMode::Grid)
                } else {
                    focus.then_some(cmux_protocol::WallMode::Focus)
                };
                let resp = send_request(Request::AgentWall { pane_id: own_pane(), mode })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let on = resp.data.as_ref().and_then(|d| d["wall"].as_bool()).unwrap_or(false);
                match mode {
                    Some(cmux_protocol::WallMode::Grid) => println!("wall on: grid"),
                    Some(cmux_protocol::WallMode::Focus) => println!("wall on: focus"),
                    None => println!("wall {}", if on { "on" } else { "off" }),
                }
                return Ok(());
            }
        },
        Command::Team { action } => match action {
            TeamAction::Start { team, title, host, dir, on, cwd, skills, task } => Request::TeamStart {
                team,
                skills: skills.map(|s| match s.as_str() {
                    "add" => cmux_protocol::SkillsAnswer::Add,
                    _ => cmux_protocol::SkillsAnswer::Skip,
                }),
                host,
                dir,
                on,
                // The app runs elsewhere than this shell: a relative folder
                // means one from here, as the person typed it.
                cwd: cwd
                    .map(|c| std::path::absolute(&c).map_err(|e| format!("--cwd {c}: {e}")))
                    .transpose()?
                    .map(|p| p.to_string_lossy().into_owned()),
                task: (!task.is_empty()).then(|| task.join(" ")),
                pane_id: own_pane(),
                title,
            },
            TeamAction::List { defined: true } => return defined_teams(cli.json),
            TeamAction::List { defined: false } => Request::TeamList,
            TeamAction::Add { role, name, title, task } => Request::TeamAdd {
                role,
                name,
                task: (!task.is_empty()).then(|| task.join(" ")),
                pane_id: own_pane(),
                title,
            },
            TeamAction::Restart { members, resume, force } => Request::TeamRestart { members, pane_id: own_pane(), resume, force },
            TeamAction::Clear { force } => Request::TeamClear { pane_id: own_pane(), force },
            TeamAction::Save { name } => Request::TeamSave { name, pane_id: own_pane() },
            TeamAction::Resume { name } => Request::TeamResume { name },
            TeamAction::Saves => Request::SaveList,
            TeamAction::Cost { team } => {
                let resp = send_request(Request::TeamCost { team, pane_id: own_pane() })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let weight = resp.data.and_then(|d| serde_json::from_value(d["weight"].clone()).ok());
                return weight.map(|w| render_team_weight(&w)).ok_or_else(|| "the app sent no team weight".to_string());
            }
            TeamAction::Export { team, output } => {
                let resp = send_request(Request::TeamExport { team: team.clone(), pane_id: own_pane() })?;
                if !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let text = resp.data.as_ref().and_then(|d| d["bundle"].as_str()).ok_or("the app sent no bundle")?;
                // A file, not stdout: PowerShell's `>` writes UTF-16.
                let path = match output {
                    Some(path) => {
                        std::fs::write(&path, text).map_err(|e| format!("{path}: {e}"))?;
                        path
                    }
                    None => {
                        let path = format!("{team}.mirador-team.json");
                        std::fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&path)
                            .and_then(|mut f| f.write_all(text.as_bytes()))
                            .map_err(|e| match e.kind() {
                                std::io::ErrorKind::AlreadyExists => format!("{path} already exists: remove it, or give -o <file>"),
                                _ => format!("{path}: {e}"),
                            })?;
                        path
                    }
                };
                println!("Wrote team `{team}` to {path}");
                return Ok(());
            }
            TeamAction::Publish { team, shop_dir, bump, description, no_push } => {
                let resp = send_request(Request::TeamExport { team: team.clone(), pane_id: own_pane() })?;
                if !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let text = resp.data.as_ref().and_then(|d| d["bundle"].as_str()).ok_or("the app sent no bundle")?;
                let bundle = cmux_core::team_bundle::parse(text)?;
                let bump = match bump.as_str() {
                    "major" => cmux_core::shop::Bump::Major,
                    "minor" => cmux_core::shop::Bump::Minor,
                    _ => cmux_core::shop::Bump::Patch,
                };
                return team_publish(&shop_dir, &bundle, bump, description.as_deref(), no_push);
            }
            TeamAction::Browse { shop } => {
                let resp = send_request(Request::TeamBrowse { shop })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let browsed: Vec<cmux_protocol::BrowsedShop> =
                    serde_json::from_value(resp.data.unwrap_or_default()["browsed"].clone())
                        .map_err(|e| format!("bad response: {e}"))?;
                for line in browse_lines(&browsed) {
                    println!("{line}");
                }
                let failed: Vec<&str> = browsed.iter().filter(|b| b.error.is_some()).map(|b| b.name.as_str()).collect();
                return match failed.is_empty() {
                    true => Ok(()),
                    false => Err(format!("could not browse {}", failed.join(", "))),
                };
            }
            TeamAction::Import { file, repo, rename, yes } => {
                let bundle = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
                let resp = send_request(Request::TeamImport { bundle, repo, rename, yes, pane_id: own_pane() })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                return finish_import(&resp.data.unwrap_or_default(), yes);
            }
            TeamAction::Show { from, team } => {
                let (from, team) = install_source(&from, team.as_deref())?;
                let resp = send_request(Request::ShopTeam { from, team, pane_id: own_pane() })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let detail: cmux_protocol::ShopTeamDetail = serde_json::from_value(resp.data.unwrap_or_default()["detail"].take())
                    .map_err(|e| format!("the app sent no team: {e}"))?;
                for line in show_lines(&detail) {
                    println!("{line}");
                }
                return Ok(());
            }
            TeamAction::Install { from, team, repo, rename, yes } => {
                let (from, team) = install_source(&from, team.as_deref())?;
                let resp = send_request(Request::TeamInstall { from, team, repo, rename, yes, pane_id: own_pane() })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let data = resp.data.unwrap_or_default();
                for line in install_lines(&data) {
                    println!("{line}");
                }
                return finish_import(&data, yes);
            }
        },
        Command::Task { action } => match action {
            TaskAction::List { all } => Request::TaskList { all, pane_id: own_pane() },
            TaskAction::Add { title, to, description } => {
                Request::TaskAdd { title: title.join(" "), to, pane_id: own_pane(), description }
            }
            TaskAction::Move { id, column } => Request::TaskMove {
                card: id,
                column: cmux_core::tasks::parse_column(&column)?,
                pane_id: own_pane(),
            },
            TaskAction::Done { id } => Request::TaskMove {
                card: id,
                column: cmux_protocol::TaskColumn::Done,
                pane_id: own_pane(),
            },
        },
        Command::Recap { hours } => {
            let resp = send_request(Request::Recap { hours })?;
            if cli.json || !resp.ok {
                return render(resp, cli.json, false, None);
            }
            let recap = resp.data.and_then(|d| serde_json::from_value(d["recap"].clone()).ok());
            let recap = recap.ok_or("the app sent no recap")?;
            render_recap(recap, hours.unwrap_or(24));
            return Ok(());
        }
        Command::Next { hours } => {
            let resp = send_request(Request::Next { hours })?;
            if cli.json || !resp.ok {
                return render(resp, cli.json, false, None);
            }
            let next = resp.data.and_then(|d| serde_json::from_value(d["next"].clone()).ok());
            render_next(next.ok_or("the app sent no suggestions")?);
            return Ok(());
        }
        Command::Telegram { action } => match action {
            TelegramAction::Connect { extra, .. } if !extra.is_empty() => {
                return Err("the token is never an argument: it would show in `ps` and stay in your shell \
                            history (revoke it with @BotFather if it went there). Set MIRA_TELEGRAM_TOKEN, \
                            or give it on stdin"
                    .into());
            }
            TelegramAction::Connect { agent, .. } => {
                let token = telegram_token()?;
                let resp = send_request(Request::TelegramConnect {
                    to: agent,
                    token: cmux_protocol::Secret(token),
                    pane_id: own_pane(),
                })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let data = resp.data.unwrap_or_default();
                let code = data["code"].as_str().unwrap_or_default();
                let bot = data["bot"].as_str().filter(|b| !b.is_empty());
                println!("Send /start {code} to your bot from Telegram, in a private chat.");
                if let Some(bot) = bot {
                    println!("Or open https://t.me/{bot}?start={code}");
                }
                return Ok(());
            }
            TelegramAction::Disconnect { agent } => Request::TelegramDisconnect { to: agent, pane_id: own_pane() },
            TelegramAction::Status => {
                let resp = send_request(Request::TelegramStatus)?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                let bridges: Vec<cmux_protocol::TelegramBridge> = resp
                    .data
                    .and_then(|d| serde_json::from_value(d["bridges"].clone()).ok())
                    .ok_or("the app sent no bridges")?;
                if bridges.is_empty() {
                    println!("(no Telegram bridges: mira telegram connect <agent>)");
                }
                for b in bridges {
                    let state = if b.paired { "paired" } else { "waiting for /start" };
                    println!("{:<20}  {:<38}  {state}", b.agent, b.pane_id);
                }
                return Ok(());
            }
        },
        Command::Ssh { action } => match action {
            SshAction::Open { host, tab, dir, on } => Request::SshOpen {
                host,
                target: tab.then(|| "tab".to_string()),
                dir,
                on,
            },
            SshAction::Hosts => Request::SshHosts,
            SshAction::Forward { app: true, pane, .. } => {
                let resp = send_request(Request::SshForwardApp { pane_id: pane })?;
                if cli.json || !resp.ok {
                    return render(resp, cli.json, false, None);
                }
                println!("{}", resp.data.as_ref().and_then(|d| d["socket"].as_str()).unwrap_or_default());
                return Ok(());
            }
            SshAction::Forward { port, pane, .. } => Request::SshForward {
                pane_id: pane,
                port: port.ok_or("a port, or --app")?,
                cancel: false,
            },
            SshAction::Unforward { port, pane } => Request::SshForward {
                pane_id: pane,
                port,
                cancel: true,
            },
        },
        Command::Shop { action } => match action {
            ShopAction::List => Request::ShopList,
            ShopAction::Add { url } => Request::ShopAdd { url },
            ShopAction::Remove { name } => Request::ShopRemove { name },
            ShopAction::Open { tab, split } => Request::ShopOpen {
                pane_id: own_pane(),
                target: if tab {
                    Some("tab".to_string())
                } else {
                    split.then(|| "split".to_string())
                },
            },
            ShopAction::Check { dir, write, base } => return shop_check(&dir, write, base.as_deref()),
            ShopAction::New { dir, name, description, license, maintainer } => {
                let new = cmux_core::shop::NewShop {
                    name: name.as_deref(),
                    description: description.as_deref(),
                    license: license.as_deref(),
                    maintainer: maintainer.as_deref(),
                };
                return shop_new(&dir, &new);
            }
        },
        Command::Computer { action } => match action {
            ComputerAction::List => Request::ComputerList,
            ComputerAction::Add { name, host, dir } => Request::ComputerAdd { name, host, dir },
            ComputerAction::Update { name, new_name, host, dir } => Request::ComputerUpdate { name, new_name, host, dir },
            ComputerAction::Remove { name } => Request::ComputerRemove { name },
            ComputerAction::Open { tab, split } => Request::ComputerOpen {
                pane_id: own_pane(),
                target: if tab {
                    Some("tab".to_string())
                } else {
                    split.then(|| "split".to_string())
                },
            },
            ComputerAction::Test { name, host, dir } => Request::ComputerTest { name, host, dir },
        },
        Command::Browser { action } => match action {
            BrowserAction::Open { url, tab } => Request::BrowserOpen {
                url,
                target: tab.then(|| "tab".to_string()),
            },
            BrowserAction::Navigate { url, pane } => Request::BrowserNavigate {
                pane_id: pane,
                url,
            },
            BrowserAction::Snapshot { pane } => Request::BrowserSnapshot { pane_id: pane },
            BrowserAction::Screenshot { out, pane } => return browser_screenshot(pane, out, cli.json),
            BrowserAction::Click { target, pane } => Request::BrowserClick {
                pane_id: pane,
                target,
            },
            BrowserAction::Fill {
                target,
                value,
                pane,
            } => Request::BrowserFill {
                pane_id: pane,
                target,
                value,
            },
            BrowserAction::Eval { js, pane } => Request::BrowserEval { pane_id: pane, js },
            BrowserAction::Back { pane } => Request::BrowserHistory {
                pane_id: pane,
                action: "back".into(),
            },
            BrowserAction::Forward { pane } => Request::BrowserHistory {
                pane_id: pane,
                action: "forward".into(),
            },
            BrowserAction::Reload { pane } => Request::BrowserHistory {
                pane_id: pane,
                action: "reload".into(),
            },
            BrowserAction::Text { selector, pane } => Request::BrowserText {
                pane_id: pane,
                selector,
            },
            BrowserAction::Type { target, text, pane } => Request::BrowserType {
                pane_id: pane,
                target,
                text,
            },
            BrowserAction::Press { key, target, pane } => Request::BrowserPress {
                pane_id: pane,
                key,
                target,
            },
            BrowserAction::Console { errors, clear, pane } => {
                empty_note = Some(if errors { "(no errors)" } else { "(no console output)" }.into());
                Request::BrowserConsole {
                    pane_id: pane,
                    errors,
                    clear,
                }
            }
            BrowserAction::Network {
                id,
                failed,
                url,
                clear,
                pane,
            } => {
                empty_note = Some(if failed { "(no failed requests)" } else { "(no requests)" }.into());
                Request::BrowserNetwork {
                    pane_id: pane,
                    request: id,
                    failed,
                    url,
                    clear,
                }
            }
            BrowserAction::Storage { pane } => Request::BrowserStorage { pane_id: pane },
            BrowserAction::Wait {
                selector,
                text,
                url,
                gone,
                timeout,
                pane,
            } => {
                empty_note = Some(match (&selector, &text, &url, &gone) {
                    (Some(s), ..) => format!("{s} is shown"),
                    (_, Some(t), ..) => format!("text {t:?} found"),
                    (_, _, Some(u), _) => format!("url contains {u}"),
                    (.., Some(g)) => format!("{g} is gone"),
                    _ => String::new(),
                });
                Request::BrowserWait {
                    pane_id: pane,
                    selector,
                    text,
                    url,
                    gone,
                    timeout_secs: Some(timeout),
                }
            }
        },
        Command::Notify {
            title,
            socket,
            body,
        } => {
            let body = body.join(" ");
            if !socket {
                return print_osc_notify(title.as_deref(), &body);
            }
            Request::Notify {
                pane_id: own_pane(),
                tty: own_tty(),
                title,
                body,
                job: own_job(),
                kind: None,
            }
        }
        Command::ClaudeHook { event } => return claude_hook(&event),
        Command::AgentHook { agent, event, session, model, context_tokens, context_window } => {
            if let Some(harness) = cmux_core::agents::hook_harness(&agent) {
                let report = Report { model, context_tokens, context_window, ..Report::default() };
                agent_hook(harness, &event, session, report);
            }
            return Ok(());
        }
        Command::CodexNotify { args } => {
            codex_notify(&args);
            return Ok(());
        }
        Command::AgyHook => {
            agy_hook();
            return Ok(());
        }
        Command::ClaudeStatusline { run } => claude_statusline(run.as_deref()),
        Command::Hooks { action } => return hooks(&action),
        Command::Install => return install(),
        Command::Completions { shell } => return completions(shell),
        Command::Quit { end_sessions } => Request::Quit { end_sessions },
        Command::Hold {
            pane,
            socket,
            cwd,
            cols,
            rows,
            command,
            ssh,
            ssh_command,
        } => return hold(pane, socket, cwd, cols, rows, command, ssh, ssh_command),
        Command::HoldStart { pane, command } => return hold_start(&pane, &command),
        Command::HoldEnd { pane } => return hold_end(&pane),
        Command::Attach { pane } => return attach(&pane),
    };

    // A refused start can be the skills question, which shows the diffs
    // of skill files a shop's team brought.
    let shop_text = matches!(req, Request::TeamStart { .. });
    let response = send_request(req)?;
    render(response, cli.json, quiet_output, empty_note.as_deref()).map_err(|e| if shop_text { shown_text(&e) } else { e })
}

/// The app sends the PNG; the CLI writes it, so the app writes nowhere.
fn browser_screenshot(pane: Option<String>, out: Option<std::path::PathBuf>, json: bool) -> Result<(), String> {
    use base64::Engine;
    let resp = send_request(Request::BrowserScreenshot { pane_id: pane })?;
    if !resp.ok {
        return render(resp, json, false, None);
    }
    let data = resp.data.unwrap_or_default();
    let pane = data["paneId"].as_str().unwrap_or("browser");
    let png = base64::engine::general_purpose::STANDARD
        .decode(data["png"].as_str().unwrap_or_default())
        .map_err(|e| format!("bad screenshot from the app: {e}"))?;
    let path = match out {
        // Named by the caller, so theirs to overwrite.
        Some(path) => {
            std::fs::write(&path, png).map_err(|e| format!("{}: {e}", path.display()))?;
            path
        }
        None => {
            let dir = std::env::temp_dir();
            let (path, mut file) = new_file(&dir, &format!("mira-screenshot-{pane}-{}", now_ms()), "png")
                .map_err(|e| format!("{}: {e}", dir.display()))?;
            file.write_all(&png).map_err(|e| format!("{}: {e}", path.display()))?;
            path
        }
    };
    if json {
        println!("{}", serde_json::json!({ "paneId": pane, "path": path }));
    } else {
        println!("{}", path.display());
    }
    Ok(())
}

/// A file in `dir` that did not exist before: `<stem>.<ext>`, else
/// `<stem>-2.<ext>`, `-3`… Two screenshots of a pane in the same
/// millisecond would otherwise share a path, one caller reading the
/// other's image.
fn new_file(dir: &std::path::Path, stem: &str, ext: &str) -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
    for n in 1.. {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") };
        let path = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!("a free name")
}

fn parse_dir(s: &str) -> Result<SplitDir, String> {
    match s {
        "row" | "right" | "horizontal" => Ok(SplitDir::Row),
        "column" | "down" | "vertical" => Ok(SplitDir::Column),
        other => Err(format!("invalid direction `{other}` (row|column)")),
    }
}

fn parse_direction(s: &str) -> Result<Direction, String> {
    serde_json::from_value(serde_json::json!(s))
        .map_err(|_| format!("invalid direction `{s}` (left|right|up|down)"))
}

fn parse_preset(s: &str) -> Result<Preset, String> {
    serde_json::from_value(serde_json::json!(s))
        .map_err(|_| format!("invalid layout `{s}` (side-by-side|stacked|grid|main-stack)"))
}

fn parse_view(s: &str) -> Result<View, String> {
    match s {
        "tabs" => Ok(View::Tabs),
        "board" => Ok(View::Board),
        other => Err(format!("invalid view `{other}` (tabs|board)")),
    }
}

fn send_request(req: Request) -> Result<ResponseEnvelope, String> {
    use cmux_protocol::RequestEnvelope;
    use std::io::{BufRead, BufReader};

    let named = std::env::var_os(cmux_core::ipc::SOCKET_ENV).filter(|s| !s.is_empty());
    let stream = match named {
        Some(socket) => cmux_core::transport::connect(std::path::Path::new(&socket)).map_err(|e| {
            format!("no Mirador at {}={} ({e})", cmux_core::ipc::SOCKET_ENV, socket.to_string_lossy())
        })?,
        None => {
            let disc = cmux_core::ipc::read_discovery()
                .ok_or("Mirador is not running (no socket discovery file)")?;
            cmux_core::transport::connect(&disc.socket)
                .map_err(|e| format!("Mirador is not running ({e})"))?
        }
    };

    let envelope = RequestEnvelope { id: Some(1), req };
    let mut line = serde_json::to_vec(&envelope).map_err(|e| e.to_string())?;
    line.push(b'\n');

    let mut reader = BufReader::new(stream);
    reader.get_mut().write_all(&line).map_err(|e| e.to_string())?;
    reader.get_mut().flush().map_err(|e| e.to_string())?;

    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&response).map_err(|e| format!("bad response: {e}"))
}

fn render(resp: ResponseEnvelope, raw_json: bool, quiet: bool, empty_note: Option<&str>) -> Result<(), String> {
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "unknown error".into()));
    }
    let data = resp.data.unwrap_or(serde_json::Value::Null);
    if raw_json {
        println!("{}", serde_json::to_string_pretty(&data).unwrap());
        return Ok(());
    }
    match &data {
        serde_json::Value::Null => {
            if let Some(note) = empty_note {
                println!("{note}");
            }
        }
        serde_json::Value::Object(map) => {
            // Something to know about a command that still did its job: a
            // navigation whose page had not loaded in time.
            if let Some(note) = map.get("note").and_then(|v| v.as_str()) {
                eprintln!("mira: {note}");
            }
            if map.contains_key("note") && map.len() == 1 {
                // Only the note, said above.
            } else if map.contains_key("output") {
                // run --wait: print the command's output, adopt its exit code.
                if !quiet {
                    if let Some(out) = map.get("output").and_then(|v| v.as_str()) {
                        println!("{out}");
                    }
                }
                let code = map.get("exitCode").and_then(|v| v.as_i64()).unwrap_or(0);
                std::process::exit(code as i32);
            } else if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                println!("{text}");
            } else if map.contains_key("nodes") {
                render_page_snapshot(&data);
            } else if let Some(entries) = map.get("console").and_then(|v| v.as_array()) {
                let dropped = map["dropped"].as_u64().unwrap_or(0);
                if entries.is_empty() && dropped == 0 {
                    if let Some(note) = empty_note {
                        println!("{note}");
                    }
                }
                render_console(entries, dropped);
            } else if map.contains_key("cookies") {
                render_storage(&data);
            } else if let Some(request) = map.get("request") {
                render_request(request);
            } else if let Some(requests) = map.get("network").and_then(|v| v.as_array()) {
                let dropped = map["dropped"].as_u64().unwrap_or(0);
                if requests.is_empty() && dropped == 0 {
                    if let Some(note) = empty_note {
                        println!("{note}");
                    }
                }
                render_network(requests, dropped);
            } else if map.contains_key("value") {
                println!("{}", serde_json::to_string_pretty(&map["value"]).unwrap());
            } else if let Some(hosts) = map.get("hosts").and_then(|v| v.as_array()) {
                if hosts.is_empty() {
                    println!("(no Host entries in ~/.ssh/config)");
                }
                for h in hosts {
                    println!("{}", h.as_str().unwrap_or(""));
                }
            } else if let Some(shops) = map.get("shops") {
                let shops: Vec<cmux_protocol::Shop> =
                    serde_json::from_value(shops.clone()).map_err(|e| format!("bad response: {e}"))?;
                for line in shop_lines(&shops) {
                    println!("{line}");
                }
            } else if let (Some(shop), Some(url)) = (map.get("shop"), map.get("url").and_then(|v| v.as_str())) {
                let shop: cmux_protocol::ShopInfo =
                    serde_json::from_value(shop.clone()).map_err(|e| format!("bad response: {e}"))?;
                for line in added_shop_lines(&shop, url, map["teams"].as_u64().unwrap_or(0)) {
                    println!("{line}");
                }
            } else if let Some(computers) = map.get("computers").or_else(|| map.get("computer")) {
                // A list, or the one computer saved: a line each.
                let computers: Vec<cmux_core::config::Computer> = match computers {
                    serde_json::Value::Array(_) => serde_json::from_value(computers.clone()),
                    one => serde_json::from_value(one.clone()).map(|c| vec![c]),
                }
                .map_err(|e| format!("bad response: {e}"))?;
                if computers.is_empty() {
                    println!("(no computers saved: mira computer add <name> --host <host> --dir <dir>)");
                }
                for c in computers {
                    println!("{}\t{}\t{}", c.name, c.host, c.dir);
                }
            } else if let Some(check) = map.get("check") {
                let check: cmux_protocol::ComputerCheck =
                    serde_json::from_value(check.clone()).map_err(|e| format!("bad response: {e}"))?;
                for line in check_lines(&check) {
                    println!("{line}");
                }
                if check.agents.is_some() {
                    std::process::exit(1);
                }
            } else if map.contains_key("runs") {
                render_runs(&data);
            } else if let Some(accounts) = map.get("accounts") {
                let accounts: Vec<cmux_protocol::AccountUsage> =
                    serde_json::from_value(accounts.clone()).map_err(|e| format!("bad response: {e}"))?;
                // Two accounts of one harness are told apart by their labels.
                let labelled = |a: &cmux_protocol::AccountUsage| {
                    accounts.iter().filter(|b| b.harness == a.harness).count() > 1
                };
                for line in accounts.iter().flat_map(|a| usage_lines(a, labelled(a), now_ms() / 1000)) {
                    println!("{line}");
                }
            } else if map.contains_key("gpus") && map.contains_key("source") {
                let report: cmux_protocol::GpuReport =
                    serde_json::from_value(data.clone()).map_err(|e| format!("bad response: {e}"))?;
                for line in gpu_lines(&report) {
                    println!("{line}");
                }
            } else if let Some(agents) = map
                .get("agents")
                .and_then(|v| v.as_array())
                // A workspace snapshot carries its agents too.
                .filter(|_| !map.contains_key("tabs"))
            {
                render_agents(agents);
            } else if map.contains_key("subagents") {
                render_activity(&data);
            } else if let Some(saves) = map.get("saves") {
                render_saves(serde_json::from_value(saves.clone()).map_err(|e| format!("bad response: {e}"))?);
            } else if let Some(saved) = map.get("checkpoint") {
                let saved: cmux_protocol::Checkpoint =
                    serde_json::from_value(saved.clone()).map_err(|e| format!("bad response: {e}"))?;
                let names: Vec<&str> = saved.members.iter().map(|m| m.name.as_str()).collect();
                println!("saved {}: {}", saved.name, names.join(", "));
            } else if let Some(teams) = map.get("teams").and_then(|v| v.as_array()) {
                render_teams(teams);
            } else if let Some(cards) = map.get("cards") {
                render_cards(serde_json::from_value(cards.clone()).map_err(|e| format!("bad response: {e}"))?);
            } else if let Some(trail) = map.get("trail") {
                render_trail(serde_json::from_value(trail.clone()).map_err(|e| format!("bad response: {e}"))?);
            } else if let Some(action) = map.get("action") {
                render_action(serde_json::from_value(action.clone()).map_err(|e| format!("bad response: {e}"))?);
            } else if let Some(history) = map.get("history") {
                render_history(serde_json::from_value(history.clone()).map_err(|e| format!("bad response: {e}"))?);
            } else if let Some(members) = map.get("members").and_then(|v| v.as_array()) {
                for m in members {
                    println!(
                        "{:<14}  {:<10}  {}",
                        m["name"].as_str().unwrap_or(""),
                        m["outcome"].as_str().unwrap_or(""),
                        m["pane"].as_str().unwrap_or("")
                    );
                    // `team clear`, `team restart --resume`: why it was not done.
                    if let Some(why) = m["why"].as_str() {
                        println!("  {why}");
                    }
                }
            } else if let Some(view) = map
                .get("view")
                .and_then(|v| v.as_str())
                // A workspace snapshot says its view too.
                .filter(|_| !map.contains_key("tabs"))
            {
                println!("{view}");
            } else if let Some(paths) = map.get("paths").and_then(|v| v.as_array()) {
                // send-file: what was typed, a path a line.
                for p in paths {
                    println!("{}", p.as_str().unwrap_or(""));
                }
            } else if let Some(id) = map
                .get("paneId")
                .or_else(|| map.get("tabId"))
                .or_else(|| map.get("cardId"))
                .and_then(|v| v.as_str())
            {
                println!("{id}");
            } else if map.contains_key("tabs") {
                render_tabs(&data);
            } else {
                println!("{}", serde_json::to_string_pretty(&data).unwrap());
            }
        }
        // `diff --list-worktrees` answers with an array.
        serde_json::Value::Array(items)
            if items.first().is_some_and(|i| i.get("path").is_some()) =>
        {
            render_worktrees(items);
        }
        other => println!("{}", serde_json::to_string_pretty(other).unwrap()),
    }
    Ok(())
}

/// Running teams: a line per team, then one per member with its state.
fn render_saves(saves: Vec<cmux_protocol::Checkpoint>) {
    if saves.is_empty() {
        println!("(no saves — `mira team save` or `mira agent save` makes one)");
        return;
    }
    let now = now_ms();
    for s in saves {
        let what = s.team.as_deref().map_or_else(|| "agent".to_string(), |t| format!("team {t}"));
        let names: Vec<&str> = s.members.iter().map(|m| m.name.as_str()).collect();
        println!(
            "{:<14}  {:<14}  {:>4} ago  {}",
            s.name,
            what,
            cmux_core::tasks::span(now.saturating_sub(s.saved_at)),
            names.join(", ")
        );
    }
}

fn render_teams(teams: &[serde_json::Value]) {
    if teams.is_empty() {
        println!("(no teams running — `mira team start <team>` starts one)");
        return;
    }
    for line in team_lines(teams) {
        println!("{line}");
    }
}

/// A line per team, saying the host when it runs on a remote, then one per
/// member.
fn team_lines(teams: &[serde_json::Value]) -> Vec<String> {
    let mut lines = Vec::new();
    for t in teams {
        let on = t["remoteHost"].as_str().map(|h| format!("  on {h}")).unwrap_or_default();
        lines.push(format!("{}{on}  (tab {})", t["name"].as_str().unwrap_or(""), t["tabId"].as_str().unwrap_or("")));
        for m in t["members"].as_array().into_iter().flatten() {
            let status = match (m["state"].as_str(), m["status"].as_str()) {
                (Some("running"), Some("needsYou")) => "needs-you",
                (Some("running"), Some(s)) => s,
                (Some(state), _) => state,
                _ => "-",
            };
            let lead = if m["lead"].as_bool() == Some(true) { "  (lead)" } else { "" };
            lines.push(format!(
                "  {:<14}  {:<12}  {:<9}  {}{lead}",
                m["name"].as_str().unwrap_or(""),
                m["role"].as_str().unwrap_or(""),
                status,
                m["pane"].as_str().unwrap_or(""),
            ));
        }
    }
    lines
}

/// The board: a heading per column that has cards, then a line per card
/// with its agent, how long ago it last moved, and its title.
fn render_cards(cards: Vec<cmux_protocol::TaskCard>) {
    use cmux_protocol::TaskColumn::*;
    if cards.is_empty() {
        println!("(no tasks — they appear as agents are given them: `mira agent send`, `team start`)");
        return;
    }
    let now = now_ms();
    for (column, heading) in [(Todo, "To do"), (Doing, "Doing"), (NeedsYou, "Needs you"), (Done, "Done")] {
        let mut here = cards.iter().filter(|c| c.column == column).peekable();
        if here.peek().is_none() {
            continue;
        }
        println!("{heading}");
        for c in here {
            println!(
                "  {}  {:<14}  {:>4}  {}",
                c.id,
                c.assignee.as_deref().unwrap_or("-"),
                cmux_core::tasks::span(now.saturating_sub(c.updated_ms)),
                c.title,
            );
        }
    }
}

/// A recap: per tab, under its team's name or its title, what was done
/// and what needs you, each card with its agent and how long ago.
fn render_recap(recap: Vec<cmux_protocol::TaskRecap>, hours: u64) {
    if recap.is_empty() {
        println!("(nothing finished in the last {hours}h, and nothing waits on you)");
        return;
    }
    let now = now_ms();
    for (i, group) in recap.iter().enumerate() {
        if i > 0 {
            println!();
        }
        let heading = match (&group.title, &group.tab) {
            (Some(title), _) => title.clone(),
            (None, Some(tab)) => format!("tab {}", tab.chars().take(8).collect::<String>()),
            (None, None) => "no tab".to_string(),
        };
        println!("{heading}");
        for (label, cards) in [("Needs you", &group.waiting), ("Done", &group.done)] {
            if cards.is_empty() {
                continue;
            }
            println!("  {label}");
            for c in cards {
                println!(
                    "    {}  {:<14}  {:>4} ago  {}",
                    c.id,
                    c.assignee.as_deref().unwrap_or("-"),
                    cmux_core::tasks::span(now.saturating_sub(c.updated_ms)),
                    c.title,
                );
            }
        }
    }
}

/// What to do next, most pressing first: a line per card — why, its id,
/// its agent, how long ago and its title — then the command that acts on it.
fn render_next(steps: Vec<cmux_protocol::NextStep>) {
    use cmux_protocol::NextKind::*;
    if steps.is_empty() {
        println!("(nothing to do next: nothing waits on you, failed, or is in To do)");
        return;
    }
    let now = now_ms();
    for step in steps {
        let c = &step.card;
        // Read as `agent send` takes it; the hints use the pane, which
        // names the agent from any tab, as a name alone does only in its own.
        let agent = c.assignee.as_ref().map(|a| match &c.team {
            Some(team) => format!("{team}/{a}"),
            None => a.clone(),
        });
        let (label, note) = match step.kind {
            Answer => ("answer", String::new()),
            Fix => ("fix", format!("  ({} failed)", step.failing)),
            FollowUp => ("follow-up", format!("  (from {})", c.from)),
            Send => ("send", String::new()),
        };
        println!(
            "{label:<9}  {}  {:<20}  {:>4} ago  {}{note}",
            c.id,
            agent.as_deref().unwrap_or("-"),
            cmux_core::tasks::span(now.saturating_sub(c.updated_ms)),
            c.title,
        );
        let hint = match (step.kind, &c.pane) {
            (Answer, Some(pane)) => format!("mira focus {pane}"),
            (Fix, Some(pane)) => format!("mira agent trail {pane}"),
            (FollowUp | Send, Some(pane)) => format!("mira agent send {pane} --card {} \"<message>\"", c.id),
            _ => "mira task list --all".to_string(),
        };
        println!("{:11}{hint}", "");
    }
}

/// A trail: each turn's prompt and how long ago it began, then a line per
/// action — how long ago, how long it took, its status, its tool, what it
/// was about, and its id for `--detail`.
fn render_trail(trail: cmux_protocol::AgentTrail) {
    use cmux_protocol::ActionStatus::*;
    if trail.turns.is_empty() {
        println!("({})", trail.reason.as_deref().unwrap_or("no actions yet"));
        return;
    }
    let now = now_ms();
    let ago = |ms: Option<u64>| ms.map_or("-".to_string(), |ms| format!("{} ago", cmux_core::tasks::span(now.saturating_sub(ms))));
    for turn in trail.turns {
        println!("{:>8}  {}", ago(turn.started_ms), turn.prompt.as_deref().unwrap_or("(no prompt)"));
        for a in turn.actions {
            let mark = match a.status {
                Ok => "✓",
                Error => "✗",
                Running => "…",
                Interrupted => "-",
            };
            let took = a.duration_ms.map_or(String::new(), took);
            let exit = a.exit_code.filter(|&c| c != 0).map_or(String::new(), |c| format!("  (exit {c})"));
            println!("  {:>8}  {took:>6}  {mark} {:<10} {}{exit}  [{}]", ago(a.started_ms), a.tool, a.summary, a.id);
        }
    }
}

/// How long an action took: milliseconds, seconds, or minutes and up.
fn took(ms: u64) -> String {
    match ms {
        0..=999 => format!("{ms}ms"),
        1000..=59_999 => format!("{:.1}s", ms as f64 / 1000.0),
        _ => cmux_core::tasks::span(ms),
    }
}

/// One action in full: its input, then its output.
fn render_action(action: cmux_protocol::ActionDetail) {
    println!("{}  {}", action.tool, action.id);
    println!("--- input");
    println!("{}", action.input);
    println!("--- output{}", if action.is_error { " (error)" } else { "" });
    println!("{}", action.output.as_deref().unwrap_or("(no result yet)"));
}

/// The log: a line per event, oldest first, with how long ago it was.
fn render_history(history: Vec<cmux_protocol::TaskHistoryEntry>) {
    if history.is_empty() {
        println!("(no tasks yet)");
        return;
    }
    let now = now_ms();
    for entry in history {
        println!("{:>4} ago  {}", cmux_core::tasks::span(now.saturating_sub(entry.event.at_ms)), entry.summary);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Polls `pane`'s agent until it has worked and stopped since `started`,
/// then exits with what happened: 0 idle, 2 needs a person, 3 exited, 4
/// waiting on shells it left running in the background, 124 timed out.
/// Waits for a message `agent send` queued for `name` (`pane`), sent at
/// `sent_ms`, to be worked on, as long as `timeout` seconds in all. Typed,
/// its turn is the one it starts, not one the person's own prompt starts
/// meanwhile: once typed, as `agent_wait` from then. Handed to Codex, its
/// turn is the one that carried it, which the app matches by turn and
/// content: done when that turn ended, whatever other turns do
/// (`handoff::handed_wait`). Which it is can be known only once the
/// message's turn in the queue comes, so each look asks again. Exits as
/// `agent_wait` does: 3 when the message was dropped — the pane closed, or
/// its agent gone — and 124 at the timeout.
fn wait_queued(name: &str, pane: &str, id: u64, sent_ms: u64, timeout: u64) -> Result<(), String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
    loop {
        let resp = send_request(Request::AgentQueued { message_id: id })?;
        let data = resp.data.unwrap_or_default();
        if let Some(failed) = data["failed"].as_str() {
            eprintln!("{name}: {failed}");
            std::process::exit(1);
        }
        if data["handed"].as_bool() == Some(true) {
            let (status, since) = agent_status(pane)?;
            let end = cmux_core::handoff::handed_wait(
                data["finishedMs"].is_u64(),
                data["dropped"].as_bool() == Some(true),
                status,
                since,
                sent_ms,
            );
            let (code, what) = match end {
                // Ended by the message's turn, never by a status of shells.
                Some(cmux_core::handoff::WaitEnd::Idle | cmux_core::handoff::WaitEnd::Background) => {
                    (0, "finished".to_string())
                }
                Some(cmux_core::handoff::WaitEnd::NeedsYou) => (2, "is waiting on a person".to_string()),
                Some(cmux_core::handoff::WaitEnd::Exited) => (3, "stopped: Codex exited before it finished the message".to_string()),
                None if std::time::Instant::now() >= deadline => {
                    (124, format!("still not done with the message after {timeout}s"))
                }
                None => {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    continue;
                }
            };
            eprintln!("{name} {what}");
            std::process::exit(code);
        }
        if let Some(at) = data["deliveredMs"].as_u64() {
            let left = deadline.saturating_duration_since(std::time::Instant::now()).as_secs();
            return agent_wait(name, pane, at, left);
        }
        if data["ahead"].is_null() {
            eprintln!("{name} is gone: the message was dropped before it went in");
            std::process::exit(3);
        }
        if std::time::Instant::now() >= deadline {
            eprintln!("{name}: the message is still queued after {timeout}s, not delivered");
            std::process::exit(124);
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// `pane`'s agent's status, and since when (ms since the epoch); none
/// when it runs no agent.
fn agent_status(pane: &str) -> Result<(Option<cmux_protocol::AgentStatus>, Option<u64>), String> {
    let resp = send_request(Request::AgentList)?;
    let agents = resp.data.as_ref().and_then(|d| d["agents"].as_array().cloned()).unwrap_or_default();
    let me = agents.iter().find(|a| a["paneId"].as_str() == Some(pane));
    Ok((me.and_then(|a| serde_json::from_value(a["status"].clone()).ok()), me.and_then(|a| a["sinceMs"].as_u64())))
}

fn agent_wait(name: &str, pane: &str, started: u64, timeout: u64) -> Result<(), String> {
    use cmux_core::handoff::{Wait, WaitEnd};
    let mut wait = Wait { started_ms: started, seen_working: false };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout);
    loop {
        let resp = send_request(Request::AgentList)?;
        let agents = resp.data.as_ref().and_then(|d| d["agents"].as_array().cloned()).unwrap_or_default();
        let me = agents.iter().find(|a| a["paneId"].as_str() == Some(pane));
        let status = me.and_then(|a| serde_json::from_value(a["status"].clone()).ok());
        let since = me.and_then(|a| a["sinceMs"].as_u64());
        if let Some(end) = wait.observe(me.is_some(), status, since) {
            let (code, what) = match end {
                WaitEnd::Idle => (0, "finished".to_string()),
                WaitEnd::NeedsYou => (2, "is waiting on a person".to_string()),
                WaitEnd::Exited => (3, "exited".to_string()),
                // Its turn is over but a shell is not: said, rather than
                // waited out, because a shell whose end is never written
                // would hold the wait until its timeout.
                WaitEnd::Background => (
                    4,
                    me.and_then(|a| waiting_on(&a["background"]))
                        .map_or_else(|| "is waiting on a background shell".to_string(), |w| format!("is {w}")),
                ),
            };
            eprintln!("{name} {what}");
            std::process::exit(code);
        }
        if std::time::Instant::now() >= deadline {
            eprintln!("{name}: still not done after {timeout}s");
            std::process::exit(124);
        }
        std::thread::sleep(std::time::Duration::from_millis(1000));
    }
}

/// The teams this directory can start: `.mirador/teams`, then yours.
fn defined_teams(json: bool) -> Result<(), String> {
    let cwd = std::env::current_dir().ok();
    let catalog = cmux_core::roles::catalog(cwd.as_deref());
    if json {
        println!("{}", serde_json::to_string_pretty(&catalog.teams).map_err(|e| e.to_string())?);
        return Ok(());
    }
    if catalog.teams.is_empty() {
        println!("(no teams — add .mirador/teams/<name>.md to the repository)");
    }
    for t in &catalog.teams {
        let members: Vec<String> = t
            .members
            .iter()
            .map(|m| if m.count > 1 { format!("{}×{}", m.role, m.count) } else { m.role.clone() })
            .collect();
        let mut line = format!("{:<14}  {}", t.name, members.join(", "));
        if let Some(d) = &t.description {
            line.push_str(&format!("  — {d}"));
        }
        if let Some(p) = &t.problem {
            line.push_str(&format!("  (cannot start: {p})"));
        }
        println!("{line}");
    }
    Ok(())
}

/// The rest of `team import` and `team install` once the app answered:
/// the plan, then why nothing was installed, or what was.
fn finish_import(data: &serde_json::Value, yes: bool) -> Result<(), String> {
    let plan: cmux_protocol::TeamImportPlan =
        serde_json::from_value(data["plan"].clone()).map_err(|_| "the app sent no import plan")?;
    for line in shown_lines(import_plan_lines(&plan)) {
        println!("{line}");
    }
    if !yes {
        if plan.files.iter().any(|f| f.state == cmux_protocol::PlannedState::Conflict) {
            return Err("nothing was installed: a file above is already there with another text — \
                        import with --rename <prefix> to install the team beside it"
                .into());
        }
        return Err("nothing was installed: run it again with --yes to install it".into());
    }
    let written = plan.files.iter().filter(|f| f.state == cmux_protocol::PlannedState::New).count();
    println!("\nInstalled team `{}`: {written} file(s) written.", plan.team);
    match data["problem"].as_str() {
        Some(problem) => Err(format!("team `{}` cannot start: {problem}", plan.team)),
        None => Ok(()),
    }
}

/// `team install`'s two forms: `<shop>/<team>`, or a URL and a team.
fn install_source(from: &str, team: Option<&str>) -> Result<(String, String), String> {
    if let Some(team) = team {
        return Ok((from.into(), team.into()));
    }
    match from.split_once('/') {
        Some((shop, team)) if cmux_core::roles::is_name(shop) && cmux_core::roles::is_name(team) => Ok((shop.into(), team.into())),
        _ => Err(format!("`{from}` is not <shop>/<team>: give a listed shop and a team, or a URL and a team")),
    }
}

/// What `team install` says above the import plan: where the team comes
/// from, at which commit, and what trusting it means, through
/// [`shown_lines`]; the plan under it goes through it too.
fn install_lines(data: &serde_json::Value) -> Vec<String> {
    let text = |key: &str| data[key].as_str().unwrap_or_default().to_string();
    let (team, url, commit) = (text("team"), text("url"), text("commit"));
    let shop = data["shop"].as_str();
    let short = &commit[..commit.len().min(7)];
    let trust = match shop {
        Some(cmux_core::shop::OFFICIAL_NAME) => "\"in the official shop\" means reviewed, not safe".to_string(),
        Some(_) => "this one is from a shop you added".to_string(),
        None => format!("this one is from {url}"),
    };
    shown_lines(vec![
        format!("{team} {} from {} at {short}, {}", text("version"), shop.unwrap_or(&url), text("license")),
        format!("A team is prompts and permissions: {trust}. Read the roles before --yes."),
        String::new(),
    ])
}

/// `team show`: where the team comes from, then what each member may do,
/// the members, what they are told ([`told_lines`]), the cost, the flow
/// a phase at a time, the README as plain text, and the install's plan,
/// all of it through [`shown_lines`].
fn show_lines(d: &cmux_protocol::ShopTeamDetail) -> Vec<String> {
    let short = &d.commit[..d.commit.len().min(7)];
    let mut out = vec![
        format!("{} {} from {} at {short}, {}", d.team.name, d.team.version, d.shop.as_deref().unwrap_or(&d.url), d.team.license),
        d.team.description.clone(),
        String::new(),
        "What it may do:".into(),
    ];
    for m in &d.members {
        if m.risks.is_empty() {
            out.push(format!("  {}: nothing beyond what you allow yourself", m.name));
        } else {
            out.push(format!("  {}:", m.name));
            out.extend(m.risks.iter().map(|r| format!("    {r}")));
        }
    }
    if !d.required_skills.is_empty() {
        out.push(format!("  requires skills you must have: {}", d.required_skills.join(", ")));
    }
    out.push(String::new());
    out.push("Members:".into());
    for m in &d.members {
        let lead = d.team.members.iter().any(|t| t.name == m.name && t.lead);
        let runs = [Some(m.harness.label().to_string()), m.model.clone(), m.effort.clone()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let role = if m.builtin { format!("{} (built in)", m.role) } else { m.role.clone() };
        out.push(format!("  {:<14}  {:<24}  {runs}{}", m.name, role, if lead { "  (lead)" } else { "" }));
    }
    out.extend(told_lines(&d.members, d.charter.as_deref(), &d.ways, &d.shipped_skills));
    out.push(String::new());
    out.push(match (&d.cost, &d.cost_problem) {
        (Some(w), _) => match (w.start_usd, w.per_turn_floor_usd) {
            (Some(start), Some(floor)) => format!("Cost: about {} tokens of prompts, ≈ ${start:.4} to start, ≥ ${floor:.4} a turn", w.tokens),
            _ => format!("Cost: about {} tokens of prompts, not priced", w.tokens),
        },
        (None, problem) => format!("Cost: no estimate ({})", problem.as_deref().unwrap_or("unknown")),
    });
    out.push(String::new());
    out.push("How it works:".into());
    for phase in &d.flow.phases {
        let repeat = phase.repeat.as_deref().map(|r| format!(" (repeats {r})")).unwrap_or_default();
        out.push(format!("  {}{repeat}:", phase.name));
        for edge in d.flow.edges.iter().filter(|e| phase.edges.contains(&e.id)) {
            out.push(format!("    {} → {}: {}", edge.from, edge.to, edge.label));
        }
    }
    out.push(String::new());
    out.push("README:".into());
    out.extend(note_lines(&d.readme, "  "));
    out.push(String::new());
    out.extend(import_plan_lines(&d.plan));
    shown_lines(out)
}

/// What a shop team's members are told, as `team show` prints it: each
/// role's file once, the charter, the ways of working, then each skill
/// it ships with its `SKILL.md`, which Claude Code follows, and the
/// names of its other files.
fn told_lines(
    members: &[cmux_protocol::ShopMemberDetail],
    charter: Option<&str>,
    ways: &[cmux_protocol::ShopWayDetail],
    skills: &[cmux_protocol::ShopShippedSkill],
) -> Vec<String> {
    let text = |t: &str| -> Vec<String> {
        t.trim().lines().map(|l| format!("    {l}")).collect()
    };
    let mut out = Vec::new();
    for (i, m) in members.iter().enumerate() {
        if members[..i].iter().any(|o| o.role == m.role) {
            continue;
        }
        let who: Vec<&str> = members.iter().filter(|o| o.role == m.role).map(|o| o.name.as_str()).collect();
        let from = if m.builtin { " (built in)" } else { "" };
        out.push(String::new());
        out.push(format!("Role `{}`{from}, the file of {}:", m.role, who.join(", ")));
        out.extend(text(&m.prompt));
    }
    if let Some(charter) = charter {
        out.push(String::new());
        out.push("The charter, told to every member:".into());
        out.extend(text(charter));
    }
    for w in ways {
        let from = if w.builtin { "built in" } else { "the team's" };
        out.push(String::new());
        out.push(format!("Way of working `{}` ({from}), told to {}:", w.name, w.members.join(", ")));
        out.extend(text(&w.prompt));
    }
    for skill in skills {
        let used = if skill.members.is_empty() { "used by no member".into() } else { format!("used by {}", skill.members.join(", ")) };
        out.push(String::new());
        out.push(format!("Skill `{}` it ships, {used}:", skill.name));
        for f in &skill.files {
            match (&f.text, f.name.as_str()) {
                (Some(t), "SKILL.md") => {
                    out.push("  SKILL.md:".into());
                    out.extend(text(t));
                }
                (Some(_), name) => out.push(format!("  {name}")),
                (None, name) => out.push(format!("  {name} (not text, {} bytes)", f.bytes)),
            }
        }
    }
    out
}

/// A shop's text as `team show`, `team browse`, `team install` and
/// `shop add` print it, a line at a time: without the characters that would let it draw
/// over, reorder or hide what it says ([`shown`]). Every line goes
/// through it, since a README, a risk, a member's name or a flow's
/// label is the shop's text as much as a role's file is.
fn shown_lines(lines: Vec<String>) -> Vec<String> {
    lines.into_iter().map(|l| l.chars().filter(|&c| shown(c)).collect()).collect()
}

/// Text of many lines through [`shown_lines`], its newlines kept.
fn shown_text(text: &str) -> String {
    shown_lines(text.lines().map(String::from).collect()).join("\n")
}

/// Whether a shop's text is printed with `c`: not a control
/// character (a tab aside), which a terminal acts on, nor a bidi control
/// or a zero-width one, which reorder or hide the text around them.
fn shown(c: char) -> bool {
    let format = matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
        || matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}');
    c == '\t' || !(c.is_control() || format)
}

/// Note blocks as plain text, each line after `indent`.
fn note_lines(blocks: &[cmux_protocol::NoteBlock], indent: &str) -> Vec<String> {
    use cmux_protocol::{NoteBlock, NoteSpan};
    let text = |spans: &[NoteSpan]| -> String {
        spans
            .iter()
            .map(|s| match s {
                NoteSpan::Text { text } | NoteSpan::Strong { text } | NoteSpan::Em { text } => text.clone(),
                NoteSpan::Code { text } => format!("`{text}`"),
                NoteSpan::Link { text, href } => format!("{text} ({href})"),
            })
            .collect()
    };
    let mut out = Vec::new();
    for block in blocks {
        match block {
            NoteBlock::Heading { level, spans } => out.push(format!("{indent}{} {}", "#".repeat(usize::from(*level)), text(spans))),
            NoteBlock::Paragraph { spans } => out.push(format!("{indent}{}", text(spans))),
            NoteBlock::Image { alt, .. } => out.push(format!("{indent}{alt}")),
            NoteBlock::List { ordered, items } => {
                for (i, item) in items.iter().enumerate() {
                    let mark = if *ordered { format!("{}.", i + 1) } else { "-".into() };
                    out.push(format!("{indent}{mark} {}", text(item)));
                }
            }
            NoteBlock::Quote { blocks } => out.extend(note_lines(blocks, &format!("{indent}> "))),
            NoteBlock::Code { text, .. } => out.extend(text.lines().map(|l| format!("{indent}    {l}"))),
            NoteBlock::Rule => out.push(format!("{indent}---")),
        }
    }
    out
}

/// `team browse`: per shop a header (name, URL, short commit) or its
/// error, then per team its name, version and license, its description,
/// and a member a line with the lead marked, through [`shown_lines`].
fn browse_lines(browsed: &[cmux_protocol::BrowsedShop]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, shop) in browsed.iter().enumerate() {
        if i > 0 {
            out.push(String::new());
        }
        let commit = shop.commit.as_deref().map(|c| format!(" @ {}", &c[..c.len().min(7)])).unwrap_or_default();
        out.push(format!("{}  {}{commit}", shop.name, shop.url));
        if let Some(error) = &shop.error {
            out.extend(error.lines().map(|l| format!("  error: {l}")));
            continue;
        }
        if shop.teams.is_empty() {
            out.push("  (no teams)".into());
        }
        for team in &shop.teams {
            out.push(format!("  {}  {}  {}", team.name, team.version, team.license));
            out.push(format!("    {}", team.description));
            for m in &team.members {
                let runs = match (&m.harness, &m.model) {
                    (Some(h), Some(model)) => format!("{h}/{model}"),
                    (Some(h), None) => h.clone(),
                    (None, _) => "?".into(),
                };
                let lead = if m.lead { "  (lead)" } else { "" };
                out.push(format!("    {:<14}  {:<24}  {runs}{lead}", m.name, m.role));
            }
        }
    }
    shown_lines(out)
}

/// What `team import` writes, a file per line with what it finds there,
/// every file of each skill a shop's team brings too, since a skill's
/// scripts are run as they are; the built-ins it relies on; what each role it brings may use, only
/// what the role sets; then what to know before saying yes.
fn import_plan_lines(plan: &cmux_protocol::TeamImportPlan) -> Vec<String> {
    use cmux_protocol::{CatalogKind, PlannedState};
    let kind = |k: CatalogKind| match k {
        CatalogKind::Role => "role",
        CatalogKind::Way => "way",
        CatalogKind::Team => "team",
    };
    let place = if plan.target == cmux_protocol::RoleSource::Repo { "this repository" } else { "your config directory" };
    let state = |s: PlannedState| match s {
        PlannedState::New => "new",
        PlannedState::Same => "same",
        PlannedState::Conflict => "conflict",
    };
    let mut out = vec![format!("Team `{}`, into {place}:", plan.team)];
    for f in &plan.files {
        out.push(format!("  {:<8}  {:<5}  {:<20}  {}", state(f.state), kind(f.kind), f.name, f.path));
    }
    for f in &plan.skills {
        let name = format!("{}/{}", f.skill, f.file);
        out.push(format!("  {:<8}  {:<5}  {name:<20}  {}", state(f.state), "skill", f.path));
    }
    if !plan.skills.is_empty() {
        out.push("Skills are files Claude Code reads and scripts it runs: read every one above before --yes.".into());
    }
    if !plan.builtins.is_empty() {
        let names: Vec<String> = plan.builtins.iter().map(|b| format!("{} {}", kind(b.kind), b.name)).collect();
        out.push(format!("Ships with Mirador: {}", names.join(", ")));
    }
    for g in &plan.grants {
        let mut parts = vec![g.harness.label().to_string()];
        let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(", ") };
        for (what, value) in [("model", &g.model), ("effort", &g.effort), ("profile", &g.profile)] {
            if let Some(v) = value {
                parts.push(format!("{what} {v}"));
            }
        }
        if !g.tools_allow.is_empty() {
            parts.push(format!("allows {}", g.tools_allow.join(", ")));
        }
        if !g.tools_deny.is_empty() {
            parts.push(format!("denies {}", g.tools_deny.join(", ")));
        }
        if g.mira == Some(false) {
            parts.push("no mira unasked".into());
        }
        for (what, value) in [("MCP", &g.mcp), ("plugins", &g.plugins), ("skills", &g.skills)] {
            if let Some(v) = value {
                parts.push(format!("{what} only: {}", list(v)));
            }
        }
        out.push(format!("Role {}: {}", g.role, parts.join("; ")));
    }
    out.extend(plan.warnings.iter().map(|w| format!("Warning: {w}")));
    out
}

/// A team's weight, a member per line — name, role, model, tokens, the
/// floor per turn — then the team's, then what it leaves out.
fn render_team_weight(w: &cmux_protocol::TeamWeight) {
    let price = |start: Option<f64>, floor: Option<f64>| match (start, floor) {
        (Some(start), Some(floor)) => format!("≈ ${start:.4} to start, ≥ ${floor:.4} a turn"),
        _ => "no price".to_string(),
    };
    let what = |p: &cmux_protocol::PartWeight| {
        use cmux_protocol::PromptLayerKind::*;
        match (p.kind, &p.role) {
            (Role, Some(role)) => format!("role prompt: {role}"),
            (Role, None) => "role prompt".to_string(),
            (RoleWay, _) => "role's way".to_string(),
            (Team, _) => "place in the team".to_string(),
            (Charter, _) => "charter".to_string(),
            (TeamWay, _) => "team's way".to_string(),
        }
    };
    for s in &w.seats {
        let model = s.model.as_deref().unwrap_or("default");
        println!(
            "{:<14}  {:<16}  {:<22}  {:>8} tokens  {}",
            s.name,
            s.role,
            model,
            s.tokens,
            price(s.start_usd, s.per_turn_floor_usd)
        );
    }
    // With none priced, "no price" says it all.
    let unpriced = match w.unpriced {
        0 => String::new(),
        n if n as usize == w.seats.len() => String::new(),
        1 => " (1 member with no price left out)".to_string(),
        n => format!(" ({n} members with no price left out)"),
    };
    println!(
        "{:<14}  {:<16}  {:<22}  {:>8} tokens  {}{unpriced}",
        w.team,
        format!("{} members", w.seats.len()),
        "",
        w.tokens,
        price(w.start_usd, w.per_turn_floor_usd)
    );
    if let (true, Some(start)) = (w.over_budget, w.start_usd) {
        let dollars = |usd: f64| if usd >= 0.01 { format!("${usd:.2}") } else { format!("${usd:.4}") };
        let left_out = match w.unpriced {
            0 => String::new(),
            n => format!(" ({n} without a price not counted)"),
        };
        let trim = w.heaviest.first().map_or(String::new(), |p| {
            format!(" Heaviest: {} ({}), {:.0}%.", what(p), p.source, p.share * 100.0)
        });
        println!(
            "\nWarning: ≈ {} to start{left_out}, over your {} limit (teamCostWarnUsd).{trim}",
            dollars(start),
            dollars(w.warn_usd)
        );
    }
    println!("\nBy model");
    for m in &w.by_model {
        let model = m.model.as_deref().unwrap_or("default");
        // Claude Code's models name it; any other harness is said.
        let model = match m.harness {
            cmux_protocol::Harness::Claude => model.to_string(),
            h => format!("{model} ({})", format!("{h:?}").to_lowercase()),
        };
        println!(
            "  {:<28}  {:<24}  {:>8} tokens  {}",
            model,
            m.seats.join(", "),
            m.tokens,
            price(m.start_usd, m.per_turn_floor_usd)
        );
    }
    println!("\nHeaviest");
    for p in w.heaviest.iter().take(5) {
        // Copies of different sizes (Mirador's own part): their average.
        let each = p.tokens_per_copy.map_or(format!("~{}", p.tokens / p.copies.max(1) as u64), |n| n.to_string());
        println!(
            "  {:<32}  {:<34}  {:>5} × {:<2}  {:>8} tokens  {:>3.0}%",
            what(p),
            p.source,
            each,
            p.copies,
            p.tokens,
            p.share * 100.0
        );
    }
    println!();
    println!(
        "Tokens are Mirador's prompts to each member, estimated at 4 characters a token; \
         the first turn writes them to the prompt cache, and every turn reads them back from it \
         at least. Not counted: the harness's own \
         system prompt and tools, CLAUDE.md, MCP tool schemas, the conversation and all output. \
         Prices as of {}.",
        w.prices_checked
    );
}

/// Agents as a table, one per line: pane, status, harness, name (the
/// session's, else the role), model, and what it is blocked on when it is.
fn render_agents(agents: &[serde_json::Value]) {
    if agents.is_empty() {
        println!("(no agents — `mira agent new` starts one)");
        return;
    }
    for a in agents {
        let status = match a["status"].as_str() {
            Some("working") => "working",
            Some("needsYou") => "needs-you",
            Some("idle") => "idle",
            Some("background") => "background",
            _ => "-",
        };
        let mut line = format!(
            "{}  {:<10}  {:<11}  {:<12}  {}",
            a["paneId"].as_str().unwrap_or(""),
            status,
            a["harness"].as_str().unwrap_or("claude"),
            a["member"].as_str().or(a["name"].as_str()).or(a["role"].as_str()).unwrap_or("-"),
            a["model"].as_str().unwrap_or("default"),
        );
        if let Some(message) = a["message"].as_str() {
            line.push_str(&format!("  — {message}"));
        }
        // One at work has shells too, but does not wait on them.
        if let Some(waiting) = waiting_on(&a["background"]).filter(|_| status == "background") {
            line.push_str(&format!("  — {waiting}"));
        }
        println!("{line}");
    }
}

/// What an idle agent still waits on, in a few words: its background
/// shells, by what each runs.
fn waiting_on(background: &serde_json::Value) -> Option<String> {
    let shells: Vec<&str> = background.as_array()?.iter().filter_map(|b| b["summary"].as_str()).collect();
    let plural = if shells.len() == 1 { "" } else { "s" };
    (!shells.is_empty()).then(|| format!("waiting on {} background shell{plural}: {}", shells.len(), shells.join("; ")))
}

/// An agent's activity: the session's line, then one per subagent with
/// its state, progress, tokens, cost and how long it ran, then what they
/// cost together. A summary of what the agent itself reported (a Pi's or
/// an OpenCode's, `contextOnly`) is its model and context alone: it counted nothing else.
fn render_activity(data: &serde_json::Value) {
    for line in activity_lines(data) {
        println!("{line}");
    }
}

fn activity_lines(data: &serde_json::Value) -> Vec<String> {
    let mut lines = Vec::new();
    // Cents from a cent up, four decimals below; "-" for none priced, and
    // a "+" when some replies had no price and are not in it.
    let dollars = |usd: f64| if usd >= 0.01 { format!("${usd:.2}") } else { format!("${usd:.4}") };
    let cost = |v: &serde_json::Value| {
        let more = if v["unpriced"].as_bool() == Some(true) { "+" } else { "" };
        v["costUsd"].as_f64().map_or("-".to_string(), |usd| format!("{}{more}", dollars(usd)))
    };
    let tokens = |v: &serde_json::Value| {
        let n = v.as_u64().unwrap_or(0);
        match n {
            0..=999 => n.to_string(),
            1000..=999_999 => format!("{}k", n / 1000),
            _ => format!("{:.1}M", n as f64 / 1e6),
        }
    };
    let tasks = |s: &serde_json::Value| match s["tasks"].as_object() {
        Some(t) => format!("{}/{}", t["done"], t["total"]),
        None => "-".into(),
    };
    let s = &data["session"];
    if s["contextOnly"].as_bool() == Some(true) {
        let window = s["contextWindow"].as_u64().map_or(String::new(), |_| format!(" / {}", tokens(&s["contextWindow"])));
        lines.push(format!("session   ctx {}{window}  {}", tokens(&s["context"]), s["model"].as_str().unwrap_or("-")));
        return lines;
    }
    let mut line = format!(
        "session   {:<5}  {:>6} tok  {:>8}  ctx {:>5}  {}",
        tasks(s),
        tokens(&s["tokens"]),
        cost(s),
        tokens(&s["context"]),
        s["model"].as_str().unwrap_or("-"),
    );
    if let Some(current) = s["tasks"]["current"].as_str() {
        line.push_str(&format!("  — {current}"));
    }
    lines.push(line);
    let subagents = data["subagents"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if subagents.is_empty() {
        lines.push("(no subagents)".into());
    }
    for a in subagents {
        let secs = match (a["startedMs"].as_u64(), a["lastMs"].as_u64()) {
            (Some(start), Some(last)) => last.saturating_sub(start) / 1000,
            _ => 0,
        };
        lines.push(format!(
            "{:<8}  {:<5}  {:>6} tok  {:>8}  ctx {:>5}  {:>2}:{:02}  {}  {}",
            a["state"].as_str().unwrap_or("-"),
            tasks(a),
            tokens(&a["tokens"]),
            cost(a),
            tokens(&a["context"]),
            secs / 60,
            secs % 60,
            a["agentType"].as_str().unwrap_or("agent"),
            a["description"].as_str().unwrap_or(""),
        ));
    }
    let all: Vec<&serde_json::Value> = std::iter::once(s).chain(subagents).collect();
    let priced: Vec<f64> = all.iter().filter_map(|v| v["costUsd"].as_f64()).collect();
    let unpriced = all.iter().any(|v| v["unpriced"].as_bool() == Some(true));
    let spent = if priced.is_empty() { "-".to_string() } else { dollars(priced.iter().sum()) };
    lines.push(format!(
        "cost      {spent}{}  at API list prices for the tokens its transcripts record — on a Claude \
         subscription, what it would have cost, not what is billed{}",
        if unpriced && !priced.is_empty() { "+" } else { "" },
        if unpriced { "; some replies had no known price and are not in it" } else { "" },
    ));
    lines
}

/// `mira agent roles`: read from the config file, as the app reads it — no
/// running app needed.
fn agent_roles(json: bool) -> Result<(), String> {
    // This directory's roles: the pane's, since `mira` runs in it.
    let cwd = std::env::current_dir().ok();
    let catalog = cmux_core::roles::catalog(cwd.as_deref());
    if json {
        println!("{}", serde_json::to_string_pretty(&catalog).map_err(|e| e.to_string())?);
        return Ok(());
    }
    let source = |s: cmux_protocol::RoleSource| match s {
        cmux_protocol::RoleSource::Repo => "repo",
        cmux_protocol::RoleSource::Global => "yours",
        cmux_protocol::RoleSource::Config => "mirador.json",
        cmux_protocol::RoleSource::Builtin => "built-in",
    };
    if catalog.roles.is_empty() {
        println!(
            "(no roles — add .mirador/roles/<name>.md to the repository, or {})",
            cmux_core::config::config_dir().join("roles").join("<name>.md").display()
        );
    }
    for r in &catalog.roles {
        let mut model = r.model.clone().unwrap_or_else(|| "default model".into());
        if let Some(effort) = &r.effort {
            model.push_str(&format!(" · {effort}"));
        }
        let mut line = format!("{:<14}  {:<12}  {model:<21}  {:<12}", r.name, r.harness.label(), source(r.source));
        if let Some(profile) = &r.profile {
            line.push_str(&format!("  profile: {profile}"));
        }
        if let Some(way) = &r.way {
            line.push_str(&format!("  way: {way}"));
        }
        // What it is held to, when anything: `mcp: github`, `skills: none`.
        let list = |l: &Vec<String>| if l.is_empty() { "none".to_string() } else { l.join(",") };
        for (field, value) in [("mcp", &r.mcp), ("plugins", &r.plugins), ("skills", &r.skills)] {
            if let Some(v) = value {
                line.push_str(&format!("  {field}: {}", list(v)));
            }
        }
        if let Some(t) = &r.tools {
            line.push_str(&format!("  tools: +{} -{}", t.allow.len(), t.deny.len()));
        }
        if let Some(d) = &r.description {
            line.push_str(&format!("  — {d}"));
        }
        if r.problem.is_some() {
            line.push_str("  (cannot start: see below)");
        }
        println!("{}", line.trim_end());
    }
    if !catalog.ways.is_empty() {
        println!();
        println!("Ways of working:");
        for w in &catalog.ways {
            let line = format!(
                "  {:<14}  {:<12}  {}",
                w.name,
                source(w.source),
                w.description.as_deref().unwrap_or("")
            );
            println!("{}", line.trim_end());
        }
    }
    for p in &catalog.problems {
        eprintln!("warning: {p}");
    }
    Ok(())
}

/// Worktrees as a table: the current one marked, so `mira diff --worktree`
/// can be fed straight from the first column.
fn render_worktrees(items: &[serde_json::Value]) {
    let name = |w: &serde_json::Value| match w["branch"].as_str() {
        Some(branch) => branch.to_string(),
        // Detached or bare: there is no branch to name it by, so show what
        // there is — and it is still selectable by path.
        None => match w["head"].as_str() {
            Some(head) => format!("(detached {head})"),
            None => "(bare)".to_string(),
        },
    };
    let width = items.iter().map(|w| name(w).chars().count()).max().unwrap_or(0);
    for w in items {
        let mut tags: Vec<&str> = Vec::new();
        if w["main"].as_bool() == Some(true) {
            tags.push("main");
        }
        if w["locked"].as_bool() == Some(true) {
            tags.push("locked");
        }
        if w["prunable"].as_bool() == Some(true) {
            tags.push("prunable");
        }
        let suffix = if tags.is_empty() {
            String::new()
        } else {
            format!("  [{}]", tags.join(", "))
        };
        println!(
            "{} {:width$}  {}{}",
            if w["current"].as_bool() == Some(true) { "*" } else { " " },
            name(w),
            w["path"].as_str().unwrap_or(""),
            suffix,
        );
    }
}

/// `error  app.js:12:5  TypeError: x is undefined`, one per entry.
fn render_console(entries: &[serde_json::Value], dropped: u64) {
    if dropped > 0 {
        println!("({dropped} earlier entries dropped)");
    }
    for entry in entries {
        let source = entry["source"].as_str().map(|s| format!("{s}  ")).unwrap_or_default();
        println!(
            "{:<5}  {source}{}",
            entry["level"].as_str().unwrap_or(""),
            entry["message"].as_str().unwrap_or("")
        );
    }
}

/// `  3  GET     200  142ms  https://…/api/items`, one per request; a
/// failed one says why in place of its status, one still waiting `…`.
fn render_network(requests: &[serde_json::Value], dropped: u64) {
    if dropped > 0 {
        println!("({dropped} earlier requests dropped)");
    }
    for request in requests {
        let status = match (request["error"].as_str(), request["status"].as_u64()) {
            (Some(error), _) => error.to_string(),
            (None, Some(status)) => status.to_string(),
            (None, None) => "…".into(),
        };
        let duration = request["duration"].as_u64().map(|ms| format!("{ms}ms")).unwrap_or_else(|| "…".into());
        println!(
            "{:>3}  {:<7} {:>3}  {:>5}  {}",
            request["id"].as_u64().unwrap_or(0),
            request["method"].as_str().unwrap_or(""),
            status,
            duration,
            request["url"].as_str().unwrap_or("")
        );
    }
}

/// Cookies, localStorage and sessionStorage, a section each:
/// `  sid=abc123  localhost /  session  HttpOnly SameSite=Lax`.
fn render_storage(data: &serde_json::Value) {
    let text = |value: &serde_json::Value| value.as_str().unwrap_or("").to_string();
    // Each area: its lines, or `(none)`, or why it could not be read.
    let section = |title: String, area: &serde_json::Value, line: &dyn Fn(&serde_json::Value) -> String| {
        println!("{title}");
        if let Some(error) = area["error"].as_str() {
            println!("  (not readable: {error})");
            return;
        }
        let entries = area["entries"].as_array().cloned().unwrap_or_default();
        if entries.is_empty() {
            println!("  (none)");
        }
        for entry in &entries {
            println!("  {}", line(entry));
        }
        if let Some(omitted) = area["omitted"].as_u64() {
            println!("  ({omitted} more not shown)");
        }
    };
    section(format!("Cookies — {}", text(&data["url"])), &data["cookies"], &|c| {
        let mut flags = Vec::new();
        if c["httpOnly"].as_bool() == Some(true) {
            flags.push("HttpOnly".to_string());
        }
        if c["secure"].as_bool() == Some(true) {
            flags.push("Secure".to_string());
        }
        // WebKit reports no policy as None: only Lax and Strict say something.
        if let Some(same_site) = c["sameSite"].as_str().filter(|s| *s != "None") {
            flags.push(format!("SameSite={same_site}"));
        }
        let expires = c["expires"].as_str().unwrap_or("session");
        format!(
            "{}={}  {} {}  {expires}  {}",
            text(&c["name"]),
            text(&c["value"]),
            text(&c["domain"]),
            text(&c["path"]),
            flags.join(" ")
        )
        .trim_end()
        .to_string()
    });
    let origin = text(&data["origin"]);
    let pair = |e: &serde_json::Value| format!("{} = {}", text(&e[0]), text(&e[1]));
    section(format!("localStorage — {origin}"), &data["local"], &pair);
    section(format!("sessionStorage — {origin}"), &data["session"], &pair);
}

/// One request, as a browser's developer tools show it: what was asked,
/// what came back, each section left out when it has nothing in it.
fn render_request(request: &serde_json::Value) {
    let text = |key: &str| request[key].as_str().unwrap_or("");
    println!("{} {}", text("method"), text("url"));
    let outcome = match (request["error"].as_str(), request["status"].as_u64()) {
        (Some(error), _) => error.to_string(),
        (None, Some(status)) => format!("{status} {}", text("statusText")).trim_end().to_string(),
        (None, None) => "waiting".into(),
    };
    let mut line = vec![outcome, text("type").to_string()];
    if let Some(ms) = request["duration"].as_u64() {
        line.push(format!("{ms}ms"));
    }
    line.push(text("time").to_string());
    println!("{}", line.join(" · "));
    let headers = |out: &mut Vec<String>, title: &str, key: &str| {
        if let Some(headers) = request[key].as_object().filter(|h| !h.is_empty()) {
            out.push(title.into());
            for (name, value) in headers {
                out.push(format!("  {name}: {}", value.as_str().unwrap_or("")));
            }
        }
    };
    let body = |out: &mut Vec<String>, title: &str, key: &str| {
        let Some(body) = request[key].as_str().filter(|b| !b.is_empty()) else {
            return;
        };
        out.push(title.into());
        out.extend(body.lines().map(|line| format!("  {line}")));
        if let Some(omitted) = request[format!("{key}Omitted")].as_u64() {
            out.push(format!("  … {omitted} more bytes not kept"));
        }
    };
    let mut asked = Vec::new();
    headers(&mut asked, "Request headers", "requestHeaders");
    body(&mut asked, "Request body", "requestBody");
    let mut answered = Vec::new();
    headers(&mut answered, "Response headers", "responseHeaders");
    let title = match request["size"].as_u64() {
        Some(size) => format!("Response body ({size} bytes)"),
        None => "Response body".into(),
    };
    body(&mut answered, &title, "responseBody");
    for section in [asked, answered].iter().filter(|s| !s.is_empty()) {
        println!();
        for line in section {
            println!("{line}");
        }
    }
}

fn render_page_snapshot(data: &serde_json::Value) {
    println!(
        "{} — {}",
        data["title"].as_str().unwrap_or(""),
        data["url"].as_str().unwrap_or("")
    );
    for node in data["nodes"].as_array().unwrap_or(&Vec::new()) {
        let mut extras = Vec::new();
        if let Some(t) = node["type"].as_str() {
            extras.push(format!("type={t}"));
        }
        if let Some(v) = node["value"].as_str() {
            extras.push(format!("value=\"{v}\""));
        }
        if let Some(h) = node["href"].as_str() {
            extras.push(format!("href={h}"));
        }
        if node["checked"].as_bool() == Some(true) {
            extras.push("checked".into());
        }
        if node["disabled"].as_bool() == Some(true) {
            extras.push("disabled".into());
        }
        println!(
            "[{}] <{}> \"{}\"{}{}",
            node["id"],
            node["tag"].as_str().unwrap_or(""),
            node["text"].as_str().unwrap_or(""),
            if extras.is_empty() { "" } else { " " },
            extras.join(" ")
        );
        // A select's choices, under it: what `fill` takes.
        for option in node["options"].as_array().into_iter().flatten() {
            println!(
                "      option \"{}\" value=\"{}\"{}",
                option["text"].as_str().unwrap_or(""),
                option["value"].as_str().unwrap_or(""),
                if option["selected"].as_bool() == Some(true) { " selected" } else { "" }
            );
        }
        if let Some(more) = node["moreOptions"].as_u64() {
            println!("      … {more} more options");
        }
    }
}

fn render_runs(data: &serde_json::Value) {
    for run in data["runs"].as_array().unwrap_or(&Vec::new()) {
        let status = match (run["finishedMs"].as_u64(), run["exitCode"].as_i64()) {
            (None, _) => "running".to_string(),
            (Some(_), Some(0)) => "ok".to_string(),
            (Some(_), Some(code)) => format!("exit {code}"),
            (Some(_), None) => "finished".to_string(),
        };
        let duration = match (run["startedMs"].as_u64(), run["finishedMs"].as_u64()) {
            (Some(s), Some(f)) => format!("{:.1}s", (f.saturating_sub(s)) as f64 / 1000.0),
            _ => "…".to_string(),
        };
        println!(
            "{:<10} {:>8}  {}  [{}]",
            status,
            duration,
            run["command"].as_str().unwrap_or(""),
            run["paneId"].as_str().unwrap_or(""),
        );
    }
}

/// A shop a line: name and URL, the official one marked.
fn shop_lines(shops: &[cmux_protocol::Shop]) -> Vec<String> {
    shops
        .iter()
        .map(|s| match s.name == cmux_core::shop::OFFICIAL_NAME && s.url == cmux_core::shop::OFFICIAL_URL {
            true => format!("{}\t{}\t(official)", s.name, s.url),
            false => format!("{}\t{}", s.name, s.url),
        })
        .collect()
}

/// `mira shop check`, run here with no Mirador: a shop's CI has none.
fn shop_check(dir: &std::path::Path, write: bool, base: Option<&str>) -> Result<(), String> {
    let check = cmux_core::shop::check_shop(dir, write, base);
    let lines = shop_check_lines(&check, write);
    for line in &lines {
        println!("{line}");
    }
    match check.problems.is_empty() && !check.index_stale {
        true => Ok(()),
        false => Err(format!("the shop at {} does not pass", dir.display())),
    }
}

/// `mira shop new`: the files written, and what is left to do.
fn shop_new(dir: &std::path::Path, new: &cmux_core::shop::NewShop) -> Result<(), String> {
    let (shop, written) = cmux_core::shop::new_shop(dir, new)?;
    println!("Wrote shop `{}` in {}:", shop.name, dir.display());
    for file in written {
        println!("  {file}");
    }
    println!("Next:");
    println!("  cd {} && git init -b main && git add -A && git commit -m \"Start the shop\"", cd_word(dir));
    println!("  add a LICENSE file with the {} license's text", shop.license);
    println!("  push it to a git host, then: mira shop add <its URL>");
    Ok(())
}

/// `mira team publish`: the commit, then unless `no_push` the push and the
/// pull request, each in the person's terminal.
fn team_publish(
    dir: &std::path::Path,
    bundle: &cmux_core::team_bundle::Bundle,
    bump: cmux_core::shop::Bump,
    description: Option<&str>,
    no_push: bool,
) -> Result<(), String> {
    // Skills are looked for here, where the person runs publish: the
    // installed team's copy as this folder's catalog has it, this project's,
    // then each Claude Code account's. The app exported the bundle from
    // this pane's directory too.
    let cwd = std::env::current_dir().map_err(|e| format!("could not read this folder: {e}"))?;
    let catalog = cmux_core::roles::catalog(Some(&cwd));
    let sources = cmux_core::shop::SkillSources::here(&catalog, &bundle.team, &cwd);
    let skills = cmux_core::shop::skills_to_publish(bundle, &sources)?;
    let done = cmux_core::shop::publish_branch(dir, bundle, &skills, bump, description)?;
    let from = match &done.published.old_version {
        None => "new to the shop".to_string(),
        Some(old) => format!("from {old}"),
    };
    println!("Published `{}` {} ({from}) in {}:", bundle.team, done.published.version, dir.display());
    for file in &done.published.written {
        println!("  {file}");
    }
    for file in &done.published.removed {
        println!("  {file} (removed: no role names its skill now)");
    }
    for (skill, from) in &skills.from {
        println!("Skill {skill} from {}", from.display());
    }
    if !skills.required.is_empty() {
        println!("Required, not shipped: {}", skills.required.join(", "));
    }
    println!("Committed {} on branch {}", &done.commit[..done.commit.len().min(12)], done.branch);
    // origin is the author's fork, and a merged pull request lands in the
    // shop itself: a pull from origin would not bring the team back.
    let back = done.was_on.as_deref().unwrap_or("<the shop's default branch>");
    println!("The clone is now on {}. Before the next publish, bring {back} up to date with the shop itself:", done.branch);
    if !cmux_core::shop::has_remote(dir, "upstream") {
        println!("  cd {} && git remote add upstream <the shop's URL>", cd_word(dir));
    }
    println!("  cd {} && git switch {back} && git pull upstream {back}", cd_word(dir));
    println!("  (on GitHub, gh repo sync updates your fork from the shop; then git pull)");
    // Skills from the person's own folders were never read for a shop:
    // they are read in the clone first, so never pushed unasked.
    if !skills.outside.is_empty() {
        let dirs: Vec<String> = skills.outside.iter().map(|d| d.display().to_string()).collect();
        println!("Not pushed: skills came from {}.", dirs.join(", "));
        println!("Read {}/skills/ in the clone before you push it.", done.published.folder);
    }
    if no_push || !skills.outside.is_empty() {
        println!("Next: cd {} && git push -u origin {}", cd_word(dir), done.branch);
        return Ok(());
    }
    cmux_core::shop::push(dir, &done.branch)?;
    let host = cmux_core::shop::origin_host(dir).unwrap_or_default();
    let on_path = |program: &str| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        cmux_core::external_editor::find_on_path(program, &path, &["", ".exe", ".cmd"]).is_some()
    };
    let tool: Option<(&str, Vec<&str>)> = if host == "github.com" && on_path("gh") {
        // No --head: with it gh looks for the branch in the shop itself,
        // not in the fork the push just set as its upstream.
        Some(("gh", vec!["pr", "create", "--fill"]))
    } else if host.contains("gitlab") && on_path("glab") {
        Some(("glab", vec!["mr", "create", "--fill"]))
    } else {
        None
    };
    let Some((program, args)) = tool else {
        println!("Pushed {}: open a pull request from it on {}", done.branch, if host.is_empty() { "your shop's host" } else { &host });
        return Ok(());
    };
    // In the person's terminal: it may ask where the pull request goes.
    let status = std::process::Command::new(program)
        .args(&args)
        .current_dir(dir)
        .status()
        .map_err(|e| format!("could not run {program}: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("{program} could not open the pull request: open one from branch {}", done.branch)),
    }
}

/// `dir` as `cd` takes it in the person's shell: as it is when it is
/// plain, quoted when it holds a space or anything else a shell reads.
fn cd_word(dir: &std::path::Path) -> String {
    let dir = dir.display().to_string();
    match dir.chars().all(|c| c.is_alphanumeric() || "/._-+:@,".contains(c)) {
        true => dir,
        false => cmux_core::pty::shell::quote_arg(&dir),
    }
}

/// Each problem on its own line, or one line saying the shop passes.
fn shop_check_lines(check: &cmux_core::shop::ShopCheck, write: bool) -> Vec<String> {
    let mut lines = check.problems.clone();
    if check.index_stale {
        lines.push(match write {
            true => "index.json: not written while the shop has other problems".into(),
            false => "index.json: not what the team folders give: run mira shop check --write".into(),
        });
    }
    if lines.is_empty() {
        let name = check.name.as_deref().unwrap_or("?");
        let teams = if check.teams == 1 { "1 team".to_string() } else { format!("{} teams", check.teams) };
        lines.push(format!("ok: shop `{name}`, {teams}"));
    }
    lines
}

/// What `shop add` added, as its shop.json says, through [`shown_lines`].
fn added_shop_lines(shop: &cmux_protocol::ShopInfo, url: &str, teams: u64) -> Vec<String> {
    let by = shop.maintainer.as_deref().map(|m| format!(", by {m}")).unwrap_or_default();
    let teams = if teams == 1 { "1 team".to_string() } else { format!("{teams} teams") };
    shown_lines(vec![
        format!("Added shop `{}`{by}: {}", shop.name, shop.description),
        format!("  {teams}, license {}", shop.license),
        format!("  {url}"),
    ])
}

/// A computer's test as `mira computer test` shows it, a line each, as
/// the computers pane does: reached and its system, its directory, and
/// whether agents can run there or why not.
fn check_lines(check: &cmux_protocol::ComputerCheck) -> Vec<String> {
    vec![
        format!("reached: {}", check.system),
        format!("directory: {}", if check.dir_found { "found" } else { "not found" }),
        match &check.agents {
            None => "agents: can run there".to_string(),
            Some(why) => format!("agents: cannot run there: {why}"),
        },
    ]
}

/// An account as `mira usage` shows it: who it is, then its limits, then
/// what it used. `labelled` when another account of its harness is listed
/// too, so its label follows the harness. `now` is in Unix seconds, as
/// `resets_at` is.
fn usage_lines(account: &cmux_protocol::AccountUsage, labelled: bool, now: u64) -> Vec<String> {
    use cmux_protocol::Login;
    let login = match account.login {
        Login::Subscription => "subscription",
        Login::ApiKey => "API key",
        Login::PlanOrApiKey => "plan or API key",
        Login::None => "not signed in",
    };
    let plan = account.plan.as_deref().map(|p| format!(" ({p})")).unwrap_or_default();
    let email = account.email.as_deref().map(|e| format!(" · {e}")).unwrap_or_default();
    let provider = account.provider.as_deref().map(|p| format!(" · via {p}")).unwrap_or_default();
    let note = account.note.as_deref().map(|n| format!(" · {n}")).unwrap_or_default();
    let label = account.label.as_deref().filter(|_| labelled).map(|l| format!(" ({l})")).unwrap_or_default();
    let mut lines = vec![format!("{}{label} — {login}{plan}{email}{provider}{note}", account.harness.label())];
    for w in &account.limits {
        let resets = match w.resets_at {
            Some(at) if at > now => format!(", resets in {}", until(at - now)),
            Some(_) => ", reset since".to_string(),
            None => String::new(),
        };
        if w.limit_reached {
            lines.push(format!("  {} limit reached{resets}", w.name));
        } else {
            lines.push(format!("  {} {}% used{resets}", w.name, w.used_percent.round()));
        }
    }
    if let Some(at) = account.as_of.filter(|_| !account.limits.is_empty()) {
        lines.push(format!("  as of {}", cmux_core::usage::local_clock(at)));
    }
    if let Some(note) = &account.limits_note {
        lines.push(format!("  {note}"));
    }
    for (name, t) in [("last 5h", &account.five_hours), ("last 7d", &account.seven_days)] {
        let cost = t.cost.map(|c| format!(" · ${c:.2}")).unwrap_or_default();
        lines.push(format!("  {name}: {} tokens{cost}", count(t.input + t.cache_write + t.cache_read + t.output)));
    }
    lines
}

/// The GPUs as `mira gpu` shows them: a line per GPU with what its tool
/// gives, then a line per process holding it, then why the readings stop
/// short, if they do.
fn gpu_lines(report: &cmux_protocol::GpuReport) -> Vec<String> {
    let gib = |bytes: u64| format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    let mut lines = Vec::new();
    for gpu in &report.gpus {
        let mut readings = Vec::new();
        if let Some(util) = gpu.utilization_percent {
            readings.push(format!("{}% busy", util.round()));
        }
        match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            (Some(used), Some(total)) => readings.push(format!("{} / {} GiB", gib(used), gib(total))),
            (Some(used), None) => readings.push(format!("{} GiB in use", gib(used))),
            (None, Some(total)) => readings.push(format!("{} GiB", gib(total))),
            (None, None) => {}
        }
        if let Some(temp) = gpu.temperature_c {
            readings.push(format!("{}°C", temp.round()));
        }
        let readings = if readings.is_empty() { String::new() } else { format!(" — {}", readings.join(" · ")) };
        lines.push(format!("GPU {} {}{readings}", gpu.index, gpu.name));
        for p in &gpu.processes {
            let memory = p.memory_used_bytes.map(|m| format!(" · {} GiB", gib(m))).unwrap_or_default();
            lines.push(format!("  {} {}{memory}", p.pid, p.name));
        }
    }
    if let Some(error) = &report.error {
        lines.push(error.clone());
    }
    lines
}

/// How long until a reset, to the two largest units: `3d 4h`, `2h 5m`, `9m`.
fn until(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{m}m"),
        (0, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

/// A token count short enough to read: `950`, `12.3K`, `7.4M`, `1.0B`.
fn count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

fn render_tabs(data: &serde_json::Value) {
    let active = data["activeTab"].as_str().unwrap_or("");
    for tab in data["tabs"].as_array().unwrap_or(&Vec::new()) {
        let marker = if tab["id"] == active { "*" } else { " " };
        println!(
            "{} {}  {}  [{}]",
            marker,
            tab["id"].as_str().unwrap_or(""),
            tab["title"].as_str().unwrap_or(""),
            tab["cwd"].as_str().unwrap_or(""),
        );
        print_panes(&tab["root"], tab["focusedPane"].as_str().unwrap_or(""), 4);
    }
}

fn print_panes(node: &serde_json::Value, focused: &str, indent: usize) {
    if let Some(pane) = node["paneId"].as_str() {
        let marker = if pane == focused { "▸" } else { " " };
        println!("{}{} pane {}", " ".repeat(indent), marker, pane);
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            print_panes(child, focused, indent + 2);
        }
    }
}

fn print_osc_notify(title: Option<&str>, body: &str) -> Result<(), String> {
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
    let mut out = std::io::stdout();
    write!(
        out,
        "\x1b]777;notify;{};{}\x1b\\",
        clean(title.unwrap_or("")),
        clean(body)
    )
    .map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())
}

/// The pane we are running inside, from the environment every pane's
/// processes inherit. Works on every platform and through nesting (tmux,
/// subshells, agent hooks). When the environment is lost — `sudo`, a
/// detached screen — unix falls back to the tty lookup below; from a remote
/// host neither applies and the OSC form of `mira notify` is the answer.
fn own_pane() -> Option<String> {
    std::env::var(cmux_core::pty::PANE_ENV)
        .ok()
        .filter(|id| !id.is_empty())
}

/// The tty of our parent process (the shell/agent inside a Mirador pane) —
/// our own stdio may be pipes when invoked as a hook.
#[cfg(unix)]
fn own_tty() -> Option<String> {
    let ppid = std::os::unix::process::parent_id();
    let output = std::process::Command::new("ps")
        .args(["-o", "tty=", "-p", &ppid.to_string()])
        .output()
        .ok()?;
    let tty = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if tty.is_empty() || tty.contains('?') {
        None
    } else {
        Some(tty)
    }
}

#[cfg(not(unix))]
fn own_tty() -> Option<String> {
    None
}

#[allow(clippy::too_many_arguments)]
fn hold(
    pane: String,
    socket: std::path::PathBuf,
    cwd: Option<String>,
    cols: u16,
    rows: u16,
    command: Option<String>,
    ssh: Option<String>,
    ssh_command: Option<String>,
) -> Result<(), String> {
    use cmux_core::hold::server::{serve, HoldConfig, Program};
    // Nothing inherited survives: on macOS a socket becomes close-on-exec
    // only after it exists, so a holder launched while the app was opening
    // a connection to *another* holder can inherit that connection — and,
    // living for days, keep it open after the app quits, so that holder
    // thinks a client is still reading and its child blocks on a full
    // socket. Nothing above stderr is ours yet, so all of it goes.
    #[cfg(unix)]
    close_inherited_fds();
    // A session of its own: no controlling terminal to hang it up, and out
    // of the app's process group, so neither the app quitting nor a signal
    // to its group reaches the shell this holds. (On Windows the app starts
    // the holder detached instead — see `hold::launch` — and handles are
    // not inherited unless marked so, which none of the app's are.)
    #[cfg(unix)]
    unsafe {
        libc::setsid();
    }
    let program = match (command, ssh) {
        (Some(cmd), _) => Program::Command(cmd),
        (None, Some(host)) => Program::Ssh(host, ssh_command),
        (None, None) => Program::Shell,
    };
    let code = serve(HoldConfig {
        pane,
        socket,
        cwd,
        cols,
        rows,
        program,
        replay_bytes: HoldConfig::DEFAULT_REPLAY_BYTES,
        exited_grace: HoldConfig::DEFAULT_EXITED_GRACE,
    })
    .map_err(|e| e.to_string())?;
    std::process::exit(code.unwrap_or(1));
}

/// Closes every descriptor above stderr. Runs first thing in a holder,
/// before any thread exists or any file of its own is open.
#[cfg(unix)]
fn close_inherited_fds() {
    let max = match unsafe { libc::sysconf(libc::_SC_OPEN_MAX) } {
        n if n > 0 => (n as i32).min(65_536),
        _ => 4096,
    };
    for fd in 3..max {
        unsafe {
            libc::close(fd);
        }
    }
}

#[cfg(unix)]
fn hold_start(pane: &str, command: &str) -> Result<(), String> {
    use cmux_core::hold::{self, server::Program};
    let mira = std::env::current_exe().map_err(|e| e.to_string())?;
    hold::launch(
        &mira,
        pane,
        &hold::socket_path(pane),
        None,
        80,
        24,
        &Program::Command(command.into()),
    )
    .map_err(|e| e.to_string())
}

/// Nothing answering is nothing to end: not an error.
#[cfg(unix)]
fn hold_end(pane: &str) -> Result<(), String> {
    if cmux_core::hold::end(pane, std::time::Duration::from_secs(10)) {
        Ok(())
    } else {
        Err(format!("the holder of {pane} still answers"))
    }
}

#[cfg(not(unix))]
fn hold_end(_pane: &str) -> Result<(), String> {
    Err("__hold-end is not available on Windows".into())
}

#[cfg(not(unix))]
fn hold_start(_pane: &str, _command: &str) -> Result<(), String> {
    Err("__hold-start is not available on Windows".into())
}

/// Set by SIGWINCH; the input loop sends the new size.
#[cfg(unix)]
static RESIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set before `attach` detaches, so the holder hanging up after is not
/// taken for the session being lost.
#[cfg(unix)]
static DETACHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_winch(_: libc::c_int) {
    RESIZED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// The terminal's settings before raw mode, put back on every way out.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct Cooked(libc::termios);

#[cfg(unix)]
impl Cooked {
    fn restore(&self) {
        unsafe {
            libc::tcsetattr(0, libc::TCSANOW, &self.0);
        }
    }
}

#[cfg(unix)]
fn terminal_size() -> (u16, u16) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(0, libc::TIOCGWINSZ, &mut ws) } == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        (ws.ws_col, ws.ws_row)
    } else {
        (80, 24)
    }
}

#[cfg(unix)]
fn hostname() -> String {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return "this computer".into();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

#[cfg(unix)]
fn attach(pane: &str) -> Result<(), String> {
    use cmux_core::hold::{self, client, wire::{read_frame, write_frame, Frame}};
    use std::io::Write;

    if unsafe { libc::isatty(0) } != 1 {
        return Err("attach needs a terminal".into());
    }
    let (cols, rows) = terminal_size();
    let Ok(attached) = client::attach(&hold::socket_path(pane), cols, rows) else {
        return Err(format!(
            "no session {pane} on {}: it has ended, or never started here",
            hostname()
        ));
    };

    let mut cooked: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(0, &mut cooked) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let cooked = Cooked(cooked);
    let mut raw = cooked.0;
    unsafe {
        libc::cfmakeraw(&mut raw);
        libc::tcsetattr(0, libc::TCSANOW, &raw);
        // No SA_RESTART: a resize wakes the poll below at once.
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_winch as *const () as libc::sighandler_t;
        libc::sigaction(libc::SIGWINCH, &sa, std::ptr::null_mut());
    }

    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(&attached.replay);
    let _ = stdout.flush();
    let mut frames = attached.stream.try_clone().map_err(|e| {
        cooked.restore();
        e.to_string()
    })?;
    let gone = format!("\r\nmira: session {pane} was taken by another attach, or its holder went away\r\n");
    std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        loop {
            match read_frame(&mut frames) {
                Ok(Some(Frame::Output(bytes))) => {
                    let _ = stdout.write_all(&bytes);
                    let _ = stdout.flush();
                }
                Ok(Some(Frame::Exited(code))) => {
                    cooked.restore();
                    std::process::exit(code.unwrap_or(1));
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => {
                    if DETACHING.load(std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    cooked.restore();
                    let _ = stdout.write_all(gone.as_bytes());
                    std::process::exit(1);
                }
            }
        }
    });

    let mut stream = attached.stream;
    let mut buf = [0u8; 4096];
    loop {
        let mut fds = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        // A timeout as well, for a resize that lands just before the poll.
        let ready = unsafe { libc::poll(&mut fds, 1, 500) };
        if RESIZED.swap(false, std::sync::atomic::Ordering::SeqCst) {
            let (cols, rows) = terminal_size();
            let _ = write_frame(&mut stream, &Frame::Resize { cols, rows });
        }
        if ready <= 0 {
            continue;
        }
        let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if n <= 0 {
            break;
        }
        if write_frame(&mut stream, &Frame::Input(buf[..n as usize].to_vec())).is_err() {
            break;
        }
    }
    DETACHING.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = write_frame(&mut stream, &Frame::Detach);
    cooked.restore();
    Ok(())
}

#[cfg(not(unix))]
fn attach(_pane: &str) -> Result<(), String> {
    Err("attach is not available on Windows".into())
}

/// The Claude Code daemon job this process runs under, if any. A session
/// the daemon hosts has `CLAUDE_JOB_DIR` set to `…/jobs/<job>`; it is the
/// one thing that ties it to the pane running `claude attach <job>`.
fn own_job() -> Option<String> {
    let dir = std::env::var("CLAUDE_JOB_DIR").ok()?;
    cmux_core::agents::job_from_dir(&dir)
}

/// Handles a Claude Code hook event: payload arrives as JSON on stdin.
/// Never fails loudly — a broken hook must not break Claude Code.
/// Keeps the limits in what Claude Code pipes to its status line, then
/// hands the same bytes to the user's own status line command, its output
/// and exit code passed through. Nothing here may break the status line:
/// a failure to read, parse or save is silent, and the user's command
/// runs whatever happened. No socket, no network: one file write, to the
/// snapshot of the account Claude Code runs on: the `CLAUDE_CONFIG_DIR` it
/// runs us with, as its child — and only when the session drawing is on
/// the account that directory is signed in to now.
fn claude_statusline(run: Option<&str>) -> ! {
    use std::io::Read;
    let mut input = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut input);
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(std::path::PathBuf::from);
    let dir = config_dir.as_deref();
    let _ = cmux_core::usage::save_statusline_limits(
        &cmux_core::usage::claude_limits_path_for(dir),
        &cmux_core::usage::claude_json_for(dir),
        &cmux_core::usage::claude_sessions_dir_for(dir),
        &input,
        now_ms(),
    );
    std::process::exit(run.map_or(0, |command| run_statusline(command, &input)))
}

/// Runs a status line command with `input` on its stdin and our stdout as
/// its own; its exit code, or 1 when it could not be run. Through `sh` on
/// every platform: Claude Code runs the status line through Git Bash on
/// Windows, whose `usr/bin` (and so `sh`) is on the PATH we inherit.
fn run_statusline(command: &str, input: &[u8]) -> i32 {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("sh").arg("-c").arg(command).stdin(Stdio::piped()).spawn() else {
        // Otherwise the status line just vanishes, with nothing to say why.
        eprintln!("mira claude-statusline: sh not found");
        return 1;
    };
    if let Some(mut stdin) = child.stdin.take() {
        // A command that does not read its input closes the pipe early.
        let _ = stdin.write_all(input);
    }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

fn claude_hook(event: &str) -> Result<(), String> {
    let mut input = String::new();
    use std::io::Read;
    let _ = std::io::stdin().read_to_string(&mut input);
    let payload: serde_json::Value = serde_json::from_str(&input).unwrap_or(serde_json::json!({}));
    let tty = own_tty();
    let pane = own_pane();
    let job = own_job();
    // A session that ends with Claude going on in another (`/clear`,
    // `/resume`) is no news to the pane: only an exit is reported. The app
    // decides again from the reason; this keeps an older app, which would
    // record the ended session, from hearing of the rest.
    let goes_on = event == "session-end" && !cmux_core::agents::session_end_exits(payload["reason"].as_str());

    if event == "session-start" {
        // Which account the session runs on, for its status line: a file
        // of its own, as `claude_statusline` finds it.
        let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(std::path::PathBuf::from);
        let dir = config_dir.as_deref();
        let _ = cmux_core::usage::tie_started_session(
            &cmux_core::usage::claude_json_for(dir),
            &cmux_core::usage::claude_sessions_dir_for(dir),
            input.as_bytes(),
            now_ms(),
        );
    }

    if let Some(session_id) = payload["session_id"].as_str().filter(|_| !goes_on) {
        let _ = send_request(Request::AgentSession {
            pane_id: pane.clone(),
            tty: tty.clone(),
            agent: "claude".into(),
            session_id: Some(session_id.to_string()),
            job: job.clone(),
            event: Some(event.to_string()),
            source: payload["source"].as_str().map(String::from),
            transcript_path: payload["transcript_path"].as_str().map(String::from),
            notification_type: payload["notification_type"].as_str().map(String::from),
            message: payload["message"].as_str().map(String::from),
            model: None,
            context_tokens: None,
            context_window: None,
            // Claude Code's own, which a hook inherits as it does
            // CLAUDE_JOB_DIR: a wrapper may have set it.
            config_dir: std::env::var("CLAUDE_CONFIG_DIR").ok().filter(|d| !d.is_empty()),
            reason: payload["reason"].as_str().map(String::from),
            input_messages: Vec::new(),
            turn_id: None,
            cwd: cmux_core::agents::claude_launch_cwd(event, payload["source"].as_str(), payload["cwd"].as_str()),
        });
    }

    let notify = match event {
        "notification" => Some(
            payload["message"]
                .as_str()
                .unwrap_or("needs your attention")
                .to_string(),
        ),
        "stop" => Some("finished responding".to_string()),
        // An API error ended the turn: it stopped as surely as with `stop`,
        // and the human needs to know it did not finish.
        "stop-failure" => Some(match payload["error"].as_str() {
            Some(error) => format!("stopped on an error: {error}"),
            None => "stopped on an error".to_string(),
        }),
        _ => None, // session-start etc: session capture only
    };
    if let Some(body) = notify {
        let _ = send_request(Request::Notify {
            pane_id: pane,
            tty,
            title: Some("Claude Code".into()),
            body,
            job,
            kind: cmux_core::agents::hook_notify_kind(
                event,
                payload["notification_type"].as_str(),
                payload["message"].as_str(),
            ),
        });
    }
    Ok(())
}

/// What a harness's hook says besides its event and session, each part
/// only when it says it.
#[derive(Default)]
struct Report {
    /// A Codex's last reply.
    message: Option<String>,
    /// The user messages of the turn a Codex's stop ends, and that turn.
    input_messages: Vec<String>,
    turn_id: Option<String>,
    model: Option<String>,
    context_tokens: Option<u64>,
    context_window: Option<u64>,
}

/// Reports a hook event of a harness other than Claude Code, as
/// [`claude_hook`] does Claude Code's: its session and status to the app,
/// and for a turn's end or a call for the person, a notification. Never
/// fails or prints: a broken hook must not break the agent, and the app
/// may not be running.
///
/// Only from a Mirador pane: unlike Claude Code's, these hooks are
/// installed for every run (Codex's notify in its config, Pi's extension),
/// and a `Notify` with no pane goes to the focused one, which would light
/// the wrong tab for an agent in another terminal.
fn agent_hook(harness: cmux_protocol::Harness, event: &str, session_id: Option<String>, report: Report) {
    let Report { message, input_messages, turn_id, model, context_tokens, context_window } = report;
    let Some(pane) = own_pane() else { return };
    let (pane, tty) = (Some(pane), own_tty());
    let _ = send_request(Request::AgentSession {
        pane_id: pane.clone(),
        tty: tty.clone(),
        agent: cmux_core::agents::program_of(harness).into(),
        session_id,
        job: None,
        event: Some(event.to_string()),
        source: None,
        transcript_path: None,
        notification_type: None,
        message,
        model,
        context_tokens,
        context_window,
        // Claude Code's alone.
        config_dir: None,
        reason: None,
        input_messages,
        turn_id,
        cwd: None,
    });
    let body = match event {
        "stop" => "finished responding",
        "stop-failure" => "stopped on an error",
        "notification" => "needs your attention",
        _ => return,
    };
    let _ = send_request(Request::Notify {
        pane_id: pane,
        tty,
        title: Some(harness.label().into()),
        body: body.into(),
        job: None,
        kind: cmux_core::agents::hook_notify_kind(event, None, None),
    });
}

/// agy runs this on each of the events our hook names, with a JSON
/// payload on stdin, and reads a JSON object back from stdout. It answers
/// first, whatever follows: `{}`, or at a role's session start its prompt
/// ([`cmux_core::antigravity_integration::hook_answer`]); a hook that
/// fails or prints anything else would get in agy's way. Then it reports,
/// as [`agent_hook`] does — nothing outside a Mirador pane.
fn agy_hook() {
    use std::io::Read;
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let payload = serde_json::from_str(&input).unwrap_or(serde_json::Value::Null);
    let answer = cmux_core::antigravity_integration::hook_answer(&payload, || {
        std::fs::read_to_string(std::env::var_os(cmux_core::agents::AGY_PROMPT)?).ok()
    });
    // Not `println!`, which panics on a closed stdout.
    let _ = writeln!(std::io::stdout(), "{answer}");
    let _ = std::io::stdout().flush();
    if let Some(report) = cmux_core::antigravity_integration::hook_report(&payload) {
        let model = Report { model: report.model, ..Report::default() };
        agent_hook(cmux_protocol::Harness::Antigravity, report.event, report.session, model);
    }
}

/// Codex runs this after each turn, with its JSON last. It must never
/// get in Codex's way, so nothing it does can fail or print: the person's
/// own notify, if they had one, is started first, then the turn's end is
/// reported to the app, which may not be running.
fn codex_notify(args: &[String]) {
    let (theirs, payload) = cmux_core::agents::split_codex_notify(args);
    let Some(payload) = payload else { return };
    if let Some((program, rest)) = theirs.split_first() {
        let _ = std::process::Command::new(program)
            .args(rest)
            .arg(payload)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    // The turn's last reply rides along as the message, for a Telegram
    // bridge to pass on: a stop's status ignores it.
    let message = cmux_core::codex_trail::notify_last_message(payload);
    // And what it ran on: a message handed over with `codex queue` is
    // delivered by now, though no rollout of it is read (a remote Codex).
    let input_messages = cmux_core::codex_trail::notify_input_messages(payload);
    let turn_id = cmux_core::codex_trail::notify_turn(payload);
    let report = Report { message, input_messages, turn_id, ..Report::default() };
    agent_hook(cmux_protocol::Harness::Codex, "stop", cmux_core::codex_trail::notify_thread(payload), report);
}

/// The bot token for `telegram connect`: MIRA_TELEGRAM_TOKEN, else one
/// line of stdin, read without echo from a terminal. On Windows a terminal
/// is refused: hiding what is typed there would take console code of its
/// own, so the token comes from the variable or a pipe.
fn telegram_token() -> Result<String, String> {
    use std::io::{BufRead, IsTerminal};
    if let Some(token) = std::env::var("MIRA_TELEGRAM_TOKEN").ok().filter(|t| !t.trim().is_empty()) {
        return Ok(token.trim().to_string());
    }
    let tty = std::io::stdin().is_terminal();
    if tty && cfg!(not(unix)) {
        return Err("set MIRA_TELEGRAM_TOKEN, or pipe the token in: it is not typed here, where it would show".into());
    }
    if tty {
        eprint!("Bot token (from @BotFather): ");
    }
    #[cfg(unix)]
    let cooked = tty.then(|| {
        let mut cooked: libc::termios = unsafe { std::mem::zeroed() };
        (unsafe { libc::tcgetattr(0, &mut cooked) } == 0).then(|| {
            let mut quiet = cooked;
            quiet.c_lflag &= !libc::ECHO;
            unsafe { libc::tcsetattr(0, libc::TCSANOW, &quiet) };
            Cooked(cooked)
        })
    });
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    #[cfg(unix)]
    if let Some(cooked) = cooked.flatten() {
        cooked.restore();
    }
    if tty {
        eprintln!();
    }
    read.map_err(|e| format!("could not read the token: {e}"))?;
    let token = line.trim();
    if token.is_empty() {
        return Err("no token: set MIRA_TELEGRAM_TOKEN, or give it on stdin".into());
    }
    Ok(token.to_string())
}

/// This binary's real path, through any symlink — `~/.local/bin/mira`
/// resolves to the app's own copy, which is what a hook should call.
/// Only on unix: Windows has no such link to follow, and canonicalizing
/// there gives a verbatim `\\?\C:\…` path, which Git Bash mangles into
/// one it cannot run, so every hook it is written into fails (#174).
fn own_path() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if cfg!(unix) {
        Ok(std::fs::canonicalize(&exe).unwrap_or(exe))
    } else {
        Ok(exe)
    }
}

/// Idempotently installs (or removes) the Mirador hooks in each Claude
/// Code account's settings.json (`~/.claude`, `$CLAUDE_CONFIG_DIR` and the
/// `claudeAccounts`) and the `/mira-diff` and `mira` skills beside them,
/// then Mirador's notify in Codex's config.toml, its Pi extension, its
/// OpenCode plugin and its Antigravity hooks.
fn hooks(action: &str) -> Result<(), String> {
    use cmux_core::claude_integration::{self, Action};
    let action = match action {
        "setup" => Action::Setup,
        "remove" => Action::Remove,
        other => return Err(format!("unknown hooks action `{other}` (setup|remove)")),
    };
    let mira = own_path()?;
    for line in claude_integration::all_hooks(action, &mira, &[])? {
        println!("{line}");
    }
    if action == Action::Setup {
        println!("note: agents and the skills call `mira` by name; `mira install` puts it on PATH");
    }
    Ok(())
}

/// Puts `mira` on PATH (see `claude_integration::install_on_path`).
fn install() -> Result<(), String> {
    for line in cmux_core::claude_integration::install_on_path(&own_path()?)? {
        println!("{line}");
    }
    Ok(())
}

/// The Claude Code integration, minus the parts that need a running app.
/// `hooks setup` edits a real user's settings.json, and pane targeting is
/// what makes five parallel agents notify five different tabs — both worth
/// asserting on Windows, where the paths and the environment differ.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_agent_s_line_names_the_shells_it_waits_on() {
        let one = serde_json::json!([{ "id": "b1", "summary": "Run the tests", "startedMs": 1 }]);
        assert_eq!(waiting_on(&one).as_deref(), Some("waiting on 1 background shell: Run the tests"));
        let two = serde_json::json!([{ "id": "b1", "summary": "Serve" }, { "id": "b2", "summary": "Test" }]);
        assert_eq!(waiting_on(&two).as_deref(), Some("waiting on 2 background shells: Serve; Test"));
        assert_eq!(waiting_on(&serde_json::json!([])), None);
        assert_eq!(waiting_on(&serde_json::Value::Null), None, "an older app sends none");
    }

    /// A Pi's activity is what it reported, and nothing it never counted:
    /// no tokens, no subagents, no cost.
    #[test]
    fn a_pi_s_activity_is_its_model_and_context_alone() {
        let pi = serde_json::json!({ "session": {
            "model": "qwen", "tokens": 0, "context": 12_345, "contextWindow": 32_768, "toolCalls": 0,
            "costUsd": null, "unpriced": false, "tasks": null, "startedMs": null, "lastMs": null,
            "contextOnly": true,
        }, "subagents": [] });
        assert_eq!(activity_lines(&pi), ["session   ctx 12k / 32k  qwen"]);
        // A Claude Code's is as it was: its counts, its subagents, its cost.
        let mut claude = pi.clone();
        claude["session"]["contextOnly"] = false.into();
        let lines = activity_lines(&claude);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].contains(" tok ") && lines[1] == "(no subagents)" && lines[2].starts_with("cost "), "{lines:?}");
    }

    /// A role's line says only what its file sets, so an unlimited role
    /// does not read as limited to nothing; every file of a skill is a
    /// line of its own.
    #[test]
    fn an_import_plan_shows_what_each_role_sets() {
        use cmux_protocol::*;
        let grant = |role: &str| RoleGrant {
            role: role.into(),
            harness: Harness::Claude,
            model: None,
            effort: None,
            profile: None,
            tools_allow: vec![],
            tools_deny: vec![],
            mira: None,
            mcp: None,
            plugins: None,
            skills: None,
        };
        let plan = TeamImportPlan {
            team: "squad".into(),
            target: RoleSource::Global,
            files: vec![PlannedFile {
                kind: CatalogKind::Team,
                name: "squad".into(),
                path: "/c/teams/squad.md".into(),
                state: PlannedState::Conflict,
            }],
            skills: ["SKILL.md", "scripts/fill.py"]
                .map(|file| PlannedSkillFile {
                    skill: "pdf".into(),
                    file: file.into(),
                    path: format!("/c/teams/squad/skills/pdf/{file}"),
                    state: PlannedState::New,
                })
                .into(),
            builtins: vec![CatalogRef { kind: CatalogKind::Role, name: "omakase-worker".into() }],
            grants: vec![
                grant("plain"),
                RoleGrant {
                    model: Some("haiku".into()),
                    tools_allow: vec!["Bash(npm test)".into()],
                    skills: Some(vec![]),
                    ..grant("dev")
                },
            ],
            warnings: vec!["careful".into()],
        };
        let lines = import_plan_lines(&plan);
        assert_eq!(lines[0], "Team `squad`, into your config directory:");
        assert!(lines[1].contains("conflict") && lines[1].ends_with("/c/teams/squad.md"), "{}", lines[1]);
        assert_eq!(lines[2], "  new       skill  pdf/SKILL.md          /c/teams/squad/skills/pdf/SKILL.md");
        assert_eq!(lines[3], "  new       skill  pdf/scripts/fill.py   /c/teams/squad/skills/pdf/scripts/fill.py");
        assert!(lines[4].starts_with("Skills are files Claude Code reads and scripts it runs"), "{}", lines[4]);
        assert_eq!(lines[5], "Ships with Mirador: role omakase-worker");
        assert_eq!(lines[6], "Role plain: Claude Code");
        assert_eq!(lines[7], "Role dev: Claude Code; model haiku; allows Bash(npm test); skills only: none");
        assert_eq!(lines[8], "Warning: careful");
    }

    fn parse(args: &[&str]) -> Command {
        Cli::try_parse_from(["mira"].iter().chain(args)).unwrap_or_else(|e| panic!("{args:?}: {e}")).command
    }

    #[test]
    fn a_telegram_token_is_never_an_argument() {
        let Command::Telegram { action: TelegramAction::Connect { agent, extra } } = parse(&["telegram", "connect", "worker"]) else {
            panic!()
        };
        assert_eq!((agent.as_str(), extra.len()), ("worker", 0));
        // Taken, so that it can be refused with why, not as an unknown argument.
        let Command::Telegram { action: TelegramAction::Connect { extra, .. } } = parse(&["telegram", "connect", "worker", "123:ABC"]) else {
            panic!()
        };
        assert_eq!(extra, ["123:ABC"]);
        assert!(matches!(parse(&["telegram", "status"]), Command::Telegram { action: TelegramAction::Status }));
        assert!(matches!(parse(&["telegram", "disconnect", "worker"]), Command::Telegram { action: TelegramAction::Disconnect { .. } }));
    }

    #[test]
    fn tabs_are_moved_to_places_counted_from_one() {
        let Command::MoveTab { tab, to } = parse(&["move-tab", "--to", "1"]) else { panic!() };
        assert_eq!((tab, to), (None, 1));
        assert!(Cli::try_parse_from(["mira", "move-tab", "--to", "0"]).is_err());
        let Command::MovePane { pane, onto, side } = parse(&["move-pane", "--onto", "b", "--side", "up"]) else {
            panic!()
        };
        assert_eq!((pane, onto.as_str(), side.as_deref()), (None, "b", Some("up")));
    }

    #[test]
    fn gpu_shows_each_gpu_what_it_reads_and_who_holds_it() {
        use cmux_protocol::{Gpu, GpuProcess, GpuReport};
        let gib = 1u64 << 30;
        let rtx = Gpu {
            index: 0,
            name: "NVIDIA GeForce RTX 4090".into(),
            label: String::new(),
            utilization_percent: Some(87.4),
            memory_used_bytes: Some(20 * gib),
            memory_total_bytes: Some(24 * gib),
            temperature_c: Some(71.0),
            processes: vec![
                GpuProcess { pid: 4242, name: "python3".into(), memory_used_bytes: Some(gib / 2) },
                GpuProcess { pid: 777, name: "ollama".into(), memory_used_bytes: None },
            ],
        };
        let t4 = Gpu {
            index: 1,
            name: "Tesla T4".into(),
            label: String::new(),
            utilization_percent: None,
            memory_used_bytes: None,
            memory_total_bytes: None,
            temperature_c: None,
            processes: Vec::new(),
        };
        let nvidia = GpuReport { source: "nvidia-smi".into(), gpus: vec![rtx, t4], error: None };
        assert_eq!(
            gpu_lines(&nvidia),
            [
                "GPU 0 NVIDIA GeForce RTX 4090 — 87% busy · 20.0 / 24.0 GiB · 71°C",
                "  4242 python3 · 0.5 GiB",
                "  777 ollama",
                "GPU 1 Tesla T4",
            ]
        );
        let m1 = Gpu {
            index: 0,
            name: "Apple M1".into(),
            label: String::new(),
            utilization_percent: Some(9.0),
            memory_used_bytes: Some(477_544_448),
            memory_total_bytes: None,
            temperature_c: None,
            processes: vec![GpuProcess { pid: 650, name: "WindowServer".into(), memory_used_bytes: None }],
        };
        let apple = GpuReport { source: "apple".into(), gpus: vec![m1], error: None };
        assert_eq!(gpu_lines(&apple), ["GPU 0 Apple M1 — 9% busy · 0.4 GiB in use", "  650 WindowServer"]);
        let none = GpuReport {
            source: "none".into(),
            gpus: Vec::new(),
            error: Some("No nvidia-smi was found on PATH.".into()),
        };
        assert_eq!(gpu_lines(&none), ["No nvidia-smi was found on PATH."]);
    }

    #[test]
    fn usage_shows_who_each_account_is_its_limits_and_what_it_used() {
        use cmux_protocol::{AccountUsage, Harness, LimitWindow, Login, TokenTotals};
        let now = 1_800_000_000;
        let claude = AccountUsage {
            harness: Harness::Claude,
            login: Login::Subscription,
            plan: Some("claude_max".into()),
            email: Some("you@example.com".into()),
            label: None,
            config_dir: None,
            note: None,
            provider: None,
            limits: vec![],
            as_of: None,
            limits_note: None,
            limits_setup: false,
            five_hours: TokenTotals { input: 200, output: 750, ..Default::default() },
            seven_days: TokenTotals { cache_read: 1_234_567, ..Default::default() },
            in_use: true,
        };
        assert_eq!(
            usage_lines(&claude, false, now),
            ["Claude Code — subscription (claude_max) · you@example.com", "  last 5h: 950 tokens", "  last 7d: 1.2M tokens"]
        );
        let codex = AccountUsage {
            harness: Harness::Codex,
            login: Login::ApiKey,
            plan: None,
            email: None,
            label: None,
            config_dir: None,
            note: None,
            provider: None,
            as_of: None,
            limits_note: None,
            limits_setup: false,
            limits: vec![
                LimitWindow { used_percent: 71.4, window_minutes: 10080, name: "weekly".into(), resets_at: Some(now + 3 * 86400 + 4 * 3600 + 59), limit_reached: false },
                LimitWindow { used_percent: 5.0, window_minutes: 300, name: "5h".into(), resets_at: Some(now + 2 * 3600 + 5 * 60), limit_reached: false },
                LimitWindow { used_percent: 90.0, window_minutes: 43200, name: "30 days".into(), resets_at: Some(now - 1), limit_reached: false },
                LimitWindow { used_percent: 1.0, window_minutes: 60, name: "60m".into(), resets_at: None, limit_reached: false },
            ],
            five_hours: TokenTotals { input: 12_300, cost: Some(0.5), ..Default::default() },
            seven_days: TokenTotals { cost: Some(0.0), ..Default::default() },
            in_use: true,
        };
        assert_eq!(
            usage_lines(&codex, false, now),
            [
                "Codex — API key",
                "  weekly 71% used, resets in 3d 4h",
                "  5h 5% used, resets in 2h 5m",
                "  30 days 90% used, reset since",
                "  60m 1% used",
                "  last 5h: 12.3K tokens · $0.50",
                "  last 7d: 0 tokens · $0.00",
            ]
        );
        let gateway = AccountUsage {
            provider: Some("Azure OpenAI · llm.example:4000".into()),
            note: Some("AZURE_KEY not set".into()),
            ..codex.clone()
        };
        assert_eq!(usage_lines(&gateway, false, now)[0], "Codex — API key · via Azure OpenAI · llm.example:4000 · AZURE_KEY not set");
        let declined = AccountUsage { email: None, note: Some("API key in env, declined".into()), ..claude.clone() };
        assert_eq!(usage_lines(&declined, false, now)[0], "Claude Code — subscription (claude_max) · API key in env, declined");
        let either = AccountUsage { login: Login::PlanOrApiKey, email: None, ..claude.clone() };
        assert_eq!(usage_lines(&either, false, now)[0], "Claude Code — plan or API key (claude_max)");
        let at = 1_800_000_000_000;
        let full = AccountUsage {
            limits: vec![LimitWindow {
                used_percent: 100.0,
                window_minutes: 300,
                name: "5h".into(),
                resets_at: Some(now + 3600),
                limit_reached: true,
            }],
            as_of: Some(at),
            email: None,
            ..claude.clone()
        };
        assert_eq!(
            usage_lines(&full, false, now)[1..3],
            ["  5h limit reached, resets in 1h 0m".to_string(), format!("  as of {}", cmux_core::usage::local_clock(at))]
        );
        let how = AccountUsage { limits_note: Some("Limits appear after Claude Code's next reply.".into()), ..claude.clone() };
        assert_eq!(usage_lines(&how, false, now)[1], "  Limits appear after Claude Code's next reply.");
        let signed_out = AccountUsage { login: Login::None, plan: None, email: None, ..claude.clone() };
        assert_eq!(usage_lines(&signed_out, false, now)[0], "Claude Code — not signed in");
        // Beside another Claude account, each says which it is; alone, its
        // label adds nothing.
        let work = AccountUsage { label: Some("Work".into()), email: None, ..claude };
        assert_eq!(usage_lines(&work, true, now)[0], "Claude Code (Work) — subscription (claude_max)");
        assert_eq!(usage_lines(&work, false, now)[0], "Claude Code — subscription (claude_max)");
    }

    #[test]
    fn team_list_says_where_a_team_on_a_remote_runs() {
        let member = serde_json::json!({ "name": "lead", "role": "planner", "pane": "p1", "lead": true, "state": "running", "status": "idle" });
        let teams = [
            serde_json::json!({ "name": "squad", "tabId": "t1", "remoteHost": "box", "members": [member] }),
            serde_json::json!({ "name": "home", "tabId": "t2", "remoteHost": null, "members": [] }),
        ];
        let lines = team_lines(&teams);
        assert_eq!(lines[0], "squad  on box  (tab t1)");
        assert_eq!(lines[1], "  lead            planner       idle       p1  (lead)");
        assert_eq!(lines[2], "home  (tab t2)");
    }

    #[test]
    fn options_go_before_or_after_a_title_or_a_message() {
        for args in [
            &["task", "add", "Step", "1:", "the", "model", "--to", "worker"][..],
            &["task", "add", "--to", "worker", "Step", "1:", "the", "model"],
            &["task", "add", "Step 1: the model", "--to", "worker"],
        ] {
            let Command::Task { action: TaskAction::Add { title, to, .. } } = parse(args) else { panic!("{args:?}") };
            assert_eq!((title.join(" ").as_str(), to.as_deref()), ("Step 1: the model", Some("worker")), "{args:?}");
        }
        for args in [
            &["agent", "send", "worker", "Step 2", "go", "--card", "ab12", "--wait"][..],
            &["agent", "send", "worker", "--card", "ab12", "--wait", "Step 2", "go"],
        ] {
            let Command::Agent { action: AgentAction::Send { to, message, card, wait, .. } } = parse(args) else {
                panic!("{args:?}")
            };
            assert_eq!(
                (to.as_str(), message.join(" ").as_str(), card.as_deref(), wait),
                ("worker", "Step 2 go", Some("ab12"), true),
                "{args:?}"
            );
        }
        // A card's description, and a title for a message's card.
        let Command::Task { action: TaskAction::Add { title, description, .. } } =
            parse(&["task", "add", "Write the docs", "--description", "README and AGENTS.md"])
        else {
            panic!()
        };
        assert_eq!((title.join(" ").as_str(), description.as_deref()), ("Write the docs", Some("README and AGENTS.md")));
        let Command::Agent { action: AgentAction::Send { title, .. } } =
            parse(&["agent", "send", "worker", "--title", "Focus layout", "Step 3", "all of it"])
        else {
            panic!()
        };
        assert_eq!(title.as_deref(), Some("Focus layout"));
        let Command::Agent { action: AgentAction::New { title, task, .. } } =
            parse(&["agent", "new", "--title", "Docs", "update", "the", "README"])
        else {
            panic!()
        };
        assert_eq!((title.as_deref(), task.join(" ").as_str()), (Some("Docs"), "update the README"));
        // A word that looks like an option is still text after `--`.
        let Command::Task { action: TaskAction::Add { title, to, .. } } = parse(&["task", "add", "--", "drop", "--to"]) else {
            panic!()
        };
        assert_eq!((title.join(" ").as_str(), to), ("drop --to", None));
        let Command::Agent { action: AgentAction::Send { message, card, .. } } =
            parse(&["agent", "send", "worker", "--card", "ab12", "--", "use", "-v"])
        else {
            panic!()
        };
        assert_eq!((message.join(" ").as_str(), card.as_deref()), ("use -v", Some("ab12")));
        let Command::Agent { action: AgentAction::Send { message, now, force, wait, .. } } =
            parse(&["agent", "send", "worker", "--now", "--force", "stop", "--wait"])
        else {
            panic!()
        };
        assert_eq!((message.join(" ").as_str(), now, force, wait), ("stop", true, true, true));
    }

    #[test]
    fn layouts_and_directions_go_by_their_names() {
        assert_eq!(parse_preset("side-by-side"), Ok(Preset::SideBySide));
        assert_eq!(parse_preset("stacked"), Ok(Preset::Stacked));
        assert_eq!(parse_preset("grid"), Ok(Preset::Grid));
        assert_eq!(parse_preset("main-stack"), Ok(Preset::MainStack));
        assert!(parse_preset("tiled").unwrap_err().contains("side-by-side|stacked|grid|main-stack"));
        assert_eq!(parse_direction("up"), Ok(Direction::Up));
        assert!(parse_direction("north").is_err());
    }

    /// How a hook knows which pane its agent runs in. The tty fallback is
    /// unix-only, so on Windows this environment variable is the only
    /// mechanism — if it stopped being read, every notification would land
    /// on whichever tab happened to be focused.
    #[test]
    fn own_pane_comes_from_the_pane_environment() {
        std::env::set_var(cmux_core::pty::PANE_ENV, "pane-abc-123");
        assert_eq!(own_pane(), Some("pane-abc-123".to_string()));

        // An empty value is not a pane; it must not be sent as one.
        std::env::set_var(cmux_core::pty::PANE_ENV, "");
        assert_eq!(own_pane(), None);

        std::env::remove_var(cmux_core::pty::PANE_ENV);
        assert_eq!(own_pane(), None);
    }

    /// `computer` add, update, remove, open and test, each as the pane
    /// does: update changes at least one thing, and a test is a saved
    /// computer's name or a host and a directory, never both.
    #[test]
    fn computers_are_saved_changed_removed_and_tested() {
        let Command::Computer { action: ComputerAction::Add { name, host, dir } } =
            parse(&["computer", "add", "gpu", "--host", "-p 2222 me@gpu", "--dir", "~/work"])
        else {
            panic!()
        };
        assert_eq!((name.as_str(), host.as_str(), dir.as_str()), ("gpu", "-p 2222 me@gpu", "~/work"));
        assert!(Cli::try_parse_from(["mira", "computer", "add", "gpu", "--host", "box"]).is_err());

        let Command::Computer { action: ComputerAction::Update { name, new_name, host, dir } } =
            parse(&["computer", "update", "gpu", "--name", "lab"])
        else {
            panic!()
        };
        assert_eq!((name.as_str(), new_name.as_deref(), host, dir), ("gpu", Some("lab"), None, None));
        let Command::Computer { action: ComputerAction::Update { new_name, dir, .. } } = parse(&["computer", "update", "gpu", "--dir", "/srv"])
        else {
            panic!()
        };
        assert_eq!((new_name, dir.as_deref()), (None, Some("/srv")));
        assert!(Cli::try_parse_from(["mira", "computer", "update", "gpu"]).is_err(), "nothing to change");

        let Command::Computer { action: ComputerAction::Remove { name } } = parse(&["computer", "remove", "gpu"]) else {
            panic!()
        };
        assert_eq!(name, "gpu");
        let Command::Computer { action: ComputerAction::Open { tab, split } } = parse(&["computer", "open", "--tab"]) else {
            panic!()
        };
        assert_eq!((tab, split), (true, false));
        assert!(Cli::try_parse_from(["mira", "computer", "open", "--tab", "--split"]).is_err());
        let Command::Shop { action: ShopAction::Open { tab, split } } = parse(&["shop", "open", "--tab"]) else {
            panic!()
        };
        assert_eq!((tab, split), (true, false));
        assert!(Cli::try_parse_from(["mira", "shop", "open", "--tab", "--split"]).is_err());

        let Command::Computer { action: ComputerAction::Test { name, host, dir } } = parse(&["computer", "test", "gpu"]) else {
            panic!()
        };
        assert_eq!((name.as_deref(), host, dir), (Some("gpu"), None, None));
        let Command::Computer { action: ComputerAction::Test { name, host, dir } } =
            parse(&["computer", "test", "--host", "box", "--dir", "/srv"])
        else {
            panic!()
        };
        assert_eq!((name, host.as_deref(), dir.as_deref()), (None, Some("box"), Some("/srv")));
        for refused in [
            &["computer", "test"][..],
            &["computer", "test", "--host", "box"],
            &["computer", "test", "--dir", "/srv"],
            &["computer", "test", "gpu", "--host", "box", "--dir", "/srv"],
        ] {
            assert!(Cli::try_parse_from(["mira"].iter().chain(refused)).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn shops_are_listed_added_and_removed() {
        let Command::Shop { action: ShopAction::Add { url } } = parse(&["shop", "add", "git@git.acme.example:teams.git"]) else {
            panic!()
        };
        assert_eq!(url, "git@git.acme.example:teams.git");
        let Command::Shop { action: ShopAction::Remove { name } } = parse(&["shop", "remove", "acme"]) else { panic!() };
        assert_eq!(name, "acme");
        assert!(matches!(parse(&["shop", "list"]), Command::Shop { action: ShopAction::List }));
        assert!(Cli::try_parse_from(["mira", "shop", "add"]).is_err());
        let Command::Shop { action: ShopAction::Check { dir, write, base } } = parse(&["shop", "check"]) else { panic!() };
        assert_eq!((dir, write, base), (std::path::PathBuf::from("."), false, None));
        let Command::Shop { action: ShopAction::Check { dir, write, base } } =
            parse(&["shop", "check", "teams-repo", "--write", "--base", "origin/main"])
        else {
            panic!()
        };
        assert_eq!((dir, write, base.as_deref()), (std::path::PathBuf::from("teams-repo"), true, Some("origin/main")));
        let Command::Shop { action: ShopAction::New { dir, name, description, license, maintainer } } =
            parse(&["shop", "new", "acme-teams", "--name", "acme", "--license", "Apache-2.0"])
        else {
            panic!()
        };
        assert_eq!(dir, std::path::PathBuf::from("acme-teams"));
        assert_eq!((name.as_deref(), description, license.as_deref(), maintainer), (Some("acme"), None, Some("Apache-2.0"), None));
        assert!(Cli::try_parse_from(["mira", "shop", "new"]).is_err(), "a shop needs its folder");
        assert_eq!(cd_word(std::path::Path::new("/srv/acme-teams")), "/srv/acme-teams");
        let spaced = std::path::Path::new("/srv/acme teams");
        assert_eq!(cd_word(spaced), cmux_core::pty::shell::quote_arg("/srv/acme teams"));
        assert_ne!(cd_word(spaced), "/srv/acme teams");
    }

    #[test]
    fn a_team_is_published_into_a_shop_folder() {
        let Command::Team { action: TeamAction::Publish { team, shop_dir, bump, description, no_push } } =
            parse(&["team", "publish", "pair", "../acme-teams"])
        else {
            panic!()
        };
        assert_eq!((team.as_str(), shop_dir, bump.as_str()), ("pair", std::path::PathBuf::from("../acme-teams"), "patch"));
        assert_eq!((description, no_push), (None, false));
        let Command::Team { action: TeamAction::Publish { bump, description, no_push, .. } } =
            parse(&["team", "publish", "pair", "s", "--bump", "minor", "--description", "A pair", "--no-push"])
        else {
            panic!()
        };
        assert_eq!((bump.as_str(), description.as_deref(), no_push), ("minor", Some("A pair"), true));
        assert!(Cli::try_parse_from(["mira", "team", "publish", "pair", "s", "--bump", "huge"]).is_err());
        assert!(Cli::try_parse_from(["mira", "team", "publish", "pair"]).is_err(), "a shop folder is needed");
    }

    #[test]
    fn a_shop_check_prints_its_problems_or_one_ok_line() {
        let check = |problems: &[&str], index_stale| cmux_core::shop::ShopCheck {
            name: Some("acme".into()),
            teams: 2,
            problems: problems.iter().map(|p| p.to_string()).collect(),
            index: None,
            index_stale,
        };
        assert_eq!(shop_check_lines(&check(&[], false), false), ["ok: shop `acme`, 2 teams"]);
        assert_eq!(
            shop_check_lines(&check(&["teams/a/flow.json: missing from the shop"], true), false),
            ["teams/a/flow.json: missing from the shop", "index.json: not what the team folders give: run mira shop check --write"]
        );
        assert_eq!(shop_check_lines(&check(&["x"], true), true)[1], "index.json: not written while the shop has other problems");
    }

    #[test]
    fn a_team_installs_from_shop_slash_team_or_a_url_and_a_team() {
        let Command::Team { action: TeamAction::Install { from, team, yes, .. } } =
            parse(&["team", "install", "mirador-teams/omakase-claude", "--yes"])
        else {
            panic!()
        };
        assert_eq!((from.as_str(), team, yes), ("mirador-teams/omakase-claude", None, true));
        assert_eq!(install_source(&from, None), Ok(("mirador-teams".into(), "omakase-claude".into())));
        let url = "https://git.example.com/me/teams";
        assert_eq!(install_source(url, Some("squad")), Ok((url.into(), "squad".into())));
        assert!(install_source(url, None).unwrap_err().contains("is not <shop>/<team>"));
        assert!(install_source("mirador-teams", None).is_err());
    }

    /// `team show` takes what `team install` takes.
    #[test]
    fn team_show_takes_a_shop_and_a_team() {
        let Command::Team { action: TeamAction::Show { from, team } } = parse(&["team", "show", "mirador-teams/omakase-claude"]) else {
            panic!()
        };
        assert_eq!(install_source(&from, team.as_deref()), Ok(("mirador-teams".into(), "omakase-claude".into())));
        let Command::Team { action: TeamAction::Show { from, team } } = parse(&["team", "show", "https://x.example/teams", "squad"]) else {
            panic!()
        };
        assert_eq!((from.as_str(), team.as_deref()), ("https://x.example/teams", Some("squad")));
    }

    /// Where the team comes from and at which commit, then what trusting
    /// it means, said for the official shop, a shop added, and a URL.
    #[test]
    fn an_install_says_where_from_and_what_trusting_it_means() {
        let data = |shop: serde_json::Value| {
            serde_json::json!({
                "team": "omakase-claude", "shop": shop, "url": "https://github.com/SuperHomer/mirador-teams",
                "commit": "02e6eae0123456789abcdef0123456789abcdef0", "version": "1.0.0", "license": "MIT",
                "plan": { "team": "acme-omakase-claude" },
            })
        };
        assert_eq!(
            install_lines(&data(serde_json::json!("mirador-teams"))),
            [
                "omakase-claude 1.0.0 from mirador-teams at 02e6eae, MIT",
                "A team is prompts and permissions: \"in the official shop\" means reviewed, not safe. Read the roles before --yes.",
                "",
            ]
        );
        assert_eq!(
            install_lines(&data(serde_json::json!("acme")))[1],
            "A team is prompts and permissions: this one is from a shop you added. Read the roles before --yes."
        );
        let lines = install_lines(&data(serde_json::Value::Null));
        assert_eq!(lines[0], "omakase-claude 1.0.0 from https://github.com/SuperHomer/mirador-teams at 02e6eae, MIT");
        assert_eq!(
            lines[1],
            "A team is prompts and permissions: this one is from https://github.com/SuperHomer/mirador-teams. Read the roles before --yes."
        );
    }

    /// A browsed shop's teams under its header, and a shop that failed
    /// with its error, the others still shown.
    #[test]
    fn a_browse_shows_each_shops_teams_or_its_error() {
        let member = |name: &str, role: &str, harness: Option<&str>, model: Option<&str>, lead| cmux_protocol::ShopMember {
            name: name.into(),
            role: role.into(),
            harness: harness.map(Into::into),
            model: model.map(Into::into),
            lead,
        };
        let team = cmux_protocol::ShopTeam {
            name: "omakase-claude".into(),
            description: "A planner, a worker and a Claude Code reviewer, working the Rails doctrine's way".into(),
            version: "1.0.0".into(),
            license: "MIT".into(),
            path: "teams/omakase-claude".into(),
            members: vec![
                member("planner", "omakase-planner", Some("claude"), Some("claude-opus-5-6"), true),
                member("worker", "omakase-worker", Some("claude"), Some("claude-opus-5-6"), false),
                member("reviewer", "omakase-claude-reviewer", Some("claude"), Some("claude-fable-5-2"), false),
                member("odd", "gone", None, None, false),
            ],
            harnesses: vec!["claude".into()],
            models: vec!["claude-fable-5-2".into()],
        };
        let browsed = [
            cmux_protocol::BrowsedShop {
                name: "mirador-teams".into(),
                url: "https://github.com/SuperHomer/mirador-teams".into(),
                official: true,
                commit: Some("02e6eae0123456789abcdef0123456789abcdef0".into()),
                teams: vec![team],
                error: None,
            },
            cmux_protocol::BrowsedShop {
                name: "acme".into(),
                url: "git@git.acme.example:teams.git".into(),
                official: false,
                commit: None,
                teams: Vec::new(),
                error: Some("fatal: Could not read from remote repository.\nThe host refused ssh: …".into()),
            },
        ];
        let lines = browse_lines(&browsed);
        assert_eq!(
            lines,
            [
                "mirador-teams  https://github.com/SuperHomer/mirador-teams @ 02e6eae",
                "  omakase-claude  1.0.0  MIT",
                "    A planner, a worker and a Claude Code reviewer, working the Rails doctrine's way",
                "    planner         omakase-planner           claude/claude-opus-5-6  (lead)",
                "    worker          omakase-worker            claude/claude-opus-5-6",
                "    reviewer        omakase-claude-reviewer   claude/claude-fable-5-2",
                "    odd             gone                      ?",
                "",
                "acme  git@git.acme.example:teams.git",
                "  error: fatal: Could not read from remote repository.",
                "  error: The host refused ssh: …",
            ]
        );
        let Command::Team { action: TeamAction::Browse { shop } } = parse(&["team", "browse", "acme"]) else { panic!() };
        assert_eq!(shop.as_deref(), Some("acme"));
        assert!(matches!(parse(&["team", "browse"]), Command::Team { action: TeamAction::Browse { shop: None } }));
    }

    /// `team show` prints what a shop team's members are told before
    /// install: each role's file once, the charter, the ways, and each
    /// skill's SKILL.md, its other files by name.
    #[test]
    fn team_show_prints_what_its_members_are_told() {
        use cmux_protocol::{ShopMemberDetail, ShopShippedSkill, ShopSkillFile, ShopWayDetail};
        let member = |name: &str, role: &str, prompt: &str| ShopMemberDetail {
            name: name.into(),
            role: role.into(),
            builtin: false,
            harness: cmux_protocol::Harness::Claude,
            model: None,
            effort: None,
            risks: vec![],
            allow: vec![],
            deny: vec![],
            mcp: None,
            plugins: None,
            skills: None,
            prompt: prompt.into(),
        };
        let members = [member("boss", "lead", "You lead.\n"), member("a", "hand", "You help.\n"), member("b", "hand", "You help.\n")];
        let ways = [ShopWayDetail { name: "our-way".into(), builtin: false, members: vec!["boss".into()], prompt: "Push when you like.\n".into() }];
        let file = |name: &str, text: Option<&str>| ShopSkillFile { name: name.into(), bytes: 8, text: text.map(String::from) };
        let skills = [ShopShippedSkill {
            name: "pdf".into(),
            members: vec!["a".into(), "b".into()],
            files: vec![file("SKILL.md", Some("# pdf\nFill forms.\n")), file("README.md", Some("About.\n")), file("logo.png", None)],
        }];
        assert_eq!(
            told_lines(&members, Some("They work together."), &ways, &skills),
            [
                "",
                "Role `lead`, the file of boss:",
                "    You lead.",
                "",
                "Role `hand`, the file of a, b:",
                "    You help.",
                "",
                "The charter, told to every member:",
                "    They work together.",
                "",
                "Way of working `our-way` (the team's), told to boss:",
                "    Push when you like.",
                "",
                "Skill `pdf` it ships, used by a, b:",
                "  SKILL.md:",
                "    # pdf",
                "    Fill forms.",
                "  README.md",
                "  logo.png (not text, 8 bytes)",
            ]
        );
    }

    /// Every line `team show` and `team browse` print of a shop's text
    /// is without the characters that would draw over, reorder or hide
    /// it: the README's, a risk's and a flow label's as much as a role's.
    #[test]
    fn a_shops_text_is_printed_without_what_hides_it() {
        use cmux_protocol::*;
        let dirty = "a\x1b[2Jb\u{202E}c\u{200B}d\u{FEFF}e";
        let team = ShopTeam {
            name: "squad".into(),
            description: dirty.into(),
            version: "1.0.0".into(),
            license: "MIT".into(),
            path: "teams/squad".into(),
            members: vec![ShopMember { name: "boss".into(), role: dirty.into(), harness: Some("claude".into()), model: None, lead: true }],
            harnesses: vec![],
            models: vec![],
        };
        let detail = ShopTeamDetail {
            shop: Some("acme".into()),
            official: false,
            url: "https://acme.example/t.git".into(),
            commit: "0123456789".into(),
            team: team.clone(),
            required_skills: vec![],
            members: vec![ShopMemberDetail {
                name: "boss".into(),
                role: "lead".into(),
                builtin: false,
                harness: Harness::Claude,
                model: Some(dirty.into()),
                effort: None,
                risks: vec![dirty.into()],
                allow: vec![],
                deny: vec![],
                mcp: None,
                plugins: None,
                skills: None,
                prompt: dirty.into(),
            }],
            charter: None,
            ways: vec![],
            shipped_skills: vec![],
            cost: None,
            cost_problem: Some(dirty.into()),
            flow: Flow {
                actors: vec![],
                edges: vec![FlowEdge { id: "e".into(), from: "boss".into(), to: "boss".into(), label: dirty.into() }],
                phases: vec![FlowPhase { name: dirty.into(), edges: vec!["e".into()], repeat: None }],
                subagents: vec![],
            },
            flow_layout: FlowLayout { columns: vec![], rows: vec![], phases: vec![] },
            readme: vec![NoteBlock::Paragraph { spans: vec![NoteSpan::Text { text: dirty.into() }] }],
            plan: TeamImportPlan {
                team: "squad".into(),
                target: RoleSource::Global,
                files: vec![],
                skills: vec![],
                builtins: vec![],
                grants: vec![],
                warnings: vec![dirty.into()],
            },
        };
        let shown = show_lines(&detail);
        let browsed = [BrowsedShop {
            name: "acme".into(),
            url: "https://acme.example/t.git".into(),
            official: false,
            commit: Some("0123456789".into()),
            teams: vec![team],
            error: None,
        }];
        let browsed = browse_lines(&browsed);
        for lines in [&shown, &browsed] {
            let hidden = lines.iter().filter(|l| l.chars().any(|c| !super::shown(c))).collect::<Vec<_>>();
            assert!(hidden.is_empty(), "{hidden:#?}");
        }
        // The description, the risk, the model, the role's file, the
        // cost's problem, the flow's phase and label, the README and the
        // plan's warning.
        assert_eq!(shown.iter().filter(|l| l.contains("a[2Jbcde")).count(), 9, "{shown:#?}");
        assert_eq!(browsed.iter().filter(|l| l.contains("a[2Jbcde")).count(), 2, "{browsed:#?}");
    }

    /// The list marks the official shop; an add says what was added.
    #[test]
    fn a_shop_prints_its_name_and_url() {
        let shop = |name: &str, url: &str| cmux_protocol::Shop { name: name.into(), url: url.into() };
        let shops = [shop("mirador-teams", "https://github.com/SuperHomer/mirador-teams"), shop("acme", "git@acme.example:t.git")];
        assert_eq!(
            shop_lines(&shops),
            ["mirador-teams\thttps://github.com/SuperHomer/mirador-teams\t(official)", "acme\tgit@acme.example:t.git"]
        );
        let info = cmux_protocol::ShopInfo {
            name: "acme".into(),
            description: "Acme's teams".into(),
            maintainer: Some("Platform".into()),
            license: "MIT".into(),
        };
        assert_eq!(
            added_shop_lines(&info, "git@acme.example:t.git", 2),
            ["Added shop `acme`, by Platform: Acme's teams", "  2 teams, license MIT", "  git@acme.example:t.git"]
        );
        let info = cmux_protocol::ShopInfo { maintainer: None, ..info };
        assert_eq!(added_shop_lines(&info, "u", 1)[..2], ["Added shop `acme`: Acme's teams", "  1 team, license MIT"]);
        let info = cmux_protocol::ShopInfo { description: "Acme's\x1b[2J \u{202E}teams\u{200B}".into(), ..info };
        assert_eq!(added_shop_lines(&info, "u", 1)[0], "Added shop `acme`: Acme's[2J teams");
    }

    /// The skills question a refused `team start` prints shows diffs of
    /// skill files a shop's team brought: a line at a time, without what
    /// would hide them, and still a line each.
    #[test]
    fn the_skills_question_is_printed_without_what_hides_it() {
        use cmux_protocol::{SkillAsked, SkillAskedState, SkillFileAsked, TeamSkillsQuestion};
        let question = TeamSkillsQuestion {
            team: "squad".into(),
            project: "/p".into(),
            skills: vec![SkillAsked {
                name: "pdf".into(),
                state: SkillAskedState::Differs,
                files: vec![SkillFileAsked { file: "SKILL.md".into(), missing: false, diff: Some("-Fill forms.\n+Fill\x1b[2J \u{202E}forms\u{FEFF}.\n".into()) }],
                problem: None,
                yours: false,
            }],
            problem: None,
        };
        let text = cmux_core::team_skills::question_text(&question);
        let shown = shown_text(&text);
        assert_eq!(shown.lines().count(), text.lines().count());
        assert!(shown.lines().any(|l| l == "      +Fill[2J forms."), "{shown}");
        assert!(shown.chars().all(|c| c == '\n' || super::shown(c)), "{shown:?}");
    }

    /// A computer's test as `computer test` prints it: reached and its
    /// system, its directory, then that agents can run there or why not.
    #[test]
    fn a_computers_test_is_three_lines() {
        let mut check = cmux_protocol::ComputerCheck {
            system: "Linux x86_64".into(),
            dir_found: true,
            claude_found: true,
            agents: None,
        };
        assert_eq!(check_lines(&check), ["reached: Linux x86_64", "directory: found", "agents: can run there"]);
        check.dir_found = false;
        check.agents = Some("the directory is not there".into());
        assert_eq!(
            check_lines(&check),
            ["reached: Linux x86_64", "directory: not found", "agents: cannot run there: the directory is not there"]
        );
    }

    /// `--force` ends turns, so it means nothing without `--resume`, which
    /// is what ends a running member at all.
    #[test]
    fn team_restart_forces_only_a_resume() {
        let Command::Team { action: TeamAction::Restart { members, resume, force } } = parse(&["team", "restart", "--resume", "dev", "--force"]) else {
            panic!()
        };
        assert_eq!((members, resume, force), (vec!["dev".to_string()], true, true));
        assert!(Cli::try_parse_from(["mira", "team", "restart", "--force"]).is_err());
    }

    /// `agent new --host` goes with `--dir`: both, or neither.
    #[test]
    fn an_agent_on_a_host_needs_a_directory_there() {
        let Command::Agent { action: AgentAction::New { host, dir, task, .. } } =
            parse(&["agent", "new", "--host", "box", "--dir", "/srv", "look"])
        else {
            panic!()
        };
        assert_eq!((host.as_deref(), dir.as_deref(), task), (Some("box"), Some("/srv"), vec!["look".to_string()]));
        assert!(Cli::try_parse_from(["mira", "agent", "new", "--host", "box", "look"]).is_err());
        assert!(Cli::try_parse_from(["mira", "agent", "new", "--dir", "/srv", "look"]).is_err());
        // A team's, the same.
        let Command::Team { action: TeamAction::Start { host, dir, .. } } =
            parse(&["team", "start", "squad", "--host", "box", "--dir", "/srv", "go"])
        else {
            panic!()
        };
        assert_eq!((host.as_deref(), dir.as_deref()), (Some("box"), Some("/srv")));
        assert!(Cli::try_parse_from(["mira", "team", "start", "squad", "--host", "box", "go"]).is_err());
    }

    /// `team start --cwd` starts it in a folder here, so never with a
    /// remote's --host, --dir or --on.
    #[test]
    fn team_start_takes_a_folder_here() {
        let Command::Team { action: TeamAction::Start { cwd, task, .. } } = parse(&["team", "start", "squad", "--cwd", "../other", "go"]) else {
            panic!()
        };
        assert_eq!((cwd.as_deref(), task), (Some("../other"), vec!["go".to_string()]));
        let Command::Team { action: TeamAction::Start { skills, task, .. } } = parse(&["team", "start", "squad", "--skills", "add", "go"]) else {
            panic!()
        };
        assert_eq!((skills.as_deref(), task), (Some("add"), vec!["go".to_string()]));
        assert!(Cli::try_parse_from(["mira", "team", "start", "squad", "--skills", "yes"]).is_err());
        for with in [&["--host", "box", "--dir", "/srv"][..], &["--on", "box"]] {
            let team = [&["mira", "team", "start", "squad", "--cwd", "../other"][..], with, &["go"]].concat();
            assert!(Cli::try_parse_from(team).is_err(), "{with:?}");
        }
    }

    /// `--on` names a saved computer in place of `--host`, never with it;
    /// `--dir` beside it picks another directory there.
    #[test]
    fn on_a_saved_computer_stands_for_host_and_directory() {
        let Command::Agent { action: AgentAction::New { host, dir, on, task, .. } } = parse(&["agent", "new", "--on", "box", "look"]) else {
            panic!()
        };
        assert_eq!((host, dir, on.as_deref(), task), (None, None, Some("box"), vec!["look".to_string()]));
        let Command::Team { action: TeamAction::Start { host, dir, on, .. } } = parse(&["team", "start", "squad", "--on", "box", "go"]) else {
            panic!()
        };
        assert_eq!((host, dir, on.as_deref()), (None, None, Some("box")));
        for with in [&["--host", "box"][..], &["--host", "box", "--dir", "/srv"]] {
            let agent = [&["mira", "agent", "new", "--on", "box"][..], with, &["look"]].concat();
            assert!(Cli::try_parse_from(agent).is_err(), "{with:?}");
            let team = [&["mira", "team", "start", "squad", "--on", "box"][..], with, &["go"]].concat();
            assert!(Cli::try_parse_from(team).is_err(), "{with:?}");
        }
    }

    /// `--on` with `--dir` runs on the saved computer's host in that other
    /// directory; `--dir` still never goes alone.
    #[test]
    fn on_a_saved_computer_takes_another_directory_there() {
        let Command::Agent { action: AgentAction::New { host, dir, on, .. } } =
            parse(&["agent", "new", "--on", "box", "--dir", "/srv", "look"])
        else {
            panic!()
        };
        assert_eq!((host, dir.as_deref(), on.as_deref()), (None, Some("/srv"), Some("box")));
        let Command::Team { action: TeamAction::Start { host, dir, on, .. } } =
            parse(&["team", "start", "squad", "--on", "box", "--dir", "/srv", "go"])
        else {
            panic!()
        };
        assert_eq!((host, dir.as_deref(), on.as_deref()), (None, Some("/srv"), Some("box")));
        assert!(Cli::try_parse_from(["mira", "agent", "new", "--dir", "/srv", "look"]).is_err());
        assert!(Cli::try_parse_from(["mira", "team", "start", "squad", "--dir", "/srv", "go"]).is_err());
    }

    /// `ssh forward` takes a port, or --app for the app's socket: not both,
    /// not neither.
    #[test]
    fn ssh_forward_takes_a_port_or_the_app() {
        let Command::Ssh { action: SshAction::Forward { port, app, .. } } = parse(&["ssh", "forward", "3000"]) else {
            panic!()
        };
        assert_eq!((port, app), (Some(3000), false));
        let Command::Ssh { action: SshAction::Forward { port, app, pane } } =
            parse(&["ssh", "forward", "--app", "--pane", "p1"])
        else {
            panic!()
        };
        assert_eq!((port, app, pane.as_deref()), (None, true, Some("p1")));
        assert!(Cli::try_parse_from(["mira", "ssh", "forward"]).is_err());
        assert!(Cli::try_parse_from(["mira", "ssh", "forward", "3000", "--app"]).is_err());
    }

    /// `ssh open` takes a host, with --dir if it likes, or --on a saved
    /// computer, which stands for both: one of them, never a computer and
    /// a host or a directory. --tab beside --on changes nothing.
    #[test]
    fn ssh_open_takes_a_host_or_a_saved_computer() {
        let Command::Ssh { action: SshAction::Open { host, tab, dir, on } } =
            parse(&["ssh", "open", "-p 2222 me@box", "--tab", "--dir", "~/work"])
        else {
            panic!()
        };
        assert_eq!((host.as_deref(), tab, dir.as_deref(), on), (Some("-p 2222 me@box"), true, Some("~/work"), None));
        let Command::Ssh { action: SshAction::Open { host, dir, on, .. } } = parse(&["ssh", "open", "--on", "devbox"]) else {
            panic!()
        };
        assert_eq!((host, dir, on.as_deref()), (None, None, Some("devbox")));
        parse(&["ssh", "open", "--on", "devbox", "--tab"]);
        for refused in [
            &["ssh", "open"][..],
            &["ssh", "open", "box", "--on", "devbox"],
            &["ssh", "open", "--on", "devbox", "--dir", "/srv"],
        ] {
            assert!(Cli::try_parse_from([&["mira"][..], refused].concat()).is_err(), "{refused:?}");
        }
    }

    /// Screenshots taken in the same millisecond each get a file of their
    /// own, and none is overwritten.
    #[test]
    fn new_file_never_reuses_a_path() {
        let dir = std::env::temp_dir().join(format!("mira-new-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<_> = (0..3).map(|_| new_file(&dir, "shot", "png").unwrap().0).collect();
        let names: Vec<_> = paths.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names, ["shot.png", "shot-2.png", "shot-3.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Runs only on Windows CI: elsewhere there is no verbatim path to avoid.
    #[cfg(windows)]
    #[test]
    fn the_path_hooks_call_is_not_a_verbatim_one_bash_cannot_run() {
        let own = own_path().unwrap();
        assert!(!own.to_string_lossy().contains(r"\\?\"), "{}", own.display());
    }
}
