import { AgentInfo, AgentStatus, BackgroundTask } from "../bindings";
import { elapsed } from "./time";

export const STATUS_LABEL: Record<AgentStatus, string> = {
  working: "working",
  needsYou: "needs you",
  idle: "idle",
  background: "background",
};

const CLASS: Record<AgentStatus, string> = {
  working: "working",
  needsYou: "needs-you",
  idle: "idle",
  // Drawn as idle until it has a look of its own.
  background: "idle",
};

/** The status a filter or a grouping goes by: an agent waiting on
 *  background shells is with the idle, its turn over. */
export function restStatus(status: AgentStatus | null | undefined): AgentStatus | null | undefined {
  return status === "background" ? "idle" : status;
}

/** What an idle agent still waits on, in words: "waiting on 1
 *  background shell", and with `summaries` what each runs after a colon.
 *  Null when it waits on none. */
export function waitingOn(background: BackgroundTask[] | undefined, summaries = false): string | null {
  const n = background?.length ?? 0;
  if (n === 0) return null;
  const words = `waiting on ${n} background ${n === 1 ? "shell" : "shells"}`;
  return summaries ? `${words}: ${background!.map((b) => b.summary).join("; ")}` : words;
}

export function capitalize(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** The shells, one a line, each with how long it has run: for a title. */
export function shellList(background: BackgroundTask[] | undefined, now = Date.now()): string {
  return (background ?? [])
    .map((b) => (b.startedMs ? `${b.summary} (${elapsed(b.startedMs, now)})` : b.summary))
    .join("\n");
}

/** The words and the hover text for a mark: its status, and the shells
 *  an idle agent waits on. */
function markLabel(status: AgentStatus | null | undefined, background: BackgroundTask[] | undefined) {
  const label = status ? STATUS_LABEL[status] : "status unknown";
  const waiting = status === "background" ? waitingOn(background) : null;
  if (!waiting) return { label, title: label };
  return { label: `${label}, ${waiting}`, title: `${label}, ${waiting}:\n${shellList(background)}` };
}

type Props = {
  status: AgentStatus | null | undefined;
  /** An idle agent's background shells, said on hover. */
  background?: BackgroundTask[];
};

/** An agent's status: a "!" square when it needs you, a pulsing dot while
 *  it works, a ring when idle, a muted ring when it is not known. */
export function StatusMark({ status, background, small }: Props & { small?: boolean }) {
  const { label, title } = markLabel(status, background);
  return (
    <span
      className={`status-mark ${status ? CLASS[status] : "unknown"}${small ? " small" : ""}`}
      role="img"
      aria-label={label}
      title={title}
    >
      {status === "needsYou" ? "!" : null}
    </span>
  );
}

/** A pip per agent, in order: a tab's agents at a glance, in the sidebar
 *  and on its board frame. Nothing for none. */
export function StatusPips({ agents }: { agents: AgentInfo[] }) {
  if (agents.length === 0) return null;
  return (
    <span className="tab-pips">
      {agents.map((a) => (
        <StatusPip key={a.paneId} status={a.status} background={a.background} />
      ))}
    </span>
  );
}

/** The 7px form of `StatusMark`, for a row listing several agents. */
export function StatusPip({ status, background }: Props) {
  const { label, title } = markLabel(status, background);
  return (
    <span
      className={`status-pip ${status ? CLASS[status] : "unknown"}`}
      role="img"
      aria-label={label}
      title={title}
    />
  );
}
