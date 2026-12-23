import { useEffect, useState } from "react";
import { FileTree, FileTreeInfo, FileTreeNode, fileTreeInfo } from "../bindings";
import { ago } from "../agents/time";

/** Whether the panel is open, for every file tree and the next launch. */
const OPEN_KEY = "mirador.fileTree.info";

// The webview's storage can throw: the panel is open without it.
export function readInfoOpen(): boolean {
  try {
    return localStorage.getItem(OPEN_KEY) !== "closed";
  } catch {
    return true;
  }
}

export function rememberInfoOpen(open: boolean) {
  try {
    localStorage.setItem(OPEN_KEY, open ? "open" : "closed");
  } catch {
    // Not remembered; nothing else depends on it.
  }
}

/** The open panel's text in `pane`, a line for each fact; "" with none. */
export function renderedInfo(pane: Element | null): string {
  const facts = pane?.querySelector(".file-info-facts");
  return facts ? [...facts.children].map((el) => el.textContent).join("\n") : "";
}

/** How long the selection stays on a row before Rust is asked about it, in
 *  ms: an arrow held down passes many, and each answer runs git. */
const SETTLE_MS = 100;

/**
 * What there is to say of the selected row, under the rows; of several,
 * how many. Its name, path
 * and status are the row's own and show at once; the rest is read in Rust
 * (`file_tree::info`) once the selection settles, and again with each new
 * `tree`. Closed, or in a pane not shown, it asks nothing.
 */
export function FileInfo({
  paneId,
  tree,
  selected,
  node,
  visible,
  open,
  onToggle,
}: {
  paneId: string;
  tree: FileTree | null;
  /** How many rows are selected. */
  selected: number;
  /** The selected row's, or null with none or several. */
  node: FileTreeNode | null;
  visible: boolean;
  open: boolean;
  onToggle: () => void;
}) {
  const [answer, setAnswer] = useState<{ path: string; info?: FileTreeInfo; error?: string } | null>(null);
  const path = node?.path;
  const asking = open && visible;

  useEffect(() => {
    if (!asking || path === undefined) return;
    let stale = false;
    const timer = setTimeout(() => {
      fileTreeInfo(paneId, path).then(
        (info) => !stale && setAnswer({ path, info }),
        (e: unknown) => !stale && setAnswer({ path, error: String(e) }),
      );
    }, SETTLE_MS);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [paneId, path, tree, asking]);

  const { info, error } = answer && answer.path === path ? answer : {};
  return (
    // A press on it leaves the keyboard where it is: in the tree.
    <div className="file-info" onMouseDown={(e) => e.preventDefault()}>
      {/* tabIndex said, or WebKit's Tab passes over a button. */}
      <button className="file-info-toggle" tabIndex={0} aria-expanded={open} onClick={onToggle}>
        <span className="diff-caret">{open ? "▾" : "▸"}</span>
        Info
      </button>
      {open && (
        <div className="file-info-facts">
          {!node ? (
            <span className="file-info-none">{selected > 1 ? `${selected} selected` : "Nothing selected"}</span>
          ) : (
            <>
              <span className="file-info-name whole" title={node.name}>
                {node.name}
              </span>
              {node.path !== node.name && (
                <span className="whole" title={node.path}>
                  {node.path}
                </span>
              )}
              {error && (
                <span className="whole" title={error}>
                  {error}
                </span>
              )}
              {info && <Facts info={info} />}
              {node.statusWords && <span>{node.statusWords}</span>}
              {info?.additions != null && info.deletions != null && info.additions + info.deletions > 0 && (
                <span>
                  <span className="diff-add-text">+{info.additions}</span>{" "}
                  <span className="diff-del-text">−{info.deletions}</span>
                </span>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}

function Facts({ info }: { info: FileTreeInfo }) {
  const inside = [
    info.files ? count(info.files, "file") : "",
    info.folders ? count(info.folders, "folder") : "",
  ].filter(Boolean);
  return (
    <>
      <span>{info.typeName}</span>
      {info.target !== null && <span title={info.target}>→ {info.target}</span>}
      {info.size !== null && <span>{fileSize(info.size)}</span>}
      {info.modified !== null && (
        <span>
          {ago(info.modified)} ago, {new Date(info.modified * 1000).toLocaleString()}
        </span>
      )}
      {info.executable && <span>executable</span>}
      {info.files !== null && <span>{inside.join(", ") || "empty"}</span>}
      {!!info.changed && <span>{info.changed} changed</span>}
    </>
  );
}

const count = (n: number, what: string) => `${n} ${what}${n === 1 ? "" : "s"}`;

/** "312 bytes", "4.2 KiB", "1.5 MiB". */
function fileSize(bytes: number): string {
  if (bytes < 1024) return count(bytes, "byte");
  const power = Math.min(Math.floor(Math.log2(bytes) / 10), 4);
  return `${(bytes / 1024 ** power).toFixed(1)} ${["", "KiB", "MiB", "GiB", "TiB"][power]}`;
}
