import { ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { SettingRow, closePane, focusPane, setConfigText, setConfigValue, settingsView } from "../bindings";
import { useUiStore } from "../state/uiStore";

type Props = {
  paneId: string;
  /** The mirador.json it shows. */
  path: string;
  focused: boolean;
};

/** A value as the file has it: a string bare, anything else as JSON. */
export function shown(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value);
}

/** `text` with each occurrence of a word of `query` marked, whatever its
 *  case. Only marks: which rows match is Rust's to say (`settingsView`). */
function marked(text: string, query: string): ReactNode {
  const words = query.split(/\s+/).filter(Boolean);
  if (words.length === 0) return text;
  const escaped = words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  // A capturing split puts every match at an odd index.
  return text
    .split(new RegExp(`(${escaped.join("|")})`, "i"))
    .map((part, i) => (i % 2 === 1 ? <mark key={i} className="settings-match">{part}</mark> : part));
}

/**
 * mirador.json's settings, by group: what the file sets each key to, or
 * its default, and a mark on a value the key does not take. Each is
 * edited with the control its kind calls for. A write never patches the
 * rows: they are read again when the file changes on disk, so the file
 * stays what the pane shows. A file that does not parse shows why,
 * above the list. A search at the top shows only the settings it finds,
 * and keeps showing only those when the rows are read again.
 */
export function SettingsPane({ paneId, path, focused }: Props) {
  const [rows, setRows] = useState<SettingRow[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  // The query the rows shown were read for: "no match" waits for the
  // reply to the query typed, never shown on the rows of the one before.
  const [readFor, setReadFor] = useState<string | null>(null);
  // What read() searches for: a read on a file change or ⟳ is of the
  // query as it is now, not as it was when the listener was made.
  const queryRef = useRef(query);
  queryRef.current = query;
  const search = useRef<HTMLInputElement>(null);
  const searchAsked = useUiStore((s) => s.settingsSearch);

  // The view is read off the main thread, so two reads in a row can come
  // back in either order: only the latest one is shown.
  const latest = useRef(0);
  const read = useCallback(() => {
    const n = ++latest.current;
    const q = queryRef.current;
    void settingsView(q)
      .then((r) => {
        if (n !== latest.current) return;
        setRows(r);
        setReadFor(q);
        setError(null);
      })
      .catch((e: unknown) => {
        if (n === latest.current) setError(String(e));
      });
  }, []);

  useEffect(() => {
    const unlisten = listen("config-file-changed", read);
    return () => void unlisten.then((f) => f());
  }, [read]);

  useEffect(read, [read, query]);

  // Opened, the pane takes the keys for its search; a pane restored at
  // launch, not focused, leaves them where they are.
  useEffect(() => {
    if (focused) search.current?.focus();
  }, []); // Only on mount: focusing the pane later leaves the caret alone.

  // A search asked from elsewhere (the palette), open already or not.
  useEffect(() => {
    // Not before the pane is focused: the palette's close hands focus to
    // the old terminal, and a field in a hidden tab cannot take it.
    if (searchAsked === null || !focused) return;
    useUiStore.getState().setSettingsSearch(null);
    setQuery(searchAsked);
    search.current?.focus();
  }, [searchAsked, focused]);

  const groups = [...new Set(rows.map((r) => r.group))];

  return (
    <div
      className={`pane settings-pane${focused ? " focused" : ""}`}
      onMouseDown={() => void focusPane(paneId)}
    >
      <div className="graph-chrome">
        <span className="graph-badge">Settings</span>
        <span className="graph-repo" title={path}>
          mirador.json
        </span>
        <button className="graph-refresh" title="Read the file again" onClick={read}>
          ⟳
        </button>
        <button className="graph-close" title="Close" onClick={() => void closePane(paneId)}>
          ✕
        </button>
      </div>
      <div className="settings-search-bar">
        <input
          ref={search}
          className="settings-search"
          placeholder="Search settings"
          spellCheck={false}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            // Escape clears a search; with none, it goes on as before.
            if (e.key === "Escape" && query !== "") {
              e.stopPropagation();
              setQuery("");
            }
          }}
        />
      </div>
      {error && <div className="editor-bar error">{error}</div>}
      <div className="settings-body">
        {!error && rows.length === 0 && readFor === query && query.trim() !== "" && (
          <div className="settings-none">No setting matches “{query.trim()}”</div>
        )}
        {groups.map((group) => (
          <section key={group}>
            <div className="editor-section">
              <span>{group}</span>
            </div>
            {rows
              .filter((r) => r.group === group)
              .map((r) => (
                <Setting key={r.key} row={r} path={path} query={query} />
              ))}
          </section>
        ))}
      </div>
    </div>
  );
}

/** One setting: its key and description, its control, and why the last
 *  write of it failed. */
function Setting({ row, path, query }: { row: SettingRow; path: string; query: string }) {
  const [failed, setFailed] = useState<string | null>(null);
  const set = row.set;
  const write = (value: unknown) =>
    void setConfigValue(row.key, value)
      .then(() => setFailed(null))
      .catch((e: unknown) => setFailed(String(e)));
  // Typed text is read as the key's kind in Rust, which says why it is
  // refused, as the palette's input does.
  const writeText = (text: string) =>
    void setConfigText(row.key, text)
      .then(() => setFailed(null))
      .catch((e: unknown) => setFailed(String(e)));

  return (
    <div className="settings-row">
      <div className="settings-text">
        <span className="settings-key">{marked(row.key, query)}</span>
        <span className="settings-description">{marked(row.description, query)}</span>
        {row.kind.kind === "readOnly" && (
          <span className="settings-where">Edit in mirador.json: {path}</span>
        )}
        {chosen(row)?.note && <span className="settings-note">{chosen(row)?.note}</span>}
        {failed && <span className="settings-error">{failed}</span>}
      </div>
      <div className="settings-value">
        {!row.valid && (
          <span className="settings-invalid" title={`${row.key} does not take this value`}>
            invalid
          </span>
        )}
        <Control row={row} set={set} write={write} writeText={writeText} />
        {set && row.kind.kind !== "readOnly" && (
          <button className="settings-reset" title="Remove it from mirador.json" onClick={() => write(null)}>
            Reset
          </button>
        )}
      </div>
    </div>
  );
}

/** The option a choice shows chosen: the file's, or unset the default's. */
export function chosen(row: SettingRow) {
  if (row.kind.kind !== "choice") return undefined;
  return row.kind.options.find((o) => (row.set ? o.value === row.value : String(o.value) === row.default));
}

/** The control a setting's kind calls for. */
function Control({
  row,
  set,
  write,
  writeText,
}: {
  row: SettingRow;
  set: boolean;
  write: (value: unknown) => void;
  writeText: (text: string) => void;
}) {
  const kind = row.kind;
  switch (kind.kind) {
    case "choice": {
      // Unset, the default is what shows chosen; the key stays unset
      // until another is picked. A value the file has that is not a
      // choice shows as itself.
      // An unavailable option can still be picked (the file may be
      // shared with a machine where it does something): greyed, with why.
      const at = kind.options.findIndex((o) => o === chosen(row));
      return (
        <select
          className={`settings-select${set ? "" : " unset"}`}
          value={at}
          onChange={(e) => write(kind.options[Number(e.target.value)].value)}
        >
          {at === -1 && (
            <option value={-1} disabled>
              {set ? shown(row.value) : row.default}
            </option>
          )}
          {kind.options.map((o, i) => (
            <option key={i} value={i} className={o.available ? undefined : "unavailable"}>
              {o.available || !o.note ? String(o.value) : `${String(o.value)} — ${o.note}`}
            </option>
          ))}
        </select>
      );
    }
    case "bool":
      return (
        <input
          type="checkbox"
          className={`settings-toggle${set ? "" : " unset"}`}
          checked={set ? row.value === true : row.default === "true"}
          onChange={(e) => write(e.target.checked)}
        />
      );
    case "slider":
      return <Slider row={row} kind={kind} set={set} writeText={writeText} />;
    case "number":
    case "text":
      return <Field row={row} set={set} writeText={writeText} />;
    case "readOnly":
      return set ? (
        <span className="settings-set" title={shown(row.value)}>
          {shown(row.value)}
        </span>
      ) : (
        <span className="settings-default">default: {row.default}</span>
      );
  }
}

/** A number dragged between two words, as macOS's Dock size is. Written
 *  when the pointer lets go or a key comes up, not on each step of the
 *  drag: the setting may zoom the window under the pointer, which would
 *  fight the drag, and each write rewrites mirador.json. Unset, it shows
 *  the default, muted. */
function Slider({
  row,
  kind: { min, max, step, low, high },
  set,
  writeText,
}: {
  row: SettingRow;
  kind: Extract<SettingRow["kind"], { kind: "slider" }>;
  set: boolean;
  writeText: (text: string) => void;
}) {
  const initial = String(set ? row.value : row.default);
  const [draft, setDraft] = useState(initial);
  useEffect(() => setDraft(initial), [initial]);
  // Read at the release, which may come before React has the last move.
  const draftRef = useRef(draft);
  draftRef.current = draft;

  const commit = () => {
    if (Number(draftRef.current) !== Number(initial)) writeText(draftRef.current);
  };

  return (
    <span className="settings-slider">
      <span className="settings-slider-end">{low}</span>
      <input
        type="range"
        className={set ? undefined : "unset"}
        min={min}
        max={max}
        step={step}
        value={draft}
        onChange={(e) => {
          draftRef.current = e.target.value;
          setDraft(e.target.value);
        }}
        // On the window: a drag may end with the pointer off the slider.
        onPointerDown={() => window.addEventListener("pointerup", commit, { once: true })}
        onKeyUp={commit}
      />
      <span className="settings-slider-end">{high}</span>
    </span>
  );
}

/** A number or text input, written on Enter or blur rather than on each
 *  keystroke; left empty, it removes the key. Escape puts back what the
 *  file has. After a failed write the typed text stays. A number is typed
 *  as text, so what is not one reaches Rust and is refused with why,
 *  rather than read as empty by a number input. */
function Field({ row, set, writeText }: { row: SettingRow; set: boolean; writeText: (text: string) => void }) {
  const number = row.kind.kind === "number";
  const initial = set ? shown(row.value) : "";
  const [draft, setDraft] = useState(initial);
  useEffect(() => setDraft(initial), [initial]);

  const commit = () => {
    if (draft === initial) return;
    writeText(draft);
  };

  return (
    <input
      className={`settings-input${number ? " number" : ""}`}
      inputMode={number ? "decimal" : undefined}
      value={draft}
      placeholder={row.default}
      spellCheck={false}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        else if (e.key === "Escape") setDraft(initial);
      }}
    />
  );
}
