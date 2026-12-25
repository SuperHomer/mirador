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
  background: "background",
};

/** The status a filter or a grouping goes by: an agent waiting on
 *  background shells is with the idle, its turn over. */
export function restStatus(status: AgentStatus | null | undefined): AgentStatus | null | undefined {
  return status === "background" ? "idle" : status;
}

/** The status in a few words, with how long it has held: "idle · 12m";
 *  for an agent waiting on background shells, how many: "1 shell · 12m".
 *  The time is since its turn ended either way. */
export function statusWords(agent: AgentInfo, now: number): string {
  const n = agent.background.length;
  const words =
    agent.status === "background" ? `${n} ${n === 1 ? "shell" : "shells"}` : agent.status ? STATUS_LABEL[agent.status] : "";
  return agent.sinceMs ? `${words} · ${elapsed(agent.sinceMs, now)}` : words;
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

/** The shells, one a line, each with how long it has run: for a title. */
export function shellList(background: BackgroundTask[] | undefined, now = Date.now()): string {
  return (background ?? [])
    .map((b) => (b.startedMs ? `${b.summary} (${elapsed(b.startedMs, now)})` : b.summary))
    .join("\n");
}

/** The words and the hover text for a mark: its status, and the shells
 *  an idle agent waits on. */
function markLabel(status: AgentStatus | null | undefined, background: BackgroundTask[] | undefined) {
  const waiting = status === "background" ? waitingOn(background) : null;
  if (waiting) return { label: waiting, title: `${waiting}:\n${shellList(background)}` };
  const label = status ? STATUS_LABEL[status] : "status unknown";
  return { label, title: label };
}

type Props = {
  status: AgentStatus | null | undefined;
  /** The agent's background shells, which a working one can have too: said
   *  on hover only for one waiting on them. */
  background?: BackgroundTask[];
};

/** An agent's status: a "!" square when it needs you, a pulsing dot while
 *  it works, a ring when idle, a ring with a dot in it while it waits on
 *  background shells, a muted ring when it is not known. */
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
