// Single action registry: feeds both the keymap dispatcher and the command
// palette, so anything bindable is palette-searchable and vice versa.
import {
  newTab,
  closePane,
  closeTab,
  splitPane,
  focusDirection,
  swapPane,
  rotatePanes,
  equalizePanes,
  applyLayout,
  type Direction,
  type Preset,
  setActiveTab,
  openBrowser,
  openDiff,
  checkUpdate,
  openGraph,
  openFileTree,
  openAgent,
  toggleAgentWall,
  setWallView,
  openAgentEditor,
  openSettings,
  openUsage,
  openGpu,
  openComputers,
  openShop,
  openWhatsNew,
  openInEditor,
  zoomPane,
  setView,
  installUpdate,
  quitEndingSessions,
  zoomTerminals,
  sendQueuedNow,
} from "../bindings";
import { useWorkspaceStore, activeTab } from "../state/workspaceStore";
import { useUpdateStore } from "../state/updateStore";
import { reportFailure, useUiStore } from "../state/uiStore";
import { startHere } from "../agents/startHere";
import { clearTeam, resumeTeam } from "../agents/teamRestart";
import { useClaudeStore } from "../state/claudeStore";
import { getTerminal, isLent, paneWithFocus, terminalWithFocus } from "../terminal/registry";
import { arrangeBoard, fitBoard } from "../state/boardStore";
import { opensInTab } from "../state/configStore";
import { pasteFromClipboard } from "../terminal/pasteImage";

/** The palette's groups: what an action is about. */
export type ActionGroup = "agents" | "git" | "pane" | "view" | "app" | "tabs";

export interface ActionDef {
  id: string;
  /** "Area: Verb", as the palette lists it. */
  title: string;
  group: ActionGroup;
  /** What it acts on, shown after the title: "uncommitted changes". */
  hint?: string;
  run: () => void;
}

function focusedPane(): string | undefined {
  const { snapshot } = useWorkspaceStore.getState();
  return activeTab(snapshot)?.focusedPane;
}

/**
 * The pane a pane action — close, split, zoom, show activity — acts on:
 * the tab's focused pane, except on the agent wall. There, clicking into
 * an agent of the active tab's wall or picking one for Focus leaves the
 * tab's focused pane where it was (`mark_pane_read`), so it can be another
 * agent than the one being typed into: the one whose terminal the wall
 * borrowed and that holds the keyboard. (On the board, clicking into a
 * tile of another tab's wall does move it: `focusPane` makes that tab the
 * active one and the tile's agent its focused pane, so the two agree.)
 *
 * Only there. Everywhere else the keyboard says nothing: only terminals
 * take DOM focus, so a diff, graph or browser pane the tab focused leaves
 * the last terminal holding it, and whether a tab switched away from
 * blurs its terminal is up to the engine (WebView2 does). Asked there,
 * the DOM can name a pane that is not the one shown as focused, or one in
 * a tab nobody is looking at.
 */
function actionPane(): string | undefined {
  const tab = activeTab(useWorkspaceStore.getState().snapshot);
  const typed = paneWithFocus();
  const onWall =
    !!tab?.wall &&
    !!typed &&
    isLent(typed) &&
    tab.wallPages.some((page) => page.includes(typed));
  return onWall ? typed : tab?.focusedPane;
}

function activeTabId(): string | undefined {
  return useWorkspaceStore.getState().snapshot?.activeTab;
}

function swapAction(direction: Direction, title: string): ActionDef {
  return {
    id: `swap_${direction}`,
    title: `Pane: Swap ${title}`,
    group: "pane",
    run: () => {
      const pane = actionPane();
      if (pane) void swapPane(pane, direction);
    },
  };
}

function layoutAction(id: string, title: string, preset: Preset): ActionDef {
  return {
    id,
    title: `Layout: ${title}`,
    group: "pane",
    run: () => {
      const tab = activeTabId();
      if (tab) void applyLayout(tab, preset);
    },
  };
}

/** Moves `offset` tabs along the sidebar's order, wrapping around. */
function cycleTab(offset: number) {
  const { snapshot } = useWorkspaceStore.getState();
  if (!snapshot || snapshot.tabs.length < 2) return;
  const tabs = snapshot.tabs;
  const idx = tabs.findIndex((t) => t.id === snapshot.activeTab);
  void setActiveTab(tabs[(idx + offset + tabs.length) % tabs.length].id);
}

export const actions: ActionDef[] = [
  { id: "new_tab", title: "Tab: New", group: "tabs", run: () => void newTab().catch((e) => reportFailure("New tab", e)) },
  {
    id: "close_pane",
    title: "Pane: Close",
    group: "pane",
    run: () => {
      const pane = actionPane();
      if (pane) void closePane(pane);
    },
  },
  {
    id: "close_tab",
    title: "Tab: Close",
    group: "tabs",
    run: () => {
      const { snapshot } = useWorkspaceStore.getState();
      if (snapshot) void closeTab(snapshot.activeTab);
    },
  },
  {
    id: "split_right",
    title: "Pane: Split Right…",
    group: "pane",
    run: () => {
      const pane = actionPane();
      if (pane) void splitPane(pane, "row").catch((e) => reportFailure("Split right", e));
    },
  },
  {
    id: "split_down",
    title: "Pane: Split Down…",
    group: "pane",
    run: () => {
      const pane = actionPane();
      if (pane) void splitPane(pane, "column").catch((e) => reportFailure("Split down", e));
    },
  },
  {
    id: "focus_left",
    title: "Pane: Focus Left",
    group: "pane",
    run: () => void focusDirection("left"),
  },
  {
    id: "focus_right",
    title: "Pane: Focus Right",
    group: "pane",
    run: () => void focusDirection("right"),
  },
  {
    id: "focus_up",
    title: "Pane: Focus Up",
    group: "pane",
    run: () => void focusDirection("up"),
  },
  {
    id: "focus_down",
    title: "Pane: Focus Down",
    group: "pane",
    run: () => void focusDirection("down"),
  },
  swapAction("left", "Left"),
  swapAction("right", "Right"),
  swapAction("up", "Up"),
  swapAction("down", "Down"),
  {
    id: "rotate_forward",
    title: "Pane: Rotate Forward",
    group: "pane",
    run: () => {
      const tab = activeTabId();
      if (tab) void rotatePanes(tab, true);
    },
  },
  {
    id: "rotate_back",
    title: "Pane: Rotate Back",
    group: "pane",
    run: () => {
      const tab = activeTabId();
      if (tab) void rotatePanes(tab, false);
    },
  },
  {
    id: "layout_even",
    title: "Layout: Even Sizes",
    group: "pane",
    run: () => {
      const tab = activeTabId();
      if (tab) void equalizePanes(tab);
    },
  },
  layoutAction("layout_side_by_side", "Side by Side", "side-by-side"),
  layoutAction("layout_stacked", "Stacked", "stacked"),
  layoutAction("layout_grid", "Grid", "grid"),
  layoutAction("layout_main_stack", "Main and Stack", "main-stack"),
  { id: "next_tab", title: "Tab: Next", group: "tabs", run: () => cycleTab(1) },
  { id: "prev_tab", title: "Tab: Previous", group: "tabs", run: () => cycleTab(-1) },
  {
    id: "toggle_sidebar",
    title: "View: Toggle Sidebar",
    group: "view",
    run: () => useWorkspaceStore.getState().toggleSidebar(),
  },
  {
    id: "command_palette",
    title: "App: Command Palette",
    group: "app",
    run: () => useUiStore.getState().togglePalette(),
  },
  {
    id: "notifications",
    title: "Agents: Open Inbox",
    group: "agents",
    run: () => useUiStore.getState().toggleNotifications(),
  },
  // Windows/Linux have no app menu supplying Edit roles, so the terminal
  // conventions (Ctrl+Shift+C/V) are wired here. Plain Ctrl+C must stay
  // with the program in the pane.
  {
    id: "copy",
    title: "Pane: Copy Selection",
    group: "pane",
    run: () => {
      // The terminal with keyboard focus first: in the agent wall that is
      // a tile's, which need not be the workspace's focused pane.
      const pane = focusedPane();
      const term =
        terminalWithFocus() ?? (pane ? getTerminal(pane) : undefined);
      const selection = term?.getSelection();
      if (selection) void navigator.clipboard.writeText(selection);
    },
  },
  {
    id: "paste",
    title: "Pane: Paste",
    group: "pane",
    run: () => {
      // Not into the PTY while the find bar has the keyboard; plain
      // Ctrl+V (Cmd+V) pastes into its field natively.
      if (document.activeElement?.closest(".find-bar")) return;
      const pane = focusedPane();
      const term =
        terminalWithFocus() ?? (pane ? getTerminal(pane) : undefined);
      if (!term) return;
      void pasteFromClipboard(term, paneWithFocus() ?? pane);
    },
  },
  {
    id: "find",
    title: "Pane: Find…",
    group: "pane",
    run: () => {
      // Asked again from the bar's own field, the pane it searches; else
      // the pane actions act on: on the wall the tile's terminal with
      // focus, elsewhere the focused pane, since a Settings or diff pane
      // leaves the last terminal holding DOM focus.
      const ui = useUiStore.getState();
      const fromBar = !!document.activeElement?.closest(".find-bar");
      const pane = (fromBar ? ui.findPane : null) ?? actionPane();
      if (!pane) return;
      if (getTerminal(pane)) {
        ui.openFind(pane);
        return;
      }
      // Settings has a search of its own. Searching the text of the other
      // panes (diff, graph, notes, browser…) is left for later: nothing.
      const { snapshot } = useWorkspaceStore.getState();
      if (snapshot?.settingsPanes.some((s) => s.paneId === pane)) openSettingsSearch("");
    },
  },
  {
    id: "copy_pane_id",
    title: "Pane: Copy ID",
    group: "pane",
    hint: "for mira --pane",
    run: () => {
      const pane = actionPane();
      if (pane) void navigator.clipboard.writeText(pane);
    },
  },
  {
    id: "commit_graph",
    title: "Git: Commit Graph",
    group: "git",
    run: () => {
      const { snapshot } = useWorkspaceStore.getState();
      const pane = activeTab(snapshot)?.focusedPane;
      if (pane) void openGraph(pane, opensInTab("graph"));
    },
  },
  {
    id: "file_tree",
    title: "Pane: Open File Tree",
    group: "pane",
    hint: "the focused pane's repository",
    run: () => {
      const { snapshot } = useWorkspaceStore.getState();
      const pane = activeTab(snapshot)?.focusedPane;
      // A remote pane's directory is not on this computer: say so.
      if (pane) void openFileTree(pane, false).catch((e) => reportFailure("Open file tree", e));
    },
  },
  {
    id: "agent_wall",
    title: "Agents: Show Wall",
    group: "agents",
    hint: "again for the splits",
    // The tab's agents' terminals in one grid in place of its splits,
    // or its splits again.
    run: () => void toggleAgentWall(focusedPane() ?? null),
  },
  {
    id: "task_board",
    title: "Agents: Task Board",
    group: "agents",
    // The cards of the tasks the focused tab's agents were given: its
    // wall, on the Tasks side.
    run: () => void setWallView(focusedPane() ?? null, "tasks"),
  },
  {
    id: "shop",
    title: "Agents: Shop — Browse Shared Teams…",
    group: "agents",
    hint: "the shops' teams, read before you install one",
    run: () => openShopPane(),
  },
  {
    id: "agent_editor",
    title: "Agents: Edit Roles, Ways & Teams",
    group: "agents",
    // The role, way-of-working and team files the focused pane's
    // directory sees, beside it.
    run: () => void openAgentEditor(focusedPane() ?? null, opensInTab("editor")),
  },
  {
    id: "agent_activity",
    title: "Agents: Show Activity",
    group: "agents",
    hint: "the focused agent",
    // The focused agent's task progress and its subagents, in a drawer:
    // the whole of what its status bar sums up.
    run: () => {
      const pane = actionPane();
      const agent = useWorkspaceStore
        .getState()
        .snapshot?.agents.find((a) => a.paneId === pane);
      if (pane && agent?.hasActivity) useUiStore.getState().openActivity(pane);
    },
  },
  {
    id: "send_queued_now",
    title: "Agents: Send Queued Messages Now",
    group: "agents",
    hint: "past the draft and the turn",
    // The messages `mira agent send` holds for the focused agent, typed
    // now: what clicking its "messages waiting" label does.
    run: () => {
      const pane = actionPane();
      const agent = useWorkspaceStore
        .getState()
        .snapshot?.agents.find((a) => a.paneId === pane);
      if (pane && agent && agent.queued > 0)
        void sendQueuedNow(pane).catch((e) => reportFailure("Send queued messages", e));
    },
  },
  {
    id: "toggle_board",
    title: "View: Board",
    group: "view",
    hint: "again for the tabs",
    // Every pane of every tab as a card on one board, or back to tabs.
    run: () => {
      const view = useWorkspaceStore.getState().snapshot?.view;
      void setView(view === "board" ? "tabs" : "board");
    },
  },
  {
    id: "board_fit",
    title: "View: Show Everything",
    group: "view",
    hint: "on the board",
    run: () => {
      if (useWorkspaceStore.getState().snapshot?.view === "board") fitBoard();
    },
  },
  // Zoom: the terminals' text, kept in mirador.json as fontSize. Ctrl +
  // wheel over a terminal does the same (useZoomWheel).
  {
    id: "terminal_zoom_in",
    title: "View: Zoom Terminals In",
    group: "view",
    run: () => void zoomTerminals(1).catch(zoomFailed),
  },
  {
    id: "terminal_zoom_out",
    title: "View: Zoom Terminals Out",
    group: "view",
    run: () => void zoomTerminals(-1).catch(zoomFailed),
  },
  {
    id: "terminal_zoom_reset",
    title: "View: Reset Terminal Zoom",
    group: "view",
    run: () => void zoomTerminals(0).catch(zoomFailed),
  },
  {
    id: "board_arrange",
    title: "View: Arrange Frames",
    group: "view",
    hint: "on the board",
    run: () => {
      if (useWorkspaceStore.getState().snapshot?.view === "board") arrangeBoard();
    },
  },
  {
    id: "open_in_editor",
    title: "Pane: Open in Editor",
    group: "pane",
    hint: "its directory, in externalEditor",
    run: () => {
      const pane = actionPane();
      if (pane) void openInEditor(pane).catch((e) => reportFailure("Open in editor", e));
    },
  },
  {
    id: "toggle_zoom",
    title: "Pane: Toggle Zoom",
    group: "pane",
    // The focused pane alone, filling its tab — or the whole tab again.
    run: () => {
      const pane = actionPane();
      if (pane) void zoomPane(pane);
    },
  },
  {
    id: "new_agent",
    title: "Agents: New Agent",
    group: "agents",
    hint: "Claude Code",
    // Beside the focused pane, in the tab you are working in.
    run: () => {
      const pane = focusedPane() ?? null;
      startHere(pane, { harness: "claude" }, "Start Claude Code", (place) =>
        openAgent(null, null, pane, false, null, place),
      );
    },
  },
  // The active tab's team, whichever of its panes is focused. In a tab
  // with none, the error bar says so.
  {
    id: "restart_team_resume",
    title: "Agents: Restart Team, Keep Conversations",
    group: "agents",
    hint: "on the updated Claude Code",
    run: () => resumeTeam(focusedPane() ?? null),
  },
  {
    id: "restart_team_fresh",
    title: "Agents: Restart Team, Start Fresh",
    group: "agents",
    hint: "new conversations",
    run: () => clearTeam(focusedPane() ?? null),
  },
  {
    id: "setup_claude_integration",
    title: "App: Set Up Claude Code Integration",
    group: "app",
    hint: "and Codex, Pi, OpenCode, Antigravity",
    // Hooks that light up tabs, the skills, and mira on PATH; Codex's,
    // Pi's, OpenCode's and Antigravity's where each is installed. The answer
    // shows at the foot of the sidebar, where the first-launch offer was.
    run: () => void useClaudeStore.getState().run(),
  },
  {
    id: "quit_ending_sessions",
    title: "App: Quit and End All Sessions",
    group: "app",
    // With persistSessions on, Cmd+Q leaves every terminal running for the
    // next launch; this ends them first. Without it, it is a plain quit.
    run: () => void quitEndingSessions(),
  },
  {
    id: "settings",
    title: "App: Settings",
    group: "app",
    // mirador.json's settings: the one pane, wherever it is, or a new one
    // where the editor would open.
    run: () => openSettingsSearch(null),
  },
  {
    id: "settings_search",
    title: "Settings: Search…",
    group: "app",
    hint: "in the Settings pane",
    // The pane with its search field taking the keys.
    run: () => openSettingsSearch(""),
  },
  {
    id: "usage",
    title: "App: Usage",
    group: "app",
    // Each harness's account and what it used: the one pane, wherever it
    // is, or a new one where the editor would open, as Settings does.
    run: () => void openUsage(focusedPane() ?? null, opensInTab("editor")),
  },
  {
    id: "gpu",
    title: "App: GPU",
    group: "app",
    // This computer's GPUs: the one pane, wherever it is, or a new one
    // where the editor would open, as Usage does.
    run: () => void openGpu(focusedPane() ?? null, opensInTab("editor")),
  },
  {
    id: "whats_new",
    title: "App: What's New",
    group: "app",
    // Opens the release notes for the running version — the same pane the
    // app shows itself once after an update, for reading again later.
    run: () => void openWhatsNew(),
  },
  {
    id: "check_for_updates",
    title: "App: Check for Updates…",
    group: "app",
    run: () => {
      // A background check is allowed to find nothing in silence. This one
      // was asked for, so it answers either way — "up to date" is a result,
      // and so is a failure. Without this the command looked broken when it
      // had in fact worked.
      const store = useUpdateStore.getState();
      store.setError(null);
      store.setCheck("checking");
      void checkUpdate()
        .then((u) => {
          store.setUpdate(u);
          store.setCheck(u ? null : "uptodate");
        })
        .catch((e: unknown) => {
          store.setError(String(e));
          store.setCheck("error");
        });
    },
  },
  {
    id: "install_update",
    title: "App: Install Update and Restart",
    group: "app",
    run: () => {
      // Only offered when a check already found something; the banner is the
      // discoverable route and this is the keyboard one.
      if (!useUpdateStore.getState().update) return;
      useUpdateStore.getState().setInstalling(true);
      void installUpdate().catch((e: unknown) =>
        useUpdateStore.getState().setError(String(e)),
      );
    },
  },
  {
    id: "new_diff_pane",
    title: "Git: New Diff Pane",
    group: "git",
    hint: "uncommitted changes",
    run: () => {
      const pane = focusedPane();
      if (pane) void openDiff(pane, opensInTab("diff"), null);
    },
  },
  {
    id: "computers",
    title: "Pane: Computers",
    group: "pane",
    hint: "add, edit and test them",
    run: () => openComputersPane(false),
  },
  {
    id: "add_computer",
    // "Remote" so typing it finds this: the palette matches titles only.
    title: "Pane: Add a Remote Computer",
    group: "pane",
    hint: "an SSH host and a directory there",
    run: () => openComputersPane(true),
  },
  {
    id: "new_browser_pane",
    title: "Pane: New Browser Pane",
    group: "pane",
    run: () => {
      const pane = focusedPane();
      if (pane) void openBrowser(pane, false, "about:blank");
    },
  },
];

/** The shops' teams: the one pane, wherever it is, or a new one where the
 *  editor would open, as Computers does. */
export function openShopPane() {
  void openShop(focusedPane() ?? null, opensInTab("editor")).catch((e) => reportFailure("Browse shared teams", e));
}

/** mirador.json's computers: the one pane, wherever it is, or a new one
 *  where the editor would open, as Settings and Usage do; on a new draft
 *  when `draft`. */
export function openComputersPane(draft: boolean) {
  if (draft) useUiStore.getState().setComputerDraft(true);
  // No pane to take the draft: it must not wait for the next one to open.
  openComputers(focusedPane() ?? null, opensInTab("editor")).catch(() =>
    useUiStore.getState().setComputerDraft(false),
  );
}

/** mirador.json's settings: the one pane, wherever it is, or a new one
 *  where the editor would open, as Usage does; searching for `query` when
 *  there is one, its field focused. */
export function openSettingsSearch(query: string | null) {
  if (query !== null) useUiStore.getState().setSettingsSearch(query);
  // No pane to take the search: it must not wait for the next one to open.
  openSettings(focusedPane() ?? null, opensInTab("editor")).catch((e) => {
    useUiStore.getState().setSettingsSearch(null);
    reportFailure("Settings", e);
  });
}

/** A zoom that could not be written: mirador.json does not parse. */
function zoomFailed(err: unknown) {
  console.warn(`mirador: zoom not saved: ${err}`);
}

export function runAction(id: string): boolean {
  const def = actions.find((a) => a.id === id);
  if (def) {
    def.run();
    return true;
  }
  // tab_1 .. tab_9: tabs only, by the number beside each in the sidebar.
  const tabJump = id.match(/^tab_([1-9])$/);
  if (tabJump) {
    const { snapshot } = useWorkspaceStore.getState();
    const target = snapshot?.tabs[Number(tabJump[1]) - 1];
    if (target) void setActiveTab(target.id);
    return true;
  }
  return false;
}
