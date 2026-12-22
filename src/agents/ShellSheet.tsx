import { BackgroundTask } from "../bindings";
import { elapsed } from "./time";

/**
 * The shells an agent left running in the background, slid over the right
 * of its terminal as its subagents are: what each runs and for how long.
 * Their output and a way to stop them are not here yet.
 */
export function ShellSheet({
  background,
  now,
  onClose,
}: {
  background: BackgroundTask[];
  now: number;
  onClose: () => void;
}) {
  return (
    <div className="subagent-sheet shell-sheet">
      <div className="subagent-sheet-head">
        <span>Shells · {background.length}</span>
        <button title="Close" onClick={onClose}>
          ×
        </button>
      </div>
      <div className="subagent-sheet-list">
        {background.map((b) => (
          <div key={b.id} className="activity-agent">
            <div className="activity-agent-top">
              <span className="activity-agent-title" title={b.summary}>
                {b.summary}
              </span>
              {b.startedMs ? <span className="activity-agent-meta">{elapsed(b.startedMs, now)}</span> : null}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
