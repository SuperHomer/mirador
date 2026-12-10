import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { ISearchDecorationOptions, ISearchOptions } from "@xterm/addon-search";
import type { UiColors } from "../bindings";
import { useConfigStore } from "../state/configStore";
import { useUiStore } from "../state/uiStore";
import { getSearch, getTerminal, terminalHost, watchTerminal } from "./registry";

type Toggles = Pick<ISearchOptions, "caseSensitive" | "wholeWord" | "regex">;

/** From the theme in force at each search, so they follow a theme switch. */
function decorations(ui: UiColors): ISearchDecorationOptions {
  return {
    matchBackground: ui.findMatch,
    matchOverviewRuler: ui.warn,
    activeMatchBackground: ui.findActiveMatch,
    activeMatchBorder: ui.warn,
    activeMatchColorOverviewRuler: ui.warn,
  };
}

/**
 * The find bar over a pane's terminal (`find`). Drawn where that terminal
 * was drawn when find was asked, its own pane or a wall tile that
 * borrowed it, and closed when the terminal moves: following it could put
 * the bar in a scaled rail tile nobody can click, still holding the
 * keyboard. Asked again there, it opens there.
 *
 * Keys typed in it stop here. The bar is a sibling of the terminal's
 * element, not inside it, so they never reach xterm's textarea, and
 * nothing of them reaches the PTY.
 */
export function FindBar() {
  const pane = useUiStore((s) => s.findPane);
  const asked = useUiStore((s) => s.findAsked);
  const closeFind = useUiStore((s) => s.closeFind);
  const [query, setQuery] = useState("");
  const [toggles, setToggles] = useState<Toggles>({});
  const [results, setResults] = useState({ index: -1, count: 0 });
  const [invalid, setInvalid] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  // Where the terminal was when find was asked: read again on each ask,
  // which is what `asked` is here for.
  const host = useMemo(() => (pane ? terminalHost(pane) : undefined), [pane, asked]);

  // Closed when the terminal is lent, given back, or goes.
  useEffect(() => {
    if (!pane || !host) return;
    return watchTerminal(pane, () => {
      if (terminalHost(pane) === host) return;
      getSearch(pane)?.clearDecorations();
      closeFind();
    });
  }, [pane, host, closeFind]);

  // A new pane searches afresh.
  useEffect(() => {
    setQuery("");
    setResults({ index: -1, count: 0 });
    setInvalid(false);
  }, [pane]);

  useEffect(() => {
    const search = pane && host ? getSearch(pane) : undefined;
    if (!search) return;
    const sub = search.onDidChangeResults(({ resultIndex, resultCount }) =>
      setResults({ index: resultIndex, count: resultCount }),
    );
    return () => sub.dispose();
  }, [pane, host]);

  // Each ask focuses the field and selects what it holds, to type over it.
  useEffect(() => {
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [asked]);

  if (!pane || !host) return null;

  const find = (text: string, backwards = false, incremental = false, opts = toggles) => {
    const search = getSearch(pane);
    if (!search) return;
    const ui = useConfigStore.getState().config?.colors.ui;
    setInvalid(false);
    if (!text) {
      search.clearDecorations();
      return;
    }
    const options: ISearchOptions = {
      ...opts,
      incremental: incremental && !backwards,
      // Always: without them onDidChangeResults never fires.
      decorations: ui ? decorations(ui) : undefined,
    };
    try {
      if (backwards) search.findPrevious(text, options);
      else search.findNext(text, options);
    } catch {
      // A regex still being typed, such as "(".
      search.clearDecorations();
      setInvalid(true);
    }
  };

  const toggle = (key: keyof Toggles) => {
    const next = { ...toggles, [key]: !toggles[key] };
    setToggles(next);
    find(query, false, true, next);
  };

  const count = !query
    ? ""
    : invalid || results.count === 0
      ? "No results"
      : results.index < 0
        ? `${results.count}+`
        : `${results.index + 1} of ${results.count}`;

  // A click must leave the keyboard in the field, so Enter still works.
  const keepFocus = (e: React.MouseEvent) => e.preventDefault();

  const close = () => {
    getSearch(pane)?.clearDecorations();
    closeFind();
    getTerminal(pane)?.focus();
  };

  return createPortal(
    <div className="find-bar">
      <input
        ref={inputRef}
        className={`find-input${invalid ? " invalid" : ""}`}
        aria-invalid={invalid}
        placeholder="Find"
        spellCheck={false}
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          find(e.target.value, false, true);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) {
            e.preventDefault();
            e.stopPropagation();
            find(query, e.shiftKey);
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            close();
          }
        }}
      />
      <span className="find-count">{count}</span>
      {(
        [
          ["caseSensitive", "Aa", "Match case"],
          ["wholeWord", "ab", "Match whole word"],
          ["regex", ".*", "Use regular expression"],
        ] as const
      ).map(([key, label, title]) => (
        <button
          key={key}
          className={`find-button find-toggle${key === "wholeWord" ? " whole-word" : ""}`}
          title={title}
          aria-pressed={!!toggles[key]}
          onMouseDown={keepFocus}
          onClick={() => toggle(key)}
        >
          {label}
        </button>
      ))}
      <button className="find-button" title="Previous (Shift+Enter)" onMouseDown={keepFocus} onClick={() => find(query, true)}>
        ↑
      </button>
      <button className="find-button" title="Next (Enter)" onMouseDown={keepFocus} onClick={() => find(query)}>
        ↓
      </button>
      <button className="find-button" title="Close (Esc)" onMouseDown={keepFocus} onClick={close}>
        ✕
      </button>
    </div>,
    host,
  );
}
