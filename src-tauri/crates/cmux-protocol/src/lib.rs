//! Shared types between the app, the CLI, and the TS bindings (mirrored by
//! hand in `src/bindings.ts` until tauri-specta generation lands).
//! Grows with the automation protocol in milestone M6.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDir {
    /// Children sit side by side (a vertical divider between them).
    Row,
    /// Children stack top to bottom (a horizontal divider between them).
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// A ready-made arrangement of a tab's panes (`cmux_core::layout::preset`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    /// Side by side in one row.
    SideBySide,
    /// Stacked in one column.
    Stacked,
    /// A grid of ceil(sqrt(n)) columns, the last row possibly short.
    Grid,
    /// The first pane large on the left, the rest stacked on the right.
    MainStack,
}

/// The split tree of one tab. Ratios are normalized to sum to 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum Node {
    Leaf {
        pane_id: String,
    },
    Split {
        dir: SplitDir,
        ratios: Vec<f32>,
        children: Vec<Node>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabSnapshot {
    pub id: String,
    /// Resolved title: explicit rename, else OSC title, else basename of
    /// the focused pane's cwd, else "shell".
    pub title: String,
    /// Focused pane's working directory, if known.
    pub cwd: Option<String>,
    pub root: Node,
    pub focused_pane: String,
    /// The color the person marked it with: a name from `TAB_COLORS` in
    /// cmux-core, which the theme turns into a shade.
    #[serde(default)]
    pub color: Option<String>,
    /// Unread notifications across the tab's panes.
    #[serde(default)]
    pub unread: u32,
    /// Body of the tab's most recent notification.
    #[serde(default)]
    pub last_notification: Option<String>,
    /// The team running in it, if it is a team's tab.
    #[serde(default)]
    pub team: Option<TeamRun>,
    /// Git branch of the focused pane's repository.
    #[serde(default)]
    pub branch: Option<String>,
    /// Pull request linked to that branch (needs `gh`).
    #[serde(default)]
    pub pr: Option<PrStatus>,
    /// TCP ports the tab's processes are listening on.
    #[serde(default)]
    pub ports: Vec<u16>,
    /// The pane shown alone, filling the tab, when one is.
    #[serde(default)]
    pub zoomed_pane: Option<String>,
    /// The tab shows its agents as the wall instead of its splits.
    #[serde(default)]
    pub wall: bool,
    /// The side of the wall it shows, or will when the wall is next on.
    #[serde(default)]
    pub wall_view: WallView,
    /// How the Agents side lays its agents out.
    #[serde(default)]
    pub wall_mode: WallMode,
    /// How the Tasks side lays its board out.
    #[serde(default)]
    pub task_layout: TaskLayout,
    /// Its agents' panes by urgency — needs you, working, idle, then the
    /// rest, ties in team order: who Focus shows when none is pinned.
    #[serde(default)]
    pub wall_urgency: Vec<String>,
    /// Its agents' panes in team order, cut into the Grid's pages of
    /// `agentsPerTab`; none without agents.
    #[serde(default)]
    pub wall_pages: Vec<Vec<String>>,
    /// Its panes that are not agents — terminals, browsers, diffs and
    /// graphs — in pane order: the wall's Tools.
    #[serde(default)]
    pub wall_tools: Vec<WallTool>,
    /// Where the tab's frame sits on the board, and its size (derived from
    /// its cards). Card positions are relative to the frame's `x`, `y`.
    #[serde(default)]
    pub frame: BoardRect,
    /// Every pane's card on the board, in the tab's pane order.
    #[serde(default)]
    pub cards: Vec<CardRect>,
}

/// One entry of the palette's action table, as the page sends it to build
/// the menu bar from: the table lives in the frontend, beside the code each
/// action runs, and the menu is built from it so the two cannot drift.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuAction {
    pub id: String,
    /// "Area: Verb", as the palette lists it.
    pub title: String,
    /// `ActionGroup` in `actions.ts`: "tabs", "view", "pane", …
    pub group: String,
}

/// A pane of a tab that is not an agent but is worth a place beside them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallTool {
    pub pane_id: String,
    pub kind: ToolKind,
    /// What the pane is, in a few words, as its card on the board says.
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    /// A shell, a command pane or an SSH pane.
    Terminal,
    Browser,
    Diff,
    Graph,
}

/// How the workspace is shown: one tab at a time with its splits, or every
/// pane of every tab as a card on one board.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    Tabs,
    Board,
}

/// The side of a tab's wall on show: its agents' terminals, or the task
/// board of what they were given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallView {
    #[default]
    Agents,
    Tasks,
}

impl WallView {
    pub fn is_agents(&self) -> bool {
        *self == WallView::Agents
    }
}

/// How the Agents side of a wall lays its agents out: one large with the
/// rest in a strip beside it, or all of them in an even grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallMode {
    #[default]
    Focus,
    Grid,
}

impl WallMode {
    pub fn is_focus(&self) -> bool {
        *self == WallMode::Focus
    }
}

/// How the Tasks side of a wall lays its board out: a column per status,
/// or a row per agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskLayout {
    #[default]
    Columns,
    Swimlanes,
}

impl TaskLayout {
    pub fn is_columns(&self) -> bool {
        *self == TaskLayout::Columns
    }
}

/// The part of the board on screen: `x`, `y` is the board point at the
/// viewport's top-left corner, `zoom` the screen pixels per board unit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, zoom: 1.0 }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct BoardRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A pane's card, relative to its tab's frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardRect {
    pub pane_id: String,
    /// What the card's header says the pane is.
    #[serde(default)]
    pub title: String,
    #[serde(flatten)]
    pub rect: BoardRect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStatus {
    pub number: u64,
    /// OPEN | MERGED | CLOSED
    pub state: String,
    pub url: String,
    /// "pass" | "fail" | "pending" | "none"
    pub checks: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub tabs: Vec<TabSnapshot>,
    pub active_tab: String,
    /// Panes with unread notifications (frontend draws the attention ring).
    #[serde(default)]
    pub unread_panes: Vec<String>,
    /// Command panes (frontend draws the 🤖 chip).
    #[serde(default)]
    pub agent_panes: Vec<AgentPane>,
    /// Browser panes and their current URLs.
    #[serde(default)]
    pub browser_panes: Vec<BrowserPane>,
    /// Remote (SSH) panes and their display host.
    #[serde(default)]
    pub remote_panes: Vec<RemotePane>,
    /// Diff panes and what each one is showing.
    #[serde(default)]
    pub diff_panes: Vec<DiffPane>,
    /// Release-notes panes and the version each one shows.
    #[serde(default)]
    pub whats_new_panes: Vec<WhatsNewPane>,
    /// Commit-graph panes and the repository each one reads.
    #[serde(default)]
    pub graph_panes: Vec<GraphPane>,
    /// Markdown panes and the file each one shows.
    #[serde(default)]
    pub markdown_panes: Vec<MarkdownPane>,
    /// File tree panes and the directory each one lists.
    #[serde(default)]
    pub file_tree_panes: Vec<FileTreePane>,
    /// Agent-editor panes: each edits the role, way and team files.
    #[serde(default)]
    pub agent_editor_panes: Vec<AgentEditorPane>,
    /// Settings panes: at most one, showing mirador.json's settings.
    #[serde(default)]
    pub settings_panes: Vec<SettingsPane>,
    /// Usage panes: at most one, showing each harness's account.
    #[serde(default)]
    pub usage_panes: Vec<UsagePane>,
    /// GPU panes: at most one, showing this computer's GPUs.
    #[serde(default)]
    pub gpu_panes: Vec<GpuPane>,
    /// Computers panes: at most one, showing the saved computers.
    #[serde(default)]
    pub computers_panes: Vec<ComputersPane>,
    /// Shop panes: at most one, showing the shops and their teams.
    #[serde(default)]
    pub shop_panes: Vec<ShopPane>,
    /// Every pane running a Claude Code agent, for the wall to draw.
    #[serde(default)]
    pub agents: Vec<AgentInfo>,
    #[serde(default)]
    pub view: View,
    #[serde(default)]
    pub camera: Camera,
    /// How many cameras were set from outside since launch (`SetCamera`):
    /// what the board's own saves say they have seen.
    #[serde(default)]
    pub camera_sets: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserPane {
    pub pane_id: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffPane {
    pub pane_id: String,
    /// Repository root the diff is taken in.
    pub repo: String,
    /// What is being diffed: "worktree", "staged", or a revspec.
    pub spec: String,
    /// The one file it shows, relative to `repo`; every file when absent.
    #[serde(default)]
    pub path: Option<String>,
}

/// A place an agent or a team could run instead of here, for the person
/// to choose: a saved computer, by its name, or the unsaved remote a pane
/// is on, by its host; and the directory there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartWhere {
    pub label: String,
    pub host: String,
    pub dir: String,
}

/// Where a start from the app could run: `here`, the directory on this
/// computer it runs in unless another is picked; besides this computer,
/// the saved computers (the one the pane is on first), and the remote the
/// pane is on when no saved computer is that remote. Both empty: only
/// here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartPlaces {
    pub here: Option<String>,
    /// The person's `defaultCwd` folder, offered first on this computer,
    /// when it is not `here`.
    pub default_dir: Option<String>,
    pub computers: Vec<StartWhere>,
    pub pane_remote: Option<StartWhere>,
    /// Why no remote can run this start, when none can: the places are
    /// still listed, to be shown and not picked, so the person sees why
    /// it runs here.
    #[serde(default)]
    pub unavailable: Option<String>,
    /// Why mirador.json cannot be read, when it cannot: no computers are
    /// listed then.
    #[serde(default)]
    pub config_problem: Option<String>,
}

/// Where the person chose that a start from the app runs. Never a host:
/// a saved computer is named, and the pane's remote is read from the pane
/// again in Rust. `dir` is another directory than the place's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StartPlace {
    Local {
        #[serde(default)]
        dir: Option<String>,
    },
    PaneRemote {
        #[serde(default)]
        dir: Option<String>,
    },
    Computer {
        name: String,
        #[serde(default)]
        dir: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePane {
    pub pane_id: String,
    /// Display label (destination), e.g. "user@box".
    pub host: String,
}

/// Automation socket request. One JSON object per line; `pane_id: None`
/// targets the focused pane of the active tab.
// One is read per socket line and handled at once, never stored in bulk,
// so a large variant costs nothing worth boxing every hook's fields for.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    ListTabs,
    NewTab {
        #[serde(default)]
        command: Option<String>,
    },
    SplitPane {
        #[serde(default)]
        pane_id: Option<String>,
        dir: SplitDir,
        #[serde(default)]
        command: Option<String>,
    },
    ClosePane {
        pane_id: String,
    },
    /// Closes a tab and every pane in it.
    CloseTab {
        tab_id: String,
    },
    FocusPane {
        pane_id: String,
    },
    /// Shows a pane alone, filling its tab; `zoom: false` shows the whole
    /// tab again, and without `zoom` it toggles.
    ZoomPane {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        zoom: Option<bool>,
    },
    /// Swaps a pane (the focused one without `pane_id`) with its neighbor
    /// in `direction`; refused when it has none there.
    SwapPane {
        #[serde(default)]
        pane_id: Option<String>,
        direction: Direction,
    },
    /// Moves a pane (the focused one without `pane_id`) onto `target`, a
    /// pane of the same tab: swapped with it without `side`, docked beside
    /// it on `side` otherwise. Refused across tabs and when nothing moved.
    MovePane {
        #[serde(default)]
        pane_id: Option<String>,
        target: String,
        #[serde(default)]
        side: Option<Direction>,
    },
    /// Moves a tab to place `to` (from 0) in the tab order, the last place
    /// past the end; refused when it is there already. The tab is `tab_id`,
    /// else the one holding `pane_id` (the asking pane), else the active one.
    MoveTab {
        #[serde(default)]
        tab_id: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        to: usize,
    },
    /// Moves every pane of a tab one place along its pane order, or back
    /// one with `back`; refused for a tab of one pane. The tab is `tab_id`,
    /// else the one holding `pane_id` (the asking pane), else the active
    /// one — as for the two below.
    RotatePanes {
        #[serde(default)]
        tab_id: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        back: bool,
    },
    /// Gives every pane of a tab an equal share of its split; refused when
    /// they already have one.
    EqualizePanes {
        #[serde(default)]
        tab_id: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Lays a tab's panes out afresh as `preset`, in their order; refused
    /// when they already are.
    ApplyLayout {
        #[serde(default)]
        tab_id: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        preset: Preset,
    },
    /// Shows the workspace as `view`; without it, only answers which view
    /// is shown.
    View {
        #[serde(default)]
        view: Option<View>,
    },
    /// Where the board is looked at. Saved, and told to the board, which
    /// shows it and drops any save of its own still pending (it would
    /// land over this one). The board's own saves are never broadcast:
    /// it shows them already.
    SetCamera {
        x: f64,
        y: f64,
        zoom: f64,
        /// The board's size on screen: with the camera, where a new frame
        /// goes (where it is being looked at).
        #[serde(default)]
        width: Option<f64>,
        #[serde(default)]
        height: Option<f64>,
    },
    /// Moves or resizes a pane's card, relative to its tab's frame. Refused
    /// (left where it was) over another card, or growing its frame into
    /// another frame; answers where the card is.
    SetCardRect {
        pane_id: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    /// Moves a tab's frame, its cards with it; refused onto another frame.
    /// Answers where the frame is.
    SetFramePosition {
        tab_id: String,
        x: f64,
        y: f64,
    },
    /// Types `data` into a pane, as the person's keys are: it counts as
    /// typing there (`handoff::send` queues behind a draft only in a pane
    /// someone typed into, and waits for typing to stop).
    SendInput {
        #[serde(default)]
        pane_id: Option<String>,
        data: String,
    },
    /// Types the paths of `paths` (absolute, on this computer) into a pane,
    /// as dropping them on it does: in an SSH pane, the paths of copies
    /// sent to its remote first. Answers the paths typed.
    SendFile {
        #[serde(default)]
        pane_id: Option<String>,
        paths: Vec<String>,
    },
    /// Answers the pane's `text`, and its terminal's `cursor` as
    /// `[row, column]` from 0 into those lines — null when its row is not
    /// among them.
    ReadScreen {
        #[serde(default)]
        pane_id: Option<String>,
        /// Trailing buffer lines to return (default: the visible screen).
        #[serde(default)]
        lines: Option<u32>,
    },
    Notify {
        #[serde(default)]
        pane_id: Option<String>,
        /// Target the pane whose shell owns this tty (e.g. "ttys004") —
        /// how hooks running inside a pane address their own pane.
        #[serde(default)]
        tty: Option<String>,
        #[serde(default)]
        title: Option<String>,
        body: String,
        /// Claude Code daemon job id, for a hook from a background session:
        /// its tty and inherited pane id are the daemon's, not a pane's.
        #[serde(default)]
        job: Option<String>,
        /// What a hook's notification is about, so a team can keep the
        /// ones the person wants; absent for a plain one (an OSC 9,
        /// `mira notify`, a run).
        #[serde(default)]
        kind: Option<NotifyKind>,
    },
    /// Quits the app. With `end_sessions`, every terminal session is ended
    /// first, held ones included; without it, held sessions keep running
    /// for the next launch (as with Cmd+Q).
    Quit {
        #[serde(default)]
        end_sessions: bool,
    },
    /// Records the agent session running in a pane (for resume-on-restore),
    /// and — from a CLI that sends them — what the hook says it is doing:
    /// Claude Code's (`mira claude-hook`), or a Codex's, Pi's or
    /// OpenCode's (`mira agent-hook`, `mira codex-notify`).
    AgentSession {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        tty: Option<String>,
        /// The harness, by its program: `claude`, `codex`, `pi`, `opencode`.
        agent: String,
        /// Its session (a Codex's thread); none only from a harness that
        /// did not say, whose event then only sets the status. Claude
        /// Code's always says.
        #[serde(default)]
        session_id: Option<String>,
        /// See `Notify::job`.
        #[serde(default)]
        job: Option<String>,
        /// The hook's event ("stop", "prompt-submit", …), in `mira
        /// claude-hook`'s words whichever harness sent it.
        /// Absent from older CLIs, which then only record the session.
        #[serde(default)]
        event: Option<String>,
        /// Why a `session-start` came (Claude Code's `source`: "startup",
        /// "resume", "clear", "compact"); absent from older CLIs.
        #[serde(default)]
        source: Option<String>,
        /// The session's transcript (`transcript_path` in the hook's
        /// payload): where its subagents' transcripts are found.
        #[serde(default)]
        transcript_path: Option<String>,
        /// A Notification hook's `notification_type` ("permission_prompt",
        /// "idle_prompt", …), when Claude Code sends one.
        #[serde(default)]
        notification_type: Option<String>,
        /// A Notification hook's message.
        #[serde(default)]
        message: Option<String>,
        /// The model it runs on, from a harness that says (Pi's extension, OpenCode's plugin).
        #[serde(default)]
        model: Option<String>,
        /// The size of its context, in tokens, and how large that can
        /// grow, from a harness that says; absent when it does not know.
        #[serde(default)]
        context_tokens: Option<u64>,
        #[serde(default)]
        context_window: Option<u64>,
        /// The `CLAUDE_CONFIG_DIR` the session runs under, when one is set:
        /// its conversations are kept there, so a resume must set it again.
        /// Absent for the default (`~/.claude`) and from older CLIs.
        #[serde(default)]
        config_dir: Option<String>,
        /// A SessionEnd hook's `reason` ("prompt_input_exit", "clear", …):
        /// only an exit forgets the session. Absent from older CLIs, whose
        /// session ends then forget nothing.
        #[serde(default)]
        reason: Option<String>,
        /// The user messages of the turn a stop ends, from a harness that
        /// says (a Codex's notify `input-messages`): how a message handed
        /// to it with `codex queue` is known to have run. Absent from
        /// older CLIs.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        input_messages: Vec<String>,
        /// The turn a stop ends, from a harness that names it (a Codex's
        /// notify `turn-id`). Absent from older CLIs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn_id: Option<String>,
        /// The directory Claude Code started in, sent with its SessionStart
        /// on a startup or a resume (`agents::claude_launch_cwd`): the
        /// agent pane's own, which its shell, busy running Claude, never
        /// reports, and where a restore resumes it. Later hooks' `cwd`
        /// follows the agent's `cd` and is not sent. Absent from older CLIs.
        #[serde(default)]
        cwd: Option<String>,
    },
    /// Starts an agent in a new pane (a split of the calling pane, or a new
    /// tab): plain Claude Code, or a role's harness, model and prompt.
    AgentNew {
        /// A role the calling pane's directory sees (`RoleCatalog`); none
        /// starts plain `claude`, or `harness`.
        #[serde(default)]
        role: Option<String>,
        /// Without a role, what to start: Claude Code (default) or Codex.
        #[serde(default)]
        harness: Option<Harness>,
        /// The title of the task's card, instead of one made from `task`.
        #[serde(default)]
        title: Option<String>,
        /// The first prompt, typed in as Claude's initial message.
        #[serde(default)]
        task: Option<String>,
        /// "split" (default) or "tab".
        #[serde(default)]
        target: Option<String>,
        /// The pane a split comes from, and whose directory the agent
        /// starts in; the focused pane when absent.
        #[serde(default)]
        pane_id: Option<String>,
        /// An ssh host to run it on instead, in `dir` there. Both or
        /// neither; Claude Code only, for now.
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        dir: Option<String>,
        /// A saved computer's name, standing for its host and dir, which
        /// the app looks up in its own config. Not with `host` or `dir`.
        #[serde(default)]
        on: Option<String>,
    },
    /// Every agent pane and what it is doing.
    AgentList,
    /// A Claude Code agent's progress and its subagents, from its
    /// transcripts: `pane_id`'s agent, or the focused pane's.
    AgentActivity {
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Shows the tab of `pane_id` (the focused pane when absent) as the
    /// wall of its agents, or its splits again when it already is. With a
    /// `mode`, shows the wall's agents in that layout instead, turning it
    /// on if it is off. Answers `{"wall": bool, "wallMode": …}`.
    AgentWall {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        mode: Option<WallMode>,
    },
    /// Shows the tab of `pane_id` (the focused pane's when absent) as its
    /// wall, on the Tasks side: its task board. Answers `{"wall": true,
    /// "wallView": "tasks"}`.
    AgentBoard {
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Opens the editor for the role, way and team files `pane_id`'s
    /// directory sees: a split of that pane, or a tab with `target` "tab".
    AgentEditor {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        target: Option<String>,
    },
    /// Shows the settings pane, or opens one: a split of `pane_id`, or a
    /// tab with `target` "tab"; without a target, where `editorOpensIn`
    /// says.
    Settings {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        target: Option<String>,
    },
    /// Types `message` into another agent's terminal as its next prompt:
    /// `to` is a teammate's name in the caller's tab (`pane_id`'s) — a team
    /// member's, a session's, a role's — or any pane's id. Refused for a
    /// pane running no agent, and for one waiting on a person unless
    /// `force`. Queued, unless `force`, while the person has a draft in
    /// its input box or is typing there, or a Codex agent is at work on a
    /// turn: the answer's `queued` says so.
    AgentSend {
        to: String,
        message: String,
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        force: bool,
        /// Into the turn at work, rather than after it: a working Codex is
        /// typed into at once (its steer), and a working Claude Code is
        /// pressed its send-now key after the message, which it would
        /// otherwise hold until its current step ends. Refused for any
        /// other harness. Unlike `force`, it answers no permission prompt.
        #[serde(default)]
        now: bool,
        /// A card written by hand the message is for, by id or a prefix of
        /// one: it is logged on that card rather than on one of its own.
        #[serde(default)]
        card: Option<String>,
        /// The title of the message's card, instead of one made from it.
        #[serde(default)]
        title: Option<String>,
    },
    /// Starts an agent on a new conversation, typing its harness's command
    /// for that (`/clear`, Codex's `/new`): `name` as `AgentSend` finds it,
    /// else `pane_id` itself. Refused as `AgentSend` is, and for a harness
    /// with no such command; a working agent takes it after its turn.
    AgentClear {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        force: bool,
    },
    /// Types the messages `AgentSend` queued for `to` (found as it finds
    /// it) now, past the person's draft and the agent's work, but not past
    /// a question asked of the person; a working Claude Code is pressed
    /// its send-now after each. Refused when none are queued.
    AgentSendQueued {
        to: String,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Where a message `AgentSend` queued is, by the `queued.id` it answered with:
    /// `ahead` of it while still queued, `deliveredMs` once typed, neither
    /// once dropped with its pane.
    AgentQueued { message_id: u64 },
    /// The pane `name` means from `pane_id`'s tab, as `AgentSend` finds it.
    AgentFind {
        name: String,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Starts a team in a tab of its own: every member, laid out, each
    /// told who its teammates are. `task` goes to the lead. The team is
    /// the one `pane_id`'s directory sees.
    TeamStart {
        team: String,
        #[serde(default)]
        task: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        /// The title of the task's card, instead of one made from `task`.
        #[serde(default)]
        title: Option<String>,
        /// An ssh host to run every member on instead, in `dir` there.
        /// Both or neither.
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        dir: Option<String>,
        /// A saved computer's name, standing for its host and dir, which
        /// the app looks up in its own config. Not with `host` or `dir`.
        #[serde(default)]
        on: Option<String>,
        /// An absolute folder on this computer to start the team in,
        /// instead of `pane_id`'s directory: the team is the one it sees,
        /// and every member works there. Not with `host`, `dir` or `on`.
        #[serde(default)]
        cwd: Option<String>,
        /// Whether to set up the skills the team brings in the project,
        /// when the start asks (`TeamSkillsQuestion`).
        #[serde(default)]
        skills: Option<SkillsAnswer>,
    },
    /// Every running team: its tab, and each member's pane and state.
    TeamList,
    /// The task board of `pane_id`'s tab, or of every tab with `all`.
    TaskList {
        #[serde(default)]
        all: bool,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// What agents finished in the last `hours` (24 when absent), and every
    /// card waiting on a person, grouped by tab and team, across every tab.
    Recap {
        #[serde(default)]
        hours: Option<u64>,
    },
    /// What is worth doing next, across every tab: cards waiting on a
    /// person, agents whose latest turn had failures (if it ended in the
    /// last `hours`, 24 when absent, or is still going), cards agents
    /// wrote, and cards no one has been sent.
    Next {
        #[serde(default)]
        hours: Option<u64>,
    },
    /// Bridges a Telegram bot to the agent `to` (as `AgentSend` finds it):
    /// the chat that sends `/start <code>` types into it and hears when its
    /// turn ends or it asks permission. Replaces that pane's bridge, if any.
    /// Answers the pane, the code, and the bot's username.
    TelegramConnect {
        to: String,
        token: Secret,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Ends the Telegram bridge of the agent `to`.
    TelegramDisconnect {
        to: String,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Every Telegram bridge, as [`TelegramBridge`]s.
    TelegramStatus,
    /// Writes a card for the agent `to` (as `AgentSend` finds it), on its
    /// tab's board, or for nobody yet, on `pane_id`'s tab's. Answers its id.
    TaskAdd {
        title: String,
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        /// More about it than the title says.
        #[serde(default)]
        description: Option<String>,
    },
    /// Puts a card written by hand in `column`; `card` is its id, or a
    /// prefix of one card's only.
    TaskMove {
        card: String,
        column: TaskColumn,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// The task log, oldest first: of the agent `name` (as `AgentSend`
    /// finds it), else of `pane_id`'s tab, or all of it with `all`.
    AgentHistory {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        all: bool,
        #[serde(default)]
        pane_id: Option<String>,
        /// The history of one card instead, by id or a prefix of one.
        #[serde(default)]
        card: Option<String>,
    },
    /// What an agent did, turn by turn: of the agent `name` (as
    /// `AgentSend` finds it), else of `pane_id`. Only its last `turns`
    /// turns when given.
    AgentTrail {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        turns: Option<u32>,
    },
    /// One action of that trail in full, by its id.
    AgentTrailDetail {
        action_id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Adds a member to the team of `pane_id`'s tab, beside the others.
    /// `task` is its first message.
    TeamAdd {
        role: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        task: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
        /// The title of the task's card, instead of one made from `task`.
        #[serde(default)]
        title: Option<String>,
    },
    /// Starts again the members of `pane_id`'s team whose agent has exited
    /// or whose pane was closed — `members` by name, or all of them. With
    /// `resume`, the running ones too: each is ended and started again in
    /// its pane, on its conversation. Not one at work or waiting on a
    /// person, unless `force`.
    TeamRestart {
        #[serde(default)]
        members: Vec<String>,
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        resume: bool,
        #[serde(default)]
        force: bool,
    },
    /// `AgentClear` for every running member of `pane_id`'s team, the lead
    /// last.
    TeamClear {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        force: bool,
    },
    /// Saves the conversations of `pane_id`'s team as `name` (the team's
    /// name by default), to resume after a restart. Nothing is saved
    /// unless every member's can be.
    TeamSave {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Opens the team save `name` in a tab of its own, each member
    /// resuming its conversation.
    TeamResume { name: String },
    /// Where a start from `pane_id` — of `role`, of the plain `harness`,
    /// or of `team` — could run besides this computer, and why none can
    /// when none can: what the app's palette asks *Where* from.
    StartPlaces {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        harness: Option<Harness>,
        #[serde(default)]
        team: Option<String>,
    },
    /// What team `team` — the one `pane_id`'s directory sees — tells its
    /// members, in tokens, and the least that costs each turn.
    TeamCost {
        team: String,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Team `team` — the one `pane_id`'s directory sees — as a bundle's
    /// text, with the roles and ways of working it needs
    /// (`cmux_core::team_bundle`).
    TeamExport {
        team: String,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// What importing `bundle`, a bundle's text, into the repository of
    /// `pane_id` (`repo`) or the user's config directory would do — and,
    /// with `yes`, does. A text, never a path: the app reads no file it is
    /// pointed at.
    TeamImport {
        bundle: String,
        #[serde(default)]
        repo: bool,
        #[serde(default)]
        rename: Option<String>,
        #[serde(default)]
        yes: bool,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// What the Shop pane shows of one shop team (`ShopTeamDetail`):
    /// `from` and `team` as `TeamInstall` takes them; the plan is for
    /// `pane_id`'s places.
    ShopTeam {
        from: String,
        team: String,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// [`TeamImport`] for the team `team` of a shop: `from` is a listed
    /// shop's name, or a git URL, which is not added to the list. The shop
    /// is fetched and the team's folder checked first. Answers the import's
    /// `plan` and `problem`, plus `team`, `shop` (its name when listed), `url`,
    /// `commit`, `version` and `license`. With `yes`, the install's pin is
    /// written beside the team file.
    TeamInstall {
        from: String,
        team: String,
        #[serde(default)]
        repo: bool,
        #[serde(default)]
        rename: Option<String>,
        #[serde(default)]
        yes: bool,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Saves one agent's conversation: `name` as `AgentSend` finds it,
    /// else `pane_id`'s, as `save_as` (what it goes by, by default).
    AgentSave {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        save_as: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Opens one agent's save `name` beside `pane_id`, or in a new tab.
    AgentResume {
        name: String,
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        tab: bool,
    },
    /// Every save, team's and agent's, newest first.
    SaveList,
    /// Agent-visible command execution: opens a command pane (split of the
    /// focused pane, or a new tab) whose PTY runs the command directly —
    /// exit detection, output capture, and human interruption all work.
    Run {
        command: String,
        /// "split" (default) or "tab"
        #[serde(default)]
        target: Option<String>,
        /// Block until the command exits; returns exit code + clean output.
        #[serde(default)]
        wait: bool,
        /// Wait timeout in seconds (default 600).
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    /// Command-pane run history (the agent activity audit log).
    ListRuns,
    /// Each harness's account: how it is signed in, its plan's limits, and
    /// what it used lately, read from its own files.
    Usage,
    /// This computer's GPUs: how busy each is, its memory and the processes
    /// holding it, as `nvidia-smi` or `ioreg` reports them.
    Gpu,
    /// Shows the usage pane, or opens one: a split of `pane_id`, or a tab
    /// with `target` "tab".
    UsageOpen {
        #[serde(default)]
        pane_id: Option<String>,
        target: String,
    },
    /// Shows the GPU pane, or opens one: a split of `pane_id`, or a tab
    /// with `target` "tab".
    GpuOpen {
        #[serde(default)]
        pane_id: Option<String>,
        target: String,
    },
    /// Opens a browser pane (split of the focused pane, or a new tab).
    BrowserOpen {
        url: String,
        #[serde(default)]
        target: Option<String>,
    },
    /// The Browser* verbs below default to the active tab's browser pane.
    BrowserNavigate {
        #[serde(default)]
        pane_id: Option<String>,
        url: String,
    },
    BrowserSnapshot {
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// The page as a PNG, base64 in `png`: the part the pane shows, at
    /// the display's resolution.
    BrowserScreenshot {
        #[serde(default)]
        pane_id: Option<String>,
    },
    BrowserClick {
        #[serde(default)]
        pane_id: Option<String>,
        /// Numeric id from a snapshot, or a CSS selector.
        target: String,
    },
    BrowserFill {
        #[serde(default)]
        pane_id: Option<String>,
        target: String,
        value: String,
    },
    BrowserEval {
        #[serde(default)]
        pane_id: Option<String>,
        js: String,
    },
    BrowserHistory {
        #[serde(default)]
        pane_id: Option<String>,
        /// "back" | "forward" | "reload"
        action: String,
    },
    /// The visible text of the element `selector` matches, or of the page.
    BrowserText {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        selector: Option<String>,
    },
    /// Types `text` into `target` key by key, at the cursor; a field or
    /// editable element not focused gets the cursor at its end first.
    BrowserType {
        #[serde(default)]
        pane_id: Option<String>,
        target: String,
        text: String,
    },
    /// Presses one key or chord ("Enter", "Shift+Tab", "Meta+A") on the
    /// focused element, or on `target`.
    BrowserPress {
        #[serde(default)]
        pane_id: Option<String>,
        key: String,
        #[serde(default)]
        target: Option<String>,
    },
    /// What the page logged to its console, and its errors, since it
    /// loaded: `errors` keeps only errors; `clear` empties the log after.
    BrowserConsole {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        errors: bool,
        #[serde(default)]
        clear: bool,
    },
    /// The page's fetch and XHR requests since it loaded, oldest first,
    /// without bodies or headers: `failed` keeps those with no response or
    /// a status of 400 and up; `url` those whose URL contains it; `clear`
    /// empties the log after. With `request`, an id from that list, that
    /// one request in full instead: its headers and bodies, each body its
    /// first 20,000 characters, with how many bytes were left out. Not
    /// named `id`, which is the envelope's own.
    BrowserNetwork {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        request: Option<u64>,
        #[serde(default)]
        failed: bool,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        clear: bool,
    },
    /// What the page keeps: the cookies the browser sends to it (HttpOnly
    /// ones too), and its origin's localStorage and sessionStorage. Each
    /// area is `{entries, omitted?}`, or `{error}` when it cannot be read.
    BrowserStorage {
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Waits until the page meets one condition: `selector` shown, `text`
    /// in its visible text, the loaded URL containing `url`, or `gone` no
    /// longer shown. Answers nothing when met; an error on timeout.
    BrowserWait {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        selector: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        gone: Option<String>,
        /// Seconds (default 10).
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    /// Opens a remote (SSH) pane running `ssh -tt <host>`, or a tab on
    /// the saved computer `on`.
    SshOpen {
        /// ssh host spec (alias, or full destination with options).
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        target: Option<String>,
        /// The directory there its shell starts in; the home without one.
        #[serde(default)]
        dir: Option<String>,
        /// A saved computer's name, standing for its host and dir, which
        /// the app looks up in its own config: a tab of its own there, as
        /// the palette opens one. Not with `host` or `dir`.
        #[serde(default)]
        on: Option<String>,
    },
    /// Host aliases from ~/.ssh/config.
    SshHosts,
    /// The saved computers (`computers` in mirador.json), as the app
    /// lists them: `computers`.
    ComputerList,
    /// Saves a computer: a name for an ssh host and the directory there
    /// where the work is. Answers the computer saved (`computer`).
    ComputerAdd { name: String, host: String, dir: String },
    /// Changes the saved computer `name`: each of `new_name`, `host` and
    /// `dir` given replaces its own. Answers the computer (`computer`).
    ComputerUpdate {
        name: String,
        #[serde(default)]
        new_name: Option<String>,
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        dir: Option<String>,
    },
    /// Removes the saved computer `name`.
    ComputerRemove { name: String },
    /// Shows the shop pane, or opens one: a split of `pane_id`, or a tab
    /// with `target` "tab"; without a target, where `editorOpensIn` says.
    ShopOpen {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        target: Option<String>,
    },
    /// Shows the computers pane, or opens one: a split of `pane_id`, or a
    /// tab with `target` "tab"; without a target, where `editorOpensIn`
    /// says.
    ComputerOpen {
        #[serde(default)]
        pane_id: Option<String>,
        #[serde(default)]
        target: Option<String>,
    },
    /// Tests a computer for agents, as an agent's start there would meet
    /// it: a saved one by `name`, or `host` and `dir` before saving one,
    /// never both. Answers a [`ComputerCheck`] (`check`), or ssh's error
    /// when the computer was not reached.
    ComputerTest {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        host: Option<String>,
        #[serde(default)]
        dir: Option<String>,
    },
    /// The team shops, the official one first: `shops`.
    ShopList,
    /// Fetches the shop at `url`, a git remote, and saves it under the
    /// name its `shop.json` gives. Answers what was added: `shop` (its
    /// `shop.json`), `url` and `teams`, how many its index lists.
    ShopAdd { url: String },
    /// Removes the saved shop `name`; the official one cannot be.
    ShopRemove { name: String },
    /// The teams of the shop `shop`, or of every shop in order, each
    /// fetched: `browsed`, a [`BrowsedShop`] each. One that cannot be
    /// fetched or read has its error in its entry; a shop named that
    /// cannot is the request's error.
    TeamBrowse {
        #[serde(default)]
        shop: Option<String>,
    },
    /// Forward (or cancel) `localhost:<port>` → remote's `localhost:<port>`
    /// over a remote pane's ControlMaster.
    SshForward {
        #[serde(default)]
        pane_id: Option<String>,
        port: u16,
        #[serde(default)]
        cancel: bool,
    },
    /// Forwards this app's socket to a remote pane's host, over its
    /// ControlMaster: a `mira` there reaches the app with `MIRA_SOCKET`
    /// set to the path it answers (`socket`).
    SshForwardApp {
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// The `mira` of this app's version on a remote pane's host, fetched
    /// there from its release the first time: its path (`mira`). A socket
    /// request with no CLI verb, for the e2e and by hand: starting an agent
    /// on a remote calls `ssh::ensure_mira` directly.
    SshMira {
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Writes `text` to `path` on a remote pane's host, exactly, owner-only.
    /// A socket request with no CLI verb, for the e2e and by hand: starting
    /// an agent on a remote calls `ssh::put_file` directly.
    SshPut {
        #[serde(default)]
        pane_id: Option<String>,
        path: String,
        text: String,
    },
    /// Opens a commit-graph pane (split of the source pane, or a new tab),
    /// for the repository the calling pane sits in.
    GraphOpen {
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Opens a markdown pane on a file (split of the source pane, or a new
    /// tab, where one already on that file is shown again). `path` is
    /// absolute: the CLI resolves it against its own directory.
    MarkdownOpen {
        path: String,
        #[serde(default)]
        target: Option<String>,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Opens a file tree pane on `dir`'s repository, or on `dir` outside
    /// one; without `dir`, on the source pane's directory's. Split of the
    /// source pane, or a tab, where one already on that root is shown
    /// again. `dir` is absolute: the CLI resolves it against its own
    /// directory.
    FileTreeOpen {
        #[serde(default)]
        dir: Option<String>,
        #[serde(default)]
        tab: bool,
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Lists the checkouts of the repository the calling pane sits in, so
    /// an agent can name one for `DiffOpen`.
    DiffWorktrees {
        #[serde(default)]
        pane_id: Option<String>,
    },
    /// Opens a diff pane (split of the source pane, or a new tab). The
    /// repository comes from the source pane's cwd: the calling pane when
    /// the CLI knows it, else whichever pane is focused.
    DiffOpen {
        /// "worktree" (default), "staged", or a revspec ("abc123",
        /// "main...HEAD").
        #[serde(default)]
        spec: Option<String>,
        #[serde(default)]
        target: Option<String>,
        /// The pane `mira diff` ran in. Absent from older clients, and
        /// when the environment is lost (sudo, a detached session).
        #[serde(default)]
        pane_id: Option<String>,
        /// Another checkout of the same repository to review instead of the
        /// calling pane's, by path or branch name.
        #[serde(default)]
        worktree: Option<String>,
        /// The one file to show: absolute (the CLI resolves it against its
        /// own directory) or relative to the repository's root.
        #[serde(default)]
        path: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub id: String,
    pub pane_id: String,
    pub command: String,
    /// Unix millis.
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPane {
    pub pane_id: String,
    pub command: String,
}

/// A coding-agent program Mirador recognizes in a pane's process table.
/// Claude Code is the one with hooks (status, resume on restart); the rest
/// are counted and shown as agents from their process alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Harness {
    #[default]
    Claude,
    Codex,
    OpenCode,
    Pi,
    Gemini,
    Amp,
    CursorAgent,
    Copilot,
    Aider,
    Goose,
    Qwen,
    Crush,
    Droid,
    Antigravity,
}

impl Harness {
    /// The name people know it by.
    pub fn label(self) -> &'static str {
        match self {
            Harness::Claude => "Claude Code",
            Harness::Codex => "Codex",
            Harness::OpenCode => "OpenCode",
            Harness::Pi => "Pi",
            Harness::Gemini => "Gemini CLI",
            Harness::Amp => "Amp",
            Harness::CursorAgent => "Cursor Agent",
            Harness::Copilot => "Copilot CLI",
            Harness::Aider => "Aider",
            Harness::Goose => "Goose",
            Harness::Qwen => "Qwen Code",
            Harness::Crush => "Crush",
            Harness::Droid => "Droid",
            Harness::Antigravity => "Antigravity",
        }
    }
}

/// What a Claude Code agent is doing, as its hooks last reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentStatus {
    /// A prompt was submitted, or a tool ran: Claude is on it.
    Working,
    /// Blocked on the human: a permission prompt, a question.
    NeedsYou,
    /// Finished its turn, waiting for the next prompt.
    Idle,
    /// Finished its turn with shells it started in the background still
    /// running. Never reported by a hook: derived from Idle and the
    /// shells listed (`PaneMeta::status`).
    Background,
}

/// What an agent's notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotifyKind {
    /// Blocked on the human: a permission prompt, a question.
    NeedsYou,
    /// Its turn ended on an error.
    Failed,
    /// Its turn ended.
    TurnEnded,
    /// It has been idle a while (or another notice that changes nothing).
    Reminder,
}

/// A pane running a coding agent: Claude Code, or another [`Harness`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub pane_id: String,
    /// The tab holding it.
    #[serde(default)]
    pub tab_id: String,
    /// The program it runs; Claude Code for anything its hooks or a role
    /// made an agent before the process was seen.
    #[serde(default)]
    pub harness: Harness,
    /// The `agentRoles` entry it was started with.
    pub role: Option<String>,
    /// Its name in its tab's team (`reviewer`, `dev-2`), when it is a
    /// member: what it is called first, whatever its harness — a Codex
    /// member has no session name to go by.
    #[serde(default)]
    pub member: Option<String>,
    /// Whether it has activity to show (`agent activity`, the panel, the
    /// wall's list): a Claude Code agent whose hooks said where its
    /// transcript is, or a Codex agent whose rollout Mirador has found.
    /// The one place that rule lives (`PaneMeta::has_activity`).
    #[serde(default)]
    pub has_activity: bool,
    /// A Pi, OpenCode or Antigravity agent on this computer with no
    /// activity because the extension, plugin or hooks that report it are
    /// not installed: what the setup fixes, so the app offers it.
    #[serde(default)]
    pub integration_missing: bool,
    /// The session's name, as `claude agents` lists it: one given with
    /// `--name` or `/rename`, or one Claude Code made up.
    #[serde(default)]
    pub name: Option<String>,
    /// The role's model, or the `--model` (`-m`) its process was started
    /// with; absent when it runs the harness's default.
    pub model: Option<String>,
    /// Its role's effort ("high", "max"); absent without a role, or when
    /// the role sets none.
    #[serde(default)]
    pub effort: Option<String>,
    /// What its hooks last said, or else what Claude Code's session file
    /// says (busy or idle); always absent for a harness other than Claude
    /// Code.
    pub status: Option<AgentStatus>,
    /// The last Notification message, e.g. what it needs permission for.
    pub message: Option<String>,
    /// The tool call a Claude Code agent waits on a permission for, read
    /// from its transcript when it started waiting; absent otherwise.
    #[serde(default)]
    pub asking: Option<Asking>,
    /// The shells a Claude Code agent has running in the background and has
    /// not heard the end of, whether it is working or idle.
    #[serde(default)]
    pub background: Vec<BackgroundTask>,
    /// What its own terminal title says it is on — the session's name or a
    /// task summary — when that adds to the role (`agents::title_topic`).
    #[serde(default)]
    pub topic: Option<String>,
    /// Unix millis of the last status change.
    pub since_ms: Option<u64>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// The ssh host it runs on, for an agent on a remote computer.
    #[serde(default)]
    pub remote_host: Option<String>,
    /// Messages `agent send` queued for it, waiting for a Codex agent's
    /// turn to end or for the person's draft in its input box to be sent
    /// or cleared.
    #[serde(default)]
    pub queued: u32,
    /// The Claude Code account it runs on, as its usage row is labelled
    /// (`AccountUsage::label`); None for another harness or a remote.
    #[serde(default)]
    pub account: Option<String>,
    /// That account's config directory, its process's `CLAUDE_CONFIG_DIR`
    /// or else the one its transcript is under; None on the default
    /// account (the app's own `CLAUDE_CONFIG_DIR`, else `~/.claude`).
    #[serde(default)]
    pub claude_config_dir: Option<String>,
}

/// How far an agent is through the task list it keeps (`TaskCreate` /
/// `TaskUpdate`, or an older `TodoWrite`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskProgress {
    pub done: u32,
    pub total: u32,
    /// What the task in progress says it is doing (its `activeForm`, or
    /// its subject).
    pub current: Option<String>,
}

/// Where a subagent is, as its transcript and its session's process say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubagentState {
    Running,
    /// Its last turn ended, or it handed back its report. It can be sent
    /// a message and run again.
    Done,
    /// Was running when the Claude Code hosting it exited.
    Stopped,
}

/// A value that must never be printed, such as a bot token: it debugs as
/// `<redacted>`, so no `{:?}` of a request shows it. Serialized as is.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// A Telegram bridge, as `TelegramStatus` lists it: never its token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramBridge {
    pub pane_id: String,
    /// The agent's name, as a message to it would name it.
    pub agent: String,
    /// Whether a chat has claimed it with its code.
    pub paired: bool,
}

/// A tool call an agent asks permission for: its tool, and what it is
/// about in a line, as its trail sums it up (a command, a path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asking {
    pub tool: String,
    pub summary: String,
}

/// A shell an agent started in the background and has not yet heard the
/// end of: Claude Code's id for it, what it runs in a line (its
/// description, else its command), and when the call that started it was
/// made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundTask {
    pub id: String,
    pub summary: String,
    pub started_ms: Option<u64>,
}

/// What one transcript adds up to: the model, the tokens, the tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSummary {
    /// The model of its last reply.
    pub model: Option<String>,
    /// Tokens it processed afresh: input not read from the cache, plus
    /// output, over every reply.
    pub tokens: u64,
    /// The size of its context at the last reply.
    pub context: u64,
    /// How large that context can grow, for its model, when known
    /// (`cmux_core::transcript::context_window`).
    #[serde(default)]
    pub context_window: Option<u64>,
    pub tool_calls: u32,
    /// What its replies cost at API list prices
    /// (`cmux_core::pricing`), each at its own model's rates and counting
    /// every token the transcript records, cache reads included. On a
    /// Claude subscription it is what the session would have cost, not
    /// what is billed. None when no reply could be priced.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    /// Some replies were by a model with no known price, and are not in
    /// `cost_usd`.
    #[serde(default)]
    pub unpriced: bool,
    /// Absent when it keeps no task list.
    pub tasks: Option<TaskProgress>,
    /// Unix millis of its first and latest entries.
    pub started_ms: Option<u64>,
    pub last_ms: Option<u64>,
    /// It is only what the agent itself reported of its model and context
    /// (Pi's extension, OpenCode's plugin), not a reading of its work: `tokens`,
    /// `tool_calls` and the times were never counted, and are not zero but
    /// unknown, so they are not to be shown. Absent from older apps.
    #[serde(default)]
    pub context_only: bool,
}

/// A subagent of a Claude Code session (`Agent` tool), from its transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentInfo {
    pub id: String,
    /// What it was asked to do, as the `Agent` call described it.
    pub description: Option<String>,
    /// Its `subagent_type`, e.g. `Explore`.
    pub agent_type: Option<String>,
    /// 1 for a subagent of the session, 2 for one of those's, …
    pub depth: u32,
    pub state: SubagentState,
    #[serde(flatten)]
    pub summary: TranscriptSummary,
}

/// What an agent pane's Claude Code session and its subagents are doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentActivity {
    pub pane_id: String,
    /// The session itself.
    pub session: TranscriptSummary,
    /// Running ones first, then the rest, latest activity first.
    pub subagents: Vec<SubagentInfo>,
}

/// What an agent pane's agent did, from its own transcript (Claude Code)
/// or rollout (Codex), oldest turn first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTrail {
    pub pane_id: String,
    pub turns: Vec<TrailTurn>,
    /// Turns before the first one in `turns`.
    pub older: u32,
    /// Turns left out between the first one — a card's, older than the
    /// latest — and the latest; 0 when they follow on.
    pub gap: u32,
    /// What it is a reading of: an answer with the version of the last
    /// is the same answer.
    pub version: Option<String>,
    /// Why there is nothing to show, when there is not: no transcript
    /// found, an agent without one, more than one Codex session.
    pub reason: Option<String>,
}

/// One turn of an agent's trail: a prompt and what the agent did for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrailTurn {
    /// Its first line, shortened. Absent for actions with no prompt before
    /// them (a transcript that starts mid-conversation).
    pub prompt: Option<String>,
    /// The whole prompt, up to a few thousand characters.
    pub text: Option<String>,
    /// Unix millis of its first and latest entries.
    pub started_ms: Option<u64>,
    pub last_ms: Option<u64>,
    /// In the order they were called.
    pub actions: Vec<TrailAction>,
}

/// One tool call, summed up: the full input and output stay in the agent's
/// transcript, read on demand as an [`ActionDetail`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrailAction {
    /// The tool call's id, which asks for its detail.
    pub id: String,
    pub tool: String,
    /// One line: a command, a path, a pattern, a URL, a description.
    pub summary: String,
    pub started_ms: Option<u64>,
    /// From the call to its result; absent until there is one.
    pub duration_ms: Option<u64>,
    pub status: ActionStatus,
    /// A failed command's, when its result says it.
    pub exit_code: Option<i32>,
    /// The first lines of its result, shortened.
    pub output: String,
    /// What sort of thing it did (`cmux_core::trail::action_kind`).
    #[serde(default)]
    pub kind: ActionKind,
}

/// What a trail action did, for counting a turn's reads and edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    /// Looked at files or the web: a read, a search, a fetch.
    Read,
    /// Changed files.
    Edit,
    /// Ran a command.
    Run,
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionStatus {
    Ok,
    Error,
    /// No result yet.
    Running,
    /// No result, and the agent moved on: interrupted, or the session
    /// was stopped under it.
    Interrupted,
}

/// One tool call in full, as its transcript has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionDetail {
    pub id: String,
    pub tool: String,
    /// Its input, as pretty-printed JSON.
    pub input: String,
    /// Its result's text; absent while there is none.
    pub output: Option<String>,
    pub is_error: bool,
}

/// A named way to start an agent: a Markdown file in a repository's
/// `.mirador/roles` or the config directory's `roles`, or an `agentRoles`
/// entry in mirador.json.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentRole {
    pub name: String,
    /// What it starts: Claude Code unless the role says otherwise.
    pub harness: Harness,
    /// `--model`: an alias ("opus", "sonnet") or a full model name.
    pub model: Option<String>,
    /// How hard its model thinks: Claude Code's `--effort`, Codex's
    /// `model_reasoning_effort` ("high", "max").
    pub effort: Option<String>,
    /// Codex's `--profile`: the person's own `<name>.config.toml` beside
    /// Codex's config.toml, for what a role cannot say itself (approvals,
    /// sandbox).
    pub profile: Option<String>,
    /// The role's own instructions, added to the harness's system prompt.
    pub prompt: Option<String>,
    /// The way of working it follows, by name: its prompt comes after the
    /// role's.
    pub way: Option<String>,
    /// One line saying what it is for, shown beside its name.
    pub description: Option<String>,
    /// Only these MCP servers, by name, wherever they are configured; none
    /// when empty. Absent, every server the agent would have anyway.
    pub mcp: Option<Vec<String>>,
    /// Only these plugins (`name` or `name@marketplace`); none when empty.
    pub plugins: Option<Vec<String>>,
    /// Only these skills (`pdf`, or `anthropic-skills:pdf`); none when
    /// empty, the built-in ones included.
    pub skills: Option<Vec<String>>,
    /// Permission rules, in Claude Code's own syntax (`Bash(git push *)`).
    pub tools: Option<ToolRules>,
    /// Whether Mirador's default allow rules for `mira` apply (Claude
    /// Code only); absent is yes. `false` leaves every `mira` behind
    /// Claude Code's permission prompt.
    pub mira: Option<bool>,
    /// Where it was defined. Set by whoever loads it, never read from it.
    #[serde(skip_deserializing)]
    pub source: RoleSource,
    /// The file it came from; none for an `agentRoles` entry.
    #[serde(skip_deserializing)]
    pub path: Option<String>,
    /// Why it cannot start, when it cannot: a way of working nobody wrote,
    /// a harness a role cannot start yet. Listed anyway — it is still the
    /// role you wrote — so this says what to fix.
    #[serde(skip_deserializing)]
    pub problem: Option<String>,
    /// Why it can only run on this computer, when a remote cannot run it;
    /// none when one can, or when it has a `problem`.
    #[serde(skip_deserializing)]
    pub remote: Option<String>,
}

/// A role's permission rules: what it may do without asking, and what it
/// may never do.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolRules {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

/// A way of working: a playbook any role can follow, from `ways/<name>.md`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWay {
    pub name: String,
    pub prompt: String,
    pub description: Option<String>,
    pub source: RoleSource,
    pub path: String,
}

/// A team: roles started together in one tab, from `teams/<name>.md`. Its
/// body is the team's charter, given to every member after its role's own
/// prompt, with the names of its teammates.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTeam {
    pub name: String,
    pub description: Option<String>,
    /// A way of working every member follows, besides its role's own.
    pub way: Option<String>,
    pub members: Vec<TeamMember>,
    /// How the members share the tab: "grid" (default), "columns", "rows".
    pub layout: Option<String>,
    pub prompt: Option<String>,
    pub source: RoleSource,
    pub path: String,
    /// Why it cannot start, when it cannot.
    pub problem: Option<String>,
    /// Why it can only run on this computer, when a remote cannot run one
    /// of its members; none when one can, or when it has a `problem`.
    #[serde(default)]
    pub remote: Option<String>,
}

/// One line of a team's `members`: a role, how many of it, and what to
/// call them (`dev` twice is `dev-1` and `dev-2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMember {
    pub role: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "one")]
    pub count: u32,
    /// The member a team's task goes to.
    #[serde(default)]
    pub lead: bool,
}

fn one() -> u32 {
    1
}

/// A team running in a tab: which pane each member is in. Kept with the
/// tab, across restarts, so the team can be listed, restarted, and grown.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRun {
    pub name: String,
    pub members: Vec<TeamSeat>,
    /// Where it runs, for a team started on a remote computer.
    #[serde(default)]
    pub remote: Option<TeamRemote>,
}

/// The ssh host a team runs on, and its directory there.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamRemote {
    pub host: String,
    pub dir: String,
}

/// What testing a computer found there, changing nothing on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerCheck {
    /// Its system and machine, as `uname -s` and `-m` say: `Linux x86_64`.
    pub system: String,
    /// Whether an agent started there would find its directory.
    pub dir_found: bool,
    /// Whether `claude` is on the PATH an agent there gets.
    pub claude_found: bool,
    /// Why agents cannot run there, in one line; none when they can.
    pub agents: Option<String>,
}

/// A member of a running team: its name, its role, and its pane — which
/// may since have been closed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamSeat {
    pub name: String,
    pub role: String,
    pub pane: String,
    #[serde(default)]
    pub lead: bool,
}

/// A named checkpoint of a team's conversations, or of one agent's (a
/// checkpoint with one member and no team), to pick the work up again
/// after a restart: `mira team save` / `team resume`, `agent save` /
/// `agent resume`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub name: String,
    /// When it was saved, in milliseconds since the epoch.
    pub saved_at: u64,
    /// The team's name, for a team's.
    #[serde(default)]
    pub team: Option<String>,
    /// The team's layout as it was defined ("grid", "columns", "rows").
    #[serde(default)]
    pub layout: Option<String>,
    /// Where the team, or the agent, worked.
    #[serde(default)]
    pub cwd: Option<String>,
    pub members: Vec<CheckpointMember>,
}

/// One agent of a checkpoint and the conversation it resumes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointMember {
    /// Its team member name, or its session's name for a lone agent.
    pub name: String,
    #[serde(default)]
    pub role: Option<String>,
    pub harness: Harness,
    #[serde(default)]
    pub lead: bool,
    #[serde(default)]
    pub cwd: Option<String>,
    /// Its conversation: Claude Code's session id, Codex's thread id.
    pub session: String,
}

/// A running team, as `mira team list` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamInfo {
    pub tab_id: String,
    pub name: String,
    pub members: Vec<TeamMemberInfo>,
    /// The ssh host it runs on, for a team on a remote computer.
    pub remote_host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMemberInfo {
    pub name: String,
    pub role: String,
    pub pane: String,
    pub lead: bool,
    pub state: SeatState,
    /// What its hooks or session file say, while it runs.
    pub status: Option<AgentStatus>,
}

/// Where a member is: its agent running, exited to a shell, or its pane
/// closed. `team restart` brings back the last two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SeatState {
    Running,
    Exited,
    Closed,
}

/// A column of the task board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskColumn {
    Todo,
    Doing,
    NeedsYou,
    Done,
}

/// How a task was given: by Mirador starting a team or an agent, by
/// `mira agent send`, or written as a card with `mira task add`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskSource {
    TeamStart,
    AgentNew,
    AgentSend,
    Manual,
}

/// How an agent's turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnEnd {
    /// It stopped and waits for its next prompt.
    Done,
    /// It stopped to ask a person something.
    NeedsYou,
    /// Its agent is gone: the pane is a shell again, or closed.
    Exited,
}

/// One line of the task log: something that happened to a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEvent {
    /// Unix millis.
    pub at_ms: u64,
    #[serde(flatten)]
    pub what: TaskEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TaskEventKind {
    /// A task given to an agent, or a card written.
    Given {
        card: String,
        source: TaskSource,
        /// The sender's name, or `you` for a person.
        from: String,
        /// The agent it was given to, by name and pane; a card written
        /// for nobody yet has neither.
        to: Option<String>,
        pane: Option<String>,
        team: Option<String>,
        tab: Option<String>,
        text: String,
        /// The card's title when one was given (`--title`, a card written
        /// by hand); else it comes from `text`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// More about a card written by hand (`task add --description`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    /// A card put in a column by hand.
    Moved {
        card: String,
        column: TaskColumn,
        /// Who moved it, as in `from`.
        by: String,
    },
    /// The agent in `pane` stopped.
    TurnEnded { pane: String, end: TurnEnd },
    /// The agent in `pane` went back to work after needing a person.
    Resumed { pane: String },
}

/// One line of `mira agent history`: an event of the log, with what the
/// rest of the log says about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskHistoryEntry {
    #[serde(flatten)]
    pub event: TaskEvent,
    /// The agent a turn end or a resume is about, by the name it was last
    /// given a task under.
    pub agent: Option<String>,
    /// For a turn end: how long since the task or the resume it ends.
    pub turn_ms: Option<u64>,
    /// The event in one line, as `mira agent history` prints it after its
    /// age: `planner → worker  agent-send  Step 2: …`, `worker done after
    /// 3m`.
    #[serde(default)]
    pub summary: String,
}

/// A card of the task board: the log folded up, one card per task given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCard {
    pub id: String,
    /// The title it was given, or else the first line of the task's text,
    /// cut short (`cmux_core::tasks::split_title`).
    pub title: String,
    /// The rest: the whole task when it says more than the title.
    #[serde(default)]
    pub description: Option<String>,
    pub source: TaskSource,
    pub from: String,
    pub assignee: Option<String>,
    pub pane: Option<String>,
    pub team: Option<String>,
    pub tab: Option<String>,
    pub column: TaskColumn,
    pub created_ms: u64,
    pub updated_ms: u64,
    /// The events that touched it, oldest first.
    pub history: Vec<TaskEvent>,
    /// For a card in Doing: the failed actions in its agent's latest turn,
    /// from its trail; 0 when that is not known.
    #[serde(default)]
    pub failing: u32,
}

/// What the agents of one tab's team got through since a time, for a person
/// coming back to it (`mira recap`): what they finished, and what is
/// waiting on that person — however long it has waited, since it is what
/// they have to pick up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecap {
    pub tab: Option<String>,
    pub team: Option<String>,
    /// What to call the group: its team's name, else its tab's own title
    /// while the tab is open; none when neither is known. Filled in by the
    /// app, which knows the tabs.
    #[serde(default)]
    pub title: Option<String>,
    /// Cards that reached Done in the window, newest first.
    pub done: Vec<TaskCard>,
    /// Cards in Needs you, newest first.
    pub waiting: Vec<TaskCard>,
}

/// Why `mira next` suggests a card: what the person can do about it, in
/// the order it is worth doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NextKind {
    /// An agent is stopped on a question; nothing moves until it is answered.
    Answer,
    /// An agent's latest turn had failed actions, which it may not have
    /// noticed or may have stopped on.
    Fix,
    /// An agent wrote this card (`task add`) for work it found and did not
    /// do: someone has to decide whether it gets done.
    FollowUp,
    /// A card the person wrote that no agent has been sent yet.
    Send,
}

/// One suggestion of `mira next`: a card and why it is worth a look.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NextStep {
    pub kind: NextKind,
    pub card: TaskCard,
    /// For a Fix: the failed actions in the agent's latest turn; else 0.
    #[serde(default)]
    pub failing: u32,
}

/// Where a role or a way of working was defined. A repository's wins over
/// the user's, a file over an `agentRoles` entry of the same name, and any
/// of them over one that ships with Mirador.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RoleSource {
    /// Shipped with Mirador, the same for everyone (`cmux_core::builtin`).
    Builtin,
    /// `agentRoles` in mirador.json.
    #[default]
    Config,
    /// A file in the config directory's `roles` or `ways`.
    Global,
    /// A file in the repository's `.mirador/roles` or `.mirador/ways`.
    Repo,
}

/// The roles and ways of working a directory sees, and what was wrong with
/// the files that did not make it in.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleCatalog {
    pub roles: Vec<AgentRole>,
    pub ways: Vec<AgentWay>,
    #[serde(default)]
    pub teams: Vec<AgentTeam>,
    /// `<file>: <what is wrong>`, one per problem.
    pub problems: Vec<String>,
    /// What a file of the same name that comes first hides: a role, way or
    /// team that is defined, and not used.
    #[serde(default)]
    pub shadowed: Vec<ShadowedFile>,
}

/// What the catalog holds: a role, a way of working, or a team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CatalogKind {
    Role,
    Way,
    Team,
}

/// A role, way or team hidden by one of the same name that comes first —
/// repo, then yours, then mirador.json, then built-in — and so not used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowedFile {
    pub kind: CatalogKind,
    pub name: String,
    pub source: RoleSource,
    /// Its file; none for an `agentRoles` entry.
    pub path: Option<String>,
    /// Where the one used instead is defined, and its file.
    pub by: RoleSource,
    pub by_path: Option<String>,
}

/// What importing a team bundle does, or did (`cmux_core::team_bundle`):
/// the files it writes, what each finds where it goes, and what its roles
/// are allowed — shown before anything is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamImportPlan {
    /// The name the team installs as.
    pub team: String,
    /// Where it installs: the repository's or yours.
    pub target: RoleSource,
    pub files: Vec<PlannedFile>,
    /// The files of the skills a shop's team brings, each a script the
    /// person runs as much as a text: none for a bundle, which carries
    /// no skills.
    #[serde(default)]
    pub skills: Vec<PlannedSkillFile>,
    /// What it uses that ships with Mirador, and so is not written.
    pub builtins: Vec<CatalogRef>,
    /// What each role it writes may do, for the person to read before
    /// saying yes.
    pub grants: Vec<RoleGrant>,
    pub warnings: Vec<String>,
}

/// One file an import writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedFile {
    pub kind: CatalogKind,
    /// As installed: with the import's prefix, if it has one.
    pub name: String,
    pub path: String,
    pub state: PlannedState,
}

/// A shop team's `flow.json`: how it works, as Mirador draws it.
/// Members are not in it; they come from the team file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flow {
    /// Outside actors: the person, GitHub, CI.
    pub actors: Vec<FlowActor>,
    pub edges: Vec<FlowEdge>,
    /// In order; each edge is in exactly one.
    pub phases: Vec<FlowPhase>,
    pub subagents: Vec<FlowSubagent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowActor {
    pub id: String,
    pub label: String,
}

/// Who sends to whom: `from` and `to` are a member's name or an actor's id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowEdge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowPhase {
    pub name: String,
    /// Edge ids.
    pub edges: Vec<String>,
    /// What it repeats until, as `until approved`.
    #[serde(default, rename = "loop")]
    pub repeat: Option<String>,
}

/// A subagent a member is expected to spawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowSubagent {
    pub member: String,
    pub description: String,
}

/// A team's flow laid out as a sequence diagram, in indices only: the
/// page turns them into positions (`shop_team::flow_layout`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowLayout {
    /// The lifelines, left to right: the actors, then the members.
    pub columns: Vec<FlowColumn>,
    /// One arrow each, top to bottom.
    pub rows: Vec<FlowRow>,
    /// Each phase's rows, in order; a phase with no edge has none.
    pub phases: Vec<FlowBand>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowColumn {
    pub index: u32,
    /// An actor's label, or a member's name.
    pub label: String,
    /// A member's role; none for an actor.
    pub sublabel: Option<String>,
    pub lead: bool,
    /// What the member is expected to spawn.
    pub subagents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowRow {
    pub index: u32,
    pub from: u32,
    /// The same as `from` for an edge back to itself.
    pub to: u32,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowBand {
    pub name: String,
    pub first: u32,
    pub last: u32,
    /// What it repeats until.
    #[serde(rename = "loop")]
    pub repeat: Option<String>,
}

/// Everything the Shop pane shows of one team of a shop, read from the
/// team's own folder at the commit fetched, never from the index: what
/// its members may do first, then who they are, what they cost, how
/// they work, its README, and what installing it would write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopTeamDetail {
    /// The shop's name when it is listed; none for a URL.
    pub shop: Option<String>,
    /// It is the official shop: reviewed there, never safe for it.
    pub official: bool,
    pub url: String,
    pub commit: String,
    /// The team as the index lists it, which its folder agrees with; a
    /// member on a built-in role with this Mirador's harness and model.
    pub team: ShopTeam,
    /// Skills the person must already have (`plugin:skill` among them).
    pub required_skills: Vec<String>,
    /// A member each, in the team's order.
    pub members: Vec<ShopMemberDetail>,
    /// The team file's body, which every member is told after its role's
    /// prompt; none when the file has no body.
    pub charter: Option<String>,
    /// The ways of working its members are told, each once: a role's own
    /// and the team's.
    pub ways: Vec<ShopWayDetail>,
    /// The skills it ships, each once, in name order: a skill's
    /// `SKILL.md` is instructions Claude Code follows.
    pub shipped_skills: Vec<ShopShippedSkill>,
    /// What its prompts cost, as `team cost` estimates it; none, with
    /// why, when it cannot be estimated.
    pub cost: Option<TeamWeight>,
    pub cost_problem: Option<String>,
    pub flow: Flow,
    /// The flow as the pane draws it.
    pub flow_layout: FlowLayout,
    /// The README, as blocks. An image shows only as its alt text.
    pub readme: Vec<NoteBlock>,
    /// What `team install` would write, without `--yes`.
    pub plan: TeamImportPlan,
}

/// One member of a shop team: its role, what it runs on, and what it is
/// allowed, as its role's file says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopMemberDetail {
    pub name: String,
    pub role: String,
    /// The role ships with Mirador: its file is this Mirador's own.
    pub builtin: bool,
    pub harness: Harness,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// What is risky in it, a line each, most telling first: commands it
    /// may run without asking, a Codex profile, the servers, plugins and
    /// skills it keeps, each "all of yours" when the role lists none.
    pub risks: Vec<String>,
    /// `tools.allow` and `tools.deny`, as written.
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    /// Only these, when set; absent is whatever the person has.
    pub mcp: Option<Vec<String>>,
    pub plugins: Option<Vec<String>>,
    /// Only these, when set, as `mcp`.
    pub skills: Option<Vec<ShopSkillDetail>>,
    /// The role's file, in full.
    pub prompt: String,
}

/// A way of working a shop team's members are told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopWayDetail {
    pub name: String,
    /// It ships with Mirador: the text is this Mirador's own.
    pub builtin: bool,
    /// The members told it, in the team's order.
    pub members: Vec<String>,
    /// Its text, as a member is told it.
    pub prompt: String,
}

/// A skill a shop team ships, with every file of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopShippedSkill {
    pub name: String,
    /// The members whose role lists it, in the team's order.
    pub members: Vec<String>,
    /// `SKILL.md` first, then the rest in name order.
    pub files: Vec<ShopSkillFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopSkillFile {
    /// Within the skill's folder, `/` between its parts.
    pub name: String,
    pub bytes: u64,
    /// Its text; none for a file that is not UTF-8, never shown.
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopSkillDetail {
    pub name: String,
    /// The files the team ships of it; none for one it requires.
    pub files: Vec<String>,
    /// The person must have it already: a plugin's, or listed in
    /// `requiredSkills`.
    pub required: bool,
}

/// Whether a team start sets up the skills its team brings in the
/// project's `.claude/skills/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkillsAnswer {
    Add,
    Skip,
}

/// What a team start asks before it starts: whether to set up the skills
/// the team brings in the project, each one it would add or change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamSkillsQuestion {
    pub team: String,
    /// The start's repository root, else its folder.
    pub project: String,
    pub skills: Vec<SkillAsked>,
    /// Why its skills cannot be added: the team's own copy cannot be read,
    /// or the project's `.claude/skills` are the person's own (the home,
    /// a Claude Code account's). Adding them is refused, starting without
    /// them is not.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillAsked {
    pub name: String,
    pub state: SkillAskedState,
    /// For `differs`: each file the project lacks or has otherwise.
    pub files: Vec<SkillFileAsked>,
    /// For `refused`: the link or the entry in the way.
    pub problem: Option<String>,
    /// For `missing`: the members' Claude Code loads one by this name
    /// anyway (a launch's probe lists it), so a member naming it starts.
    #[serde(default)]
    pub yours: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SkillAskedState {
    /// Not in the project: it is added.
    Missing,
    /// In the project, otherwise: the team's files replace those.
    Differs,
    /// A link on the way: never written.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillFileAsked {
    pub file: String,
    pub missing: bool,
    /// Unified, from the project's to the team's, when both are text.
    pub diff: Option<String>,
}

/// One file of a skill an install writes, beside its team's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedSkillFile {
    pub skill: String,
    /// Within the skill's folder, `/` between its parts: `SKILL.md`.
    pub file: String,
    pub path: String,
    pub state: PlannedState,
}

/// What a file to import finds where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlannedState {
    /// Nothing there: it is written.
    New,
    /// The same text: left as it is.
    Same,
    /// A different text: the import is refused rather than overwrite it.
    Conflict,
}

/// A role, way or team by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogRef {
    pub kind: CatalogKind,
    pub name: String,
}

/// What an imported role starts and may use, as its file says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleGrant {
    pub role: String,
    pub harness: Harness,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub profile: Option<String>,
    pub tools_allow: Vec<String>,
    pub tools_deny: Vec<String>,
    /// `false` when it turns off Mirador's default `mira` rules.
    pub mira: Option<bool>,
    pub mcp: Option<Vec<String>>,
    pub plugins: Option<Vec<String>>,
    pub skills: Option<Vec<String>>,
}

/// A team shop in the shop list (`shops` in mirador.json): the name its
/// `shop.json` gave it when it was added, and the git URL it is fetched
/// from. Fields default, as `Computer`'s do, so a bad entry is dropped by
/// `config::shops_in` rather than failing the file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Shop {
    pub name: String,
    pub url: String,
}

/// A team shop, as its `shop.json` describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopInfo {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer: Option<String>,
    /// An SPDX id, covering every team that names none of its own.
    pub license: String,
}

/// A team as a shop's `index.json` lists it, for browsing. The fields are
/// in the index's key order: a generated index is compared byte for byte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopTeam {
    pub name: String,
    pub description: String,
    pub version: String,
    pub license: String,
    /// Its folder in the shop: `teams/<name>`.
    pub path: String,
    pub members: Vec<ShopMember>,
    pub harnesses: Vec<String>,
    pub models: Vec<String>,
}

/// One shop as `team browse` gives it: its teams at the commit fetched,
/// or why it could not be read (`error`, with no commit or teams).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowsedShop {
    pub name: String,
    pub url: String,
    /// It is the official shop: reviewed there, never safe for it.
    #[serde(default)]
    pub official: bool,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub teams: Vec<ShopTeam>,
    #[serde(default)]
    pub error: Option<String>,
}

/// One member of a [`ShopTeam`]. A member on a built-in role has no
/// harness or model in the index: the reader fills them from its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopMember {
    pub name: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub lead: bool,
}

/// What the editor's team form sets in a team file: `teams::set_team_fields`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamFields {
    pub description: Option<String>,
    pub way: Option<String>,
    pub layout: Option<String>,
    pub members: Vec<TeamMember>,
    /// The body.
    pub charter: Option<String>,
}

/// What the editor's role form sets in a role file: `roles::set_role_fields`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleFields {
    pub harness: Harness,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Codex's `--profile`: only a Codex role keeps one.
    pub profile: Option<String>,
    pub way: Option<String>,
    pub description: Option<String>,
    /// `tools.deny`: the permission rules it may not use.
    pub deny: Vec<String>,
    /// The body.
    pub prompt: Option<String>,
}

/// What the editor's way page sets in a way file: `roles::set_way_fields`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WayFields {
    pub description: Option<String>,
    /// The body.
    pub prompt: String,
}

/// A form's fields, saved into the file of their kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FileFields {
    Team(TeamFields),
    Role(RoleFields),
    Way(WayFields),
}

/// What a role form's pickers offer for a harness a role can start: the
/// models and efforts the launch passes on. A file's own value is offered
/// besides, so one not listed still round-trips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessChoices {
    pub harness: Harness,
    pub models: Vec<String>,
    pub efforts: Vec<String>,
    /// Codex's profiles (`codex_integration::profiles`); empty for the
    /// other harnesses, which have none.
    pub profiles: Vec<String>,
}

/// One part of what an agent is told, in the order it is told:
/// `roles::role_layers`, then for a team member `teams::member_layers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptLayer {
    pub kind: PromptLayerKind,
    /// The file it comes from, or "written by Mirador".
    pub source: String,
    pub text: String,
}

/// The weight of a team's prompts: what Mirador adds to each member's
/// context, as an estimate in tokens, and the least that costs per turn.
///
/// A lower bound. Not counted: the harness's own system prompt and tool
/// definitions, CLAUDE.md, MCP servers' tool schemas, the conversation,
/// and every output token — all re-sent or paid each turn too, and
/// usually far more than the team's prompts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamWeight {
    pub team: String,
    pub seats: Vec<SeatWeight>,
    /// Every seat's tokens.
    pub tokens: u64,
    /// The priced seats' floors, summed; none when no seat is priced,
    /// rather than a floor of $0.
    pub per_turn_floor_usd: Option<f64>,
    /// The priced seats' start costs, summed; none when no seat is priced.
    pub start_usd: Option<f64>,
    /// Seats whose model has no known price, left out of the floor and
    /// the start cost.
    pub unpriced: u32,
    /// The limit `start_usd` was judged against (`teamCostWarnUsd`).
    pub warn_usd: f64,
    /// `start_usd` is over `warn_usd`. Never for a team with no price; a
    /// partly priced one is judged on what is priced.
    pub over_budget: bool,
    /// The seats grouped by the model they run, heaviest first.
    pub by_model: Vec<ModelWeight>,
    /// The parts the team's tokens come from, each file once with every
    /// seat that is told it, heaviest first.
    pub heaviest: Vec<PartWeight>,
    /// When the prices were checked (`pricing::PRICES_CHECKED`).
    pub prices_checked: String,
}

/// One member's share of [`TeamWeight`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatWeight {
    /// The member's name: `dev-2` for a role counted twice.
    pub name: String,
    pub role: String,
    pub harness: Harness,
    /// As the role says it; none for the harness's default.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// What it is told, layer by layer, as the editor shows it.
    pub layers: Vec<LayerWeight>,
    pub tokens: u64,
    /// The model's cache-read price, in US dollars per million tokens,
    /// which the floor is worked out at; none with no known price.
    pub cache_read_per_million: Option<f64>,
    /// Those tokens read from the prompt cache, the least a turn re-sends
    /// them for; none when the model has no known price.
    pub per_turn_floor_usd: Option<f64>,
    /// Those tokens written to the prompt cache, which the first turn
    /// does; none when the model has no known price.
    pub start_usd: Option<f64>,
}

/// The seats of a [`TeamWeight`] that run one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelWeight {
    pub harness: Harness,
    /// As the roles say it; none for the harness's default.
    pub model: Option<String>,
    /// Their names, in the team's order.
    pub seats: Vec<String>,
    pub tokens: u64,
    /// None when the model has no known price.
    pub start_usd: Option<f64>,
    pub per_turn_floor_usd: Option<f64>,
}

/// One file's share of a [`TeamWeight`]: every seat told it, together.
/// What Mirador writes for each seat is one part, though its copies differ.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartWeight {
    pub kind: PromptLayerKind,
    /// The file, or "written by Mirador".
    pub source: String,
    /// For a role's prompt, the role: roles in mirador.json share one
    /// source, and are told apart by it.
    pub role: Option<String>,
    /// What one copy weighs; none when the copies differ, as Mirador's do.
    pub tokens_per_copy: Option<u64>,
    /// How many seats are told it.
    pub copies: u32,
    pub tokens: u64,
    /// Of the team's tokens, from 0 to 1.
    pub share: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerWeight {
    pub kind: PromptLayerKind,
    pub source: String,
    pub tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PromptLayerKind {
    /// The role's own prompt.
    Role,
    /// The way of working the role follows.
    RoleWay,
    /// Who the member is in its team, and its teammates.
    Team,
    /// The team file's body.
    Charter,
    /// The team's way of working, when the role does not follow it already.
    TeamWay,
}

/// A team or role that uses a role or a way of working: a team with the
/// role as a member or the way as its own, a role following the way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsedBy {
    pub kind: CatalogKind,
    pub name: String,
    /// A team of that name runs, or an agent runs with that role.
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestEnvelope {
    #[serde(default)]
    pub id: Option<u64>,
    #[serde(flatten)]
    pub req: Request,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResponseEnvelope {
    #[serde(default)]
    pub id: Option<u64>,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationDto {
    pub id: String,
    pub pane_id: String,
    pub title: Option<String>,
    pub body: String,
    /// Unix millis.
    pub at_ms: u64,
    pub read: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCommand {
    pub name: String,
    pub command: String,
    /// Where the command runs: a new "tab", or a "split" of the focused pane.
    #[serde(default = "default_command_target")]
    pub target: String,
}

fn default_command_target() -> String {
    "split".to_string()
}

/// Terminal colors after theme resolution. All values are `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedColors {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub selection_background: String,
    /// 16 ANSI colors (normal 0-7, bright 8-15).
    pub palette: Vec<String>,
    /// The app's own colors around the terminals, from the same theme.
    pub ui: UiColors,
}

/// The app's colors, one per token on `:root` in `src/styles.css`, each
/// `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiColors {
    pub bg: String,
    pub bg_alt: String,
    pub surface: String,
    pub text: String,
    pub subtext: String,
    pub muted: String,
    pub accent: String,
    pub overlay: String,
    pub status_working: String,
    pub status_needs_you: String,
    pub status_idle: String,
    /// An agent whose turn ended with shells still running in the
    /// background: the theme's teal, the colour of its `--hue-5`.
    pub status_background: String,
    pub danger: String,
    pub warn: String,
    pub merged: String,
    pub tint_needs_you_row: String,
    pub tint_needs_you_head: String,
    pub tint_needs_you_area: String,
    pub tint_needs_you_panel: String,
    pub tint_hover: String,
    pub tint_info: String,
    pub tint_warn: String,
    pub tint_error_row: String,
    /// A find match's background in a terminal, and the current match's:
    /// the background toward warn's yellow, as far as the text stays
    /// readable on it.
    pub find_match: String,
    pub find_active_match: String,
    /// Ink on a needs-you fill: the needs-you mark, the board's Open.
    pub on_needs_you: String,
    /// Eight hues told apart from one another, for things that are only
    /// different, not good or bad: the graph's lanes, subagent types.
    pub categorical: Vec<String>,
}

/// Fully-resolved runtime configuration pushed to the frontend on load and
/// on every hot-reload (`config-changed` event).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedConfig {
    pub font_family: String,
    pub font_size: f32,
    /// The size of the whole host window, 1 being the standard size: the
    /// host webview's zoom. Its CSS pixels are logical ones times this.
    pub ui_scale: f64,
    pub scrollback: u32,
    pub mac_option_is_meta: bool,
    pub colors: ResolvedColors,
    /// accelerator ("mod+shift+d") → action id ("split_down")
    pub keybindings: std::collections::HashMap<String, String>,
    pub custom_commands: Vec<CustomCommand>,
    pub agent_roles: Vec<AgentRole>,
    /// How many agents a page of the wall's Grid layout holds: 4, 6 or 9.
    pub agents_per_tab: u8,
    /// What starting a team may cost, in US dollars, before it warns.
    pub team_cost_warn_usd: f64,
    pub agent_click: AgentClick,
    /// Where the app opens the roles, ways and teams editor, a diff and
    /// the commit graph: a tab of its own or a split of the focused pane.
    pub editor_opens_in: OpensIn,
    pub diff_opens_in: OpensIn,
    pub graph_opens_in: OpensIn,
    /// What a click on a Markdown file's path in a terminal does, and
    /// where its Markdown pane opens when that is to view it.
    pub markdown_click: MarkdownClick,
    pub markdown_opens_in: OpensIn,
    /// The command that opens a pane's directory in the person's editor:
    /// mirador.json's `externalEditor`, else "code".
    pub external_editor: String,
    /// The sidebar's width in pixels: mirador.json's, in range, or 248.
    pub sidebar_width: u32,
    /// Whether the sidebar shows this computer's GPUs: mirador.json's
    /// `sidebarGpu`, else true.
    pub sidebar_gpu: bool,
    /// Whether a file tree's rows have icons: mirador.json's
    /// `fileTreeIcons`, else true.
    pub file_tree_icons: bool,
    /// The width of Focus's rail in pixels, or `None` for the layout's
    /// default, about a third of the wall.
    pub focus_rail_width: Option<u32>,
    pub focus_rail_position: RailPosition,
    /// The color of messages agents send each other with `mira agent
    /// send`, in the receiving agent's pane, as `#rrggbb`; `None` to leave
    /// them as the agent draws them.
    pub agent_message_color: Option<String>,
}

/// Where Focus shows the wall's agents and tools other than the one it
/// shows large: down a rail on the right, as tabs in that one's header,
/// or as a row of tabs under it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RailPosition {
    #[default]
    Right,
    Top,
    Bottom,
}

/// Where a pane the app opens goes: in a new tab, or split beside the
/// focused pane — the values of a custom command's `target`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpensIn {
    Tab,
    Split,
}

/// What clicking an agent in the sidebar does: show its tab's wall in
/// Focus with that agent pinned, or show its pane alone, filling its tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentClick {
    #[default]
    Wall,
    Pane,
}

/// What a click on a Markdown file's path a terminal prints does: reveal
/// it in Finder or Explorer, as any other file, or open it in a Markdown
/// pane, as `mira md` does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkdownClick {
    #[default]
    Reveal,
    View,
}

/// What a mirador.json setting holds, and so how it can be edited.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SettingKind {
    /// One of these options, offered in this order.
    Choice { options: Vec<ChoiceOption> },
    Bool,
    Number { min: f64, max: f64 },
    /// A number set by dragging, in steps of `step`, between the words
    /// `low` and `high` at its two ends ("Small", "Large"): typed, it is
    /// a Number.
    Slider { min: f64, max: f64, step: f64, low: String, high: String },
    Text,
    /// Shown, but edited in the file: lists and maps a form cannot hold.
    ReadOnly,
}

/// One value a Choice setting offers, and whether picking it does
/// anything here. An unavailable one can still be written: the file may
/// be shared with a machine where it does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceOption {
    /// A JSON string or number.
    pub value: serde_json::Value,
    pub available: bool,
    /// Why it is unavailable, or what it does here.
    pub note: Option<String>,
}

/// A mirador.json key as the Settings pane shows it: what it is, and what
/// the file sets it to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingRow {
    /// The key in mirador.json ("fontSize").
    pub key: String,
    /// The key as words, for a person to read and search ("Font size").
    pub label: String,
    /// "Appearance", "Terminal", "Agents", "Panes" or "Advanced".
    pub group: String,
    pub kind: SettingKind,
    /// The value in effect when the file does not set it, for a person.
    pub default: String,
    pub description: String,
    /// Whether the file has the key at all, even as null.
    pub set: bool,
    /// The value in the file as written, if it sets one. A key set to
    /// null is `set` with a null value, which crosses as null all the same.
    pub value: Option<serde_json::Value>,
    /// Whether that value is one the key takes. Always true when unset.
    pub valid: bool,
}

/// One line of a diff hunk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    /// "context" | "add" | "del" | "meta" ("\ No newline at end of file").
    pub kind: String,
    /// Line number on the old side (None for additions).
    pub old_line: Option<u32>,
    /// Line number on the new side (None for deletions).
    pub new_line: Option<u32>,
    /// Line text, without the leading +/-/space marker.
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub old_start: u32,
    pub new_start: u32,
    /// Text trailing the `@@ … @@` marker — git's guess at the enclosing
    /// function or section.
    pub header: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFile {
    pub path: String,
    /// Where a rename or copy came from.
    pub old_path: Option<String>,
    /// "added" | "deleted" | "renamed" | "copied" | "modified" | "untracked"
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    pub binary: bool,
    /// Body dropped for being too large; the counts are still exact.
    pub truncated: bool,
    pub hunks: Vec<DiffHunk>,
}

/// What a diff pane renders.
/// A ref pointing at a commit, as the graph labels it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphRef {
    pub name: String,
    /// "head" | "branch" | "remote" | "tag"
    pub kind: String,
}

/// One segment of a branch line, drawn between a row and the row below it:
/// `from` is its lane on this row, `to` its lane on the next. Equal lanes
/// are a straight line down; differing ones a branch or a merge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphLink {
    pub from: u32,
    pub to: u32,
}

/// One commit, placed in a lane, with the lines leaving its row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphRow {
    pub sha: String,
    pub short: String,
    pub subject: String,
    pub author: String,
    /// Author time, seconds since the epoch.
    pub timestamp: i64,
    pub refs: Vec<GraphRef>,
    /// Which lane the commit's dot sits in.
    pub lane: u32,
    pub links: Vec<GraphLink>,
    /// More than one parent, so the dot is drawn hollow.
    pub merge: bool,
}

/// A repository's commit graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphResult {
    pub repo: String,
    pub rows: Vec<GraphRow>,
    /// Lanes in use, so the view can size its gutter once.
    pub lanes: u32,
    /// History was cut at the row limit; older commits exist.
    pub truncated: bool,
}

/// A pane editing the role, way and team files of the directory it was
/// opened from (its pane's `cwd`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentEditorPane {
    pub pane_id: String,
    pub cwd: Option<String>,
}

/// A pane showing mirador.json's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPane {
    pub pane_id: String,
    /// The mirador.json it shows, for keys edited in the file itself.
    pub path: String,
}

/// A pane showing each harness's account and what it used.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsagePane {
    pub pane_id: String,
}

/// A pane showing this computer's GPUs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuPane {
    pub pane_id: String,
}

/// A pane showing the shops and their teams, to read one before
/// installing it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopPane {
    pub pane_id: String,
}

/// A pane showing the computers saved in mirador.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputersPane {
    pub pane_id: String,
}

/// A pane showing a commit graph, and the repository it reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphPane {
    pub pane_id: String,
    pub repo: String,
}

/// A pane showing a local markdown file, by its absolute path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownPane {
    pub pane_id: String,
    pub path: String,
}

/// The markdown files a pane can open: absolute paths, shallowest first,
/// and the directory they are listed from (a repository's root, or the
/// directory itself outside one).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownFiles {
    pub root: String,
    pub files: Vec<String>,
}

/// A pane listing the files under `root`, an absolute directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTreePane {
    pub pane_id: String,
    pub root: String,
}

/// A row of a terminal's buffer, as the page reads it: its text with the
/// trailing blanks trimmed, whether xterm wrapped the row before onto it,
/// and how many blank cells are left between its text and the right edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalRow {
    pub text: String,
    pub wrapped: bool,
    pub gap: usize,
}

/// A char of one of the rows sent: `col` counts chars of that row's text.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TerminalRowPos {
    pub row: usize,
    pub col: usize,
}

/// Part of a message an agent received through `mira agent send`, in one
/// of the rows sent: chars `start..end` of row `row`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TerminalMessageSpan {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

/// The body of a message an earlier pass saw under its header, as the
/// screen showed it: its rows whole, and whether the screen cut it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalSeenBody {
    pub rows: Vec<String>,
    pub open: bool,
}

/// The received messages some rows of a terminal show, and the bodies
/// to remember for its next pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalMessages {
    pub spans: Vec<TerminalMessageSpan>,
    pub seen: Vec<TerminalSeenBody>,
}

/// A path in a terminal's output that exists on this computer: the first
/// and last char of it (`last` included, maybe on a later row), the word
/// as printed with its rows joined, and the path it names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerminalPathLink {
    pub start: TerminalRowPos,
    pub last: TerminalRowPos,
    pub text: String,
    pub path: String,
}

/// The files under a directory: a repository's root, or the directory
/// itself outside one. `truncated` when there were more than a tree shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTree {
    pub root: String,
    pub repo: bool,
    pub nodes: Vec<FileTreeNode>,
    pub truncated: bool,
}

/// A file or directory in a `FileTree`. `path` is relative to the tree's
/// root and `/`-separated on every platform. `status` is git's, in the
/// words of `DiffFile::status` ("modified", "added", "deleted", "renamed",
/// "copied", "untracked"); a directory is "modified" when anything under
/// it changed, and "untracked" when it is a repository of its own that
/// git does not list into.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTreeNode {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub icon: FileIconKind,
    pub status: Option<String>,
    /// `status` as a person reads it, with what is staged of it: "modified,
    /// staged and not staged". `None` when clean, and for a directory only
    /// marked for what is under it.
    pub status_words: Option<String>,
    pub children: Vec<FileTreeNode>,
}

/// What a file tree says of its selected row, beside what the row's node
/// has. Anything absent is not known, or does not apply: a deleted file has
/// no size, a clean one no lines added.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTreeInfo {
    /// Its type in words: "Rust source", "Folder".
    pub type_name: String,
    /// In bytes; a file's only, so none for a link.
    pub size: Option<u64>,
    /// Seconds since the epoch; a link's own.
    pub modified: Option<u64>,
    pub executable: bool,
    /// What a symbolic link points at, as written in it.
    pub target: Option<String>,
    /// Lines its uncommitted diff adds and removes, both or neither: none
    /// when it has no diff, or one whose lines are not counted.
    pub additions: Option<u32>,
    pub deletions: Option<u32>,
    /// A directory's: the files and folders the tree lists directly in it,
    /// and what is changed anywhere under it.
    pub files: Option<usize>,
    pub folders: Option<usize>,
    pub changed: Option<usize>,
}

/// What a row of a file tree is drawn as, told from its name alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileIconKind {
    /// Open or closed is the page's to know.
    Folder,
    Rust,
    /// TypeScript too.
    JavaScript,
    Python,
    /// C++ and Objective-C too.
    C,
    /// Source in any other language.
    Code,
    Shell,
    /// HTML and stylesheets.
    Web,
    Markdown,
    /// JSON, YAML, TOML and the like.
    Data,
    Image,
    Lock,
    Config,
    Archive,
    Binary,
    Docker,
    Make,
    /// What declares a package and its dependencies: Cargo.toml.
    Package,
    Text,
    /// Anything else.
    File,
}

/// One inline run inside a release note's text. Carries text, never markup:
/// the frontend maps each variant to a React element, so remote note text is
/// never interpreted as HTML in the privileged webview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NoteSpan {
    Text { text: String },
    Code { text: String },
    Strong { text: String },
    Em { text: String },
    /// Only `http(s)` links become links; anything else stays Text.
    Link { text: String, href: String },
}

/// One block of a release note, or of a local markdown file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NoteBlock {
    Heading { level: u8, spans: Vec<NoteSpan> },
    /// A screenshot or GIF on a line of its own. The bytes are fetched and
    /// cached separately, by `url`; `alt` is what stands in for it while
    /// loading, or if it never arrives.
    Image { alt: String, url: String },
    Paragraph { spans: Vec<NoteSpan> },
    /// `ordered` for a numbered list (`1.`), which counts from one.
    List { ordered: bool, items: Vec<Vec<NoteSpan>> },
    /// A `>` blockquote; what it quotes is blocks of its own.
    Quote { blocks: Vec<NoteBlock> },
    Code { text: String, lang: Option<String> },
    Rule,
}

/// A pane showing release notes, and which version's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhatsNewPane {
    pub pane_id: String,
    pub version: String,
    /// Set when the pane covers every release after this version, up to
    /// `version` — an update that skipped some.
    #[serde(default)]
    pub since: Option<String>,
}

/// One checkout of a repository, as `git worktree list` reports it.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    /// Absolute path of the checkout — the identity a diff pane stores.
    pub path: String,
    /// Short branch name ("feature/login"), absent when detached or bare.
    pub branch: Option<String>,
    /// Short HEAD sha, absent on a bare repository.
    pub head: Option<String>,
    /// The repository's original checkout, as opposed to a linked one.
    pub main: bool,
    /// A bare repository has no files to diff.
    pub bare: bool,
    /// `git worktree lock` — shown so a pane can say why writes may fail.
    pub locked: bool,
    /// Git considers this entry stale (its directory is gone).
    pub prunable: bool,
    /// The checkout the asking pane is currently reading.
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffResult {
    pub repo: String,
    /// The spec as requested ("worktree", "staged", or a revspec).
    pub spec: String,
    /// Header line: "uncommitted changes", a commit subject, a range.
    pub label: String,
    pub files: Vec<DiffFile>,
}

/// How a harness is signed in, which is what its usage is billed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Login {
    /// A plan's account (Claude Pro/Max, ChatGPT): usage counts against
    /// the plan's limits.
    Subscription,
    /// An API key: usage is billed per token.
    ApiKey,
    /// A plan's account and an environment key Claude Code was told both
    /// yes and no about, for different keys: either may be what is billed.
    PlanOrApiKey,
    /// Not signed in, or nothing says how.
    None,
}

/// One of a plan's rate-limit windows, as the harness last reported it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    pub used_percent: f64,
    /// How long the window is: 300 for five hours, 10080 for a week.
    pub window_minutes: u64,
    /// What to call it: `5h`, `weekly` (`cmux_core::usage::window_name`).
    #[serde(default)]
    pub name: String,
    /// When it resets, in Unix seconds. Older Codex versions wrote none.
    #[serde(default)]
    pub resets_at: Option<u64>,
    /// Known only from a request the plan refused: the window is full.
    #[serde(default)]
    pub limit_reached: bool,
}

/// The tokens an account used over a stretch of time, by how each is
/// priced (as `cmux_core::pricing::Usage` splits them).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenTotals {
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
    /// At list prices, for an API key only: on a plan the dollars are not
    /// what is paid. Models with no known price add tokens and no cost.
    pub cost: Option<f64>,
}

/// What a harness's account is, read from its own files
/// (`cmux_core::usage`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountUsage {
    pub harness: Harness,
    pub login: Login,
    /// The plan as the harness names it (`claude_max`, `plus`).
    pub plan: Option<String>,
    pub email: Option<String>,
    /// What tells this account from another of the same harness: for
    /// Claude Code, the name given it in `claudeAccounts`, else its
    /// organization or email domain, else its directory's name — never
    /// the whole email. None for a harness with one account.
    #[serde(default)]
    pub label: Option<String>,
    /// The directory the account's files are in: Claude Code's config
    /// directory (`CLAUDE_CONFIG_DIR`, else `~/.claude`).
    #[serde(default)]
    pub config_dir: Option<String>,
    /// What else the login says: "API key in env, declined".
    #[serde(default)]
    pub note: Option<String>,
    /// Where the harness sends its requests when not to its maker's own
    /// API: the provider's name and host, `Azure OpenAI · llm.example:4000`,
    /// or either alone. None for its default API.
    #[serde(default)]
    pub provider: Option<String>,
    /// The plan's windows, the most used first. Claude Code's come from
    /// its status line (`mira claude-statusline`) or a refused request.
    pub limits: Vec<LimitWindow>,
    /// Unix millis of what the limits were read from: Claude's status line
    /// snapshot or refusal, Codex's rollout line.
    #[serde(default)]
    pub as_of: Option<u64>,
    /// Why a plan shows no limits, and how to get them.
    #[serde(default)]
    pub limits_note: Option<String>,
    /// A plan with no limits whose status line is not our wrapper yet:
    /// setting the integration up would show them.
    #[serde(default)]
    pub limits_setup: bool,
    /// What it used in the last five hours and the last seven days: the
    /// lengths of the plans' own windows.
    pub five_hours: TokenTotals,
    pub seven_days: TokenTotals,
    /// Signed in, or used lately: false for a harness never used here,
    /// which the sidebar leaves out.
    #[serde(default)]
    pub in_use: bool,
}

/// This computer's GPUs, as their driver's tool reports them
/// (`cmux_core::gpu`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuReport {
    /// What the readings came from: `nvidia-smi`, `apple` (ioreg), or
    /// `none` when neither is here.
    pub source: String,
    pub gpus: Vec<Gpu>,
    /// Why there are no readings, or why they stopped short.
    #[serde(default)]
    pub error: Option<String>,
}

/// One GPU. A reading its tool does not give is None, not zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub index: u32,
    pub name: String,
    /// What the sidebar calls it: "GPU" when this computer has one, else
    /// "GPU <index>", the tool's own 0-based index that `mira gpu` and
    /// nvidia-smi show, so a row and its card match.
    #[serde(default)]
    pub label: String,
    pub utilization_percent: Option<f64>,
    pub memory_used_bytes: Option<u64>,
    /// None on Apple silicon: its memory is the system's, shared.
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f64>,
    pub processes: Vec<GpuProcess>,
}

/// A process holding the GPU.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuProcess {
    pub pid: u32,
    pub name: String,
    pub memory_used_bytes: Option<u64>,
}

/// A pane's scrollback from the previous session, as the page replays it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedScrollback {
    /// What the terminal is fed, the size record taken off.
    pub data: String,
    /// The size the save was taken at, the only one its serialized form is
    /// right at; none when the save does not say, or says a size no pane
    /// could have had.
    pub size: Option<SavedSize>,
}

/// The size a scrollback was saved at: the terminal's, in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSize {
    pub cols: u16,
    pub rows: u16,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_never_prints() {
        let line = r#"{"cmd":"telegram_connect","to":"worker","token":"123:ABC"}"#;
        let req: Request = serde_json::from_str(line).unwrap();
        assert!(!format!("{req:?}").contains("ABC"), "{req:?}");
        assert!(format!("{req:?}").contains("<redacted>"));
        assert_eq!(serde_json::to_value(&req).unwrap()["token"], "123:ABC", "sent as is");
    }

    /// The places as `bindings.ts` sends them: tagged by `kind`, `dir`
    /// left out when it is the place's own.
    #[test]
    fn a_start_place_reads_as_the_page_sends_it() {
        let place = |json: &str| serde_json::from_str::<StartPlace>(json).unwrap();
        assert_eq!(place(r#"{"kind":"local"}"#), StartPlace::Local { dir: None });
        assert_eq!(place(r#"{"kind":"local","dir":"/w"}"#), StartPlace::Local { dir: Some("/w".into()) });
        assert_eq!(place(r#"{"kind":"paneRemote"}"#), StartPlace::PaneRemote { dir: None });
        assert_eq!(place(r#"{"kind":"computer","name":"box"}"#), StartPlace::Computer { name: "box".into(), dir: None });
        assert!(serde_json::from_str::<StartPlace>(r#"{"kind":"host","host":"evil"}"#).is_err(), "never a host");
    }
}
