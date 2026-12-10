// Live Terminal instances by pane id, for automation round-trips
// (read-screen), scrollback persistence, and the agent wall, which borrows
// a pane's terminal to draw it somewhere else.
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SerializeAddon } from "@xterm/addon-serialize";
import { SearchAddon } from "@xterm/addon-search";
import { storeScrollback } from "../bindings";

interface Entry {
  term: Terminal;
  serialize: SerializeAddon;
  fit: FitAddon;
  search: SearchAddon;
  /** The pane's own container, where the terminal lives when not lent. */
  home: HTMLElement;
  /** The element the terminal is lent to, if it is. */
  borrower: HTMLElement | null;
  /** Lent with `fit: false`: the borrower keeps it at the size it has. */
  keepsSize: boolean;
  /** The pane's own container is on screen (`setPaneShown`): only then is
   *  a terminal given back sized to it. */
  shown: boolean;
  /** Output arrived since the last save. */
  dirty: boolean;
}

const terminals = new Map<string, Entry>();
const listeners = new Map<string, Set<() => void>>();

function changed(paneId: string) {
  listeners.get(paneId)?.forEach((fn) => fn());
}

/**
 * Calls `fn` whenever the pane's terminal is registered, unregistered,
 * lent or returned. Returns the unsubscribe.
 */
export function watchTerminal(paneId: string, fn: () => void): () => void {
  let set = listeners.get(paneId);
  if (!set) listeners.set(paneId, (set = new Set()));
  set.add(fn);
  return () => {
    set.delete(fn);
    if (set.size === 0) listeners.delete(paneId);
  };
}

export function registerTerminal(
  paneId: string,
  term: Terminal,
  serialize: SerializeAddon,
  fit: FitAddon,
  search: SearchAddon,
  home: HTMLElement,
  shown: boolean,
) {
  const entry: Entry = {
    term,
    serialize,
    fit,
    search,
    home,
    borrower: null,
    keepsSize: false,
    shown,
    dirty: false,
  };
  term.onWriteParsed(() => {
    entry.dirty = true;
  });
  terminals.set(paneId, entry);
  changed(paneId);
}

export function unregisterTerminal(paneId: string, term: Terminal) {
  if (terminals.get(paneId)?.term === term) {
    terminals.delete(paneId);
    changed(paneId);
  }
}

export function getTerminal(paneId: string): Terminal | undefined {
  return terminals.get(paneId)?.term;
}

export function getSearch(paneId: string): SearchAddon | undefined {
  return terminals.get(paneId)?.search;
}

/**
 * Where the pane's terminal is drawn right now: a wall tile that borrowed
 * it, else its own pane. `watchTerminal` fires when that changes.
 */
export function terminalHost(paneId: string): HTMLElement | undefined {
  const entry = terminals.get(paneId);
  return entry ? (entry.borrower ?? entry.home) : undefined;
}

export function isLent(paneId: string): boolean {
  return !!terminals.get(paneId)?.borrower;
}

export function isLentTo(paneId: string, host: HTMLElement): boolean {
  return terminals.get(paneId)?.borrower === host;
}

/**
 * Moves the pane's live terminal into `host` — the same xterm, buffer and
 * PTY, not a copy — and sizes it (and so the PTY) to fit there. Returns
 * the function that gives it back, or null when there is no terminal to
 * lend or it is already lent elsewhere.
 *
 * Lending works because the wall is drawn over its tab's splits: a
 * terminal drawn in the wall is never also wanted in its own pane, and the
 * PTY has one size, which belongs to whichever place is showing it.
 *
 * A lent terminal stays lent while the wall's tab is hidden, until the
 * wall goes and its pane shows and takes it back (`reclaimTerminal`).
 * Every move resizes the PTY, and Claude Code redraws on each resize; a
 * narrowing one leaves rewrapped fragments and reprinted banners behind.
 * Returning every agent whenever the wall hid resized all of them twice
 * per visit, which is what made tiles fill with debris.
 *
 * `fit: false` lends it at the size it has: a wall's mini tile scales the
 * terminal down to fit instead. Focus moves between agents often, and
 * resizing the PTY each time would reflow the agent's screen into a
 * thumbnail's few columns and back. Giving it back fits it to its own pane
 * only while that pane is on screen. Under the wall it is not: fitting
 * there sized the PTY to a split nobody saw, so an agent shown large and
 * then moved to the rail came back at its pane's width, three columns for
 * a much-split pane, and redrew once more for nothing. Its pane fits it
 * when it shows (`setPaneShown`).
 */
export function lendTerminal(
  paneId: string,
  host: HTMLElement,
  { fit = true }: { fit?: boolean } = {},
): (() => void) | null {
  const entry = terminals.get(paneId);
  const element = entry?.term.element;
  if (!entry || !element || entry.borrower) return null;
  entry.borrower = host;
  entry.keepsSize = !fit;
  host.appendChild(element);
  if (fit) entry.fit.fit();
  changed(paneId);
  return () => {
    // The pane may have closed, or remounted with a new terminal, since.
    if (terminals.get(paneId) !== entry || entry.borrower !== host) return;
    entry.borrower = null;
    entry.keepsSize = false;
    const el = entry.term.element;
    if (el) entry.home.appendChild(el);
    if (entry.shown) entry.fit.fit();
    changed(paneId);
  };
}

/**
 * Whether the pane's own container is on screen — not under its tab's
 * wall, not behind a zoomed pane, its tab active. Shown again with its
 * terminal at home, the terminal is fitted to it now: a give-back while it
 * was hidden left it at the size it had elsewhere, and a hidden pane is
 * moved off screen by a transform, so no resize will come to fit it.
 */
export function setPaneShown(paneId: string, shown: boolean) {
  const entry = terminals.get(paneId);
  if (!entry || entry.shown === shown) return;
  entry.shown = shown;
  if (shown && !entry.borrower) entry.fit.fit();
}

/**
 * Brings a lent terminal back to its own pane: the pane is on screen now.
 * The borrower's release then does nothing; the wall lends it again the
 * next time it is shown.
 */
export function reclaimTerminal(paneId: string) {
  const entry = terminals.get(paneId);
  if (!entry?.borrower) return;
  entry.borrower = null;
  entry.keepsSize = false;
  const el = entry.term.element;
  if (el) entry.home.appendChild(el);
  entry.fit.fit();
  changed(paneId);
}

/**
 * Refits the pane's terminal to wherever it is drawn now, unless it is
 * lent to a tile that keeps its size (`fit: false`): fitted to that tile,
 * it would take the tile's box, which is the terminal itself less its
 * scrollbar, and lose two columns each time.
 */
export function fitTerminal(paneId: string) {
  const entry = terminals.get(paneId);
  if (entry && !entry.keepsSize) entry.fit.fit();
}

/**
 * The terminal holding keyboard focus, wherever it is drawn. In the wall,
 * that need not be the workspace's focused pane, so copy and paste look
 * here first.
 */
export function terminalWithFocus(): Terminal | undefined {
  const active = document.activeElement;
  return active ? terminalAt(active) : undefined;
}

/**
 * The pane whose terminal holds keyboard focus, wherever it is drawn —
 * the pane `terminalWithFocus` belongs to. On the agent wall, pane
 * actions act on it rather than on the tab's focused pane, for the same
 * reason copy and paste look here first; elsewhere they do not ask it
 * (see `actionPane`).
 */
export function paneWithFocus(): string | undefined {
  const active = document.activeElement;
  if (!active) return undefined;
  for (const [pane, { term }] of terminals) {
    if (term.element?.contains(active)) return pane;
  }
  return undefined;
}

/** The terminal drawn where `el` is, wherever that is: its pane or a wall tile. */
export function terminalAt(el: Element): Terminal | undefined {
  for (const { term } of terminals.values()) {
    if (term.element?.contains(el)) return term;
  }
  return undefined;
}

export function registeredPanes(): string[] {
  return [...terminals.keys()];
}

/**
 * Persist the scrollback of every pane that changed since its last save
 * (30s tick + window blur). Serializing 10k lines blocks the renderer, so
 * idle panes — most of them, with many tabs open — are skipped.
 */
export function saveAllScrollbacks(maxLines = 10_000) {
  for (const [paneId, entry] of terminals) {
    if (!entry.dirty) continue;
    try {
      const data = entry.serialize.serialize({ scrollback: maxLines });
      entry.dirty = false;
      if (data) void storeScrollback(paneId, data);
    } catch {
      /* pane mid-teardown */
    }
  }
}

/**
 * The last `lines` lines of content (default: one screenful), as plain
 * text. Content ends at the cursor row or the screen's last non-blank row,
 * whichever is lower. A shell's cursor is on its last line, and the blank
 * rows below are padding; but a full-screen TUI (Pi, OpenCode) parks its
 * cursor in its input box, and draws the rest of the box and a footer
 * below it — rows a read ending at the cursor dropped, so the screen check
 * found no input box and refused every message to it.
 *
 * With it, the cursor as [row, column], the row indexing the lines of
 * `text` — or null when its row is not among them. Whether an agent's
 * input box holds a draft is told by where its cursor is.
 */
export function readScreenText(
  paneId: string,
  lines?: number | null,
): { text: string; cursor: [number, number] | null; afterCursor: string } {
  const term = terminals.get(paneId)?.term;
  if (!term) return { text: "", cursor: null, afterCursor: "" };
  const buf = term.buffer.active;
  const cursorLine = buf.baseY + buf.cursorY;
  let lastLine = cursorLine;
  for (let i = buf.baseY + term.rows - 1; i > lastLine; i--) {
    if (buf.getLine(i)?.translateToString(true).trim()) {
      lastLine = i;
      break;
    }
  }
  const count = lines && lines > 0 ? lines : term.rows;
  let first = Math.max(0, lastLine + 1 - count);
  const out: string[] = [];
  for (let i = first; i <= lastLine; i++) {
    out.push(buf.getLine(i)?.translateToString(true) ?? "");
  }
  // Drop leading/trailing blank lines — agents care about content.
  while (out.length > 0 && out[0] === "") {
    out.shift();
    first++;
  }
  while (out.length > 0 && out[out.length - 1] === "") out.pop();
  const row = cursorLine - first;
  const cursor: [number, number] | null =
    row >= 0 && row < out.length ? [row, buf.cursorX] : null;
  // The cursor's row from the cursor on, dim cells blanked: an agent's
  // placeholder is dim, what the person typed is not (`has_draft`).
  let afterCursor = "";
  const line = cursor ? buf.getLine(cursorLine) : undefined;
  const cell = buf.getNullCell();
  for (let x = buf.cursorX; line && x < line.length; x++) {
    if (!line.getCell(x, cell) || cell.getWidth() === 0) continue;
    afterCursor += cell.isDim() ? " " : cell.getChars() || " ";
  }
  return { text: out.join("\n"), cursor, afterCursor };
}
