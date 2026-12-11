import { useEffect, useReducer, useRef, useState } from "react";
import { AgentInfo, agentLabel, focusPane, markPaneRead, RailPosition, TabSnapshot, WallTool } from "../bindings";
import { useUiStore, WallFilter } from "../state/uiStore";
import { getTerminal } from "../terminal/registry";
import { useAgentActivity } from "./ActivityPanel";
import { AgentStatusBar, ContextMeter, Sheet } from "./AgentStatusBar";
import { StatusMark, restStatus, shellList, statusWords, waitingOn } from "./StatusMark";
import { ShellSheet } from "./ShellSheet";
import { SubagentSheet } from "./SubagentSheet";
import { elapsed } from "./time";
import { AskingLine } from "./AskingLine";
import { useLentTerminal } from "./useLentTerminal";
import { SendNextTask } from "./SendNextTask";
import { ToolMark } from "./ToolMark";
import { ToolView } from "./ToolView";
import { useConfigStore } from "../state/configStore";
import { FOCUS_RAIL_WIDTH, useDragWidth } from "../layout/useDragWidth";

/** How long after the last keystroke into the focused agent Focus may
 *  move to another: never out from under someone typing. */
const TYPING_GRACE_MS = 2000;

/** The least width the agent shown large keeps beside a rail made wide. */
const FOCUS_TILE_MIN = 240;
/** The handle between the tile and the rail, in the column that was the
 *  layout's gap (styles.css, `.focus-layout`). */
const RAIL_HANDLE = 6;

/** The layout's columns for a rail set `width` pixels wide, or undefined
 *  for styles.css's default, about a third. However wide it is set, the
 *  rail gives way in a narrow window, down to its own least width, before
 *  the tile goes below FOCUS_TILE_MIN. */
function railColumns(width: number | null): React.CSSProperties | undefined {
  if (width === null) return undefined;
  const most = `calc(100% - ${FOCUS_TILE_MIN + RAIL_HANDLE}px)`;
  return {
    gridTemplateColumns: `minmax(0, 1fr) ${RAIL_HANDLE}px minmax(${FOCUS_RAIL_WIDTH.min}px, min(${width}px, ${most}))`,
  };
}

/** How wide a drag can make the rail in `layout`: all of it but the tile's
 *  least width and the handle. */
function focusLayoutRoom(layout: HTMLElement): number {
  const style = getComputedStyle(layout);
  const content = layout.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
  return content - FOCUS_TILE_MIN - RAIL_HANDLE;
}

/**
 * What Focus shows large: the pinned agent or tool while it is in the tab,
 * else the most urgent agent (`wallUrgency`) — never a tool unpinned. A pin
 * or an unpin applies at once; a change in urgency waits until nobody has
 * typed into the focused pane for `TYPING_GRACE_MS`.
 */
function useFocused(
  tab: TabSnapshot,
  agents: AgentInfo[],
  tools: WallTool[],
): AgentInfo | WallTool | undefined {
  const pinnedPane = useUiStore((s) => s.pinned[tab.id]);
  const here = (pane: string | null | undefined) =>
    agents.some((a) => a.paneId === pane) || tools.some((t) => t.paneId === pane);
  const pin = here(pinnedPane) ? pinnedPane : null;
  const candidate =
    pin ?? tab.wallUrgency.find((p) => agents.some((a) => a.paneId === p)) ?? agents[0]?.paneId ?? null;
  const [focused, setFocused] = useState(candidate);
  const present = here(focused);
  const typedAt = useRef(0);
  const lastPin = useRef(pin);
  const [tick, recheck] = useReducer((n: number) => n + 1, 0);

  useEffect(() => {
    if (!focused) return;
    const term = getTerminal(focused);
    if (!term) return;
    const typing = term.onData(() => {
      typedAt.current = Date.now();
    });
    return () => typing.dispose();
  }, [focused]);

  useEffect(() => {
    const pinChanged = lastPin.current !== pin;
    lastPin.current = pin;
    if (candidate === focused) return;
    if (pinChanged || !present) {
      setFocused(candidate);
      return;
    }
    const wait = typedAt.current + TYPING_GRACE_MS - Date.now();
    if (wait <= 0) {
      setFocused(candidate);
      return;
    }
    const timer = window.setTimeout(recheck, wait);
    return () => window.clearTimeout(timer);
  }, [candidate, focused, pin, present, tick]);

  return agents.find((a) => a.paneId === focused) ?? tools.find((t) => t.paneId === focused);
}

/** What Focus says where it has nothing to show large, by where the rest
 *  of the wall is to pick from. */
const NOTHING_LARGE: Record<RailPosition, string> = {
  right: "Pick a tool on the right to show it here.",
  top: "Pick a tool above to show it here.",
  bottom: "Pick a tool below to show it here.",
};

/**
 * Focus (18a): one agent large, with its terminal live and full size, and
 * the others where `focusRailPosition` puts them. On the right (the
 * default) they go down a rail by status — those that need you, then
 * those at work, as live thumbnails, then the idle as one line each, then
 * the tools as live thumbnails too. Top, they are tabs in the large one's
 * header, beside its name; bottom, a row of tabs under it, centered
 * (`FocusRibbon`). The chip filter narrows the rail and the tabs, never
 * what is shown large.
 */
export function FocusLayout({
  tab,
  agents,
  tools,
  filter,
  unread,
  visible,
  current,
  keyboard,
  sendable,
  now,
}: {
  tab: TabSnapshot;
  agents: AgentInfo[];
  tools: WallTool[];
  filter: WallFilter;
  unread: string[];
  visible: boolean;
  current: boolean;
  /** The wall is on screen in the active tab: the keyboard is its. */
  keyboard: boolean;
  /** The agents with a next task to be sent. */
  sendable: Set<string>;
  now: number;
}) {
  const focused = useFocused(tab, agents, tools);
  const pin = (pane: string) => useUiStore.getState().pinAgent(tab.id, pane);
  const layoutRef = useRef<HTMLDivElement>(null);
  const railRef = useRef<HTMLDivElement>(null);
  const rail = useDragWidth(
    "focusRailWidth",
    useConfigStore((s) => s.config?.focusRailWidth ?? null),
    FOCUS_RAIL_WIDTH,
    "left",
  );
  const position = useConfigStore((s) => s.config?.focusRailPosition ?? "right");

  // The keyboard goes to the agent shown large as the wall comes on screen,
  // and follows it when it changes — after a pin, or while it was in the
  // agent that was large, now a thumbnail that takes no input. The tile's
  // own effect has lent its terminal by now.
  const focusedPane = focused?.paneId;
  const shownBefore = useRef<string | undefined>(undefined);
  // Read while rendering, before the commit moves the terminals: moving a
  // focused element out of the page blurs it, so by the effect the agent
  // that was large has lost the keyboard either way.
  const held = useRef(false);
  if (shownBefore.current !== focusedPane) {
    const before = shownBefore.current ? getTerminal(shownBefore.current)?.element : undefined;
    held.current = !!before?.contains(document.activeElement);
  }
  useEffect(() => {
    const before = shownBefore.current;
    shownBefore.current = focusedPane;
    if (!keyboard || !focusedPane) return;
    const layout = layoutRef.current;
    const pinned = useUiStore.getState().pinned[tab.id] === focusedPane;
    if (before && before !== focusedPane && !held.current && !pinned) return;
    const term = getTerminal(focusedPane);
    if (term?.element && layout?.contains(term.element)) term.focus();
  }, [keyboard, focusedPane]);

  const others = agents.filter(
    (a) => a.paneId !== focusedPane && (filter === "all" || restStatus(a.status) === filter),
  );
  const asking = others.filter((a) => a.status === "needsYou");
  // Agents with no known status are with the working: there is no telling.
  const working = others.filter((a) => a.status === "working" || !a.status);
  const idle = others.filter((a) => restStatus(a.status) === "idle");
  const otherTools = tools.filter(
    (t) => t.paneId !== focusedPane && (filter === "all" || filter === "tools"),
  );
  const waiting = tab.wallUrgency
    .filter((p) => p !== focusedPane)
    .map((p) => agents.find((a) => a.paneId === p))
    .filter((a): a is AgentInfo => a?.status === "needsYou");

  const ribbon = (placement: RibbonPlacement) => (
    <FocusRibbon
      agents={agents}
      tools={tools}
      filter={filter}
      focusedPane={focusedPane}
      visible={visible}
      now={now}
      onPick={pin}
      placement={placement}
    />
  );
  // Top: the others as tabs in the large one's own header, beside its name.
  const headTabs = position === "top" ? ribbon("head") : undefined;
  const large =
    focused && "kind" in focused ? (
      <FocusedToolTile
        key={focused.paneId}
        tool={focused}
        focused={current && tab.focusedPane === focused.paneId}
        unread={unread.includes(focused.paneId)}
        visible={visible}
        current={current}
        headTabs={headTabs}
      />
    ) : focused ? (
      <FocusedTile
        key={focused.paneId}
        agent={focused}
        waiting={waiting}
        onPin={pin}
        unread={unread.includes(focused.paneId)}
        visible={visible}
        current={current}
        canSend={sendable.has(focused.paneId)}
        now={now}
        headTabs={headTabs}
      />
    ) : (
      <div className="focus-none">{NOTHING_LARGE[position]}</div>
    );

  // Tabs, not thumbnails: the others' terminals stay in their own panes,
  // and there is no width to drag. With nothing large there is no header
  // to hold the top's tabs, so they get a row of their own.
  if (position !== "right") {
    return (
      <div className={`focus-layout stacked ${position}`} ref={layoutRef}>
        {position === "top" && !focused && ribbon("row")}
        {large}
        {position === "bottom" && ribbon("bottom")}
      </div>
    );
  }

  return (
    <div className="focus-layout" ref={layoutRef} style={railColumns(rail.width)}>
      {large}
      <div
        className={`width-handle${rail.dragging ? " dragging" : ""}`}
        title="Drag to resize · double-click for the default width"
        onPointerDown={(e) => {
          const layout = layoutRef.current;
          const shown = railRef.current;
          if (!layout || !shown) return;
          rail.onPointerDown(e, shown.getBoundingClientRect().width, focusLayoutRoom(layout));
        }}
        onDoubleClick={rail.onDoubleClick}
      />
      <div className="focus-rail" ref={railRef}>
        {others.length === 0 && otherTools.length === 0 && (
          <div className="rail-empty">
            {agents.length + tools.length > 1 ? "Nothing else matches this filter." : "Nothing else in this tab."}
          </div>
        )}
        {asking.length > 0 && (
          <section className="rail-section needs-you">
            <div className="rail-label">Needs you · {asking.length}</div>
            {asking.map((a) => (
              <MiniTile key={a.paneId} agent={a} visible={visible} now={now} onPick={pin} />
            ))}
          </section>
        )}
        {working.length > 0 && (
          <section className="rail-section working">
            <div className="rail-label">Working · {working.length}</div>
            <div className={`rail-grid${working.length >= 2 ? " two" : ""}`}>
              {working.map((a) => (
                <MiniTile key={a.paneId} agent={a} visible={visible} now={now} onPick={pin} />
              ))}
            </div>
          </section>
        )}
        {idle.length > 0 && (
          <section className="rail-section">
            <div className="rail-label">Idle · {idle.length}</div>
            {idle.map((a) => (
              <IdleLine
                key={a.paneId}
                agent={a}
                visible={visible}
                canSend={sendable.has(a.paneId)}
                now={now}
                onPick={pin}
              />
            ))}
          </section>
        )}
        {otherTools.length > 0 && (
          <section className="rail-section tools">
            <div className="rail-label">Tools · {otherTools.length}</div>
            <div className={`rail-grid${otherTools.length >= 2 ? " two" : ""}`}>
              {otherTools.map((t) =>
                t.kind === "terminal" ? (
                  <MiniToolTile key={t.paneId} tool={t} visible={visible} onPick={pin} />
                ) : (
                  <ToolLine key={t.paneId} tool={t} onPick={pin} />
                ),
              )}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

/** The agent shown large: its live terminal at full size, what it is on,
 *  and its status bar. */
function FocusedTile({
  agent,
  waiting,
  onPin,
  unread,
  visible,
  current,
  canSend,
  now,
  headTabs,
}: {
  agent: AgentInfo;
  /** It has a next task to be sent. */
  canSend: boolean;
  /** The others as tabs beside its name (focusRailPosition top). */
  headTabs?: React.ReactNode;
  /** The others that need you, most urgent first. */
  waiting: AgentInfo[];
  onPin: (pane: string) => void;
  unread: boolean;
  visible: boolean;
  current: boolean;
  now: number;
}) {
  const pane = agent.paneId;
  const { hostRef, shown } = useLentTerminal(pane, visible, { fit: true });
  const [sheet, setSheet] = useState<Sheet>(null);
  const { activity } = useAgentActivity(pane, visible && agent.hasActivity);
  const status = agent.status;
  // What each shell runs: the status beside it already says how many.
  const shells = agent.background.map((b) => b.summary).join("; ");
  const task = agent.topic ?? activity?.session.tasks?.current ?? null;
  return (
    <div className={`focus-tile${status ? ` ${status}` : ""}`}>
      <div className="focus-head">
        <div className="focus-line">
          <StatusMark status={status} background={agent.background} />
          <span className="focus-name">{agentLabel(agent)}</span>
          {status && (
            <span className={`focus-status ${status}`}>
              {statusWords(agent, now)}
            </span>
          )}
          {headTabs}
          {task && <span className="focus-task">{task}</span>}
          {waiting.length > 0 && (
            <button
              className="focus-waiting"
              title="Show the next agent that needs you"
              onClick={() => onPin(waiting[0].paneId)}
            >
              {waiting.length} more waiting: {agentLabel(waiting[0])} ›
            </button>
          )}
        </div>
        {status === "needsYou" && <AskingLine agent={agent} className="focus-message" />}
        {restStatus(status) === "idle" && (agent.sinceMs || canSend || shells) && (
          <div className="focus-note">
            <span className="line-text" title={shells ? shellList(agent.background, now) : undefined}>
              {shells ? `Running: ${shells}.` : "Idle."}
              {agent.sinceMs ? ` Its last turn ended ${elapsed(agent.sinceMs, now)} ago.` : ""}
            </span>
            {canSend && <SendNextTask pane={agent.paneId} label="Send next task…" />}
          </div>
        )}
      </div>
      <div className="focus-body">
        <div
          className="focus-term"
          data-pane={pane}
          onMouseDown={() => {
            if (unread) void markPaneRead(pane);
            // On the board, a wall in another tab's frame: its tab becomes
            // the active one, so the keyboard stays in the tile pressed.
            if (!current) void focusPane(pane);
          }}
        >
          {/* The terminal's element is appended here by `lendTerminal`, so
              React must own nothing inside it. */}
          <div className="focus-term-host" ref={hostRef} />
          {!shown && <span className="wall-term-missing">shown elsewhere</span>}
        </div>
        {sheet === "subagents" && <SubagentSheet activity={activity} now={now} onClose={() => setSheet(null)} />}
        {sheet === "shells" && agent.background.length > 0 && (
          <ShellSheet background={agent.background} now={now} onClose={() => setSheet(null)} />
        )}
      </div>
      <AgentStatusBar
        agent={agent}
        activity={activity}
        now={now}
        sheet={sheet}
        onToggleSheet={(kind) => setSheet((s) => (s === kind ? null : kind))}
      />
    </div>
  );
}

/** A tool shown large: its live terminal at full size, or the diff or
 *  graph pane itself, under what it is — none of an agent's status,
 *  asking line or next task. */
function FocusedToolTile({
  tool,
  focused,
  unread,
  visible,
  current,
  headTabs,
}: {
  tool: WallTool;
  /** Its pane is the one the keyboard goes to. */
  focused: boolean;
  unread: boolean;
  visible: boolean;
  current: boolean;
  /** The others as tabs beside its name (focusRailPosition top). */
  headTabs?: React.ReactNode;
}) {
  const pane = tool.paneId;
  const terminal = tool.kind === "terminal";
  const { hostRef, shown } = useLentTerminal(pane, visible && terminal, { fit: true });
  return (
    <div className="focus-tile tool">
      <div className="focus-head">
        <div className="focus-line">
          <span className="tool-mark">
            <ToolMark kind={tool.kind} />
          </span>
          <span className="focus-name">{tool.title}</span>
          {headTabs}
        </div>
      </div>
      <div className="focus-body">
        <div
          className="focus-term"
          data-pane={pane}
          onMouseDown={() => {
            if (unread) void markPaneRead(pane);
            if (!current) void focusPane(pane);
          }}
        >
          {terminal ? (
            <>
              {/* The terminal's element is appended here by `lendTerminal`,
                  so React must own nothing inside it. */}
              <div className="focus-term-host" ref={hostRef} />
              {!shown && <span className="wall-term-missing">shown elsewhere</span>}
            </>
          ) : (
            <ToolView tool={tool} focused={focused} visible={visible} />
          )}
        </div>
      </div>
    </div>
  );
}

/**
 * A diff or graph on the rail, in one line, as an idle agent is: scaled
 * down to a thumbnail it would be unreadable, and each one drawn is
 * another git diff or log. Clicking it pins it large.
 */
function ToolLine({ tool, onPick }: { tool: WallTool; onPick: (pane: string) => void }) {
  return (
    <div className="idle-line" title={`Show ${tool.title} large`} onClick={() => onPick(tool.paneId)}>
      <span className="tool-mark">
        <ToolMark kind={tool.kind} />
      </span>
      <span className="idle-name">{tool.title}</span>
    </div>
  );
}

/** A tool on the rail: its live terminal drawn smaller, as an agent's is,
 *  under what it is. Clicking it pins it large. */
function MiniToolTile({
  tool,
  visible,
  onPick,
}: {
  tool: WallTool;
  visible: boolean;
  onPick: (pane: string) => void;
}) {
  const pane = tool.paneId;
  const { hostRef, shown } = useLentTerminal(pane, visible, { fit: false });
  const fit = useMiniFit(hostRef);
  return (
    <div
      className="mini-tile tool"
      title={`Show ${tool.title} large`}
      onClick={() => onPick(pane)}
      style={fit.style}
    >
      <div className="mini-head">
        <span className="tool-mark">
          <ToolMark kind={tool.kind} />
        </span>
        <span className="mini-name">{tool.title}</span>
      </div>
      <div className="mini-body" ref={fit.bodyRef}>
        <div className="mini-host" ref={hostRef} />
        {!shown && <span className="wall-term-missing">shown elsewhere</span>}
      </div>
    </div>
  );
}

/** An agent on the rail: its live terminal, drawn smaller and cropped to
 *  its latest lines, and what it is on. Clicking it pins it large. */
function MiniTile({
  agent,
  visible,
  now,
  onPick,
}: {
  agent: AgentInfo;
  visible: boolean;
  now: number;
  onPick: (pane: string) => void;
}) {
  const pane = agent.paneId;
  const { hostRef, shown } = useLentTerminal(pane, visible, { fit: false });
  const fit = useMiniFit(hostRef);
  const { activity } = useAgentActivity(pane, visible && agent.hasActivity);
  const task = agent.topic ?? activity?.session?.tasks?.current ?? null;
  const status = agent.status;
  return (
    <div
      className={`mini-tile${status ? ` ${status}` : ""}`}
      title={`Show ${agentLabel(agent)} large`}
      onClick={() => onPick(pane)}
      // The scale and the terminal's height, measured: the values a class
      // cannot hold.
      style={fit.style}
    >
      <div className="mini-head">
        <StatusMark status={status} background={agent.background} small />
        <span className="mini-name">{agentLabel(agent)}</span>
        {status && agent.sinceMs && (
          <span className={`mini-elapsed ${status}`}>{elapsed(agent.sinceMs, now)}</span>
        )}
      </div>
      <div className="mini-body" ref={fit.bodyRef}>
        {/* The tile's own wrapper takes the scale; the terminal's element,
            appended into it by `lendTerminal`, is left untouched. */}
        <div className="mini-host" ref={hostRef} />
        {!shown && <span className="wall-term-missing">shown elsewhere</span>}
      </div>
      <div className="mini-foot">
        <ContextMeter activity={activity} />
        {/* Waiting, what it asks for takes the task's place: the tile's
            110px have no room for another line. */}
        {status === "needsYou" ? (
          <AskingLine agent={agent} className="mini-task" />
        ) : (
          task && <span className="mini-task">{task}</span>
        )}
      </div>
    </div>
  );
}

/** The smallest a rail terminal is drawn, as before; never larger than
 *  its own size. */
const MINI_MIN_SCALE = 0.65;

/**
 * A rail tile's terminal scaled to the tile's width — as large as the
 * width allows, never under MINI_MIN_SCALE nor over 1 — and the tile's
 * body as tall as that scaled terminal, so a wide tile shows it larger
 * and no tile is taller than what it shows. Both are only measured: the
 * terminal, lent into `hostRef`, keeps its size and so does its PTY.
 */
function useMiniFit(hostRef: React.RefObject<HTMLDivElement | null>) {
  const bodyRef = useRef<HTMLDivElement>(null);
  const [fit, setFit] = useState<{ scale: number; height: number } | null>(null);
  useEffect(() => {
    const body = bodyRef.current;
    const host = hostRef.current;
    if (!body || !host) return;
    // The host wraps the lent terminal exactly, and its layout size is
    // the terminal's own: the scale is a transform, which layout ignores.
    const measure = () => {
      const width = host.offsetWidth;
      const height = host.offsetHeight;
      if (width === 0 || height === 0) return;
      const scale = Math.min(1, Math.max(MINI_MIN_SCALE, body.clientWidth / width));
      setFit((f) => (f && f.scale === scale && f.height === height ? f : { scale, height }));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(body);
    observer.observe(host);
    return () => observer.disconnect();
  }, [hostRef]);
  const style = fit
    ? ({ "--mini-scale": fit.scale, "--mini-term-h": `${fit.height}px` } as React.CSSProperties)
    : undefined;
  return { bodyRef, style };
}

/** Where a FocusRibbon sits: in the header of the one shown large, beside
 *  its name (top); in a row of its own when nothing is large (top); or
 *  under the one shown large, centered (bottom). */
type RibbonPlacement = "head" | "row" | "bottom";

/**
 * The wall's agents and tools as tabs (focusRailPosition top or bottom),
 * in the rail's order: those that need you, then at work, then idle, then
 * the tools. A tab is a name and a status, never a thumbnail: the live
 * terminals are the rail's. In the header, the header itself is the one
 * shown large, so only the others have tabs; under it, every one does,
 * the one shown large selected. The chip filter narrows the tabs as it
 * does the rail but never takes the selected one away. Clicking a tab
 * shows it large.
 */
function FocusRibbon({
  agents,
  tools,
  filter,
  focusedPane,
  visible,
  now,
  onPick,
  placement,
}: {
  agents: AgentInfo[];
  tools: WallTool[];
  filter: WallFilter;
  focusedPane: string | undefined;
  visible: boolean;
  now: number;
  onPick: (pane: string) => void;
  placement: RibbonPlacement;
}) {
  const listRef = useRef<HTMLDivElement>(null);
  const withSelected = placement === "bottom";
  const keep = (pane: string, matches: boolean) =>
    pane === focusedPane ? withSelected : matches;
  // Agents with no known status are with the working, as on the rail.
  const group = (a: AgentInfo) => (a.status === "needsYou" ? 0 : restStatus(a.status) === "idle" ? 2 : 1);
  const shownAgents = agents
    .filter((a) => keep(a.paneId, filter === "all" || restStatus(a.status) === filter))
    .sort((a, b) => group(a) - group(b));
  const shownTools = tools.filter((t) => keep(t.paneId, filter === "all" || filter === "tools"));

  // The selected tab stays in view as Focus moves to another, and when a
  // filter chip changes which tabs come before it. The row is scrolled by
  // hand: scrollIntoView would scroll every ancestor too.
  useEffect(() => {
    const list = listRef.current;
    const selected = list?.querySelector<HTMLElement>(".ribbon-tab.selected");
    if (!list || !selected) return;
    const left = selected.offsetLeft;
    const right = left + selected.offsetWidth;
    if (left < list.scrollLeft) list.scrollLeft = left;
    else if (right > list.scrollLeft + list.clientWidth) list.scrollLeft = right - list.clientWidth;
  }, [focusedPane, filter]);

  // Beside the large one's name, no others means no tabs at all.
  if (placement === "head" && shownAgents.length + shownTools.length === 0) return null;
  const tabClass = (pane: string, kind: string | undefined) =>
    `ribbon-tab${kind ? ` ${kind}` : ""}${pane === focusedPane ? " selected" : ""}`;
  return (
    <div
      className={`focus-ribbon ${placement}`}
      role="tablist"
      ref={listRef}
      // A wheel turned over the row scrolls it sideways: it has no other way.
      onWheel={(e) => {
        if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) e.currentTarget.scrollLeft += e.deltaY;
      }}
    >
      {shownAgents.map((a) => (
        <RibbonAgentTab
          key={a.paneId}
          agent={a}
          className={tabClass(a.paneId, a.status ?? undefined)}
          selected={a.paneId === focusedPane}
          visible={visible}
          now={now}
          onPick={onPick}
        />
      ))}
      {shownTools.map((t) => (
        <div
          key={t.paneId}
          role="tab"
          aria-selected={t.paneId === focusedPane}
          className={tabClass(t.paneId, "tool")}
          title={`Show ${t.title} large`}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onPick(t.paneId)}
        >
          <span className="tool-mark">
            <ToolMark kind={t.kind} />
          </span>
          <span className="ribbon-name">{t.title}</span>
        </div>
      ))}
      {shownAgents.length + shownTools.length === 0 && (
        <span className="ribbon-empty">Nothing matches this filter.</span>
      )}
    </div>
  );
}

/** One agent's tab in the ribbon: its own component, for the activity hook. */
function RibbonAgentTab({
  agent,
  className,
  selected,
  visible,
  now,
  onPick,
}: {
  agent: AgentInfo;
  className: string;
  selected: boolean;
  visible: boolean;
  now: number;
  onPick: (pane: string) => void;
}) {
  const { activity } = useAgentActivity(agent.paneId, visible && agent.hasActivity);
  return (
    <div
      role="tab"
      aria-selected={selected}
      className={className}
      title={`Show ${agentLabel(agent)} large`}
      // As the rail's and Focus | Grid: the keyboard stays in the
      // terminal. Clicking the tab already shown changes no
      // focusedPane, so nothing would give it back.
      onMouseDown={(e) => e.preventDefault()}
      onClick={() => onPick(agent.paneId)}
    >
      <StatusMark status={agent.status} background={agent.background} small />
      <span className="ribbon-name">{agentLabel(agent)}</span>
      {agent.status && agent.sinceMs && (
        <span className={`mini-elapsed ${agent.status}`}>{elapsed(agent.sinceMs, now)}</span>
      )}
      <ContextMeter activity={activity} />
    </div>
  );
}

/** An idle agent on the rail, in one line. Clicking it pins it large. */
function IdleLine({
  agent,
  visible,
  canSend,
  now,
  onPick,
}: {
  agent: AgentInfo;
  visible: boolean;
  canSend: boolean;
  now: number;
  onPick: (pane: string) => void;
}) {
  const { activity } = useAgentActivity(agent.paneId, visible && agent.hasActivity);
  const shells = waitingOn(agent.background, true);
  return (
    <div className="idle-line" title={`Show ${agentLabel(agent)} large`} onClick={() => onPick(agent.paneId)}>
      <StatusMark status={agent.status} background={agent.background} small />
      <span className="idle-name">{agentLabel(agent)}</span>
      <span className="idle-task" title={shells ? shellList(agent.background, now) : undefined}>
        {[shells, agent.topic].filter(Boolean).join(" · ")}
      </span>
      {canSend && <SendNextTask pane={agent.paneId} label="Send task" />}
      <ContextMeter activity={activity} />
      {agent.sinceMs && <span className={`idle-elapsed ${agent.status}`}>{elapsed(agent.sinceMs, now)}</span>}
    </div>
  );
}
