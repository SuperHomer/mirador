import { ILink, Terminal } from "@xterm/xterm";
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
  revealTerminalPath,
  terminalPathLinks,
} from "../bindings";
import { toXtermTheme, checkFontAvailable } from "../state/configStore";
import "@xterm/xterm/css/xterm.css";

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
  // A `file:` address (`ls --hyperlink` prints one per name) is revealed
  // in Finder or Explorer as a printed path is, never opened. xterm hands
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
      else if (fileUrlPath(uri)) reveal(paneId, uri);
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

function reveal(paneId: string, text: string) {
  revealTerminalPath(paneId, text).catch((err) => console.warn("could not reveal", text, err));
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
 * resolved again there, so the page never names what gets revealed.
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
    const cellOf: number[] = [];
    const widthOf: number[] = [];
    let end = 0; // the cell after the last non-blank one
    const cell = buffer().getNullCell();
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
              reveal(paneId, text);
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

/** Applies a hot-reloaded config to a live terminal. */
export function applyConfig(term: Terminal, config: ResolvedConfig): void {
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
