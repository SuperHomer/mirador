import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  FileTree,
  FileTreeNode,
  closePane,
  focusPane,
  loadFileTree,
  openTreeFileDiff,
  openTreeFileInEditor,
} from "../bindings";
import { useConfigStore } from "../state/configStore";
import { isMac } from "../keymap/accelerator";
import { reportFailure } from "../state/uiStore";
import { paneIds, useWorkspaceStore } from "../state/workspaceStore";
import { dropFiles, paneAt } from "../terminal/dropFiles";
import { getTerminal, lastFocusedTerminal } from "../terminal/registry";
import { pressDrag } from "../layout/pressDrag";
import { diffTheme } from "../diff/DiffPane";
import { FileIcon } from "./FileIcon";
import { FileInfo, readInfoOpen, rememberInfoOpen, renderedInfo } from "./FileInfo";

interface Props {
  paneId: string;
  /** Absolute directory it lists. */
  root: string;
  focused: boolean;
  /** On screen: its tab shown, and no wall or zoomed pane in its place. */
  visible: boolean;
  /** Under its tab's wall, which has no tile for it: it loads nothing
   *  until the wall goes off, and then loads afresh. */
  walled?: boolean;
}

/** The diff pane's letters, but an untracked file is U here: in a tree it
 *  is not an addition to anything shown. */
const STATUS_GLYPH: Record<string, string> = {
  added: "A",
  untracked: "U",
  deleted: "D",
  renamed: "R",
  copied: "C",
  modified: "M",
};

/**
 * What a file tree pane shows, as text: `read-screen`'s answer for one,
 * which has no terminal to read. Null when `paneId` is no file tree pane.
 * Read from the page, so it says what was drawn — the rows unfolded, each
 * name and its status letter — not what Rust listed. A line for each row,
 * the selected ones marked `> `; the row's diff button is left out. Then,
 * after a blank line, the info panel's, when it is open.
 */
export function renderedFileTree(paneId: string): string | null {
  const body = document.querySelector<HTMLElement>(`[data-file-tree-pane="${CSS.escape(paneId)}"]`);
  if (!body) return null;
  const text = (el: Element, part: string) => el.querySelector(part)?.textContent ?? "";
  const rows = [...body.querySelectorAll('[role="treeitem"], .diff-empty, .diff-note')]
    .map((el) => {
      if (el.role !== "treeitem") return el.textContent;
      const mark = el.ariaSelected === "true" ? "> " : "  ";
      const indent = "  ".repeat(Number(el.ariaLevel) - 1);
      const caret = text(el, ".diff-caret") || " ";
      return `${mark}${indent}${caret} ${text(el, ".diff-tree-name")} ${text(el, ".diff-status")}`.trimEnd();
    })
    .join("\n");
  const info = renderedInfo(body.parentElement);
  return info ? `${rows}\n\n${info}` : rows;
}

const allDirs = (nodes: FileTreeNode[], into: Set<string> = new Set()) => {
  for (const n of nodes) {
    if (n.dir) {
      into.add(n.path);
      allDirs(n.children, into);
    }
  }
  return into;
};

interface VisibleRow {
  node: FileTreeNode;
  /** From 1, as `aria-level` counts. */
  level: number;
  /** Its place among its siblings, from 1, and how many they are. */
  position: number;
  siblings: number;
}

/** The rows on screen or scrolled off it: every node whose directories are
 *  all unfolded, top to bottom. */
const visibleRows = (
  nodes: FileTreeNode[],
  open: Set<string>,
  level = 1,
  into: VisibleRow[] = [],
): VisibleRow[] => {
  nodes.forEach((node, i) => {
    into.push({ node, level, position: i + 1, siblings: nodes.length });
    if (node.dir && open.has(node.path)) visibleRows(node.children, open, level + 1, into);
  });
  return into;
};

const allPaths = (nodes: FileTreeNode[], into: Set<string> = new Set()) => {
  for (const n of nodes) {
    into.add(n.path);
    allPaths(n.children, into);
  }
  return into;
};

/** The selected rows, by path, and the two rows the next key or click
 *  starts from. */
interface Selection {
  paths: ReadonlySet<string>;
  /** The row the keys act on, and Tab stops at. Selected, unless a click
   *  has just taken it out; null only with nothing selected. */
  cursor: string | null;
  /** Where a range starts: Shift selects from here to the cursor. */
  anchor: string | null;
}

const NONE: Selection = { paths: new Set(), cursor: null, anchor: null };

const only = (path: string): Selection => ({ paths: new Set([path]), cursor: path, anchor: path });

/** Every row from the anchor to `path`, and those alone. */
const extended = (sel: Selection, rows: VisibleRow[], path: string): Selection => {
  const index = (p: string | null) => rows.findIndex((r) => r.node.path === p);
  const [from, to] = [index(sel.anchor), index(path)];
  if (from < 0 || to < 0) return only(path);
  const between = rows.slice(Math.min(from, to), Math.max(from, to) + 1);
  return { paths: new Set(between.map((r) => r.node.path)), cursor: path, anchor: sel.anchor };
};

const toggled = (sel: Selection, path: string): Selection => {
  const paths = new Set(sel.paths);
  if (!paths.delete(path)) paths.add(path);
  return { paths, cursor: path, anchor: path };
};

/**
 * The selection after directories fold: `shown` gives a row still showing
 * back, and for a hidden one the directory over it. Hidden rows are
 * selected no more; the directory over the cursor takes it, and is.
 */
const folded = (sel: Selection, shown: (path: string) => string): Selection => {
  const paths = new Set([...sel.paths].filter((p) => shown(p) === p));
  const cursor = sel.cursor && shown(sel.cursor);
  if (cursor && cursor !== sel.cursor) paths.add(cursor);
  return { paths, cursor, anchor: sel.anchor && shown(sel.anchor) };
};

/** The selection without the paths a refresh no longer lists. A cursor that
 *  went moves to a row still selected. */
const stillThere = (sel: Selection, listed: Set<string>): Selection => {
  const paths = [...sel.paths].filter((p) => listed.has(p));
  const kept = (path: string | null) => (path !== null && listed.has(path) ? path : null);
  const cursor = kept(sel.cursor) ?? paths[paths.length - 1] ?? null;
  return { paths: new Set(paths), cursor, anchor: kept(sel.anchor) ?? cursor };
};

/** Whether a click is one that adds to the selection: Cmd's on macOS, where
 *  Ctrl's is the context menu, and Ctrl's elsewhere. */
const adds = (e: React.MouseEvent) => (isMac ? e.metaKey : e.ctrlKey);

/** A click that selects, or asks for a menu, and does nothing else. */
const modified = (e: React.MouseEvent) => e.shiftKey || e.metaKey || e.ctrlKey;

/** Cmd held on macOS, Ctrl elsewhere, and not the other. */
const withMod = (e: React.KeyboardEvent) => (isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey);

/** Cmd+Enter on macOS, Ctrl+Enter elsewhere. */
const isSend = (e: React.KeyboardEvent) => withMod(e) && !e.shiftKey && !e.altKey && e.key === "Enter";

/**
 * Cmd+C on macOS, Ctrl+C elsewhere, with Alt or without. By the letter, for
 * a layout that has C on another key; with Alt by the key as well, since
 * Option+C types "ç". Not Windows' AltGr, which is Ctrl+Alt too, and types
 * a letter: "ć" on that key, on a Polish layout.
 */
const isCopy = (e: React.KeyboardEvent) =>
  withMod(e) &&
  !e.shiftKey &&
  !e.getModifierState("AltGraph") &&
  (e.key.toLowerCase() === "c" || (e.altKey && e.code === "KeyC"));

/** A row's path from the disk's root, in the separator `root` is written
 *  with: rows have `/` everywhere. */
const absolutePath = (root: string, path: string) => {
  const separator = !root.startsWith("/") && root.includes("\\") ? "\\" : "/";
  return (root.endsWith(separator) ? root : root + separator) + path.split("/").join(separator);
};

/** How long after a letter the next one still adds to it, in ms. */
const TYPE_AHEAD_MS = 500;

/** The terminal pane at a point, which a drag of rows can be dropped on:
 *  its id, and where to draw that it would. Null over anything else. */
const dropTargetAt = ({ clientX, clientY }: PointerEvent) => {
  const el = paneAt(clientX, clientY);
  const pane = el?.dataset.pane;
  if (!el || !pane || !getTerminal(pane)) return null;
  const { left, top, width, height } = el.getBoundingClientRect();
  return { pane, left, top, width, height };
};

/**
 * The files of a pane's repository, or of its directory outside one, each
 * marked with what git says about it. Listed and ordered in Rust
 * (cmux-core/src/file_tree.rs); this only draws it. Every directory starts
 * collapsed, the top level showing.
 *
 * Any number of rows are selected, always ones that are showing. While the
 * tree has the keyboard, DOM focus is on the cursor's row, or on the body
 * around the rows with no cursor: the keys are heard there either way.
 */
export function FileTreePane({ paneId, root, focused, visible, walled = false }: Props) {
  const [tree, setTree] = useState<FileTree | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [selection, setSelection] = useState(NONE);
  const { cursor } = selection;
  /** Where the rows being dragged would land, over a terminal. */
  const [dropTarget, setDropTarget] = useState<ReturnType<typeof dropTargetAt>>(null);
  /** What follows the pointer while rows are dragged, as Finder's drag
   *  image does: the first row's icon, and its name or how many. */
  const [ghost, setGhost] = useState<{ x: number; y: number; node: FileTreeNode; count: number } | null>(null);
  const [infoOpen, setInfoOpen] = useState(readInfoOpen);
  const paneRef = useRef<HTMLDivElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  /** Whether the tree has the keyboard. Kept, not read when needed: a
   *  focused row that goes takes the page's focus with it. */
  const holdsFocus = useRef(false);
  const typed = useRef({ text: "", at: 0 });
  const colors = useConfigStore((s) => s.config?.colors);
  const name = root.split(/[\\/]/).filter(Boolean).pop() || root;

  const refresh = useCallback(() => {
    setLoading(true);
    let stale = false;
    void loadFileTree(paneId)
      .then((t) => {
        if (stale) return;
        setTree(t);
        const listed = allPaths(t.nodes);
        setSelection((sel) => stillThere(sel, listed));
        setError(null);
      })
      .catch((e: unknown) => {
        if (!stale) setError(String(e));
      })
      .finally(() => {
        if (!stale) setLoading(false);
      });
    return () => {
      stale = true;
    };
  }, [paneId]);

  useEffect(() => (walled ? undefined : refresh()), [refresh, root, walled]);

  // The tree goes stale the moment anything writes a file, usually the
  // agent in the pane next door; coming back to the pane shows it afresh,
  // as a working-tree diff does. Not as the wall goes off: the load above
  // has just run for that.
  const wasFocused = useRef(focused);
  const wasWalled = useRef(walled);
  useEffect(() => {
    if (focused && !wasFocused.current && !wasWalled.current) refresh();
    wasFocused.current = focused;
    wasWalled.current = walled;
  }, [focused, refresh, walled]);

  // None while an error is drawn in their place, so no key acts on them.
  const rows = useMemo(() => (tree && !error ? visibleRows(tree.nodes, open) : []), [tree, error, open]);
  const first = rows.length > 0 ? rows[0].node.path : null;

  /** The rows as last drawn, for a click: a handler made anew with them
   *  would draw every row again. */
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  /** The selected rows' paths in the tree's order, whatever order they
   *  were selected in. */
  const selectedPaths = useMemo(
    () => rows.map((r) => r.node.path).filter((path) => selection.paths.has(path)),
    [rows, selection.paths],
  );

  const selectedRef = useRef(selectedPaths);
  selectedRef.current = selectedPaths;

  const cursorRow = () =>
    cursor === null ? null : bodyRef.current?.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]');

  const selectSome = () =>
    setSelection((sel) => (sel.paths.size > 0 || first === null ? sel : only(sel.cursor ?? first)));

  // The focused pane takes the keyboard, or its keys would go on to the
  // terminal it was opened from. Not from something already in it: a press
  // on a row focuses that row before the pane is told it is the focused one.
  // It lets go when it is no longer that pane, or not shown: what has the
  // focus next may take no keyboard (a diff), and the keys would still act
  // here. Only as that changes, so never on that press before its news.
  useEffect(() => {
    const active = document.activeElement;
    const inside = active instanceof HTMLElement && !!paneRef.current?.contains(active);
    if (!focused || !visible) {
      if (inside) active.blur();
      return;
    }
    if (inside) return;
    selectSome();
    (cursorRow() ?? bodyRef.current)?.focus({ preventScroll: true });
    // Not again for a new first row: only on becoming focused, or shown.
  }, [focused, visible]);

  // Focused while it was loading, it had no row to select then.
  const loaded = tree !== null;
  useEffect(() => {
    if (loaded && holdsFocus.current) selectSome();
  }, [loaded]);

  // Focus follows the cursor, and stays in the tree when the row that
  // had it is gone.
  useLayoutEffect(() => {
    if (holdsFocus.current) (cursorRow() ?? bodyRef.current)?.focus({ preventScroll: true });
  }, [cursor, rows]);

  // Opening the info panel too, which takes room from the rows.
  useLayoutEffect(() => {
    cursorRow()?.scrollIntoView({ block: "nearest" });
  }, [cursor, infoOpen]);

  /** A click on a row; without `e`, a plain one. */
  const pick = useCallback((path: string, e?: React.MouseEvent) => {
    // macOS's click for the context menu.
    if (isMac && e?.ctrlKey) return;
    setSelection((sel) => {
      if (e?.shiftKey) return extended(sel, rowsRef.current, path);
      return e && adds(e) ? toggled(sel, path) : only(path);
    });
  }, []);

  /** A press on a row, which may become a drag onto a terminal: of every
   *  selected row, or of this one alone when it is not selected. */
  const grab = useCallback(
    (path: string, down: React.PointerEvent<HTMLElement>) => {
      // macOS's press for the context menu.
      if (isMac && down.ctrlKey) return;
      let dragged: string[] | null = null;
      let first: FileTreeNode | undefined;
      const end = () => {
        setDropTarget(null);
        setGhost(null);
      };
      pressDrag(down, {
        move: (e) => {
          if (!dragged) {
            dragged = selectedRef.current.includes(path) ? selectedRef.current : [path];
            // The press put the keyboard on this row: the cursor goes too.
            setSelection((sel) => (sel.paths.has(path) ? { ...sel, cursor: path } : only(path)));
            const top = dragged[0];
            first = rowsRef.current.find((r) => r.node.path === top)?.node;
          }
          setDropTarget(dropTargetAt(e));
          if (first) setGhost({ x: e.clientX, y: e.clientY, node: first, count: dragged.length });
        },
        drop: (e) => {
          end();
          const target = dropTargetAt(e);
          // Not from a tree closed since.
          if (!dragged || !target || !paneRef.current) return;
          dropFiles(target.pane, dragged.map((p) => absolutePath(root, p)));
        },
        cancel: end,
      });
    },
    [root],
  );

  // The cursor a drag from Finder shows: the arrow, with a plus over a
  // terminal that takes the drop. On the whole page, since the row holds
  // the pointer and its cursor would win over the target's.
  const dragging = ghost !== null;
  const over = dropTarget !== null;
  useEffect(() => {
    const classes = document.documentElement.classList;
    classes.toggle("file-dragging", dragging);
    classes.toggle("file-drag-over", over);
    return () => classes.remove("file-dragging", "file-drag-over");
  }, [dragging, over]);

  const toggle = useCallback((path: string) => {
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });
    // A directory being unfolded has no selected row under it.
    setSelection((sel) => folded(sel, (p) => (p.startsWith(`${path}/`) ? path : p)));
  }, []);

  const collapseAll = () => {
    setOpen(new Set());
    setSelection((sel) => folded(sel, (p) => p.split("/")[0]));
  };

  const openFile = useCallback(
    (path: string) =>
      void openTreeFileInEditor(paneId, path).catch((e) => reportFailure("Open in editor", e)),
    [paneId],
  );

  const openDiff = useCallback(
    (path: string) =>
      void openTreeFileDiff(paneId, path).catch((e) => reportFailure("Open diff", e)),
    [paneId],
  );

  const toggleInfo = () => {
    rememberInfoOpen(!infoOpen);
    setInfoOpen(!infoOpen);
  };

  /** The terminal of this tab that had the keyboard last. */
  const lastTerminal = () => {
    const tabs = useWorkspaceStore.getState().snapshot?.tabs ?? [];
    const panes = tabs.map((t) => paneIds(t.root)).find((ids) => ids.includes(paneId));
    return panes && lastFocusedTerminal(panes);
  };

  /** What a key does to the tree; false when it is not the tree's. */
  const press = (e: React.KeyboardEvent): boolean => {
    const at = rows.findIndex((r) => r.node.path === cursor);
    const row = at < 0 ? undefined : rows[at];
    const nearest = (i: number) => rows[Math.min(Math.max(i, 0), rows.length - 1)].node.path;
    const select = (i: number) => {
      if (rows.length > 0) setSelection(only(nearest(i)));
    };
    /** To a row, selecting all up to it with Shift. */
    const move = (i: number) => {
      if (!e.shiftKey) select(i);
      else if (rows.length > 0) setSelection((sel) => extended(sel, rows, nearest(i)));
    };
    const activate = () => {
      if (!row) return;
      if (row.node.dir) toggle(row.node.path);
      else if (row.node.status !== "deleted") openFile(row.node.path);
    };
    const page = () => {
      const height = bodyRef.current?.querySelector<HTMLElement>('[role="treeitem"]')?.offsetHeight;
      return height ? Math.max(1, Math.floor(bodyRef.current!.clientHeight / height)) : 1;
    };

    switch (e.key) {
      case "ArrowDown":
        move(at + 1);
        return true;
      case "ArrowUp":
        move(row ? at - 1 : rows.length - 1);
        return true;
      case "Home":
        move(0);
        return true;
      case "End":
        move(rows.length - 1);
        return true;
      case "PageDown":
        move(at + page());
        return true;
      case "PageUp":
        move(at - page());
        return true;
    }
    // With the rest, Shift makes a letter, and nothing else here.
    if (!e.shiftKey) {
      switch (e.key) {
        case "ArrowRight":
          if (!row?.node.dir) return true;
          if (!open.has(row.node.path)) toggle(row.node.path);
          else if (row.node.children.length > 0) select(at + 1);
          return true;
        case "ArrowLeft":
          if (!row) return true;
          if (row.node.dir && open.has(row.node.path)) toggle(row.node.path);
          else if (row.level > 1) setSelection(only(row.node.path.slice(0, row.node.path.lastIndexOf("/"))));
          return true;
        case "Enter":
          // Held down, it would open the file again and again.
          if (!e.repeat) activate();
          return true;
        case " ":
          select(at);
          return true;
        case "Escape": {
          if (selection.paths.size > 0) {
            setSelection(NONE);
            return true;
          }
          const terminal = lastTerminal();
          if (!terminal) return false;
          void focusPane(terminal);
          // Itself too: the pane may be the focused one already, and then
          // hears of no change.
          getTerminal(terminal)?.focus();
          return true;
        }
      }
    }

    // A character, by code point; the named keys left are not the tree's.
    if ([...e.key].length !== 1 || e.key === " ") return false;
    const letter = e.key.toLowerCase();
    const now = performance.now();
    const before = now - typed.current.at < TYPE_AHEAD_MS ? typed.current.text : "";
    if (letter === "d" && !e.shiftKey && !before && row && !row.node.dir && row.node.status) {
      if (!e.repeat) openDiff(row.node.path);
      return true;
    }
    const text = before + letter;
    typed.current = { text, at: now };
    // The same letter again steps through its rows; a longer text may
    // still be the selected row's.
    const again = [...text].every((c) => c === letter);
    const start = again ? at + 1 : Math.max(at, 0);
    for (let i = 0; i < rows.length; i++) {
      const to = (start + i) % rows.length;
      if (rows[to].node.name.toLowerCase().startsWith(again ? letter : text)) {
        select(to);
        break;
      }
    }
    return true;
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (isCopy(e)) {
      // Written here and now: WebKit refuses the clipboard to anything
      // later than the key's own handler.
      const paths = e.altKey ? selectedPaths.map((path) => absolutePath(root, path)) : selectedPaths;
      if (paths.length > 0) {
        navigator.clipboard.writeText(paths.join("\n")).catch((err) => reportFailure("Copy paths", err));
      }
    } else if (isSend(e)) {
      if (!e.repeat && selectedPaths.length > 0) {
        const terminal = lastTerminal();
        if (terminal) dropFiles(terminal, selectedPaths.map((path) => absolutePath(root, path)));
        else reportFailure("Drop files", "this tab has no terminal");
      }
    } else if (e.metaKey || e.ctrlKey || e.altKey || e.nativeEvent.isComposing || !press(e)) return;
    e.preventDefault();
    e.stopPropagation();
  };

  // The Edit menu's Copy, which may take Cmd+C before the page hears a key.
  // A key heard above is default-prevented, and so makes no copy event. On
  // the document: with no text selected the event is the page body's, not
  // the focused row's.
  useEffect(() => {
    const onCopy = (e: ClipboardEvent) => {
      if (!bodyRef.current?.contains(document.activeElement) || selectedPaths.length === 0) return;
      e.clipboardData?.setData("text/plain", selectedPaths.join("\n"));
      e.preventDefault();
    };
    document.addEventListener("copy", onCopy);
    return () => document.removeEventListener("copy", onCopy);
  }, [selectedPaths]);

  return (
    <div
      ref={paneRef}
      className={`pane diff-pane file-tree-pane${focused ? " focused" : ""}`}
      style={diffTheme(colors)}
      onMouseDown={() => void focusPane(paneId)}
    >
      {/* A press on it leaves the keyboard where it is: in the tree. */}
      <div className="diff-chrome" onMouseDown={(e) => e.preventDefault()}>
        <span className="diff-label" title={root}>
          {name}
        </span>
        {tree && !tree.repo && <span className="diff-totals">not a repository</span>}
        <button title="Expand all" disabled={!tree} onClick={() => tree && setOpen(allDirs(tree.nodes))}>
          ⊞
        </button>
        <button title="Collapse all" onClick={collapseAll}>
          ⊟
        </button>
        <button title="Refresh" disabled={loading} onClick={() => refresh()}>
          ⟳
        </button>
        <button title="Close file tree" onClick={() => void closePane(paneId)}>
          ×
        </button>
      </div>

      <div
        ref={bodyRef}
        className="file-tree-body"
        data-file-tree-pane={paneId}
        tabIndex={-1}
        onKeyDown={onKeyDown}
        onFocus={() => (holdsFocus.current = true)}
        // The window losing focus blurs the row too, but leaves it the
        // page's active element, and so the tree the keyboard's.
        onBlur={(e) => (holdsFocus.current = e.currentTarget.contains(document.activeElement))}
      >
        {error ? (
          <div className="diff-empty diff-error">{error}</div>
        ) : !tree ? (
          <div className="diff-empty">Loading…</div>
        ) : tree.nodes.length === 0 ? (
          <div className="diff-empty">No files</div>
        ) : (
          <>
            <div className="file-tree-rows" role="tree" aria-label={name} aria-multiselectable>
              {rows.map(({ node, level, position, siblings }) => (
                <Row
                  key={node.path}
                  node={node}
                  level={level}
                  position={position}
                  siblings={siblings}
                  expanded={open.has(node.path)}
                  selected={selection.paths.has(node.path)}
                  tabStop={node.path === (cursor ?? first)}
                  onPick={pick}
                  onGrab={grab}
                  onToggle={toggle}
                  onOpenFile={openFile}
                  onOpenDiff={openDiff}
                />
              ))}
            </div>
            {tree.truncated && (
              <div className="diff-note">
                More files than a tree shows: only the first {countNodes(tree.nodes)} are listed.
              </div>
            )}
          </>
        )}
      </div>
      {rows.length > 0 && (
        <FileInfo
          paneId={paneId}
          tree={tree}
          selected={selectedPaths.length}
          node={(selectedPaths.length === 1 && rows.find((r) => r.node.path === selectedPaths[0])?.node) || null}
          visible={visible}
          open={infoOpen}
          onToggle={toggleInfo}
        />
      )}
      {dropTarget &&
        // Over the page: the target may be in another tab's frame, on a
        // board drawn at another scale.
        createPortal(
          <div
            className="pane-drop file-drop"
            style={{ left: dropTarget.left, top: dropTarget.top, width: dropTarget.width, height: dropTarget.height }}
          />,
          document.body,
        )}
      {ghost &&
        // Below and right of the pointer, not over the point it drops on;
        // and taking no pointer, so `dropTargetAt` sees what is under it.
        createPortal(
          <div className="file-drag-ghost" style={{ left: ghost.x + 12, top: ghost.y + 14 }}>
            <FileIcon kind={ghost.node.icon} />
            <span>{ghost.count === 1 ? ghost.node.name : `${ghost.count} items`}</span>
          </div>,
          document.body,
        )}
    </div>
  );
}

const countNodes = (nodes: FileTreeNode[]): number =>
  nodes.reduce((n, c) => n + 1 + countNodes(c.children), 0);

function Marker({ node }: { node: FileTreeNode }) {
  if (!node.status) return <span className="diff-status" />;
  // A directory's "modified" means something under it changed: a dot, so
  // it does not read as the directory itself being edited.
  const glyph = node.dir && node.status === "modified" ? "•" : (STATUS_GLYPH[node.status] ?? "M");
  return (
    <span className={`diff-status s-${node.status}`} title={node.statusWords ?? node.status}>
      {glyph}
    </span>
  );
}

/** Memoized, with props that stay the same while it does: moving the
 *  cursor draws two rows, not a whole unfolded repository. */
const Row = memo(function Row({
  node,
  level,
  position,
  siblings,
  expanded,
  selected,
  tabStop,
  onPick,
  onGrab,
  onToggle,
  onOpenFile,
  onOpenDiff,
}: {
  node: FileTreeNode;
  level: number;
  position: number;
  siblings: number;
  expanded: boolean;
  selected: boolean;
  /** The one row Tab stops at: the cursor's, else the first. */
  tabStop: boolean;
  onPick: (path: string, e?: React.MouseEvent) => void;
  onGrab: (path: string, down: React.PointerEvent<HTMLElement>) => void;
  onToggle: (path: string) => void;
  onOpenFile: (path: string) => void;
  onOpenDiff: (path: string) => void;
}) {
  // A deleted file has nothing on disk to open, but still a diff.
  const gone = !node.dir && node.status === "deleted";
  const kind = node.dir ? "diff-tree-dir" : `diff-tree-file file-tree-file${gone ? " file-tree-gone" : ""}`;
  // A div, not a button: a file's diff action is a button inside it, and a
  // button may not hold another.
  return (
    <div
      className={`${kind}${selected ? " selected" : ""}`}
      style={{ paddingLeft: `${6 + (level - 1) * 12}px` }}
      title={gone ? `${node.path} (deleted)` : node.path}
      role="treeitem"
      aria-level={level}
      aria-posinset={position}
      aria-setsize={siblings}
      aria-selected={selected}
      aria-expanded={node.dir ? expanded : undefined}
      tabIndex={tabStop ? 0 : -1}
      onPointerDown={(e) => onGrab(node.path, e)}
      onMouseDown={(e) => {
        if (!e.shiftKey) return;
        // Or it would select the page's text up to here. The press then
        // no longer focuses the row by itself.
        e.preventDefault();
        e.currentTarget.focus({ preventScroll: true });
      }}
      onClick={(e) => onPick(node.path, e)}
      onDoubleClick={(e) => {
        if (modified(e)) return;
        if (node.dir) onToggle(node.path);
        else if (!gone) onOpenFile(node.path);
      }}
    >
      <span
        className="diff-caret"
        onClick={(e) => node.dir && !modified(e) && onToggle(node.path)}
        // Its two clicks have toggled it twice already.
        onDoubleClick={(e) => node.dir && e.stopPropagation()}
      >
        {node.dir && (expanded ? "▾" : "▸")}
      </span>
      <FileIcon kind={node.icon} open={expanded} />
      <span className="diff-tree-name">{node.name}</span>
      {!node.dir && node.status && (
        <button
          className="file-tree-diff"
          title={`Show the changes to ${node.path}`}
          tabIndex={-1}
          onClick={(e) => {
            // The keyboard is the row's: `d` does this from there. And the
            // row alone is selected, whatever is held: this is no click on it.
            e.stopPropagation();
            e.currentTarget.parentElement?.focus({ preventScroll: true });
            onPick(node.path);
            onOpenDiff(node.path);
          }}
          // Two clicks on it are not the row's double-click, which would
          // open the editor.
          onDoubleClick={(e) => e.stopPropagation()}
        >
          diff
        </button>
      )}
      <Marker node={node} />
    </div>
  );
});

export default memo(FileTreePane);
