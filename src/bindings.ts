// Hand-written mirror of the Rust protocol crate types and command wrappers.
// (Replaced by tauri-specta generation in a later milestone.)
import { invoke, Channel } from "@tauri-apps/api/core";

export type SplitDir = "row" | "column";
export type Direction = "left" | "right" | "up" | "down";
/** A ready-made arrangement of a tab's panes (cmux-protocol's `Preset`). */
export type Preset = "side-by-side" | "stacked" | "grid" | "main-stack";

export type Node =
  | { type: "leaf"; paneId: string }
  | { type: "split"; dir: SplitDir; ratios: number[]; children: Node[] };

export interface PrStatus {
  number: number;
  state: "OPEN" | "MERGED" | "CLOSED" | string;
  url: string;
  checks: "pass" | "fail" | "pending" | "none" | string;
}

export interface TabSnapshot {
  id: string;
  title: string;
  cwd: string | null;
  root: Node;
  focusedPane: string;
  /** The color it is marked with: one of `TAB_COLORS`. */
  color: TabColor | null;
  unread: number;
  lastNotification: string | null;
  branch: string | null;
  pr: PrStatus | null;
  ports: number[];
  /** The pane shown alone, filling the tab, when one is. */
  zoomedPane: string | null;
  /** The tab shows its agents as the wall instead of its splits. */
  wall: boolean;
  /** The side of the wall it shows, or will when the wall is next on. */
  wallView: WallView;
  /** How the Agents side lays its agents out. */
  wallMode: WallMode;
  /** How the Tasks side lays its board out. */
  taskLayout: TaskLayout;
  /** Its agents' panes by urgency: who Focus shows when none is pinned. */
  wallUrgency: string[];
  /** Its agents' panes in team order, in pages of `agentsPerTab`. */
  wallPages: string[][];
  /** Its panes that are not agents — terminals, browsers, diffs, graphs —
   *  in pane order: the wall's Tools. */
  wallTools: WallTool[];
  /** The team running in it, when it is a team's tab. */
  team: TeamRun | null;
  /** Its frame on the board; its cards are placed relative to `x`, `y`. */
  frame: BoardRect;
  /** Every pane's card, in the tab's pane order. */
  cards: CardRect[];
}

/** A pane of a tab that is not an agent but is worth a place beside them. */
export interface WallTool {
  paneId: string;
  kind: ToolKind;
  /** What the pane is, in a few words, as its card on the board says. */
  title: string;
}

/** A terminal is a shell, a command pane or an SSH pane. */
export type ToolKind = "terminal" | "browser" | "diff" | "graph";

/** Tabs one at a time with their splits, or every pane on one board. */
export type View = "tabs" | "board";

/** The side of a tab's wall: its agents' terminals, or its task board. */
export type WallView = "agents" | "tasks";

/** The Agents side: one agent large with a strip beside it, or a grid. */
export type WallMode = "focus" | "grid";

/** The Tasks side: a column per status, or a row per agent. */
export type TaskLayout = "columns" | "swimlanes";

/** The board point at the viewport's top-left, and screen px per unit. */
export interface Camera {
  x: number;
  y: number;
  zoom: number;
}

export interface BoardRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** A pane's card, relative to its tab's frame. */
export interface CardRect extends BoardRect {
  paneId: string;
  /** What the card's header says the pane is. */
  title: string;
}

/** A team running in a tab (`cmux_protocol::TeamRun`). */
export interface TeamRun {
  name: string;
  members: { name: string; role: string; pane: string; lead: boolean }[];
  /** Where it runs, for a team started on a remote computer. */
  remote: { host: string; dir: string } | null;
}

/** A team definition (`cmux_protocol::AgentTeam`). */
export interface AgentTeam {
  name: string;
  description: string | null;
  way: string | null;
  members: {
    role: string;
    name: string | null;
    count: number;
    lead: boolean;
  }[];
  layout: string | null;
  prompt: string | null;
  source: RoleSource;
  path: string;
  problem: string | null;
  /** Why it can only run on this computer: a member a remote cannot run yet. */
  remote: string | null;
}

export interface AgentPane {
  paneId: string;
  command: string;
}

export interface BrowserPaneInfo {
  paneId: string;
  url: string;
}

export interface DiffPaneInfo {
  paneId: string;
  repo: string;
  spec: string;
  /** The one file it shows, relative to `repo`; every file when absent. */
  path?: string | null;
}

export interface DiffLine {
  kind: "context" | "add" | "del" | "meta";
  oldLine: number | null;
  newLine: number | null;
  content: string;
}

export interface DiffHunk {
  oldStart: number;
  newStart: number;
  header: string;
  lines: DiffLine[];
}

export interface DiffFile {
  path: string;
  oldPath: string | null;
  status: "added" | "deleted" | "renamed" | "copied" | "modified" | "untracked";
  additions: number;
  deletions: number;
  binary: boolean;
  truncated: boolean;
  hunks: DiffHunk[];
}

export interface Worktree {
  path: string;
  branch: string | null;
  head: string | null;
  main: boolean;
  bare: boolean;
  locked: boolean;
  prunable: boolean;
  current: boolean;
}

export interface DiffResult {
  repo: string;
  spec: string;
  label: string;
  files: DiffFile[];
}

export type NoteSpan =
  | { kind: "text"; text: string }
  | { kind: "code"; text: string }
  | { kind: "strong"; text: string }
  | { kind: "em"; text: string }
  | { kind: "link"; text: string; href: string };

export type NoteBlock =
  | { kind: "image"; alt: string; url: string }
  | { kind: "heading"; level: number; spans: NoteSpan[] }
  | { kind: "paragraph"; spans: NoteSpan[] }
  | { kind: "list"; ordered: boolean; items: NoteSpan[][] }
  | { kind: "quote"; blocks: NoteBlock[] }
  | { kind: "code"; text: string; lang: string | null }
  | { kind: "rule" };

export interface ReleaseNotes {
  version: string;
  title: string;
  /** Parsed in Rust; see cmux-core/src/notes.rs for why. */
  blocks: NoteBlock[];
  url: string;
}

export interface WhatsNewPaneInfo {
  paneId: string;
  version: string;
  /** Set when the pane covers every release after this one up to `version`. */
  since: string | null;
}

export interface GraphRef {
  name: string;
  kind: "head" | "branch" | "remote" | "tag";
}

/** One lane segment between a row and the row below it. */
export interface GraphLink {
  from: number;
  to: number;
}

export interface GraphRow {
  sha: string;
  short: string;
  subject: string;
  author: string;
  timestamp: number;
  refs: GraphRef[];
  lane: number;
  links: GraphLink[];
  merge: boolean;
}

export interface GraphResult {
  repo: string;
  rows: GraphRow[];
  lanes: number;
  truncated: boolean;
}

export interface GraphPaneInfo {
  paneId: string;
  repo: string;
}

/** Absolute paths, shallowest first, and the directory they are listed
 *  from: a repository's root, or the pane's directory outside one. */
export interface MarkdownFiles {
  root: string;
  files: string[];
}

export interface FileTreePaneInfo {
  paneId: string;
  /** Absolute directory it lists: a repository's root, or a plain one. */
  root: string;
}

/** A file or directory, `path` relative to the tree's root and
 *  `/`-separated. `status` is git's, in the diff pane's words; a
 *  directory is "modified" when anything under it changed. */
export interface FileTreeNode {
  name: string;
  path: string;
  dir: boolean;
  icon: FileIconKind;
  status: string | null;
  /** `status` with what is staged of it: "modified, not staged". Null
   *  when clean, and for a directory marked for what is under it. */
  statusWords: string | null;
  children: FileTreeNode[];
}

/** What a row of a file tree is drawn as (`cmux_protocol::FileIconKind`). */
export type FileIconKind =
  | "folder"
  | "rust"
  | "javascript"
  | "python"
  | "c"
  | "code"
  | "shell"
  | "web"
  | "markdown"
  | "data"
  | "image"
  | "lock"
  | "config"
  | "archive"
  | "binary"
  | "docker"
  | "make"
  | "package"
  | "text"
  | "file";

/** Built in Rust (cmux-core/src/file_tree.rs): directories first, then
 *  files, each alphabetical; cut at 5000 entries, `truncated` then. */
export interface FileTree {
  root: string;
  repo: boolean;
  nodes: FileTreeNode[];
  truncated: boolean;
}

/** What a file tree says of its selected row, beside its node
 *  (`cmux_protocol::FileTreeInfo`). Null is not known, or not to be said
 *  of it. */
export interface FileTreeInfo {
  /** Its type in words: "Rust source". */
  typeName: string;
  /** In bytes. */
  size: number | null;
  /** Seconds since the epoch. */
  modified: number | null;
  executable: boolean;
  /** What a symbolic link points at. */
  target: string | null;
  /** Lines its uncommitted diff adds and removes, both or neither. */
  additions: number | null;
  deletions: number | null;
  /** A directory's: what is directly in it, and changed anywhere under it. */
  files: number | null;
  folders: number | null;
  changed: number | null;
}

export interface MarkdownPaneInfo {
  paneId: string;
  /** Absolute path of the file it shows. */
  path: string;
}

/** `background`: its turn ended with shells it started in the background
 *  still running. */
export type AgentStatus = "working" | "needsYou" | "idle" | "background";

/** A tool call an agent asks permission for, summed up as in its trail. */
export interface Asking {
  tool: string;
  summary: string;
}

/** A shell an agent left running in the background
 *  (`cmux_protocol::BackgroundTask`): its id, what it runs in a line, and
 *  when the call that started it was made. */
export interface BackgroundTask {
  id: string;
  summary: string;
  startedMs: number | null;
}

/** The agent program a pane runs (`cmux_protocol::Harness`). */
export type Harness =
  | "claude"
  | "codex"
  | "openCode"
  | "pi"
  | "gemini"
  | "amp"
  | "cursorAgent"
  | "copilot"
  | "aider"
  | "goose"
  | "qwen"
  | "crush"
  | "droid"
  | "antigravity";

/** The name people know each harness by (`Harness::label`). */
export const HARNESS_LABEL: Record<Harness, string> = {
  claude: "Claude Code",
  codex: "Codex",
  openCode: "OpenCode",
  pi: "Pi",
  gemini: "Gemini CLI",
  amp: "Amp",
  cursorAgent: "Cursor Agent",
  copilot: "Copilot CLI",
  aider: "Aider",
  goose: "Goose",
  qwen: "Qwen Code",
  crush: "Crush",
  droid: "Droid",
  antigravity: "Antigravity",
};

/** What to call an agent: its name in its team, its session's name, its
 *  role, or its harness. A Codex member has no session name, and would
 *  otherwise go by its role (`omakase-reviewer`, not `reviewer`). */
export const agentLabel = (a: AgentInfo): string =>
  a.member ?? a.name ?? a.role ?? HARNESS_LABEL[a.harness];

/** The agents of tab `tabId`, in the snapshot's order: the sidebar's pips
 *  for it, and its frame's on the board. */
export const tabAgents = (s: WorkspaceSnapshot, tabId: string): AgentInfo[] =>
  s.agents.filter((a) => a.tabId === tabId);

/** The agents waiting on you — the Inbox's cards and the count on its
 *  button — tabs in sidebar order, each tab's in its wall's order. */
export const waitingAgents = (s: WorkspaceSnapshot): AgentInfo[] =>
  s.tabs.flatMap((t) =>
    s.agents
      .filter((a) => a.tabId === t.id && a.status === "needsYou")
      .sort((a, b) => t.wallUrgency.indexOf(a.paneId) - t.wallUrgency.indexOf(b.paneId)),
  );

/** A pane running a coding agent: Claude Code, Codex, OpenCode, … */
export interface AgentInfo {
  paneId: string;
  /** The tab holding it. */
  tabId: string;
  /** What it runs. Only Claude Code has hooks, and so a status. */
  harness: Harness;
  role: string | null;
  /** Its name in its tab's team, when it is a member. */
  member: string | null;
  /** A Claude Code agent with a known transcript, or a Codex one with a
   *  known rollout: `getAgentActivity` has something to read. */
  hasActivity: boolean;
  /** A Pi, OpenCode or Antigravity agent here with no activity because
   *  the extension, plugin or hooks that report it are not installed: the
   *  setup fixes it. */
  integrationMissing: boolean;
  /** The Claude Code session's name, as `claude agents` lists it. */
  name: string | null;
  model: string | null;
  /** Its role's effort ("high", "max"); null without one. */
  effort: string | null;
  /** Its hooks' status, or else busy/idle from Claude Code's session file. */
  status: AgentStatus | null;
  message: string | null;
  /** The tool call a Claude Code agent waits on a permission for. */
  asking: Asking | null;
  /** The shells a Claude Code agent has running in the background and has
   *  not heard the end of, whether it is working or idle. */
  background: BackgroundTask[];
  /** What its own terminal title says it is on, when that adds to the role. */
  topic: string | null;
  sinceMs: number | null;
  cwd: string | null;
  branch: string | null;
  /** The ssh host it runs on, for an agent on a remote computer. */
  remoteHost: string | null;
  /** Messages `mira agent send` queued for it behind the person's draft. */
  queued: number;
  /** The Claude Code account it runs on, as its usage row is labelled. */
  account: string | null;
  /** That account's config directory (`CLAUDE_CONFIG_DIR`); null on the
   *  default account. */
  claudeConfigDir: string | null;
}

/** How far an agent is through its task list (`cmux_protocol::TaskProgress`). */
export interface TaskProgress {
  done: number;
  total: number;
  /** What the task in progress says it is doing. */
  current: string | null;
}

export type SubagentState = "running" | "done" | "stopped";

/** What one transcript adds up to (`cmux_protocol::TranscriptSummary`). */
export interface TranscriptSummary {
  model: string | null;
  /** Fresh tokens: input not read from the cache, plus output. */
  tokens: number;
  /** Context size at the last reply. */
  context: number;
  /** How large the context can grow, when known: a guess of 1M for every
   *  Claude model for now. */
  contextWindow: number | null;
  toolCalls: number;
  /** What its replies cost at API list prices, each at its own model's
   *  rates: on a Claude subscription, what it would have cost, not what is
   *  billed. Null when no reply could be priced (Codex, always). */
  costUsd: number | null;
  /** Some replies had no known price and are not in `costUsd`. */
  unpriced: boolean;
  /** Null when it keeps no task list. */
  tasks: TaskProgress | null;
  startedMs: number | null;
  lastMs: number | null;
  /** Only the model and context the agent itself reported (a Pi, an OpenCode): its
   *  tokens, tool calls and times were never counted, so are not shown. */
  contextOnly: boolean;
}

/** How a harness is signed in (`cmux_protocol::Login`). */
export type Login = "subscription" | "apiKey" | "planOrApiKey" | "none";

/** One of a plan's rate-limit windows, as the harness last reported it. */
export interface LimitWindow {
  usedPercent: number;
  /** 300 for five hours, 10080 for a week. */
  windowMinutes: number;
  /** What to call it, by its length: `5h`, `weekly`, `30 days`. */
  name: string;
  /** Unix seconds; null from older Codex versions. */
  resetsAt: number | null;
  /** Known from a request the plan refused: the window is full. */
  limitReached: boolean;
}

/** Tokens used over a stretch of time, by how each is priced. */
export interface TokenTotals {
  input: number;
  cacheWrite: number;
  cacheRead: number;
  output: number;
  /** At list prices, on an API key only; models with no price add none. */
  cost: number | null;
}

/** A harness's account, from its own files (`cmux_protocol::AccountUsage`). */
export interface AccountUsage {
  harness: Harness;
  login: Login;
  /** As the harness names it: `claude_max`, `plus`. */
  plan: string | null;
  email: string | null;
  /** What tells two accounts of one harness apart: a Claude Code
   *  account's configured name, organization, email domain or directory
   *  name, never the whole email. */
  label: string | null;
  /** Claude Code's config directory for this account. */
  configDir: string | null;
  /** What else the login says: "API key in env, declined". */
  note: string | null;
  /** Where it sends when not to its maker's own API: the provider's name
   *  and host, `Azure OpenAI · llm.example:4000`, or either alone. */
  provider: string | null;
  /** The most used first; empty for Claude Code, which keeps none on disk. */
  limits: LimitWindow[];
  /** Unix millis of what the limits were read from. */
  asOf: number | null;
  /** Why a plan shows no limits, and how to get them. */
  limitsNote: string | null;
  /** No limits until the integration wraps Claude Code's status line:
   *  setting it up (the user's click) would show them. */
  limitsSetup: boolean;
  fiveHours: TokenTotals;
  sevenDays: TokenTotals;
  /** Signed in, or used lately: false for a harness never used here. */
  inUse: boolean;
}

/** A process holding a GPU. */
export interface GpuProcess {
  pid: number;
  name: string;
  /** Null on Apple silicon, whose tool says none. */
  memoryUsedBytes: number | null;
}

/** One GPU; a reading its tool does not give is null, not zero. */
export interface Gpu {
  index: number;
  name: string;
  /** "GPU" when this computer has one, else "GPU <index>", as `mira gpu` shows. */
  label: string;
  utilizationPercent: number | null;
  memoryUsedBytes: number | null;
  /** Null on Apple silicon: its memory is the system's. */
  memoryTotalBytes: number | null;
  temperatureC: number | null;
  processes: GpuProcess[];
}

/** This computer's GPUs (`cmux_protocol::GpuReport`). */
export interface GpuReport {
  source: "nvidia-smi" | "apple" | "none";
  gpus: Gpu[];
  /** Why there are no readings, or why they stopped short. */
  error: string | null;
}

export interface SubagentInfo extends TranscriptSummary {
  id: string;
  description: string | null;
  agentType: string | null;
  depth: number;
  state: SubagentState;
}

/** A Claude Code agent's progress and its subagents. */
export interface AgentActivity {
  paneId: string;
  session: TranscriptSummary;
  /** Running ones first, then latest activity first. */
  subagents: SubagentInfo[];
}

export type ActionStatus = "ok" | "error" | "running" | "interrupted";

/** One tool call of an agent's trail (`cmux_protocol::TrailAction`). */
export interface TrailAction {
  id: string;
  tool: string;
  /** One line: a command, a path, a pattern, a URL, a description. */
  summary: string;
  startedMs: number | null;
  durationMs: number | null;
  status: ActionStatus;
  exitCode: number | null;
  /** The first lines of its result. */
  output: string;
  /** What sort of thing it did. */
  kind: ActionKind;
}

/** What a trail action did (`cmux_protocol::ActionKind`). */
export type ActionKind = "read" | "edit" | "run" | "other";

/** One turn: a prompt and what the agent did for it. */
export interface TrailTurn {
  /** Its first line; null for actions with no prompt before them. */
  prompt: string | null;
  /** The whole prompt, up to a few thousand characters. */
  text: string | null;
  startedMs: number | null;
  lastMs: number | null;
  actions: TrailAction[];
}

/** What a pane's agent did, oldest turn first, or why there is nothing. */
export interface AgentTrail {
  paneId: string;
  turns: TrailTurn[];
  /** Turns before the first one sent. */
  older: number;
  /** Turns left out between the first — a card's, older than the latest —
   *  and the latest; 0 when they follow on. */
  gap: number;
  /** What it is a reading of: the same as the last answer's, the same answer. */
  version: string | null;
  reason: string | null;
}

/** One action in full, read from the agent's own file on demand. */
export interface ActionDetail {
  id: string;
  tool: string;
  /** Its input, as pretty-printed JSON. */
  input: string;
  /** Its result; null while there is none. */
  output: string | null;
  isError: boolean;
}

export type TaskColumn = "todo" | "doing" | "needsYou" | "done";
export type TaskSource = "teamStart" | "agentNew" | "agentSend" | "manual";

/** A card of the task board (`cmux_protocol::TaskCard`). */
export interface TaskCard {
  id: string;
  title: string;
  /** The whole task when it says more than the title; a card written by
   *  hand's own description. */
  description: string | null;
  source: TaskSource;
  from: string;
  assignee: string | null;
  pane: string | null;
  team: string | null;
  tab: string | null;
  column: TaskColumn;
  createdMs: number;
  updatedMs: number;
  /** In Doing: the failed actions in its agent's latest turn. */
  failing: number;
}

/** One line of the task log (`cmux_protocol::TaskHistoryEntry`): the
 *  event's fields, flattened, and the line `mira agent history` prints. */
export interface TaskHistoryEntry {
  atMs: number;
  kind: "given" | "moved" | "turnEnded" | "resumed";
  card?: string;
  /** A task given: its whole text. */
  text?: string;
  /** A task given: who gave it (`you` for a person), and to whom. */
  from?: string;
  to?: string | null;
  /** A task given: its card's title when one was given, and where its
   *  agent was: the tab's id. */
  title?: string;
  tab?: string | null;
  /** A task given, a turn ended or resumed: the agent's pane. */
  pane?: string | null;
  /** A move: the column, and who made it. */
  column?: TaskColumn;
  by?: string;
  /** A turn end: how it ended. */
  end?: "done" | "needsYou" | "exited";
  agent: string | null;
  turnMs: number | null;
  summary: string;
}

/** The history of a card, else of a tab, else of every tab; oldest first. */
export const taskHistory = (tabId: string | null, card: string | null) =>
  invoke<TaskHistoryEntry[]>("task_history", { tabId, card });

/** The cards of a tab, or of every tab when `tabId` is null; of the done
 *  ones, only the latest. */
export const taskCards = (tabId: string | null) =>
  invoke<TaskCard[]>("task_cards", { tabId });
/** Writes a card in a tab, as `mira task add`; its id. */
export const taskAdd = (
  tabId: string,
  title: string,
  description: string | null,
  assignee: string | null,
) => invoke<string>("task_add", { tabId, title, description, assignee });
/** Sends a card written by hand to an agent and puts it in Doing. */
export const taskSend = (card: string, paneId: string) =>
  invoke<string>("task_send", { card, paneId });
/** Sends an agent its own first To do card, else its tab's first unassigned. */
export const sendNextTask = (paneId: string) =>
  invoke<string>("send_next_task", { paneId });

/** Where a role or a way of working was defined (`cmux_protocol::RoleSource`). */
export type RoleSource = "repo" | "global" | "config" | "builtin";

/** A named way to start an agent (`cmux_protocol::AgentRole`). */
export interface AgentRole {
  name: string;
  harness: Harness;
  model: string | null;
  /** How hard its model thinks: Claude Code's `--effort`, Codex's
   * `model_reasoning_effort`. */
  effort: string | null;
  /** Codex's `--profile`, from the person's own `<name>.config.toml`. */
  profile: string | null;
  prompt: string | null;
  /** The way of working it follows. */
  way: string | null;
  description: string | null;
  /** Only these MCP servers, plugins, skills; absent is everything. */
  mcp: string[] | null;
  plugins: string[] | null;
  skills: string[] | null;
  tools: { allow: string[]; deny: string[] } | null;
  /** Whether Mirador's default `mira` allow rules apply; null is yes. */
  mira: boolean | null;
  source: RoleSource;
  path: string | null;
  /** Why it cannot start, when it cannot. */
  problem: string | null;
  /** Why it can only run on this computer, when a remote cannot run it. */
  remote: string | null;
}

export interface AgentWay {
  name: string;
  prompt: string;
  description: string | null;
  source: RoleSource;
  path: string;
}

/** The roles and ways a pane's directory sees (`cmux_protocol::RoleCatalog`). */
export interface RoleCatalog {
  roles: AgentRole[];
  ways: AgentWay[];
  teams: AgentTeam[];
  problems: string[];
  /** Files hidden by one of the same name that comes first. */
  shadowed: ShadowedFile[];
}

/** What the catalog holds (`cmux_protocol::CatalogKind`). */
export type CatalogKind = "role" | "way" | "team";

/** A role, way or team hidden by one of the same name — repo, then yours,
 *  then mirador.json, then built-in — and so not used. */
export interface ShadowedFile {
  kind: CatalogKind;
  name: string;
  source: RoleSource;
  /** Its file; null for an `agentRoles` entry. */
  path: string | null;
  /** Where the one used instead is defined, and its file. */
  by: RoleSource;
  byPath: string | null;
}

/** One part of what a team member is told, in order (`cmux_protocol::PromptLayer`). */
export interface PromptLayer {
  kind: "role" | "roleWay" | "team" | "charter" | "teamWay";
  /** The file it comes from, or "written by Mirador". */
  source: string;
  text: string;
}

/** A team or role using a role or a way of working, and whether it runs. */
export interface UsedBy {
  kind: CatalogKind;
  name: string;
  running: boolean;
}

export interface RemotePaneInfo {
  paneId: string;
  host: string;
}

export interface WorkspaceSnapshot {
  tabs: TabSnapshot[];
  activeTab: string;
  unreadPanes: string[];
  agentPanes: AgentPane[];
  browserPanes: BrowserPaneInfo[];
  remotePanes: RemotePaneInfo[];
  diffPanes: DiffPaneInfo[];
  whatsNewPanes: WhatsNewPaneInfo[];
  graphPanes: GraphPaneInfo[];
  markdownPanes: MarkdownPaneInfo[];
  fileTreePanes: FileTreePaneInfo[];
  agentEditorPanes: AgentEditorPaneInfo[];
  settingsPanes: SettingsPaneInfo[];
  usagePanes: UsagePaneInfo[];
  gpuPanes: GpuPaneInfo[];
  computersPanes: ComputersPaneInfo[];
  shopPanes: ShopPaneInfo[];
  agents: AgentInfo[];
  view: View;
  camera: Camera;
  /** Cameras set from outside since launch: what the board's saves say they have seen. */
  cameraSets: number;
}

export interface NotificationDto {
  id: string;
  paneId: string;
  title: string | null;
  body: string;
  atMs: number;
  read: boolean;
}

export type PtyData = ArrayBuffer | Uint8Array | string;

export interface CustomCommand {
  name: string;
  command: string;
  target: "tab" | "split" | string;
}

export interface ResolvedColors {
  background: string;
  foreground: string;
  cursor: string;
  selectionBackground: string;
  palette: string[];
  /** The app's colors from the same theme: one per `:root` token. */
  ui: UiColors;
}

/** The app's colors (`UiColors`), each `#rrggbb`: `bgAlt` is `--bg-alt`. */
export interface UiColors {
  bg: string;
  bgAlt: string;
  surface: string;
  text: string;
  subtext: string;
  muted: string;
  accent: string;
  overlay: string;
  statusWorking: string;
  statusNeedsYou: string;
  statusIdle: string;
  statusBackground: string;
  danger: string;
  warn: string;
  merged: string;
  tintNeedsYouRow: string;
  tintNeedsYouHead: string;
  tintNeedsYouArea: string;
  tintNeedsYouPanel: string;
  tintHover: string;
  tintInfo: string;
  tintWarn: string;
  tintErrorRow: string;
  /** A find match's background in a terminal, and the current match's. */
  findMatch: string;
  findActiveMatch: string;
  /** Ink on a needs-you fill. */
  onNeedsYou: string;
  /** Eight distinct hues for the graph's lanes and subagent types. */
  categorical: string[];
}

export interface ResolvedConfig {
  fontFamily: string;
  fontSize: number;
  /** The size of the whole window, 1 being the standard size: the host
   *  webview's zoom. A logical pixel is `uiScale` of its CSS pixels. */
  uiScale: number;
  scrollback: number;
  macOptionIsMeta: boolean;
  colors: ResolvedColors;
  keybindings: Record<string, string>;
  customCommands: CustomCommand[];
  /** Only mirador.json's: a pane's roles come from `agentRoles()`. */
  agentRoles: AgentRole[];
  /** How many agents a page of the wall's Grid layout holds: 4, 6 or 9. */
  agentsPerTab: number;
  /** What starting a team may cost, in US dollars, before it warns. */
  teamCostWarnUsd: number;
  agentClick: AgentClick;
  /** Where the app opens the editor, a diff and the commit graph. */
  editorOpensIn: OpensIn;
  diffOpensIn: OpensIn;
  graphOpensIn: OpensIn;
  /** What a click on a Markdown file's path in a terminal does, and where
   *  its Markdown pane opens when that is to view it. */
  markdownClick: MarkdownClick;
  markdownOpensIn: OpensIn;
  /** The command that opens a pane's directory in the person's editor:
   *  mirador.json's `externalEditor`, else "code". */
  externalEditor: string;
  /** The sidebar's width in pixels: mirador.json's or the default, 248. */
  sidebarWidth: number;
  /** Whether the sidebar shows this computer's GPUs: mirador.json's
   *  `sidebarGpu`, else true. */
  sidebarGpu: boolean;
  /** Whether a file tree's rows have icons: mirador.json's
   *  `fileTreeIcons`, else true. */
  fileTreeIcons: boolean;
  /** The width of Focus's rail in pixels, or null for the default, about
   *  a third of the wall. */
  focusRailWidth: number | null;
  focusRailPosition: RailPosition;
  /** The color of messages agents send each other with `mira agent send`,
   *  in the receiving agent's pane, as `#rrggbb`; null to leave them as
   *  the agent draws them. */
  agentMessageColor: string | null;
}

/** Where Focus shows the wall's other agents and tools: the rail on the
 *  right, tabs in the header of the one shown large, or a row of tabs
 *  under it (`cmux_protocol::RailPosition`). */
export type RailPosition = "right" | "top" | "bottom";

/** A sidebar agent's click: its tab's wall on it, or its pane alone. */
export type AgentClick = "wall" | "pane";

/** A click on a Markdown file's path in a terminal: reveal it in Finder or
 *  Explorer, or open it in a Markdown pane (`cmux_protocol::MarkdownClick`). */
export type MarkdownClick = "reveal" | "view";

/** A pane the app opens: in a tab of its own, or split beside the
 *  focused one (`cmux_protocol::OpensIn`). */
export type OpensIn = "tab" | "split";

export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
}

export const appVersion = () => invoke<string>("app_version");
/** The update a previous check found, if any. Pulled on mount because the
 *  `update-available` event can fire before React is listening. */
export const availableUpdate = () =>
  invoke<UpdateInfo | null>("available_update");
export const checkUpdate = () => invoke<UpdateInfo | null>("check_update");
/** Downloads, verifies, installs and restarts. Does not return. */
export const installUpdate = () => invoke<void>("install_update");

export const workspaceSnapshot = () =>
  invoke<WorkspaceSnapshot>("workspace_snapshot");
export const getConfig = () => invoke<ResolvedConfig>("get_config");
/** Whether to offer the Claude Code integration (decided in Rust). */
export const claudeIntegrationOffer = () =>
  invoke<boolean>("claude_integration_offer");
/** `mira` on PATH, then the hooks and the skills. Lines of what was done. */
export const setupClaudeIntegration = () =>
  invoke<string[]>("setup_claude_integration");
/** "Not now": the offer is not made again. */
export const dismissClaudeIntegration = () =>
  invoke<void>("dismiss_claude_integration");
/** Ends every terminal session, held ones included, then quits. */
export const quitEndingSessions = () => invoke<void>("quit_ending_sessions");
export const newTab = (command?: string) =>
  invoke<{ tabId: string; paneId: string }>("new_tab", {
    command: command ?? null,
  });
export const closeTab = (tabId: string) => invoke<void>("close_tab", { tabId });
export const setActiveTab = (tabId: string) =>
  invoke<void>("set_active_tab", { tabId });
export const renameTab = (tabId: string, title: string) =>
  invoke<void>("rename_tab", { tabId, title });
/** The colors a tab can be marked with, as cmux-core's `TAB_COLORS`
 *  names them; styles.css draws each as `--tab-<name>`. */
export const TAB_COLORS = ["red", "orange", "yellow", "green", "blue", "purple"] as const;
export type TabColor = (typeof TAB_COLORS)[number];
export const setTabColor = (tabId: string, color: TabColor | null) =>
  invoke<void>("set_tab_color", { tabId, color });
/** Moves the tab to place `to` (from 0); answers whether it moved. */
export const moveTab = (tabId: string, to: number) =>
  invoke<boolean>("move_tab", { tabId, to });
export const splitPane = (paneId: string, dir: SplitDir, command?: string) =>
  invoke<string>("split_pane", { paneId, dir, command: command ?? null });
export const closePane = (paneId: string) =>
  invoke<void>("close_pane", { paneId });
export const focusPane = (paneId: string) =>
  invoke<void>("focus_pane", { paneId });
export const focusDirection = (direction: Direction) =>
  invoke<void>("focus_direction", { direction });
/**
 * Swaps the pane with its neighbor in `direction`; the focus goes with it.
 * This and the three below answer whether the tab changed.
 */
export const swapPane = (paneId: string, direction: Direction) =>
  invoke<boolean>("swap_pane", { paneId, direction });
/**
 * Moves the pane onto `target`, a pane of its tab: swapped with it when
 * `side` is null, docked beside it on `side` otherwise. The focus goes with
 * it; answers whether the tab changed.
 */
export const movePane = (paneId: string, target: string, side: Direction | null) =>
  invoke<boolean>("move_pane", { paneId, target, side });
export const rotatePanes = (tabId: string, forward: boolean) =>
  invoke<boolean>("rotate_panes", { tabId, forward });
export const equalizePanes = (tabId: string) =>
  invoke<boolean>("equalize_panes", { tabId });
export const applyLayout = (tabId: string, preset: Preset) =>
  invoke<boolean>("apply_layout", { tabId, preset });
export const setView = (view: View) => invoke<void>("set_view", { view });
/**
 * Saved with the session; sends no snapshot back. With the board's size on
 * screen, it says where the board is looked at: where a new frame goes.
 */
export const setCamera = (
  camera: Camera,
  viewport: { width: number; height: number },
  seen: number,
) => invoke<void>("set_camera", { ...camera, ...viewport, seen });
/** The camera showing the whole board in a viewport of this size. */
export const boardFit = (width: number, height: number) =>
  invoke<Camera>("board_fit", { width, height });
/** Packs the frames into rows for a viewport of this size: the camera
 *  showing them all there. */
export const boardArrange = (width: number, height: number) =>
  invoke<Camera>("board_arrange", { width, height });
/**
 * Moves or resizes a card. Refused over another card, or growing its frame
 * into another frame: the answer is where the card is.
 */
export const setCardRect = (paneId: string, r: BoardRect) =>
  invoke<BoardRect>("set_card_rect", { paneId, x: r.x, y: r.y, w: r.w, h: r.h });
/** Moves a tab's frame; refused onto another frame. */
export const setFramePosition = (tabId: string, x: number, y: number) =>
  invoke<{ x: number; y: number }>("set_frame_position", { tabId, x, y });
/** The camera showing a pane's card centred: at 100%, or at `zoom`. */
export const boardCardCamera = (
  paneId: string,
  width: number,
  height: number,
  zoom: number | null = null,
) => invoke<Camera>("board_card_camera", { paneId, width, height, zoom });
export const setSplitRatios = (
  tabId: string,
  path: number[],
  ratios: number[],
) => invoke<void>("set_split_ratios", { tabId, path, ratios });
/**
 * "spawned" | "reattached" | "restored" (session command pane, idle).
 * `rerun` marks the attach as user-initiated: only then may a pane restored
 * from the last session actually run its command.
 */
export const attachPane = (
  paneId: string,
  cols: number,
  rows: number,
  onData: Channel<PtyData>,
  rerun = false,
) =>
  invoke<"spawned" | "reattached" | "resumed" | "restored">("attach_pane", {
    paneId,
    cols,
    rows,
    onData,
    rerun,
  });
export const openBrowser = (paneId: string | null, tab: boolean, url: string) =>
  invoke<string>("open_browser", { paneId, tab, url });
export const openDiff = (
  paneId: string | null,
  tab: boolean,
  spec: string | null,
  worktree: string | null = null,
  path: string | null = null,
) => invoke<string>("open_diff", { paneId, tab, spec, worktree, path });
export const loadDiff = (paneId: string) =>
  invoke<DiffResult>("load_diff", { paneId });
export const setDiffSpec = (paneId: string, spec: string) =>
  invoke<void>("set_diff_spec", { paneId, spec });
/** Newest first: one release, or every release after `since`. */
export const whatsNew = (version: string, since: string | null) =>
  invoke<ReleaseNotes[]>("whats_new", { version, since });
/** Raw image bytes, fetched and cached by the backend — never by the page. */
export const releaseImage = (url: string) =>
  invoke<ArrayBuffer>("release_image", { url });
/**
 * Saves a pasted image for `paneId` and answers the text to type: its
 * path, on the pane's remote for an SSH pane, quoted for the pane's shell.
 * The bytes go raw, not as a JSON array of numbers; a raw body carries
 * nothing else, so the pane goes in a header.
 */
export const pasteImage = (paneId: string, bytes: ArrayBuffer) =>
  invoke<string>("paste_image", bytes, { headers: { "mirador-pane": paneId } });
/**
 * The text to type for files dropped on `paneId`: their paths, or on an
 * SSH pane the copies sent to its remote, quoted for the pane's shell.
 */
export const sendFiles = (paneId: string, paths: string[]) =>
  invoke<string>("send_files", { paneId, paths });
/** Omit `version` for the running build; pass one to preview an update's. */
export const openWhatsNew = (
  version: string | null = null,
  since: string | null = null,
) => invoke<string>("open_whats_new", { version, since });
export const openGraph = (paneId: string | null, tab: boolean) =>
  invoke<string>("open_graph", { paneId, tab });
/** `path` must be absolute. A tab already on the file is shown again. */
export const openMarkdown = (paneId: string | null, path: string, tab: boolean) =>
  invoke<string>("open_markdown", { paneId, path, tab });
/** The markdown files of the pane's repository, or of its directory. */
export const listMarkdown = (paneId: string | null) =>
  invoke<MarkdownFiles>("list_markdown", { paneId });
/** Follow the pane's file on disk: `markdown-changed` carries its path. */
export const watchMarkdown = (paneId: string) =>
  invoke<void>("watch_markdown", { paneId });
export const unwatchMarkdown = (paneId: string) =>
  invoke<void>("unwatch_markdown", { paneId });
/** The pane's file, parsed in Rust (cmux-core/src/notes.rs). */
export const readMarkdown = (paneId: string) =>
  invoke<NoteBlock[]>("read_markdown", { paneId });
/** Lists `dir`'s repository (or `dir`), or else the source pane's. A tab
 *  already on that root is shown again. */
export const openFileTree = (paneId: string | null, tab: boolean, dir: string | null = null) =>
  invoke<string>("open_file_tree", { paneId, tab, dir });
/** The pane's tree, listed in Rust from the root it was opened on. */
export const loadFileTree = (paneId: string) =>
  invoke<FileTree>("load_file_tree", { paneId });
/** What there is to say of a row of the tree, by its path relative to the
 *  pane's root. Runs git. */
export const fileTreeInfo = (paneId: string, path: string) =>
  invoke<FileTreeInfo>("file_tree_info", { paneId, path });
/** Opens a row of the tree, by its path relative to the pane's root, in
 *  the person's editor (`externalEditor`). */
export const openTreeFileInEditor = (paneId: string, path: string) =>
  invoke<void>("open_tree_file_in_editor", { paneId, path });
/** Opens the uncommitted diff of a row of the tree, alone, where
 *  `diffOpensIn` says. */
export const openTreeFileDiff = (paneId: string, path: string) =>
  invoke<string>("open_tree_file_diff", { paneId, path });
/** What a role or team that a remote cannot run says beside its name;
 *  why is its `remote`. */
export const LOCAL_ONLY = "this computer only";
/** What a role's menu entry says beside its name. */
export const roleHint = (r: AgentRole): string =>
  r.problem
    ? `can't start: ${r.problem}`
    : [
        r.harness === "claude" ? null : HARNESS_LABEL[r.harness],
        r.model ?? "default model",
        r.effort,
        r.profile ? `profile: ${r.profile}` : null,
        r.way ? `way: ${r.way}` : null,
        r.mcp || r.plugins || r.skills || r.tools ? "limited" : null,
        r.remote ? LOCAL_ONLY : null,
        r.source === "repo"
          ? "repo"
          : r.source === "builtin"
            ? "built-in"
            : null,
      ]
        .filter(Boolean)
        .join(" · ");

/** Starts a team in a tab of its own; `task` goes to its lead. `place`
 *  is the Where step's choice (null: here, in `paneId`'s directory): on a
 *  remote every member runs there; in a folder here, the team that folder
 *  sees, working there. `skills` answers `teamSkillsQuestion`: without
 *  one when it is needed, the start is refused. */
export const startTeam = (
  team: string,
  task: string | null,
  paneId: string | null,
  place: StartPlace | null = null,
  skills: SkillsAnswer | null = null,
) => invoke<string>("start_team", { team, task, paneId, place, skills });

/** Whether a team start sets up the skills its team brings in the
 *  project (`cmux_protocol::SkillsAnswer`). */
export type SkillsAnswer = "add" | "skip";
/** What a team start asks before it starts (`cmux_protocol::TeamSkillsQuestion`). */
export interface TeamSkillsQuestion {
  team: string;
  /** The start's repository root, else its folder. */
  project: string;
  skills: SkillAsked[];
  /** Why the team's copy of its skills cannot be read: no add then. */
  problem: string | null;
}
export interface SkillAsked {
  name: string;
  state: "missing" | "differs" | "refused";
  /** For `differs`: each file the project lacks or has otherwise. */
  files: { file: string; missing: boolean; diff: string | null }[];
  /** For `refused`: the link in the way. */
  problem: string | null;
  /** For `missing`: the members' Claude Code loads one by this name anyway. */
  yours: boolean;
}
/** What starting `team` at `place` asks about its skills, or null when
 *  nothing does (a remote start never does). */
export const teamSkillsQuestion = (team: string, paneId: string | null, place: StartPlace | null) =>
  invoke<TeamSkillsQuestion | null>("team_skills_question", { team, paneId, place });

/** What a team tells its members, in estimated tokens, and the least that
 *  costs per turn (`cmux_protocol::TeamWeight`). A lower bound: the
 *  harness's own prompt and tools, CLAUDE.md, MCP tool schemas, the
 *  conversation and all output are not counted. */
export interface TeamWeight {
  team: string;
  seats: SeatWeight[];
  tokens: number;
  /** The priced seats' floors, summed; null when no seat is priced. */
  perTurnFloorUsd: number | null;
  /** The priced seats' start costs, summed; null when no seat is priced. */
  startUsd: number | null;
  /** The limit `startUsd` was judged against (`teamCostWarnUsd`). */
  warnUsd: number;
  /** `startUsd` is over `warnUsd`; never with no price. */
  overBudget: boolean;
  /** Seats whose model has no known price, left out of the floor and the
   *  start cost. */
  unpriced: number;
  /** When the prices were checked, as YYYY-MM-DD. */
  /** The seats grouped by model, heaviest first. */
  byModel: ModelWeight[];
  /** Each part once, every seat told it together, heaviest first. */
  heaviest: PartWeight[];
  pricesChecked: string;
}

/** One member's share of a team's weight. */
export interface SeatWeight {
  name: string;
  role: string;
  harness: Harness;
  /** As the role says it; null for the harness's default. */
  model: string | null;
  effort: string | null;
  layers: LayerWeight[];
  tokens: number;
  /** The model's cache-read price, USD per million tokens, the floor is
   *  worked out at; null with no known price. */
  cacheReadPerMillion: number | null;
  /** Those tokens read from the prompt cache each turn; null with no
   *  known price. */
  perTurnFloorUsd: number | null;
  /** Those tokens written to the prompt cache, by the first turn; null
   *  with no known price. */
  startUsd: number | null;
}

/** The seats of a team that run one model. */
export interface ModelWeight {
  harness: Harness;
  /** As the roles say it; null for the harness's default. */
  model: string | null;
  seats: string[];
  tokens: number;
  /** Null when the model has no known price. */
  startUsd: number | null;
  perTurnFloorUsd: number | null;
}

/** One file's share of a team's tokens, every seat told it together. */
export interface PartWeight {
  kind: PromptLayer["kind"];
  /** The file, or "written by Mirador". */
  source: string;
  /** For a role's prompt, the role. */
  role: string | null;
  /** One copy's tokens; null when the copies differ, as Mirador's do. */
  tokensPerCopy: number | null;
  copies: number;
  tokens: number;
  /** Of the team's tokens, 0 to 1. */
  share: number;
}

export interface LayerWeight {
  kind: PromptLayer["kind"];
  source: string;
  tokens: number;
}

/** The weight of `team`, the one `paneId`'s directory sees. */
export const teamCost = (team: string, paneId: string | null) =>
  invoke<TeamWeight>("team_cost", { team, paneId });

/** The usage pane: at most one, showing each harness's account. */
export interface UsagePaneInfo {
  paneId: string;
}

/** The GPU pane: at most one, showing this computer's GPUs. */
export interface GpuPaneInfo {
  paneId: string;
}

/** The computers pane: at most one, showing the saved computers. */
export interface ComputersPaneInfo {
  paneId: string;
}

/** The shop pane: at most one, showing the shops and their teams. */
export interface ShopPaneInfo {
  paneId: string;
}

/** The settings pane: at most one, showing mirador.json's settings. */
export interface SettingsPaneInfo {
  paneId: string;
  /** The mirador.json it shows. */
  path: string;
}

/** What a setting holds, and so how it can be edited. */
/** One value a choice offers; an unavailable one does nothing here, and
 *  its note says why. */
export interface ChoiceOption {
  value: string | number;
  available: boolean;
  note: string | null;
}

export type SettingKind =
  | { kind: "choice"; options: ChoiceOption[] }
  | { kind: "bool" }
  | { kind: "number"; min: number; max: number }
  /** A number set by dragging, between the words `low` and `high`. */
  | { kind: "slider"; min: number; max: number; step: number; low: string; high: string }
  | { kind: "text" }
  | { kind: "readOnly" };

/** A mirador.json key, and what the file sets it to (`SettingRow`). */
export interface SettingRow {
  key: string;
  /** The key as words ("Font size"). */
  label: string;
  group: string;
  kind: SettingKind;
  /** The value in effect when the file does not set it, for a person. */
  default: string;
  description: string;
  /** Whether the file has the key at all, even as null. */
  set: boolean;
  /** The value in the file as written; null when it sets none (or null). */
  value: unknown;
  /** Whether that value is one the key takes. */
  valid: boolean;
}

/** Shows the settings pane, or opens one beside `paneId` or in a tab. */
export const openSettings = (paneId: string | null, tab: boolean) =>
  invoke<string>("open_settings", { paneId, tab });
/** Every setting `query` matches (all without one), or why mirador.json
 *  cannot be read. */
export const settingsView = (query?: string) =>
  invoke<SettingRow[]>("settings_view", { query: query ?? null });
/** Sets `key` in mirador.json, or removes it with null. */
export const setConfigValue = (key: string, value: unknown) =>
  invoke<void>("set_config_value", { key, value });
/** Sets `key` to what `text` reads as for its kind, or removes it when
 *  `text` is blank; refused with the reason the pane shows. */
export const setConfigText = (key: string, text: string) =>
  invoke<void>("set_config_text", { key, text });
/** Zooms every terminal `steps` whole points, or back to the default with
 *  0 (`fontSize`). Resolves to the new size. */
export const zoomTerminals = (steps: number) => invoke<number>("zoom_terminals", { steps });

/** An agent-editor pane, and the directory whose files it edits. */
export interface AgentEditorPaneInfo {
  paneId: string;
  cwd: string | null;
}

/** What an editor pane shows (`agent_editor::EditorCatalog`). */
export interface EditorCatalog {
  catalog: RoleCatalog;
  /** Where a repository file goes; null outside a repository. */
  repoDir: string | null;
  globalDir: string;
  /** What the role form's pickers offer, per harness a role can start. */
  choices: HarnessChoices[];
}

export type AgentFileKind = "role" | "way" | "team";

/** Models and efforts the launch passes on for a harness; a file's own
 *  value is offered besides, so one not listed still round-trips. */
export interface HarnessChoices {
  harness: Harness;
  models: string[];
  efforts: string[];
  /** Codex's profiles; empty for the other harnesses. */
  profiles: string[];
}

/** The team form's fields (`cmux_protocol::TeamFields`). */
export interface TeamFields {
  description: string | null;
  way: string | null;
  layout: string | null;
  members: AgentTeam["members"];
  /** The body. */
  charter: string | null;
}

/** The role form's fields (`cmux_protocol::RoleFields`). */
export interface RoleFields {
  harness: Harness;
  model: string | null;
  effort: string | null;
  /** Codex's `--profile`; only a Codex role keeps one. */
  profile: string | null;
  way: string | null;
  description: string | null;
  /** `tools.deny`. */
  deny: string[];
  /** The body. */
  prompt: string | null;
}

/** The way page's fields (`cmux_protocol::WayFields`). */
export interface WayFields {
  description: string | null;
  /** The body. */
  prompt: string;
}

export type FileFields =
  | ({ kind: "team" } & TeamFields)
  | ({ kind: "role" } & RoleFields)
  | ({ kind: "way" } & WayFields);

export const openAgentEditor = (paneId: string | null, tab: boolean) =>
  invoke<string>("open_agent_editor", { paneId, tab });
export const agentEditorCatalog = (paneId: string) =>
  invoke<EditorCatalog>("agent_editor_catalog", { paneId });
/** The teams and roles using the role or way `name`, running or not. */
export const agentEditorUsedBy = (paneId: string, kind: CatalogKind, name: string) =>
  invoke<UsedBy[]>("agent_editor_used_by", { paneId, kind, name });
/** What `member` of `team` is told when the team starts, layer by layer,
 *  and the prompt they join into, as the launch joins them. */
export const agentEditorTold = (paneId: string, team: string, member: string) =>
  invoke<{ layers: PromptLayer[]; prompt: string | null }>("agent_editor_told", { paneId, team, member });
export const agentFileRead = (paneId: string, path: string) =>
  invoke<string>("agent_file_read", { paneId, path });
/** Warnings for the text; rejects with why it cannot be saved. */
export const agentFileCheck = (
  kind: AgentFileKind,
  name: string,
  text: string,
) => invoke<string[]>("agent_file_check", { kind, name, text });
export const agentFileTemplate = (kind: AgentFileKind) =>
  invoke<string>("agent_file_template", { kind });
export const agentFileSave = (
  paneId: string,
  kind: AgentFileKind,
  source: RoleSource,
  name: string,
  text: string,
  create: boolean,
) =>
  invoke<EditorCatalog>("agent_file_save", {
    paneId,
    kind,
    source,
    name,
    text,
    create,
  });
/** Saves a form's fields into `name` in `source`'s place, applied to the
 *  file at `from` (a built-in's `builtin:` name saves a new file of yours
 *  or the repository's, with `create`), or to nothing for a new one. */
export const agentFileSaveFields = (
  paneId: string,
  source: RoleSource,
  name: string,
  from: string | null,
  fields: FileFields,
  create: boolean,
) =>
  invoke<EditorCatalog>("agent_file_save_fields", { paneId, source, name, from, fields, create });
/** What `team restart` or `team clear` did for a member: "restarted",
 *  "reopened", "resumed", "cleared" — or not ("busy", "working", …), with
 *  `why` in words. */
export interface Restarted {
  name: string;
  pane: string;
  outcome: string;
  why?: string;
}
/** Starts again the members of `paneId`'s team (`members` by name, all
 *  when empty) whose agent exited or whose pane was closed; a running
 *  member is left alone — unless `resume`, which ends it and starts it
 *  again in its pane, on its conversation, when it is idle or `force`. */
export const teamRestart = (
  members: string[],
  paneId: string | null,
  resume: boolean,
  force: boolean,
) => invoke<Restarted[]>("team_restart", { members, paneId, resume, force });
/** Starts each running member of `paneId`'s team on a new conversation, the
 *  lead last ("cleared"); one waiting on a person is left alone, with
 *  `why`, unless `force`. */
export const teamClear = (paneId: string | null, force: boolean) =>
  invoke<Restarted[]>("team_clear", { paneId, force });
export const agentFileDelete = (paneId: string, path: string) =>
  invoke<EditorCatalog>("agent_file_delete", { paneId, path });

/** What importing a team bundle writes, or wrote
 *  (`cmux_protocol::TeamImportPlan`). */
export interface TeamImportPlan {
  /** The name it installs as. */
  team: string;
  target: RoleSource;
  files: PlannedFile[];
  /** The files of the skills a shop's team brings; none for a bundle. */
  skills: PlannedSkillFile[];
  /** What it uses that ships with Mirador, and so is not written. */
  builtins: { kind: CatalogKind; name: string }[];
  grants: RoleGrant[];
  warnings: string[];
}
export interface PlannedFile {
  kind: CatalogKind;
  name: string;
  path: string;
  /** Nothing there; the same text; a different text, which refuses it. */
  state: "new" | "same" | "conflict";
}
export interface PlannedSkillFile {
  skill: string;
  /** Within the skill's folder: `SKILL.md`, `scripts/fill.py`. */
  file: string;
  path: string;
  state: "new" | "same" | "conflict";
}
/** What an imported role starts and may use, as its file says. */
export interface RoleGrant {
  role: string;
  harness: Harness;
  model: string | null;
  effort: string | null;
  profile: string | null;
  toolsAllow: string[];
  toolsDeny: string[];
  /** false when it turns off Mirador's default `mira` rules. */
  mira: boolean | null;
  mcp: string[] | null;
  plugins: string[] | null;
  skills: string[] | null;
}
/** Exports `team` to a file picked in a save dialog: its path, or null
 *  when cancelled. */
export const agentEditorExportTeam = (paneId: string, team: string) =>
  invoke<string | null>("agent_editor_export_team", { paneId, team });
/** A bundle file picked in an open dialog, checked to be one: its text,
 *  or null when cancelled. */
export const agentEditorPickTeamBundle = (paneId: string) =>
  invoke<string | null>("agent_editor_pick_team_bundle", { paneId });
/** What importing `bundle` (its text) would do; nothing is written. */
export const agentEditorPlanTeamImport = (paneId: string, bundle: string, repo: boolean, rename: string | null) =>
  invoke<TeamImportPlan>("agent_editor_plan_team_import", { paneId, bundle, repo, rename });
/** Imports `bundle`: what it wrote, and why the team cannot start, if it
 *  cannot. */
export const agentEditorImportTeam = (paneId: string, bundle: string, repo: boolean, rename: string | null) =>
  invoke<{ plan: TeamImportPlan; problem: string | null }>("agent_editor_import_team", {
    paneId,
    bundle,
    repo,
    rename,
  });

/** The roles `paneId`'s directory sees: its repository's, then yours.
 *  With `cwd`, the ones that folder sees instead. */
export const agentRoles = (paneId: string | null, cwd: string | null = null) =>
  invoke<RoleCatalog>("agent_roles", { paneId, cwd });
/** A folder picked in the system's dialog, opened at `start`; null when
 *  the person cancels. */
export const pickFolder = (start: string | null) =>
  invoke<string | null>("pick_folder", { start });
/** `harness`: without a role, Claude Code (default) or Codex. */
export const openAgent = (
  role: string | null,
  task: string | null,
  paneId: string | null,
  tab: boolean,
  harness: Harness | null = null,
  place: StartPlace | null = null,
) => invoke<string>("open_agent", { role, task, paneId, tab, harness, place });

/** A place something could run instead of here: a saved computer, by its
 *  name, or the unsaved remote a pane is on, by its host. */
export interface StartWhere {
  label: string;
  host: string;
  dir: string;
}
/** Where a start could run (`StartPlaces`): `here`, the directory on
 *  this computer it runs in unless another is picked; besides, the saved
 *  computers, the one the pane is on first, and the pane's remote when no
 *  saved computer is it. */
export interface StartPlaces {
  here: string | null;
  /** The person's `defaultCwd` folder, offered first here, when it is not `here`. */
  defaultDir: string | null;
  computers: StartWhere[];
  paneRemote: StartWhere | null;
  /** Why no remote can run this start: the places are listed, not picked. */
  unavailable: string | null;
  /** Why mirador.json cannot be read: no computers are listed then. */
  configProblem: string | null;
}
/** Where the person chose that a start runs (`StartPlace`). Never a host:
 *  Rust reads the pane's remote from the pane, a computer from the config.
 *  `dir` is another directory than the place's own. */
export type StartPlace =
  | { kind: "local"; dir?: string | null }
  | { kind: "paneRemote"; dir?: string | null }
  | { kind: "computer"; name: string; dir?: string | null };
/** The directories on the remote `place` stands for that go on from
 *  `typed`, each a whole path ending in `/`; Rust resolves the host from
 *  the place, as a start does. `remote_dirs`. */
export const remoteDirs = (paneId: string | null, place: StartPlace, typed: string) =>
  invoke<string[]>("remote_dirs", { paneId, place, typed });
/** Where a role, a plain harness or a team started from `paneId` could
 *  run besides here; none when it can only run here (Codex, a role a
 *  remote refuses, a role joining its tab's team, Windows).
 *  `start_places`. */
export const startPlaces = (
  paneId: string | null,
  role: string | null,
  harness: Harness | null,
  team: string | null,
) => invoke<StartPlaces>("start_places", { paneId, role, harness, team });
/** Shows a pane alone in its tab; `false` shows the whole tab; absent toggles. */
export const zoomPane = (paneId: string, zoom: boolean | null = null) =>
  invoke<boolean>("zoom_pane", { paneId, zoom });
/** Opens the pane's directory in `externalEditor`; refused for a pane on
 *  a remote computer, or whose directory is not known yet. */
export const openInEditor = (paneId: string) => invoke<void>("open_in_editor", { paneId });
/** A row of a terminal's buffer: its text with trailing blanks trimmed,
 *  whether xterm wrapped the row before onto it, and the blank cells
 *  between its text and the right edge. */
export interface TerminalRow {
  text: string;
  wrapped: boolean;
  gap: number;
}
/** A char of one of the rows sent: `col` counts chars (code points). */
export interface TerminalRowPos {
  row: number;
  col: number;
}
/** A path in a terminal's output that exists on this computer, from
 *  `start` to `last` included, maybe over several rows; `text` is the
 *  word as printed, its rows joined. */
export interface TerminalPathLink {
  start: TerminalRowPos;
  last: TerminalRowPos;
  text: string;
  path: string;
}
/** The paths in `rows` of a terminal pane's output that exist; none for a
 *  pane on a remote computer, refused past 64 rows. `terminal_path_links`. */
export const terminalPathLinks = (paneId: string, rows: TerminalRow[]) =>
  invoke<TerminalPathLink[]>("terminal_path_links", { paneId, rows });
/** Part of a message an agent received through `mira agent send`: chars
 *  (code points) `start..end` of row `row` of the rows sent. */
export interface TerminalMessageSpan {
  row: number;
  start: number;
  end: number;
}
/** The body of a message an earlier pass saw under its header: its rows
 *  whole, as the screen showed them, and whether the screen cut it. */
export interface TerminalSeenBody {
  rows: string[];
  open: boolean;
}
/** The received messages some rows show, and the bodies to remember. */
export interface TerminalMessages {
  spans: TerminalMessageSpan[];
  seen: TerminalSeenBody[];
}
/** The received messages `rows` of a terminal show, given the bodies its
 *  earlier passes saw; refused past 500 rows or 20 bodies.
 *  `terminal_message_rows`. */
export const terminalMessageRows = (rows: string[], seen: TerminalSeenBody[]) =>
  invoke<TerminalMessages>("terminal_message_rows", { rows, seen });
/** Acts on the path a terminal pane printed as `text` (the word as seen,
 *  or a `file://` URI): Rust resolves it again, opens a folder, reveals a
 *  file in Finder/Explorer — never opens it — or, with `markdownClick` on
 *  view, shows a Markdown file in a Markdown pane. `open_terminal_path`. */
export const openTerminalPath = (paneId: string, text: string) =>
  invoke<void>("open_terminal_path", { paneId, text });
/** One entry of the palette's actions, as the menu bar lists it. */
export interface MenuAction {
  id: string;
  title: string;
  group: string;
}
/** Hands the palette's actions to Rust, which builds the macOS menu bar
 *  from them; elsewhere it keeps them and draws nothing. */
export const setMenuActions = (actions: MenuAction[]) =>
  invoke<void>("set_menu_actions", { actions });
/** What `externalEditor` is called in a menu: VS Code for `code`, else
 *  its program. */
export function editorName(command: string | undefined): string {
  const program = command?.trim().split(/\s+/)[0] || "code";
  return program === "code" ? "VS Code" : program;
}
export const markPaneRead = (paneId: string) =>
  invoke<void>("mark_pane_read", { paneId });
/** Types the messages queued for the agent in `paneId` now, past the
 *  person's draft and the agent's turn, never past a question asked of
 *  the person (`mira agent send-queued`). How many there were. */
export const sendQueuedNow = (paneId: string) =>
  invoke<number>("send_queued_now", { paneId });
/** The wall for the tab of `paneId` (the focused pane when null). */
export const toggleAgentWall = (paneId: string | null) =>
  invoke<boolean>("toggle_agent_wall", { paneId });
export const setWallView = (paneId: string | null, view: WallView) =>
  invoke<void>("set_wall_view", { paneId, view });
/** Lays out a side of the wall of `paneId`'s tab; neither turns it on. */
export const setWallMode = (paneId: string | null, mode: WallMode) =>
  invoke<void>("set_wall_mode", { paneId, mode });
export const setTaskLayout = (paneId: string | null, layout: TaskLayout) =>
  invoke<void>("set_task_layout", { paneId, layout });
/** Writes `agentsPerTab` (4, 6 or 9) to mirador.json. */
export const setAgentsPerTab = (n: number) => invoke<void>("set_agents_per_tab", { n });
export const getAgentActivity = (paneId: string) =>
  invoke<AgentActivity>("get_agent_activity", { paneId });
/** Its last `turns` turns, and any begun at or after `sinceMs`. */
export const getAgentTrail = (paneId: string, turns: number | null, sinceMs: number | null) =>
  invoke<AgentTrail>("get_agent_trail", { paneId, turns, sinceMs });
export const getTrailDetail = (paneId: string, actionId: string) =>
  invoke<ActionDetail>("get_trail_detail", { paneId, actionId });
export const accountUsage = () => invoke<AccountUsage[]>("account_usage");
/** This computer's GPUs, from `nvidia-smi` or `ioreg`. */
export const gpuStatus = () => invoke<GpuReport>("gpu_status");
/** The GPUs worth a sidebar line, each with its three biggest processes. */
export const gpuSidebar = () => invoke<Gpu[]>("gpu_sidebar");
/** Shows the GPU pane, or opens one beside `paneId` or in a tab. */
export const openGpu = (paneId: string | null, tab: boolean) =>
  invoke<string>("open_gpu", { paneId, tab });
/** Shows the usage pane, or opens one beside `paneId` or in a tab. */
export const openUsage = (paneId: string | null, tab: boolean) =>
  invoke<string>("open_usage", { paneId, tab });
export const loadGraph = (paneId: string, limit: number | null = null) =>
  invoke<GraphResult>("load_graph", { paneId, limit });
export const graphShowCommit = (paneId: string, sha: string) =>
  invoke<string>("graph_show_commit", { paneId, sha });
export const listWorktrees = (paneId: string) =>
  invoke<Worktree[]>("list_worktrees", { paneId });
export const setDiffWorktree = (paneId: string, worktree: string) =>
  invoke<void>("set_diff_worktree", { paneId, worktree });
/** An SSH pane on `host`: a split of `paneId`, or a tab; its shell starts in
 *  `dir` there when given (a saved computer's), else in the home. */
export const openSsh = (paneId: string | null, tab: boolean, host: string, dir: string | null = null) =>
  invoke<string>("open_ssh", { paneId, tab, host, dir });
export const sshHosts = () => invoke<string[]>("ssh_hosts");

/** A computer agents can work on: an ssh host and the directory there. */
export interface Computer {
  name: string;
  host: string;
  dir: string;
}
/** The computers mirador.json lists, or why it cannot be read. */
export const listComputers = () => invoke<Computer[]>("list_computers");
/** One team of a shop, as its index lists it (`cmux_protocol::ShopTeam`). */
export interface ShopTeam {
  name: string;
  description: string;
  version: string;
  license: string;
  path: string;
  members: { name: string; role: string; harness?: string; model?: string; lead: boolean }[];
  harnesses: string[];
  models: string[];
}
/** A shop's teams at the commit fetched, or why it could not be read. */
export interface BrowsedShop {
  name: string;
  url: string;
  /** It is the official shop: reviewed there, never safe for it. */
  official: boolean;
  commit: string | null;
  teams: ShopTeam[];
  error: string | null;
}
/** A shop team's flow.json (`cmux_protocol::Flow`). */
export interface Flow {
  actors: { id: string; label: string }[];
  edges: { id: string; from: string; to: string; label: string }[];
  phases: { name: string; edges: string[]; loop?: string | null }[];
  subagents: { member: string; description: string }[];
}
/** A flow as a sequence diagram (`cmux_protocol::FlowLayout`): columns
 *  left to right, rows top to bottom, each phase's span of rows. */
export interface FlowLayout {
  columns: { index: number; label: string; sublabel: string | null; lead: boolean; subagents: string[] }[];
  rows: { index: number; from: number; to: number; label: string }[];
  phases: { name: string; first: number; last: number; loop: string | null }[];
}
/** Everything the shop pane shows of one team (`cmux_protocol::ShopTeamDetail`). */
export interface ShopTeamDetail {
  shop: string | null;
  /** The official shop: reviewed there, never safe for it. */
  official: boolean;
  url: string;
  commit: string;
  team: ShopTeam;
  requiredSkills: string[];
  members: ShopMemberDetail[];
  /** The team file's body, told to every member after its role's prompt. */
  charter: string | null;
  /** The ways of working its members are told, each once. */
  ways: ShopWayDetail[];
  /** The skills it ships, each once; a SKILL.md is instructions Claude Code follows. */
  shippedSkills: ShopShippedSkill[];
  cost: TeamWeight | null;
  costProblem: string | null;
  flow: Flow;
  /** The flow laid out as a sequence diagram, in indices. */
  flowLayout: FlowLayout;
  readme: NoteBlock[];
  plan: TeamImportPlan;
}
export interface ShopWayDetail {
  name: string;
  /** Ships with Mirador: the text is this Mirador's own. */
  builtin: boolean;
  /** The members told it, in the team's order. */
  members: string[];
  prompt: string;
}
export interface ShopShippedSkill {
  name: string;
  /** The members whose role lists it, in the team's order. */
  members: string[];
  /** SKILL.md first, then the rest in name order. */
  files: ShopSkillFile[];
}
export interface ShopSkillFile {
  name: string;
  bytes: number;
  /** Null for a file that is not UTF-8, which is never shown. */
  text: string | null;
}
export interface ShopMemberDetail {
  name: string;
  role: string;
  builtin: boolean;
  harness: Harness;
  model: string | null;
  effort: string | null;
  /** What is risky in its role, most telling first; "all of yours" for
   *  servers, plugins or skills it lists none of. */
  risks: string[];
  allow: string[];
  deny: string[];
  /** Only these when set; null is whatever the person has. */
  mcp: string[] | null;
  plugins: string[] | null;
  skills: { name: string; files: string[]; required: boolean }[] | null;
  /** The role's file, in full. */
  prompt: string;
}
/** Shows the shop pane, or opens one beside `paneId` or in a tab. */
export const openShop = (paneId: string | null, tab: boolean) => invoke<string>("open_shop", { paneId, tab });
/** Every shop's teams, each fetched now; a shop that cannot be read says why. */
export const shopBrowse = () => invoke<BrowsedShop[]>("shop_browse");
/** Adds the shop at `url`, as `mira shop add` does: its name. */
export const shopAdd = (url: string) => invoke<string>("shop_add", { url });
/** What the shop pane shows of team `team` of shop `from`. */
export const shopTeamDetail = (from: string, team: string, paneId: string | null) =>
  invoke<ShopTeamDetail>("shop_team_detail", { from, team, paneId });
/** Installs it, as `mira team install --yes` does, at `commit`, the one
 *  read: refused if the shop has moved on since. */
export const shopTeamInstall = (from: string, team: string, commit: string, paneId: string | null) =>
  invoke<{ plan: TeamImportPlan; problem: string | null }>("shop_team_install", { from, team, commit, paneId });
/** Shows the computers pane, or opens one beside `paneId` or in a tab. */
export const openComputers = (paneId: string | null, tab: boolean) =>
  invoke<string>("open_computers", { paneId, tab });
/** Changes the computer `original`; refused as `addComputer` is, or for a taken name. */
export const updateComputer = (original: string, name: string, host: string, dir: string) =>
  invoke<Computer>("update_computer", { original, name, host, dir });
export const removeComputer = (name: string) => invoke<void>("remove_computer", { name });
/** What an agent's start on `host`, in `dir` there, would meet. */
export interface ComputerCheck {
  /** `uname -s` and `-m` there: "Linux x86_64". */
  system: string;
  dirFound: boolean;
  claudeFound: boolean;
  /** Why agents cannot run there, in one line; null when they can. */
  agents: string | null;
}
/** Tests a host and a directory, saved or not; rejects with ssh's message
 *  when it is not reached, or after 30s. */
export const testComputer = (host: string, dir: string) =>
  invoke<ComputerCheck>("test_computer", { host, dir });
/** Adds one; refused for a taken or unsafe name, or an empty host or dir. */
export const addComputer = (name: string, host: string, dir: string) =>
  invoke<Computer>("add_computer", { name, host, dir });
export const setBrowserBounds = (
  paneId: string,
  x: number,
  y: number,
  w: number,
  h: number,
) => invoke<void>("set_browser_bounds", { paneId, x, y, w, h });
/** The page as PNG bytes, raw: for a board card whose page is hidden. */
export const browserScreenshot = (paneId: string) =>
  invoke<ArrayBuffer>("browser_screenshot", { paneId });
export const setBrowserVisible = (paneId: string, visible: boolean) =>
  invoke<void>("set_browser_visible", { paneId, visible });
export const browserNavigate = (paneId: string, url: string) =>
  invoke<void>("browser_navigate", { paneId, url });
export const browserHistory = (
  paneId: string,
  action: "back" | "forward" | "reload",
) => invoke<void>("browser_history", { paneId, action });
export const storeScrollback = (paneId: string, data: string) =>
  invoke<void>("store_scrollback", { paneId, data });
/** A pane's scrollback from the previous session (`SavedScrollback`). */
export interface SavedScrollback {
  /** What the terminal is fed, the size record taken off. */
  data: string;
  /** The size it was saved at; null when the save does not say, or says
   *  one no pane could have had. */
  size: SavedSize | null;
}
/** The size a scrollback was saved at: the terminal's. */
export interface SavedSize {
  cols: number;
  rows: number;
}
export const loadScrollback = (paneId: string) =>
  invoke<SavedScrollback | null>("load_scrollback", { paneId });
export const writePty = (paneId: string, data: string) =>
  invoke<void>("write_pty", { paneId, data });
export const resizePty = (paneId: string, cols: number, rows: number) =>
  invoke<void>("resize_pty", { paneId, cols, rows });
export const ackPty = (paneId: string, bytes: number) =>
  invoke<void>("ack_pty", { paneId, bytes });
export const listNotifications = () =>
  invoke<NotificationDto[]>("list_notifications");
export const markAllNotificationsRead = () =>
  invoke<void>("mark_all_notifications_read");
