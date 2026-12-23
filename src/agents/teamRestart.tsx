import { Restarted, TabSnapshot, WorkspaceSnapshot, teamClear, teamRestart } from "../bindings";
import { reportFailure } from "../state/uiStore";

/** Restarts the whole team of `paneId`'s tab, each member back in its
 *  conversation: how it moves to an updated Claude Code. */
export const resumeTeam = (paneId: string | null) =>
  void sayLeftAlone("Restart team", teamRestart([], paneId, true, false));

/** Starts each member of the team of `paneId`'s tab on a new conversation. */
export const clearTeam = (paneId: string | null) =>
  void sayLeftAlone("Start team fresh", teamClear(paneId, false));

/** Names the members `call` left alone, with why, in the error bar; says
 *  nothing when there are none. */
async function sayLeftAlone(what: string, call: Promise<Restarted[]>) {
  try {
    const left = (await call).filter((m) => m.why);
    if (left.length > 0) reportFailure(what, left.map((m) => `${m.name}: ${m.why}`).join("; "));
  } catch (e) {
    reportFailure(what, e);
  }
}

/** A member of a running team, as its tab keeps it. */
type Seat = { name: string; role: string };

/** Each team tab with members `concerned` — by its team's name and the
 *  member — those of them that are not running, which start again, and
 *  those that are: back in their conversation (`resume`), or on a remote,
 *  where that is not done yet, left as they are (`keep`). A tab with none
 *  is left out. */
export function teamRuns(
  snapshot: WorkspaceSnapshot | null,
  concerned: (team: string, seat: Seat) => boolean,
) {
  const agentPanes = new Set((snapshot?.agents ?? []).map((a) => a.paneId));
  return (snapshot?.tabs ?? []).flatMap((t: TabSnapshot) => {
    const members = (t.team?.members ?? []).filter((m) => concerned(t.team!.name, m));
    if (members.length === 0) return [];
    const running = members.filter((m) => agentPanes.has(m.pane)).map((m) => m.name);
    const local = !t.team!.remote;
    return [
      {
        tab: t,
        local,
        stopped: members.filter((m) => !agentPanes.has(m.pane)).map((m) => m.name),
        resume: local ? running : [],
        keep: local ? [] : running,
      },
    ];
  });
}

/** A restart waiting for a yes: what it would do. */
export interface Confirm {
  runs: ReturnType<typeof teamRuns>;
  /** Running agents in no team, which no command restarts. */
  alone: string[];
}

/** Restarts the members `confirm` asked about; each one's outcome by name,
 *  with why for one left alone. */
export function restart(confirm: Confirm): Promise<string> {
  const runs = confirm.runs.filter((r) => r.stopped.length + r.resume.length > 0);
  return Promise.all(
    // Those members by name, in their tab: any of its panes names the
    // team, and its focused one is still there.
    runs.map((r) => teamRestart([...r.stopped, ...r.resume], r.tab.focusedPane, r.local, false)),
  ).then((done) => {
    const outcomes = done.flat().map((d) => `${d.name} ${d.outcome}${d.why ? ` (${d.why})` : ""}`);
    return outcomes.length ? outcomes.join(", ") : "Nothing restarted";
  });
}

/** The question a restart asks, inline: who it restarts, what that does to
 *  those running, and who it cannot restart. */
export function RestartConfirm({
  confirm,
  onRestart,
  onCancel,
}: {
  confirm: Confirm;
  onRestart: () => void;
  onCancel: () => void;
}) {
  const resume = confirm.runs.flatMap((r) => r.resume);
  const names = [...confirm.runs.flatMap((r) => r.stopped), ...resume];
  const keep = [...confirm.runs.flatMap((r) => r.keep), ...confirm.alone];
  return (
    <div className="editor-bar confirm">
      <span>
        {names.length > 0 ? `Restart ${names.join(", ")}?` : "Nothing to restart."}
        {resume.length > 0 &&
          ` Running, back in the same conversation: ${resume.join(", ")}. Claude Code and Codex keep the prompt a conversation started with until it is compacted. Any at work or waiting on you is left alone.`}
        {keep.length > 0 &&
          ` Running, and not restarted: ${keep.join(", ")}. Only a team's members on this computer are, so stop an agent first to start it on the new prompt.`}
      </span>
      {names.length > 0 && (
        <button className="primary" onClick={onRestart}>
          Restart
        </button>
      )}
      <button onClick={onCancel}>{names.length > 0 ? "Cancel" : "OK"}</button>
    </div>
  );
}
