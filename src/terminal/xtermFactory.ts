import { ILink, Terminal } from "@xterm/xterm";
import type { IUnicodeVersionProvider } from "@xterm/xterm";
import { WebglAddon } from "@xterm/addon-webgl";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { ClipboardAddon } from "@xterm/addon-clipboard";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ResolvedConfig,
  TerminalPathLink,
  revealTerminalPath,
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

/** How long a line's links are kept: long enough for a mouse moving over
 *  it, short enough that a file created since becomes a link. */
const PATH_LINKS_TTL_MS = 3000;
const PATH_LINKS_CACHE = 100;

/**
 * Links on the paths a line of output names that exist on this computer.
 * Rust finds them (`terminal_path_links`) — what counts as a path, and
 * whether it exists, is decided there and tested — and answers in chars;
 * this maps them to cells, where a wide character before a path takes
 * two. One buffer line at a time: a path wrapped onto the next row is
 * not found.
 *
 * A click sends the word as printed, not the path Rust answered: it is
 * resolved again there, so the page never names what gets revealed.
 */
function pathLinks(term: Terminal, paneId: string) {
  const cache = new Map<string, { at: number; links: Promise<TerminalPathLink[]> }>();
  const linksOf = (line: string) => {
    const hit = cache.get(line);
    if (hit && Date.now() - hit.at < PATH_LINKS_TTL_MS) return hit.links;
    const links = terminalPathLinks(paneId, line).catch(() => []);
    cache.delete(line);
    cache.set(line, { at: Date.now(), links });
    if (cache.size > PATH_LINKS_CACHE) cache.delete(cache.keys().next().value!);
    return links;
  };
  return {
    provideLinks(y: number, callback: (links: ILink[] | undefined) => void) {
      const bufferLine = term.buffer.active.getLine(y - 1);
      const line = bufferLine?.translateToString(true);
      if (!bufferLine || !line?.trim()) return callback(undefined);
      void linksOf(line).then((found) => {
        if (!found.length) return callback(undefined);
        // For each char of the line, the cell (0-based) it starts in and
        // how many it covers, as `translateToString` laid them out.
        const cellOf: number[] = [];
        const widthOf: number[] = [];
        const cell = term.buffer.active.getNullCell();
        for (let x = 0; x < bufferLine.length; x++) {
          bufferLine.getCell(x, cell);
          const width = cell.getWidth();
          if (!width) continue; // the right half of a wide character
          const chars = Array.from(cell.getChars() || " ");
          for (let i = 0; i < chars.length; i++) {
            cellOf.push(x);
            widthOf.push(width);
          }
        }
        const chars = Array.from(line);
        const links: ILink[] = [];
        for (const { start, end, path } of found) {
          if (end > cellOf.length || start >= end) continue;
          const text = chars.slice(start, end).join("");
          links.push({
            // 1-based, the end cell included.
            range: {
              start: { x: cellOf[start] + 1, y },
              end: { x: cellOf[end - 1] + widthOf[end - 1], y },
            },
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
