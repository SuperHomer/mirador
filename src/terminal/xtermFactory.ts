import { IBuffer, IBufferLine, IDisposable, ILink, IMarker, ITerminalAddon, Terminal } from "@xterm/xterm";
import type { IUnicodeVersionProvider } from "@xterm/xterm";
import { WebglAddon } from "@xterm/addon-webgl";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { ClipboardAddon } from "@xterm/addon-clipboard";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ResolvedConfig,
  TerminalPathLink,
  TerminalRow,
  TerminalRowPos,
  TerminalSeenBody,
  openTerminalPath,
  terminalMessageRows,
  terminalPathLinks,
} from "../bindings";
import { toXtermTheme, checkFontAvailable } from "../state/configStore";
import "@xterm/xterm/css/xterm.css";

/**
 * Unicode 11's character widths, which every terminal here draws with
 * (`createTerminal`). The addon hands its provider to whatever terminal it
 * is activated on, and xterm offers no way to ask a terminal for it.
 */
const unicode11: IUnicodeVersionProvider = (() => {
  let provider: IUnicodeVersionProvider | undefined;
  const capture = { unicode: { register: (p: IUnicodeVersionProvider) => (provider = p) } };
  new Unicode11Addon().activate(capture as unknown as Terminal);
  if (!provider) throw new Error("the Unicode 11 addon registered no widths");
  return provider;
})();

/** The cells `text` takes in a terminal, escape sequences removed first. */
export function cellWidth(text: string): number {
  let width = 0;
  for (const ch of text) width += unicode11.wcwidth(ch.codePointAt(0) ?? 0);
  return width;
}

export function createTerminal(config: ResolvedConfig, paneId: string): Terminal {
  checkFontAvailable(config.fontFamily);
  const term = new Terminal({
    cursorBlink: true,
    allowProposedApi: true,
    scrollback: config.scrollback,
    fontFamily: config.fontFamily,
    fontSize: config.fontSize,
    // Off by default: on non-US Mac layouts Option is the third-level
    // shift that types [ ] { } | \ @ #, and treating it as Meta swallows
    // those characters (they arrive as ESC+digit). Users who want Alt-as-
    // Meta for readline word motions opt in with `macOptionIsMeta`.
    macOptionIsMeta: config.macOptionIsMeta,
    theme: toXtermTheme(config),
  });

  // Character widths as programs count them today: an emoji such as 💀 or
  // ✅ is two cells. xterm's default table is Unicode 6's, where it is
  // one, while Claude Code, ConPTY and every current terminal count two.
  // Text drawn in one go looks right either way, but a program that then
  // moves the cursor to update part of a line lands one cell off for each
  // such character before it: a status line's "83%" updated to 84 showed
  // as "834", the 4 written over the %.
  term.loadAddon(new Unicode11Addon());
  term.unicode.activeVersion = "11";
  // OSC 52: let programs in the terminal read/write the system clipboard.
  term.loadAddon(new ClipboardAddon());
  // Clickable URLs, opened in the system browser (not the webview).
  term.loadAddon(
    new WebLinksAddon((event, uri) => {
      event.preventDefault();
      void openUrl(uri);
    }),
  );
  // Paths the output prints: `ls`'s names, `src/main.rs:42`, `~/notes`.
  term.registerLinkProvider(pathLinks(term, paneId));
  // Messages from other agents, in agentMessageColor.
  const messages = new ReceivedMessages();
  term.loadAddon(messages);
  messages.setColor(config.agentMessageColor);
  receivedMessages.set(term, messages);
  // Hyperlinks a program prints (OSC 8: text with an address behind it,
  // which is how Claude Code prints its links) open the same way. With no
  // handler, xterm's default asked on every click with window.confirm
  // ("This link could potentially be dangerous") and then opened nothing:
  // it opens the address with window.open, and the app has no new-window
  // handler, so wry refuses the window. WKWebView does not even show the
  // confirm. The text need not be the address, so the address shows on
  // hover.
  //
  // Unlike a plain URL, which WebLinksAddon's pattern bounds, the address
  // here is whatever the program sent: quotes, spaces, backslashes, bidi
  // controls, any length. So it is parsed once, and both the opener and
  // the tooltip get the parser's spelling of it, never the raw string:
  // what the tooltip shows is what opens.
  //
  // A `file:` address (`ls --hyperlink` prints one per name) does what a
  // click on a printed path does: never opened by the system. xterm hands
  // the handler a non-http address only with `allowNonHttpProtocols`, so
  // it is on, and every scheme but these three does nothing. The page
  // sends the address as it came: Rust decides whether it is a path on
  // this computer, and what a click does with it.
  term.options.linkHandler = {
    allowNonHttpProtocols: true,
    activate: (event, uri) => {
      event.preventDefault();
      const url = webUrl(uri);
      if (url) void openUrl(url);
      else if (fileUrlPath(uri)) openPath(paneId, uri);
    },
    hover: (_event, uri) => {
      const shown = webUrl(uri) ?? fileUrlPath(uri);
      if (shown && term.element) term.element.title = shown;
    },
    leave: () => {
      term.element?.removeAttribute("title");
    },
  };

  return term;
}

/**
 * `uri` as a click may open it: http or https only, as everywhere in the
 * app. With allowNonHttpProtocols on (for `file:`), xterm hands the
 * handler every scheme, so this is the check that keeps any other from
 * openUrl. Spelled as the URL parser writes it: `href` percent-encodes
 * quotes, spaces, angle brackets and bidi controls, turns backslashes into
 * slashes and an IDN host into punycode. Null for anything else.
 */
function webUrl(uri: string): string | null {
  try {
    const url = new URL(uri);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}

/** The path a `file:` address names, decoded, for its tooltip. */
function fileUrlPath(uri: string): string | null {
  try {
    const url = new URL(uri);
    return url.protocol === "file:" ? decodeURIComponent(url.pathname) : null;
  } catch {
    return null;
  }
}

function openPath(paneId: string, text: string) {
  openTerminalPath(paneId, text).catch((err) => console.warn("could not open", text, err));
}

/** How long a window's links are kept: long enough for a mouse moving
 *  over it, short enough that a file created since becomes a link. */
const PATH_LINKS_TTL_MS = 3000;
const PATH_LINKS_CACHE = 100;
/** The most rows sent for one row's links; Rust refuses more. */
const PATH_LINKS_MAX_ROWS = 64;

/** A buffer row as Rust reads it, with, for each char of its text, the
 *  cell (0-based) it starts in and how many it covers. */
interface WindowRow extends TerminalRow {
  cellOf: number[];
  widthOf: number[];
}

/**
 * Links on the paths the output names that exist on this computer. Rust
 * finds them (`terminal_path_links`) — what counts as a path, and whether
 * it exists, is decided there and tested — and answers in chars of rows;
 * this maps them to cells, where a wide character before a path takes two.
 *
 * It sends the line under the mouse with the one before and after it. A
 * line xterm wrapped is read whole, so a path it cut is one link over its
 * rows. An agent's TUI breaks a long word itself, with a newline: the word
 * at the edge is joined with the next line's first only when the join
 * exists.
 *
 * A click sends the word as printed, not the path Rust answered: it is
 * resolved again there, so the page never names what gets opened.
 */
function pathLinks(term: Terminal, paneId: string) {
  const cache = new Map<string, { at: number; links: Promise<TerminalPathLink[]> }>();
  const linksOf = (rows: TerminalRow[]) => {
    const key = JSON.stringify(rows);
    const hit = cache.get(key);
    if (hit && Date.now() - hit.at < PATH_LINKS_TTL_MS) return hit.links;
    const links = terminalPathLinks(paneId, rows).catch(() => []);
    cache.delete(key);
    cache.set(key, { at: Date.now(), links });
    if (cache.size > PATH_LINKS_CACHE) cache.delete(cache.keys().next().value!);
    return links;
  };
  const buffer = () => term.buffer.active;
  // The first and last row of the line xterm wrapped row `i` into.
  const lineStart = (i: number) => {
    while (i > 0 && buffer().getLine(i)?.isWrapped) i--;
    return i;
  };
  const lineEnd = (i: number) => {
    while (buffer().getLine(i + 1)?.isWrapped) i++;
    return i;
  };
  const readRow = (i: number, first: boolean): WindowRow | undefined => {
    const line = buffer().getLine(i);
    if (!line) return undefined;
    const { cellOf, widthOf, end } = cellsOf(term, line);
    return {
      text: line.translateToString(true),
      wrapped: !first && line.isWrapped,
      gap: Math.max(0, term.cols - end),
      cellOf,
      widthOf,
    };
  };
  return {
    provideLinks(y: number, callback: (links: ILink[] | undefined) => void) {
      const row = y - 1;
      if (!buffer().getLine(row)?.translateToString(true).trim()) return callback(undefined);
      // The line under the mouse, and the lines before and after it, so a
      // row can be either half of an agent's broken word.
      const start = lineStart(row);
      const end = lineEnd(row);
      let first = start > 0 ? lineStart(start - 1) : start;
      let last = end + 1 < buffer().length ? lineEnd(end + 1) : end;
      if (last - first + 1 > PATH_LINKS_MAX_ROWS) [first, last] = [start, end];
      if (last - first + 1 > PATH_LINKS_MAX_ROWS) {
        first = Math.max(start, row - PATH_LINKS_MAX_ROWS / 2);
        last = Math.min(end, first + PATH_LINKS_MAX_ROWS - 1);
      }
      const rows: WindowRow[] = [];
      for (let i = first; i <= last; i++) {
        const read = readRow(i, i === first);
        if (!read) break;
        rows.push(read);
      }
      const sent = rows.map(({ text, wrapped, gap }) => ({ text, wrapped, gap }));
      void linksOf(sent).then((found) => {
        // 1-based, the end cell included.
        const cellAt = (p: TerminalRowPos, end: boolean) => {
          const r = rows[p.row];
          if (!r || p.col >= r.cellOf.length) return undefined;
          const x = r.cellOf[p.col] + (end ? r.widthOf[p.col] : 1);
          return { x, y: first + p.row + 1 };
        };
        const links: ILink[] = [];
        for (const { start, last, text, path } of found) {
          if (first + start.row > row || first + last.row < row) continue;
          const from = cellAt(start, false);
          const to = cellAt(last, true);
          if (!from || !to) continue;
          links.push({
            range: { start: from, end: to },
            text,
            decorations: { underline: true, pointerCursor: true },
            activate: (event) => {
              event.preventDefault();
              openPath(paneId, text);
            },
            hover: () => {
              if (term.element) term.element.title = path;
            },
            leave: () => {
              term.element?.removeAttribute("title");
            },
          });
        }
        callback(links.length ? links : undefined);
      });
    },
  };
}

/**
 * For each char (code point) of a buffer line's text, as translateToString
 * gives it, the cell it starts in and how many it covers; and the cell
 * after the last non-blank one. Rust answers in chars, the terminal draws
 * in cells, and a wide character takes two.
 */
function cellsOf(term: Terminal, line: IBufferLine) {
  const cellOf: number[] = [];
  const widthOf: number[] = [];
  let end = 0;
  const cell = term.buffer.active.getNullCell();
  for (let x = 0; x < line.length; x++) {
    line.getCell(x, cell);
    const width = cell.getWidth();
    if (!width) continue; // the right half of a wide character
    const chars = cell.getChars();
    if (chars.trim()) end = x + width;
    for (let n = Array.from(chars || " ").length; n > 0; n--) {
      cellOf.push(x);
      widthOf.push(width);
    }
  }
  return { cellOf, widthOf, end };
}

/** Each terminal's highlighter, for applyConfig to give a new color. */
const receivedMessages = new WeakMap<Terminal, ReceivedMessages>();
/** Rows read above the screen, so a message whose header just scrolled
 *  off still colors the body under it. */
const MESSAGE_ROWS_ABOVE = 30;
/** The most a pass waits after output, a scroll or a resize. */
const MESSAGE_PASS_MS = 100;

type DrawnSpan = { marker: IMarker; x: number; width: number; text: string };

/**
 * Colors the messages agents send each other with `mira agent send` in
 * the pane of the agent that received them, so a person watching can
 * tell a teammate's message from the person's own prompt.
 *
 * It reads the screen rather than remembering what was sent: the agent's
 * TUI re-wraps, indents and truncates a message, so the text sent is not
 * the text shown. Which rows are a message is decided in Rust
 * (`handoff::received`), where it is tested on real screens; this only
 * reads rows, maps the chars Rust answers in to cells, and draws. What
 * it keeps between passes is what the screen showed: the bodies Rust saw
 * under their header (`seen`), sent back with each pass, so a body whose
 * header has scrolled off — as Claude Code's full-screen view does on
 * every scroll, redrawing the alternate screen with no scrollback — is
 * still found. Rust decides what to remember; this only holds it, for the
 * terminal's life, across buffer switches and color changes.
 *
 * A pass runs at most `MESSAGE_PASS_MS` after output, a scroll or a
 * resize — not reset by each write, so a pane streaming output is not
 * starved of passes. It reads the screen and `MESSAGE_ROWS_ABOVE` rows
 * above it, and asks Rust only when a row holds `[message`, which every
 * header starts with, even one the TUI wrapped, or when it remembers a
 * body.
 *
 * Each span keeps its own decoration from one pass to the next, and goes
 * only when xterm disposes its marker (a full repaint, `CSI J`, disposes
 * the markers on the rows it clears), when its row's text changes, or
 * when Rust finds other spans on its row. Rebuilding them all whenever a
 * pass found anything different — which a scroll does, since the rows
 * read move with it — painted frames with no color and made it blink.
 * So a span stays after its row leaves the rows read, or its header
 * scrolls too far above for Rust to recognize it: its text is the same,
 * so it is still that message. An answer that comes after a newer pass
 * began is dropped, and a span is placed only on a row that still reads
 * as it was sent: with full scrollback each new line shifts every row's
 * index while Rust answers.
 *
 * The color is a decoration's foregroundColor, which the WebGL and DOM
 * renderers both draw per cell, on whichever buffer is active, by row
 * alone. So the decorations go the moment the buffer switches, or a
 * message on the normal screen would color the same row of an editor on
 * the alternate one; a pass then reads the buffer now showing.
 */
class ReceivedMessages implements ITerminalAddon {
  private term: Terminal | null = null;
  private color: string | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private pass = 0;
  /** A marker follows its row as the buffer scrolls or trims, so its
   *  line is where the span is now; `text` is that row when placed. */
  private drawn: DrawnSpan[] = [];
  /** The bodies Rust saw on earlier passes, given back to it. */
  private seen: TerminalSeenBody[] = [];
  private subscriptions: IDisposable[] = [];

  activate(term: Terminal) {
    this.term = term;
    const schedule = () => this.schedule();
    this.subscriptions = [
      term.onWriteParsed(schedule),
      term.onScroll(schedule),
      term.onResize(schedule),
      term.buffer.onBufferChange(() => {
        this.clear();
        this.schedule();
      }),
    ];
  }

  /** Null leaves messages as the agent draws them, and does no work. */
  setColor(color: string | null) {
    if (color === this.color) return;
    this.color = color;
    this.clear();
    this.schedule();
  }

  dispose() {
    clearTimeout(this.timer);
    this.pass++;
    this.subscriptions.forEach((s) => s.dispose());
    this.clear();
    this.seen = [];
    this.term = null;
  }

  private schedule() {
    if (!this.color || !this.term || this.timer !== undefined) return;
    this.timer = setTimeout(() => {
      this.timer = undefined;
      void this.run();
    }, MESSAGE_PASS_MS);
  }

  private clear() {
    // A marker's decorations go with it.
    this.drawn.forEach((span) => span.marker.dispose());
    this.drawn = [];
  }

  /** Drops the spans xterm disposed, and those whose row was rewritten. */
  private prune(buffer: IBuffer) {
    this.drawn = this.drawn.filter((span) => {
      const keep =
        !span.marker.isDisposed &&
        buffer.getLine(span.marker.line)?.translateToString(true) === span.text;
      if (!keep) span.marker.dispose();
      return keep;
    });
  }

  private async run() {
    const pass = ++this.pass;
    const term = this.term;
    if (!term || !this.color) return;
    const buffer = term.buffer.active;
    const first = Math.max(0, buffer.viewportY - MESSAGE_ROWS_ABOVE);
    const last = Math.min(buffer.length - 1, buffer.viewportY + term.rows - 1);
    const rows: string[] = [];
    for (let i = first; i <= last; i++) rows.push(buffer.getLine(i)?.translateToString(true) ?? "");
    if (!this.seen.length && !rows.some((row) => row.includes("[message"))) return this.prune(buffer);
    let spans, seen;
    try {
      ({ spans, seen } = await terminalMessageRows(rows, this.seen));
    } catch (err) {
      console.warn("mirador: could not find received messages", err);
      // Resent as it is, a memory refused once would be refused on every
      // pass and nothing colored again; without it the next header starts over.
      this.seen = [];
      return;
    }
    const color = this.color;
    if (pass !== this.pass || this.term !== term || !color || term.buffer.active !== buffer) return;
    this.seen = seen;
    let moved = false;
    const placed = spans.flatMap(({ row, start, end }) => {
      const line = buffer.getLine(first + row);
      // Scrolled or rewritten since it was read: the next pass places it.
      if (!line || line.translateToString(true) !== rows[row]) {
        moved = true;
        return [];
      }
      if (end <= start) return [];
      const { cellOf, widthOf } = cellsOf(term, line);
      const x = cellOf[start];
      return [{ y: first + row, x, width: cellOf[end - 1] + widthOf[end - 1] - x, text: rows[row] }];
    });
    if (moved) this.schedule();
    this.prune(buffer);
    const same = (a: { y: number; x: number; width: number }, b: DrawnSpan) =>
      a.y === b.marker.line && a.x === b.x && a.width === b.width;
    const answered = new Set(placed.map(({ y }) => y));
    this.drawn = this.drawn.filter((span) => {
      const keep = !answered.has(span.marker.line) || placed.some((p) => same(p, span));
      if (!keep) span.marker.dispose();
      return keep;
    });
    const cursor = buffer.baseY + buffer.cursorY;
    for (const span of placed) {
      if (this.drawn.some((d) => same(span, d))) continue;
      const marker = term.registerMarker(span.y - cursor);
      if (!marker) continue;
      this.drawn.push({ marker, x: span.x, width: span.width, text: span.text });
      term.registerDecoration({ marker, x: span.x, width: span.width, foregroundColor: color });
    }
  }
}

/** Applies a hot-reloaded config to a live terminal. */
export function applyConfig(term: Terminal, config: ResolvedConfig): void {
  receivedMessages.get(term)?.setColor(config.agentMessageColor);
  checkFontAvailable(config.fontFamily);
  term.options.theme = toXtermTheme(config);
  term.options.fontFamily = config.fontFamily;
  term.options.fontSize = config.fontSize;
  term.options.scrollback = config.scrollback;
  term.options.macOptionIsMeta = config.macOptionIsMeta;
}

/**
 * Prefer the WebGL renderer; fall back to xterm's DOM renderer when the
 * context can't be created (WebKitGTK blacklists) or is lost at runtime.
 * Returns the addon so the caller can release the context, or null when
 * the DOM renderer is in use; `onLost` fires if the context is lost later.
 */
export function attachRenderer(
  term: Terminal,
  onLost?: () => void,
): WebglAddon | null {
  try {
    const webgl = new WebglAddon();
    webgl.onContextLoss(() => {
      console.warn("WebGL context lost; falling back to DOM renderer");
      webgl.dispose();
      onLost?.();
    });
    term.loadAddon(webgl);
    return webgl;
  } catch (err) {
    console.warn("WebGL renderer unavailable; using DOM renderer", err);
    return null;
  }
}
