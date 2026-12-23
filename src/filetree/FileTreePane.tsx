import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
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
import { reportFailure } from "../state/uiStore";
import { paneIds, useWorkspaceStore } from "../state/workspaceStore";
import { getTerminal, lastFocusedTerminal } from "../terminal/registry";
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
 * the selected one marked `> `; the row's diff button is left out. Then,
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

const contains = (nodes: FileTreeNode[], path: string): boolean =>
  nodes.some((n) => n.path === path || (path.startsWith(`${n.path}/`) && contains(n.children, path)));

/** How long after a letter the next one still adds to it, in ms. */
const TYPE_AHEAD_MS = 500;

/**
 * The files of a pane's repository, or of its directory outside one, each
 * marked with what git says about it. Listed and ordered in Rust
 * (cmux-core/src/file_tree.rs); this only draws it. Every directory starts
 * collapsed, the top level showing.
 *
 * One row at most is selected, always one that is showing. While the tree
 * has the keyboard, DOM focus is on that row, or on the body around the
 * rows when none is: the keys are heard there either way.
 */
export function FileTreePane({ paneId, root, focused, visible, walled = false }: Props) {
  const [tree, setTree] = useState<FileTree | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<string | null>(null);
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
        setSelected((path) => (path !== null && contains(t.nodes, path) ? path : null));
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

  const selectedRow = () => bodyRef.current?.querySelector<HTMLElement>('[aria-selected="true"]');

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
    setSelected((path) => path ?? first);
    (selectedRow() ?? bodyRef.current)?.focus({ preventScroll: true });
    // Not again for a new first row: only on becoming focused, or shown.
  }, [focused, visible]);

  // Focused while it was loading, it had no row to select then.
  const loaded = tree !== null;
  useEffect(() => {
    if (loaded && holdsFocus.current) setSelected((path) => path ?? first);
  }, [loaded]);

  // Focus follows the selection, and stays in the tree when the row that
  // had it is gone.
  useLayoutEffect(() => {
    if (holdsFocus.current) (selectedRow() ?? bodyRef.current)?.focus({ preventScroll: true });
  }, [selected, rows]);

  // Opening the info panel too, which takes room from the rows.
  useLayoutEffect(() => {
    selectedRow()?.scrollIntoView({ block: "nearest" });
  }, [selected, infoOpen]);

  const toggle = useCallback((path: string) => {
    setOpen((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });
    // Folded over the selected row, the directory takes the selection. (A
    // directory being unfolded has no selected row under it.)
    setSelected((prev) => (prev?.startsWith(`${path}/`) ? path : prev));
  }, []);

  const collapseAll = () => {
    setOpen(new Set());
    setSelected((prev) => prev && prev.split("/")[0]);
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

  /** What a key does to the tree; false when it is not the tree's. */
  const press = (e: React.KeyboardEvent): boolean => {
    const at = rows.findIndex((r) => r.node.path === selected);
    const row = at < 0 ? undefined : rows[at];
    const select = (i: number) => {
      if (rows.length > 0) setSelected(rows[Math.min(Math.max(i, 0), rows.length - 1)].node.path);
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

    // Shift makes a letter, and nothing else here.
    if (!e.shiftKey) {
      switch (e.key) {
        case "ArrowDown":
          select(at + 1);
          return true;
        case "ArrowUp":
          select(row ? at - 1 : rows.length - 1);
          return true;
        case "Home":
          select(0);
          return true;
        case "End":
          select(rows.length - 1);
          return true;
        case "PageDown":
          select(at + page());
          return true;
        case "PageUp":
          select(at - page());
          return true;
        case "ArrowRight":
          if (!row?.node.dir) return true;
          if (!open.has(row.node.path)) toggle(row.node.path);
          else if (row.node.children.length > 0) select(at + 1);
          return true;
        case "ArrowLeft":
          if (!row) return true;
          if (row.node.dir && open.has(row.node.path)) toggle(row.node.path);
          else if (row.level > 1) setSelected(row.node.path.slice(0, row.node.path.lastIndexOf("/")));
          return true;
        case "Enter":
          // Held down, it would open the file again and again.
          if (!e.repeat) activate();
          return true;
        case " ":
          select(at);
          return true;
        case "Escape": {
          if (row) {
            setSelected(null);
            return true;
          }
          const tab = useWorkspaceStore
            .getState()
            .snapshot?.tabs.find((t) => paneIds(t.root).includes(paneId));
          const terminal = tab && lastFocusedTerminal(paneIds(tab.root));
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
    if (e.metaKey || e.ctrlKey || e.altKey || e.nativeEvent.isComposing || !press(e)) return;
    e.preventDefault();
    e.stopPropagation();
  };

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
            <div className="file-tree-rows" role="tree" aria-label={name}>
              {rows.map(({ node, level, position, siblings }) => (
                <Row
                  key={node.path}
                  node={node}
                  level={level}
                  position={position}
                  siblings={siblings}
                  expanded={open.has(node.path)}
                  selected={node.path === selected}
                  tabStop={node.path === (selected ?? first)}
                  onSelect={setSelected}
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
          node={rows.find((r) => r.node.path === selected)?.node ?? null}
          visible={visible}
          open={infoOpen}
          onToggle={toggleInfo}
        />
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
 *  selection draws two rows, not a whole unfolded repository. */
const Row = memo(function Row({
  node,
  level,
  position,
  siblings,
  expanded,
  selected,
  tabStop,
  onSelect,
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
  /** The one row Tab stops at: the selected one, else the first. */
  tabStop: boolean;
  onSelect: (path: string) => void;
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
      onClick={() => onSelect(node.path)}
      onDoubleClick={() => {
        if (node.dir) onToggle(node.path);
        else if (!gone) onOpenFile(node.path);
      }}
    >
      <span
        className="diff-caret"
        onClick={() => node.dir && onToggle(node.path)}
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
            // The keyboard is the row's: `d` does this from there.
            e.currentTarget.parentElement?.focus({ preventScroll: true });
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
