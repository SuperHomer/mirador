import { Harness, HARNESS_LABEL, LOCAL_ONLY, openAgent, openAgentEditor, startTeam, TabSnapshot, toggleAgentWall } from "../bindings";
import { startHere } from "./startHere";
import { roleLine, useRoleCatalog } from "./NewMenu";
import { opensInTab } from "../state/configStore";

/**
 * The wall of a tab with no agents yet (21d): the ways to start one — a
 * role of this repository, a whole team, or plain Claude Code, Codex, Pi,
 * OpenCode or Antigravity — or back to the splits.
 */
export function EmptyWall({ tab }: { tab: TabSnapshot }) {
  const pane = tab.focusedPane;
  const catalog = useRoleCatalog(pane);
  const roles = catalog?.roles ?? [];
  const teams = catalog?.teams ?? [];
  const start = (role: string | null, harness: Harness | null) =>
    startHere(pane, { role, harness }, `Start ${role ?? HARNESS_LABEL[harness ?? "claude"]}`, (place) =>
      openAgent(role, null, pane, false, harness, place),
    );
  return (
    <div className="empty-wall">
      <div className="empty-wall-column">
        <h2 className="empty-wall-title">No agents in {tab.title} yet.</h2>
        <p className="empty-wall-body">
          Start one here, or run <code>claude</code>, <code>codex</code>… in any pane of this tab. It
          shows up on the wall by itself.
        </p>

        {roles.length > 0 && (
          <>
            <div className="empty-wall-label">Start a role</div>
            <div className="empty-wall-roles">
              {roles.map((r) => (
                <div key={r.name} className={`empty-wall-role${r.problem ? " problem" : ""}`}>
                  <span className="empty-wall-role-name">{r.name}</span>
                  <span className="empty-wall-role-meta" title={r.remote ?? undefined}>
                    {r.problem ?? roleLine(r)}
                  </span>
                  <button
                    className="empty-wall-start"
                    disabled={!!r.problem}
                    onClick={() => void start(r.name, null)}
                  >
                    Start
                  </button>
                </div>
              ))}
            </div>
          </>
        )}

        {teams.length > 0 && (
          <>
            <div className="empty-wall-label">Or a whole team</div>
            {teams.map((t) => (
              <div key={t.name} className="empty-wall-team">
                <span className="empty-wall-role-name">{t.name}</span>
                <span className="empty-wall-role-meta" title={t.remote ?? undefined}>
                  {t.problem ??
                    [t.members.map((m) => (m.count > 1 ? `${m.role}×${m.count}` : m.role)).join(", "), t.remote ? LOCAL_ONLY : null]
                      .filter(Boolean)
                      .join(" · ")}
                </span>
                <button
                  className="empty-wall-link"
                  onClick={() =>
                    startHere(pane, { team: t.name }, `Start team ${t.name}`, (place, _on, skills) =>
                      startTeam(t.name, null, pane, place, skills),
                    )
                  }
                >
                  Start team…
                </button>
              </div>
            ))}
          </>
        )}

        <div className="empty-wall-links">
          <button className="empty-wall-link" onClick={() => void start(null, "claude")}>
            Plain Claude Code
          </button>
          {(["codex", "pi", "openCode", "antigravity"] as Harness[]).map((h) => (
            <button key={h} className="empty-wall-link" onClick={() => void start(null, h)}>
              Plain {HARNESS_LABEL[h]}
            </button>
          ))}
          <button className="empty-wall-link" onClick={() => void toggleAgentWall(pane)}>
            Show Splits
          </button>
          <button className="empty-wall-link" onClick={() => void openAgentEditor(pane, opensInTab("editor"))}>
            No roles? Create one
          </button>
        </div>
      </div>
    </div>
  );
}
