import { useEffect, useMemo, useRef, useState } from "react";
import {
  AgentRole,
  AgentTeam,
  Computer,
  MarkdownFiles,
  agentRoles,
  pickFolder,
  listMarkdown,
  openMarkdown,
  listComputers,
  startTeam,
  newTab,
  splitPane,
  openSsh,
  sshHosts,
  openAgent,
  roleHint,
  LOCAL_ONLY,
  setActiveTab,
  StartPlace,
  remoteDirs,
  SettingRow,
  settingsView,
  setConfigText,
  setConfigValue,
} from "../bindings";
import { acceleratorsByAction, formatAccel } from "../keymap/accelerator";
import { ActionGroup, actions, openComputersPane, openSettingsSearch, openShopPane } from "../keymap/actions";
import { useConfigStore } from "../state/configStore";
import { reportFailure, useUiStore } from "../state/uiStore";
import { useWorkspaceStore, activeTab } from "../state/workspaceStore";
import { startHere } from "../agents/startHere";
import { chosen as chosenOption, shown } from "../settings/SettingsPane";

interface Entry {
  id: string;
  title: string;
  hint?: string;
  /** Where an empty query lists it; a step's own entries have none. */
  group?: ActionGroup;
  /** A custom command's hint is the command it runs. */
  command?: boolean;
  /** Already formatted for this platform; absent when nothing is bound. */
  accel?: string;
  /** It moves on to the next step of the same start (Where › Path)
   *  rather than running: the palette stays open. */
  keepOpen?: boolean;
  /** Listed to be read, not picked: choosing it does nothing, and the
   *  palette stays open. Its hint says why. */
  disabled?: boolean;
  /** Shown on hover: what the hint has no room for. */
  tooltip?: string;
  run: () => void;
}

/**
 * An entry that opens a second step rather than running: "Agents: New
 * Agent…" lists the roles, "Agents: Start Team…" the teams, "Pane: SSH…"
 * the hosts. A palette with every role, team and host at the top buried
 * its commands once there were a dozen of each.
 */
interface Step {
  id: string;
  title: string;
  /** What it opens: "pick a role ›". */
  hint: string;
  group: ActionGroup;
  /** Shown before the query once inside: "New Agent". */
  crumb: string;
  placeholder: string;
  /** What to say when the step has nothing in it. */
  empty: string;
  /** Its entries are made from the query (a typed path), so they are
   *  shown as they are, not ranked against it. */
  unranked?: boolean;
  entries: Entry[];
}

/** A place picked in Where, for its Path step: what to start with, the
 *  remote's name ("box", null here), and the directory it means when no
 *  other is given. */
interface Choice {
  place: StartPlace;
  on: string | null;
  dir: string | null;
}

/** `key` tells apart a row shown twice: once in RECENT, once in its group. */
type Row = { kind: "entry"; entry: Entry; key?: string } | { kind: "step"; step: Step };

/** The commands last run from the palette, newest first, by entry id. */
const RECENT_KEY = "mirador.palette.recent";
const RECENT_MAX = 5;

// The webview's storage can throw (or be empty): the palette works without.
function readRecent(): string[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(ids) ? ids.filter((id): id is string => typeof id === "string") : [];
  } catch {
    return [];
  }
}

function rememberRecent(id: string) {
  try {
    const ids = [id, ...readRecent().filter((r) => r !== id)].slice(0, RECENT_MAX);
    localStorage.setItem(RECENT_KEY, JSON.stringify(ids));
  } catch {
    // Not remembered; nothing else depends on it.
  }
}

/** The groups an empty query lists, in order. */
const GROUPS: [ActionGroup, string][] = [
  ["agents", "AGENTS"],
  ["git", "GIT"],
  ["pane", "PANE"],
  ["view", "VIEW"],
  ["app", "APP"],
  ["tabs", "TABS"],
];

/** Rows under a group label; `label` is null for a ranked list. */
interface Section {
  label: string | null;
  rows: Row[];
}

const rowId = (r: Row) =>
  r.kind === "entry" ? (r.key ?? r.entry.id) : `step:${r.step.id}`;

/** Subsequence fuzzy match; higher is better, null = no match. */
function fuzzyScore(query: string, text: string): number | null {
  if (!query) return 0;
  const q = query.toLowerCase();
  const t = text.toLowerCase();
  let qi = 0;
  let score = 0;
  let streak = 0;
  for (let ti = 0; ti < t.length && qi < q.length; ti++) {
    if (t[ti] === q[qi]) {
      streak += 1;
      score += streak + (ti === 0 || t[ti - 1] === " " ? 5 : 0);
      qi++;
    } else {
      streak = 0;
    }
  }
  return qi === q.length ? score : null;
}

/** What choosing a setting from the top does, by its kind. */
const SETTING_HINTS: Record<SettingRow["kind"]["kind"], string> = {
  bool: "toggle",
  choice: "pick a value ›",
  number: "type a value ›",
  slider: "type a value ›",
  text: "type a value ›",
  readOnly: "in the Settings pane",
};

/** What a team is, for its row: its members, and where it comes from. */
const teamHint = (t: AgentTeam) =>
  t.problem
    ? `can't start: ${t.problem}`
    : [
        t.members.map((m) => (m.count > 1 ? `${m.role}×${m.count}` : m.role)).join(", "),
        t.remote ? LOCAL_ONLY : null,
        t.source === "repo" ? "repo" : t.source === "builtin" ? "built-in" : null,
      ]
        .filter(Boolean)
        .join(" · ");

export function CommandPalette() {
  const open = useUiStore((s) => s.paletteOpen);
  const close = useUiStore((s) => s.closePalette);
  const customCommands = useConfigStore((s) => s.config?.customCommands ?? []);
  const keybindings = useConfigStore((s) => s.config?.keybindings);
  const tabs = useWorkspaceStore((s) => s.snapshot?.tabs);
  const [query, setQuery] = useState("");
  // The selected row, by id: rows can arrive or go while the palette is
  // open (roles read, a tab closed), and an index would then point at
  // another command. Its index is kept for when the row itself goes.
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const lastIndex = useRef(0);
  const [hosts, setHosts] = useState<string[]>([]);
  const [roles, setRoles] = useState<AgentRole[]>([]);
  const [teams, setTeams] = useState<AgentTeam[]>([]);
  const [computers, setComputers] = useState<Computer[]>([]);
  const [markdown, setMarkdown] = useState<MarkdownFiles>({ root: "", files: [] });
  const [recent, setRecent] = useState<string[]>([]);
  const inputRef = useRef<HTMLInputElement>(null);
  /** The file tree's row, or its body, that had the keyboard on opening. */
  const treeFocus = useRef<HTMLElement | null>(null);

  // The step open, if any: its entries replace the top level.
  const [stepId, setStepId] = useState<string | null>(null);

  // The settings the query finds, as Rust's matcher finds them for the
  // Settings pane (`settingsView`), so one is found in both or neither.
  // Read for each query, the latest reply shown; each row carries the
  // value the file has now, for its title and its step.
  const [foundSettings, setFoundSettings] = useState<SettingRow[]>([]);
  const settingsRead = useRef(0);
  useEffect(() => {
    const n = ++settingsRead.current;
    if (!open || stepId || !query.trim()) return setFoundSettings([]);
    // A mirador.json that does not parse finds none here; the Settings
    // pane says why.
    settingsView(query).then(
      (rows) => n === settingsRead.current && setFoundSettings(rows),
      () => n === settingsRead.current && setFoundSettings([]),
    );
  }, [open, stepId, query]);
  // The setting a step edits, and why the last value typed for it was
  // refused, until the query changes.
  const [setting, setSetting] = useState<SettingRow | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  useEffect(() => setRefused(null), [query]);

  const focusedPane = () =>
    activeTab(useWorkspaceStore.getState().snapshot)?.focusedPane ?? null;

  // A setting at the top: "Settings: Font size: 13". A bool flips at
  // once; a choice, a number or text opens a step of its own; what the
  // palette cannot edit opens the Settings pane on it.
  const settingEntry = (s: SettingRow): Entry => {
    const kind = s.kind.kind;
    const openStep = () => {
      setSetting(s);
      setRefused(null);
      setStepId("setting");
      setQuery(kind === "choice" || !s.set ? "" : shown(s.value));
    };
    return {
      id: `setting:${s.key}`,
      // A read-only value is a whole object or list: no title holds it.
      title: kind === "readOnly" ? `Settings: ${s.label}` : `Settings: ${s.label}: ${s.set ? shown(s.value) : s.default}`,
      hint: SETTING_HINTS[kind],
      keepOpen: kind === "choice" || kind === "number" || kind === "slider" || kind === "text",
      run:
        kind === "bool"
          ? () => {
              const on = s.set ? s.value === true : s.default === "true";
              void setConfigValue(s.key, !on).catch((e) => reportFailure(s.label, e));
            }
          : kind === "readOnly"
            ? () => openSettingsSearch(s.key)
            : openStep,
    };
  };

  const { entries, steps } = useMemo(() => {
    // Shown so the palette teaches its own shortcuts: the keys a command
    // already has are the reason to stop opening the palette for it.
    const accels = acceleratorsByAction(keybindings);
    const accelOf = (id: string) => {
      const accel = accels.get(id);
      return accel ? formatAccel(accel) : undefined;
    };
    const base: Entry[] = actions
      // "Agents: New Agent…" is a step now, whose first entry is this action.
      .filter((a) => a.id !== "command_palette" && a.id !== "new_agent")
      .map((a) => ({
        id: a.id,
        title: a.title,
        hint: a.hint,
        group: a.group,
        accel: accelOf(a.id),
        run: a.run,
      }));
    // Every open tab, by the number its shortcut jumps to.
    const tabEntries: Entry[] = (tabs ?? []).map((t, i) => ({
      id: `tab:${t.id}`,
      title: `Tab: ${t.title}`,
      group: "tabs",
      accel: i < 9 ? accelOf(`tab_${i + 1}`) : undefined,
      run: () => void setActiveTab(t.id),
    }));
    const custom: Entry[] = customCommands.map((c) => ({
      id: `custom:${c.name}`,
      title: c.name,
      hint: c.command,
      group: "pane",
      command: true,
      run: () => {
        if (c.target === "tab") {
          void newTab(c.command).catch((e) => reportFailure(c.name, e));
        } else {
          const pane = focusedPane();
          if (pane) void splitPane(pane, "row", c.command).catch((e) => reportFailure(c.name, e));
        }
      },
    }));
    const plain = actions.find((a) => a.id === "new_agent");
    // The roles the focused pane's directory sees — its repository's, then
    // yours — each splitting the focused pane: the agent joins the tab you
    // are working in.
    const agents: Step = {
      id: "agent",
      title: "Agents: New Agent…",
      hint: "pick a role ›",
      group: "agents",
      crumb: "New Agent",
      placeholder: "Search roles…",
      empty: "No matching role",
      entries: [
        {
          id: "agent:",
          title: "Claude Code",
          hint: "no role",
          accel: accelOf("new_agent"),
          run: () => plain?.run(),
        },
        ...roles.map((r) => ({
          id: `agent:${r.name}`,
          title: r.name,
          hint: roleHint(r),
          tooltip: r.remote ?? undefined,
          run: () => {
            const pane = focusedPane();
            startHere(pane, { role: r.name }, `Start ${r.name}`, (place) =>
              openAgent(r.name, null, pane, false, null, place),
            );
          },
        })),
      ],
    };
    // Teams the same way, each in a tab of its own.
    const teamStep: Step = {
      id: "team",
      title: "Agents: Start Team…",
      hint: "pick a team ›",
      group: "agents",
      crumb: "Start Team",
      placeholder: "Search teams…",
      empty: "No matching team",
      entries: [
        ...teams.map((t) => ({
          id: `team:${t.name}`,
          title: t.name,
          hint: teamHint(t),
          tooltip: t.remote ?? undefined,
          run: () => {
            const pane = focusedPane();
            startHere(pane, { team: t.name }, `Start team ${t.name}`, (place, _on, skills) =>
              startTeam(t.name, null, pane, place, skills),
            );
          },
        })),
        // Last: a team someone else wrote, from a shop.
        { id: "shop:browse", title: "Browse shared teams…", hint: "the shops' teams", run: () => openShopPane() },
      ],
    };
    // ~/.ssh/config aliases.
    const ssh: Step = {
      id: "ssh",
      title: "Pane: SSH…",
      hint: "pick a host ›",
      group: "pane",
      crumb: "SSH",
      placeholder: "Search hosts…",
      empty: "No matching host",
      entries: hosts.map((host) => ({
        id: `ssh:${host}`,
        title: host,
        hint: "open remote pane",
        run: () => void openSsh(null, false, host),
      })),
    };
    // The saved computers (mirador.json), each opening a tab on it, in its
    // directory. Adding and changing them is the computers pane's.
    const computerStep: Step = {
      id: "computers",
      title: "Pane: SSH to a Computer…",
      hint: "pick a saved computer ›",
      group: "pane",
      crumb: "SSH to a Computer",
      placeholder: "Search computers…",
      empty: "No matching computer",
      entries: [
        ...computers.map((c) => ({
          id: `computer:${c.name}`,
          title: `${c.name} · ${c.host} · ${c.dir}`,
          hint: "open in a new tab",
          // A tab of its own, its shell in the computer's directory: a
          // remote terminal like any other, its splits on it too.
          run: () => void openSsh(null, true, c.host, c.dir).catch((e) => reportFailure(`Open ${c.name}`, e)),
        })),
        {
          id: "computer:add",
          title: "Add a computer…",
          hint: "in the computers pane",
          run: () => openComputersPane(true),
        },
      ],
    };
    // The markdown files of the focused pane's repository (or directory),
    // by their path in it, each opening beside that pane.
    const markdownStep: Step = {
      id: "markdown",
      title: "Pane: Open Markdown File…",
      hint: "pick a file ›",
      group: "pane",
      crumb: "Open Markdown File",
      placeholder: "Search markdown files…",
      empty: "No matching file",
      entries: markdown.files.map((path) => ({
        id: `markdown:${path}`,
        title: path.startsWith(markdown.root) ? path.slice(markdown.root.length + 1) : path,
        run: () => void openMarkdown(focusedPane(), path, false).catch((e) => reportFailure("Open markdown file", e)),
      })),
    };
    // A step with nothing in it is not offered; "Agents: New Agent…" always
    // has plain Claude Code, and SSH to a Computer its "Add a computer…".
    const steps = [agents, teamStep, ssh, computerStep, markdownStep].filter((st) => st.entries.length > 0);
    return { entries: [...base, ...custom, ...tabEntries], steps };
  }, [customCommands, roles, teams, hosts, computers, markdown, keybindings, tabs]);

  // A start that could run on a remote asks where it runs (`startHere`):
  // this computer first, then the pane's remote, then each saved
  // computer, with its host and directory; then, in Path, the directory
  // there. Never listed at the top: only a start opens them.
  const pending = useUiStore((s) => s.where);
  const [choice, setChoice] = useState<Choice | null>(null);
  const toPath = (c: Choice) => {
    setChoice(c);
    setStepId("path");
    setQuery("");
  };
  // A remote that cannot run this start is listed all the same, dimmed,
  // with why in its hint: hiding it left the person guessing (#315).
  const unavailable = pending?.places.unavailable ?? null;
  const placeHint = (host: string, dir: string) => (unavailable ? `can't run there: ${unavailable}` : `${host} · ${dir}`);
  const whereStep = useMemo<Step | null>(() => pending && {
    id: "where",
    title: "Where",
    hint: "",
    group: "agents",
    crumb: pending.label,
    placeholder: "Where it runs…",
    empty: "No matching place",
    entries: [
      {
        id: "where:here",
        title: "This computer",
        keepOpen: true,
        run: () => toPath({ place: { kind: "local" }, on: null, dir: pending.places.here }),
      },
      ...(pending.places.paneRemote ? [pending.places.paneRemote] : []).map((r) => ({
        id: "where:remote",
        title: `On ${r.label}`,
        hint: placeHint(r.host, r.dir),
        tooltip: unavailable ?? undefined,
        keepOpen: true,
        disabled: unavailable !== null,
        run: () => toPath({ place: { kind: "paneRemote" }, on: r.label, dir: r.dir }),
      })),
      ...pending.places.computers.map((c) => ({
        id: `where:computer:${c.label}`,
        title: `On ${c.label}`,
        hint: placeHint(c.host, c.dir),
        tooltip: unavailable ?? undefined,
        keepOpen: true,
        disabled: unavailable !== null,
        run: () => toPath({ place: { kind: "computer", name: c.label }, on: c.label, dir: c.dir }),
      })),
      // No computers listed because mirador.json does not parse: say so
      // where they would be.
      ...(pending.places.configProblem
        ? [{ id: "where:config", title: "Saved computers", hint: pending.places.configProblem, tooltip: pending.places.configProblem, disabled: true, run: () => {} }]
        : []),
    ],
  }, [pending]);
  // The place picked, else this computer when Path is asked first.
  const chosen = useMemo<Choice | null>(
    () => choice ?? (pending && { place: { kind: "local" }, on: null, dir: pending.places.here }),
    [choice, pending],
  );
  // The directories listed on the remote for a typed path, by what was
  // asked: the path up to its last `/`, and a `.` when hidden ones are
  // wanted. Typing on in a name filters what was listed; a listing that
  // failed is kept as none, so it is not asked again at each keystroke.
  const [listed, setListed] = useState<Map<string, string[]>>(new Map());
  const slash = query.lastIndexOf("/") + 1;
  const begun = query.slice(slash);
  const asked = query.slice(0, slash) + (begun.startsWith(".") ? "." : "");
  const listKey = chosen ? `${JSON.stringify(chosen.place)}|${asked}` : "";
  useEffect(() => {
    if (stepId !== "path-typed" || !pending || !chosen || listed.has(listKey)) return;
    const timer = setTimeout(() => {
      const keep = (dirs: string[]) => setListed((m) => new Map(m).set(listKey, dirs));
      remoteDirs(pending.pane, chosen.place, asked).then(keep, () => keep([]));
    }, 250);
    return () => clearTimeout(timer);
  }, [stepId, pending, chosen, listKey, asked, listed]);
  const pathCrumb = pending && chosen ? `${pending.label}${chosen.on ? ` on ${chosen.on}` : ""}` : "";
  // Its own directory, or another: here the system's folder dialog (the
  // palette is closed by then, and a cancel starts nothing), on a remote
  // a path typed in the next step.
  const pathStep = useMemo<Step | null>(() => {
    if (!pending || !chosen) return null;
    const { place, on, dir } = chosen;
    // On this computer, the person's default folder comes first, so that
    // Enter takes it (`start_places` says why).
    const defaultDir = place.kind === "local" ? pending.places.defaultDir : null;
    return {
      id: "path",
      title: "Path",
      hint: "",
      group: "agents",
      crumb: pathCrumb,
      placeholder: "Which directory…",
      empty: "No matching path",
      entries: [
        ...(defaultDir
          ? [
              {
                id: "path:default",
                title: "Default folder",
                hint: defaultDir,
                run: () => pending.go({ kind: "local", dir: defaultDir }, null),
              },
            ]
          : []),
        { id: "path:current", title: "Current path", hint: dir ?? "", run: () => pending.go(place, on) },
        place.kind === "local"
          ? {
              id: "path:select",
              title: "Select a path…",
              hint: "pick a folder",
              run: () =>
                void pickFolder(dir)
                  .then((picked) => picked && pending.go({ kind: "local", dir: picked }, null))
                  .catch((e) => reportFailure(pending.label, e)),
            }
          : {
              id: "path:select",
              title: "Select a path…",
              hint: "type a path ›",
              keepOpen: true,
              run: () => {
                setStepId("path-typed");
                setQuery(dir ?? "");
              },
            },
      ],
    };
  }, [pending, chosen, pathCrumb]);
  // A path on the remote, typed: the query is the path. "Use" it, or
  // pick a directory listed there, which goes into the query to go on.
  const typedStep = useMemo<Step | null>(() => {
    if (!pending || !chosen || chosen.place.kind === "local") return null;
    const { place, on } = chosen;
    const path = query.trim();
    return {
      id: "path-typed",
      title: "Path",
      hint: "",
      group: "agents",
      crumb: `${pathCrumb} › Path`,
      placeholder: `Path on ${on}…`,
      empty: `Type a path on ${on}`,
      unranked: true,
      entries: [
        ...(path ? [{ id: "path:use", title: `Use ${path}`, run: () => pending.go({ ...place, dir: path }, on) }] : []),
        ...(listed.get(listKey) ?? [])
          .filter((dir) => (dir.slice(0, -1).split("/").pop() ?? "").startsWith(begun))
          .map((dir) => ({
            id: `path:dir:${dir}`,
            title: dir,
            keepOpen: true,
            run: () => setQuery(dir),
          })),
      ],
    };
  }, [pending, chosen, pathCrumb, query, listed, listKey, begun]);
  // A team start that would set up skills in the project, asked once its
  // place is chosen (`startHere`): what Rust found of each, then add,
  // start without, or cancel. The diffs are too long for a row; the CLI
  // prints them.
  const pendingSkills = useUiStore((s) => s.skills);
  const skillsStep = useMemo<Step | null>(() => {
    if (!pendingSkills) return null;
    const { question: q, go } = pendingSkills;
    const refused = q.problem ?? q.skills.find((s) => s.state === "refused")?.problem ?? null;
    const differs = q.skills.some((s) => s.state === "differs");
    const missing = q.skills.some((s) => s.state === "missing" && !s.yours);
    const state = (s: (typeof q.skills)[number]) =>
      s.state === "missing"
        ? "new"
        : s.state === "differs"
          ? `differs: ${s.files.length} file${s.files.length === 1 ? "" : "s"}`
          : `can't add: ${s.problem ?? ""}`;
    return {
      id: "skills",
      title: "Skills",
      hint: "",
      group: "agents",
      crumb: pendingSkills.label,
      placeholder: "Add the skills to this project?",
      empty: "No matching answer",
      unranked: true,
      entries: [
        {
          id: "skills:add",
          title: "Add the skills",
          hint: refused
            ? `can't: ${refused}`
            : `into ${q.project}/.claude/skills${differs ? " · `mira team start` prints the diffs" : ""}`,
          tooltip: refused ?? undefined,
          disabled: refused !== null,
          run: () => go("add"),
        },
        {
          id: "skills:skip",
          title: "Start without them",
          // Rust refuses a role naming a skill Claude Code cannot see, so
          // a skip is remembered only once none is missing.
          hint: missing ? "a member whose role names a skill you don't have elsewhere won't start" : "",
          run: () => go("skip"),
        },
        { id: "skills:cancel", title: "Cancel", hint: "start nothing", run: () => {} },
        ...q.skills.map((s) => ({
          id: `skills:skill:${s.name}`,
          title: `Skill ${s.name}`,
          hint: state(s),
          tooltip: s.files.map((f) => f.file).join(", ") || undefined,
          disabled: true,
          run: () => {},
        })),
      ],
    };
  }, [pendingSkills]);
  // A choice's values, the one in effect marked, each written as it is
  // picked; and back to the default when the file sets it.
  const reset = (s: SettingRow) =>
    s.set
      ? [
          {
            id: "setting:reset",
            title: `Reset to default (${s.default})`,
            run: () => void setConfigValue(s.key, null).catch((e) => reportFailure(s.label, e)),
          },
        ]
      : [];
  const choiceStep = useMemo<Step | null>(() => {
    const kind = setting?.kind;
    if (!setting || kind?.kind !== "choice") return null;
    const s = setting;
    const current = chosenOption(s);
    return {
      id: "setting",
      title: s.label,
      hint: "",
      group: "app",
      crumb: s.label,
      placeholder: "Search values…",
      empty: "No matching value",
      entries: [
        ...kind.options.map((o, i) => ({
          id: `setting:option:${i}`,
          title: String(o.value),
          // An unavailable value can still be picked, as in the pane: the
          // file may be shared with a machine where it does something.
          hint: o === current ? "current" : o.available ? undefined : (o.note ?? undefined),
          run: () => void setConfigValue(s.key, o.value).catch((e) => reportFailure(s.label, e)),
        })),
        ...reset(s),
      ],
    };
  }, [setting]);
  // A number, a slider's included, or text, typed: the query is the value, read as the key's
  // kind in Rust (`setConfigText`), as the Settings pane's field is. The
  // palette stays open until it is written, and says why when it is not.
  const typedSettingStep = useMemo<Step | null>(() => {
    if (!setting || !["number", "slider", "text"].includes(setting.kind.kind)) return null;
    const s = setting;
    return {
      id: "setting",
      title: s.label,
      hint: "",
      group: "app",
      crumb: s.label,
      placeholder: `default: ${s.default}`,
      empty: "",
      unranked: true,
      entries: [
        {
          id: "setting:set",
          title: query.trim() ? `Set to ${query}` : `Reset to default (${s.default})`,
          hint: refused ?? undefined,
          keepOpen: true,
          run: () => {
            const typed = query;
            setConfigText(s.key, typed).then(close, (e: unknown) => {
              // Said only while the query is the one refused.
              if (inputRef.current?.value === typed) setRefused(String(e));
            });
          },
        },
      ],
    };
  }, [setting, query, refused, close]);
  const step =
    stepId === "setting"
      ? (choiceStep ?? typedSettingStep)
      : stepId === "skills"
      ? skillsStep
      : stepId === "where"
      ? whereStep
      : stepId === "path"
        ? pathStep
        : stepId === "path-typed"
          ? typedStep
          : (steps.find((st) => st.id === stepId) ?? null);

  const sections = useMemo<Section[]>(() => {
    const rank = <T,>(items: T[], text: (t: T) => string) =>
      items
        .map((item) => ({ item, score: fuzzyScore(query, text(item)) }))
        .filter((x): x is { item: T; score: number } => x.score !== null)
        .sort((a, b) => b.score - a.score)
        .map((x) => x.item);
    if (step) {
      const shown = step.unranked ? step.entries : rank(step.entries, (e) => e.title);
      const rows = shown.map((entry) => ({ kind: "entry" as const, entry }));
      return [{ label: null, rows }];
    }
    if (!query) {
      // What was run last, when it can still run: a step's entry by the
      // name it has from the top ("New Agent › reviewer").
      const runnable = new Map<string, Entry>(entries.map((e) => [e.id, e]));
      for (const st of steps) {
        for (const e of st.entries) runnable.set(e.id, { ...e, title: `${st.crumb} › ${e.title}` });
      }
      const recentRows: Row[] = recent.flatMap((id) => {
        const entry = runnable.get(id);
        return entry ? [{ kind: "entry" as const, entry, key: `recent:${id}` }] : [];
      });
      // Then each group's steps and commands, in the actions' order.
      const groups = GROUPS.map(([group, label]) => ({
        label,
        rows: [
          ...steps.filter((st) => st.group === group).map((st) => ({ kind: "step" as const, step: st })),
          ...entries.filter((e) => e.group === group).map((entry) => ({ kind: "entry" as const, entry })),
        ],
      }));
      return [{ label: "RECENT", rows: recentRows }, ...groups].filter((sec) => sec.rows.length > 0);
    }
    const top: Row[] = rank<Row>(
      [
        ...entries.map((entry) => ({ kind: "entry" as const, entry })),
        ...steps.map((st) => ({ kind: "step" as const, step: st })),
      ],
      (r) => (r.kind === "entry" ? r.entry.title : r.step.title),
    );
    // What a step holds is still found from the top by its name — a
    // `reviewer` you know needs no second step — below the commands, so a
    // dozen roles never crowd them out.
    const deep: Row[] = steps.flatMap((st) =>
      rank(st.entries, (e) => e.title).map((e) => ({
        kind: "entry" as const,
        entry: { ...e, id: `deep:${e.id}`, title: `${st.crumb} › ${e.title}` },
      })),
    );
    // Then the settings it finds, in the Settings pane's order: Rust's
    // matcher, not this one, so the two lists agree.
    const settingRows: Row[] = foundSettings.map((s) => ({
      kind: "entry" as const,
      entry: settingEntry(s),
    }));
    return [{ label: null, rows: [...top, ...deep, ...settingRows] }];
  }, [entries, steps, step, query, recent, foundSettings]);
  // The rows in the order shown, which the arrow keys walk.
  const filtered = useMemo(() => sections.flatMap((sec) => sec.rows), [sections]);
  const found = filtered.findIndex((r) => rowId(r) === selectedId);
  const selected = found >= 0 ? found : Math.min(lastIndex.current, filtered.length - 1);
  lastIndex.current = Math.max(selected, 0);
  const select = (i: number) => {
    lastIndex.current = i;
    setSelectedId(filtered[i] ? rowId(filtered[i]) : null);
  };

  useEffect(() => {
    if (open) {
      const active = document.activeElement as HTMLElement | null;
      treeFocus.current = active?.closest(".file-tree-body") ? active : null;
      void sshHosts().then(setHosts);
      // A mirador.json that does not parse lists none here; the computers
      // pane says why.
      void listComputers().then(setComputers, () => setComputers([]));
      const pane =
        activeTab(useWorkspaceStore.getState().snapshot)?.focusedPane ?? null;
      // A pane with no known directory, or no markdown, offers no step.
      listMarkdown(pane).then(setMarkdown, () => setMarkdown({ root: "", files: [] }));
      agentRoles(pane)
        .then((c) => {
          setRoles(c.roles);
          setTeams(c.teams);
        })
        .catch(() => {
          setRoles([]);
          setTeams([]);
        });
      setQuery("");
      setRecent(readRecent());
      lastIndex.current = 0;
      setSelectedId(null);
      // Opened on a step (the wall's "Start a team…"), else the top level.
      // A step with no entries yet is shown once they are read.
      setStepId(useUiStore.getState().paletteStep);
      // Focus after the overlay renders.
      requestAnimationFrame(() => inputRef.current?.focus());
    } else {
      setChoice(null);
      setListed(new Map());
      setSetting(null);
      // Hand focus back to the file tree that had it, while its pane is
      // still the focused one and nothing has taken it since.
      const tree = treeFocus.current;
      treeFocus.current = null;
      if (tree?.isConnected && tree.closest(".pane.focused")) {
        const now = document.activeElement;
        if (!now || now === document.body) tree.focus();
        return;
      }
      // Else to the focused terminal.
      const textarea = document.querySelector<HTMLTextAreaElement>(
        ".pane.focused textarea",
      );
      textarea?.focus();
    }
  }, [open]);

  useEffect(() => {
    lastIndex.current = 0;
    setSelectedId(null);
  }, [query, stepId]);

  // Keep the selected row in view as the arrows walk past the list's edge.
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    listRef.current?.querySelector(".palette-item.selected")?.scrollIntoView({ block: "nearest" });
  }, [selected, sections]);

  if (!open) return null;

  const enter = (st: Step) => {
    setStepId(st.id);
    setQuery("");
    inputRef.current?.focus();
  };
  const back = () => {
    // Back from Where, or from Skills, is no choice at all: the start is
    // dropped. Back
    // from Path is back to Where when it was asked; from a typed path,
    // back to Path.
    if (step?.id === "where" || step?.id === "skills") return close();
    if (step?.id === "path") {
      if (pending?.first !== "where") return close();
      setChoice(null);
      setStepId("where");
      setQuery("");
      return;
    }
    if (step?.id === "path-typed") {
      setStepId("path");
      setQuery("");
      return;
    }
    setStepId(null);
    setQuery("");
  };
  const choose = (row: Row | undefined) => {
    if (!row) return;
    if (row.kind === "step") {
      enter(row.step);
      return;
    }
    // Listed to be read: nothing runs, nothing is remembered or closed.
    if (row.entry.disabled) {
      inputRef.current?.focus();
      return;
    }
    // By the id it has inside its step, so a deep entry and the same
    // entry picked in its step are one recent command.
    if (row.entry.keepOpen) {
      row.entry.run();
      inputRef.current?.focus();
      return;
    }
    // Where's and Path's rows are a choice for one start, not commands to
    // run again.
    // Nor is a setting's new value: the next time, its value differs.
    const once = ["where", "path", "path-typed", "skills", "setting"].includes(step?.id ?? "") || row.entry.id.startsWith("setting:");
    if (!once) rememberRecent(row.entry.id.replace(/^deep:/, ""));
    close();
    row.entry.run();
  };
  const crumb = step?.crumb;

  return (
    <div className="palette-overlay" onMouseDown={close}>
      <div className="palette" onMouseDown={(e) => e.stopPropagation()}>
        <div className="palette-field">
          {crumb && (
            <button
              className="palette-crumb"
              title="Back (Esc)"
              onClick={() => {
                back();
                inputRef.current?.focus();
              }}
            >
              {crumb} ›
            </button>
          )}
          <input
            ref={inputRef}
            className="palette-input"
            placeholder={step?.placeholder ?? "Type a command…"}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                // Inside a step, back to the top first.
                if (crumb) back();
                else close();
              } else if (e.key === "Backspace" && crumb && query === "") {
                e.preventDefault();
                back();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                select(Math.min(selected + 1, filtered.length - 1));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                select(Math.max(selected - 1, 0));
              } else if (e.key === "Enter") {
                e.preventDefault();
                choose(filtered[selected]);
              }
              e.stopPropagation();
            }}
          />
        </div>
        <div className="palette-list" ref={listRef}>
          {sections.map((sec, si) => {
            const offset = sections.slice(0, si).reduce((n, x) => n + x.rows.length, 0);
            return (
              <div key={sec.label ?? "ranked"}>
                {sec.label && <div className="palette-group">{sec.label}</div>}
                {sec.rows.map((row, ri) => {
                  const i = offset + ri;
                  const title = row.kind === "entry" ? row.entry.title : row.step.title;
                  const hint = row.kind === "entry" ? row.entry.hint : row.step.hint;
                  const accel = row.kind === "entry" ? row.entry.accel : undefined;
                  const command = row.kind === "entry" && row.entry.command;
                  const disabled = row.kind === "entry" && row.entry.disabled;
                  return (
                    <div
                      key={rowId(row)}
                      className={`palette-item${i === selected ? " selected" : ""}${disabled ? " disabled" : ""}`}
                      aria-disabled={disabled || undefined}
                      title={row.kind === "entry" ? row.entry.tooltip : undefined}
                      onMouseEnter={() => select(i)}
                      onClick={() => choose(row)}
                    >
                      <span className="palette-title">{title}</span>
                      <span className={`palette-hint${command ? " command" : ""}`}>{hint}</span>
                      {accel && <kbd className="palette-accel">{accel}</kbd>}
                    </div>
                  );
                })}
              </div>
            );
          })}
          {filtered.length === 0 && (
            <div className="palette-empty">
              {step ? step.empty : "No matching commands"}
            </div>
          )}
        </div>
        <div className="palette-foot">
          Groups: <span>Agents</span> · <span>Git</span> · <span>Pane</span> · <span>View</span> · <span>App</span>
        </div>
      </div>
    </div>
  );
}
