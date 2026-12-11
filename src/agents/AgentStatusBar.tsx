import { useEffect } from "react";
import { AgentActivity, AgentInfo, HARNESS_LABEL, sendQueuedNow } from "../bindings";
import { reportFailure } from "../state/uiStore";
import { useClaudeStore } from "../state/claudeStore";
import { duration, modelName, tokens } from "./ActivityPanel";
import { SPENT_MEANS, spentLabel, spentOf } from "./teamWeight";

/** Green under half full, yellow to 80%, red past it. */
export function fullness(pct: number): string {
  return pct < 50 ? "low" : pct <= 80 ? "mid" : "high";
}

/**
 * How full an agent's context is, as a small bar and a percentage — what a
 * Focus tile or rail line shows of an agent not in front. Nothing when the
 * harness reports no context window.
 */
export function ContextMeter({ activity }: { activity: AgentActivity | null }) {
  const session = activity?.session;
  const pct = session?.contextWindow
    ? Math.min(100, Math.round((session.context / session.contextWindow) * 100))
    : null;
  if (pct === null) return null;
  return (
    <span className="context-meter">
      <span className={`agent-bar-meter mini-meter ${fullness(pct)}`}>
        <span style={{ "--fill": `${pct}%` } as React.CSSProperties} />
      </span>
      <span className={`mini-pct ${fullness(pct)}`}>{pct}%</span>
    </span>
  );
}

/** Which panel the bar has open over the terminal: one at a time. */
export type Sheet = "subagents" | "shells" | null;

/**
 * The foot of an agent's tile: what it runs (harness, model, effort), how
 * full its context is, what it has used, and — for a Claude Code agent —
 * the way to its subagents, and to the shells it left running in the
 * background while it has any. Says "not reported" where the harness gives
 * nothing to read.
 */
export function AgentStatusBar({
  agent,
  activity,
  now,
  sheet,
  onToggleSheet,
  compact = false,
}: {
  agent: AgentInfo;
  activity: AgentActivity | null;
  now: number;
  sheet: Sheet;
  onToggleSheet: (kind: Exclude<Sheet, null>) => void;
  /** A grid tile's footer: the model, the context and the subagents,
   *  without the chips, the effort or the usage. */
  compact?: boolean;
}) {
  const session = activity?.session ?? null;
  const model = modelName(session?.model ?? null) ?? modelName(agent.model);
  const used = session?.context ?? 0;
  const window = session?.contextWindow ?? null;
  const pct = window ? Math.min(100, Math.round((used / window) * 100)) : null;
  const end = agent.status === "working" ? now : (session?.lastMs ?? null);
  const subagents = agent.harness === "claude" && agent.hasActivity;
  const waiting = <QueuedLabel paneId={agent.paneId} count={agent.queued} />;
  const shells = agent.background.length;
  // The last shell ended with its panel open: closed, not left empty.
  useEffect(() => {
    if (sheet === "shells" && shells === 0) onToggleSheet("shells");
  }, [sheet, shells, onToggleSheet]);
  const pill = (
    <>
      {shells > 0 && (
        <button
          className={`agent-bar-shells${sheet === "shells" ? " open" : ""}`}
          onClick={() => onToggleSheet("shells")}
        >
          Shells {shells} {sheet === "shells" ? "▾" : "▸"}
        </button>
      )}
      {subagents && (
        <button
          className={`agent-bar-subagents${sheet === "subagents" ? " open" : ""}`}
          onClick={() => onToggleSheet("subagents")}
        >
          Subagents {activity?.subagents.length ?? 0} {sheet === "subagents" ? "▾" : "▸"}
        </button>
      )}
    </>
  );
  if (compact) {
    return (
      <div className="agent-bar compact">
        {model && <span className="agent-bar-model">{model}</span>}
        {pct !== null && (
          <>
            <span className={`agent-bar-meter ${fullness(pct)}`}>
              <span style={{ "--fill": `${pct}%` } as React.CSSProperties} />
            </span>
            <span className="agent-bar-pct">{pct}%</span>
          </>
        )}
        {waiting}
        {pill}
      </div>
    );
  }
  return (
    <div className="agent-bar">
      <span className="agent-bar-chips">
        <span className="agent-bar-chip">{HARNESS_LABEL[agent.harness]}</span>
        {/* Only off the default account: the one it is on goes unsaid. */}
        {agent.claudeConfigDir && agent.account && (
          <span className="agent-bar-chip outline" title={agent.claudeConfigDir}>
            {agent.account}
          </span>
        )}
        {model && <span className="agent-bar-chip">{model}</span>}
        {agent.effort && (
          <span className="agent-bar-chip outline">effort {agent.effort}</span>
        )}
      </span>
      {agent.integrationMissing ? (
        <span className="agent-bar-context">
          {HARNESS_LABEL[agent.harness]} integration not installed
          <button className="agent-bar-setup" onClick={() => void useClaudeStore.getState().run()}>
            Set up
          </button>
        </span>
      ) : !agent.hasActivity ? (
        <span className="agent-bar-context">
          {agent.harness === "pi" || agent.harness === "openCode"
            ? `Context not reported — restart ${HARNESS_LABEL[agent.harness]} to load the integration`
            : "Context not reported"}
        </span>
      ) : (
        session && (
          <>
            <span className="agent-bar-context">
              Context
              {pct !== null && (
                <>
                  <span className={`agent-bar-meter ${fullness(pct)}`}>
                    {/* The fill's width is the one value that cannot be a class. */}
                    <span style={{ "--fill": `${pct}%` } as React.CSSProperties} />
                  </span>
                  <span className="agent-bar-pct">{pct}%</span>
                </>
              )}
              <span>
                {tokens(used)}
                {window ? ` / ${tokens(window)}` : ""}
              </span>
            </span>
            {!session.contextOnly && (
              <span className="agent-bar-usage" title={session.costUsd !== null ? SPENT_MEANS : undefined}>
                {tokens(session.tokens)} tokens
                {session.costUsd !== null ? ` · ${spentLabel(spentOf([session]))}` : ""} ·{" "}
                {duration(session.startedMs, end)}
              </span>
            )}
          </>
        )
      )}
      {waiting}
      {pill}
    </div>
  );
}

/**
 * Messages `mira agent send` holds back from an agent while the person has
 * a draft in its input box: nothing while none wait.
 */
export function QueuedLabel({ paneId, count }: { paneId: string; count: number }) {
  if (count <= 0) return null;
  return (
    <button
      className="queued-label"
      title="Messages from agents, typed in one at a time once the input box is empty and the agent is free (for Codex, once its turn ends). Click to send them now, into your draft and the agent's turn."
      // On a card's header, which drags the card: a click is not a drag.
      onPointerDown={(e) => e.stopPropagation()}
      onClick={() => void sendQueuedNow(paneId).catch((e) => reportFailure("Send queued messages", e))}
    >
      {count === 1 ? "1 message waiting" : `${count} messages waiting`}
    </button>
  );
}
