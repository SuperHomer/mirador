import { useEffect, useState } from "react";
import { HARNESS_LABEL, RoleGrant, TeamImportPlan, agentEditorImportTeam, agentEditorPlanTeamImport } from "../bindings";

type Props = {
  paneId: string;
  /** The bundle file's text, as picked. */
  bundle: string;
  /** Whether the editor is in a repository, which it can install into. */
  hasRepo: boolean;
  onInstalled: (plan: TeamImportPlan, problem: string | null) => void;
  onCancel: () => void;
};

/** A role's grant, only what its file sets; what hands out more than an
 *  agent has by default — tools it may use unasked, a Codex profile — is
 *  marked as the risk it is. */
function grantParts(g: RoleGrant): { text: string; risky?: boolean }[] {
  const list = (v: string[]) => (v.length ? v.join(", ") : "none");
  return [
    { text: HARNESS_LABEL[g.harness] },
    g.model ? { text: `model ${g.model}` } : null,
    g.effort ? { text: `effort ${g.effort}` } : null,
    g.profile ? { text: `Codex profile ${g.profile}`, risky: true } : null,
    g.toolsAllow.length ? { text: `allows ${g.toolsAllow.join(", ")}`, risky: true } : null,
    g.toolsDeny.length ? { text: `denies ${g.toolsDeny.join(", ")}` } : null,
    g.mira === false ? { text: "no mira unasked" } : null,
    g.mcp ? { text: `MCP only: ${list(g.mcp)}` } : null,
    g.plugins ? { text: `plugins only: ${list(g.plugins)}` } : null,
    g.skills ? { text: `skills only: ${list(g.skills)}` } : null,
  ].filter((p) => p !== null);
}

/**
 * What a team bundle would install, before it does: what its roles may
 * use, the built-ins it relies on, each file and what is there already.
 * Rust plans it again on every change and once more to install; this only
 * shows the plan.
 */
export function ImportSheet({ paneId, bundle, hasRepo, onInstalled, onCancel }: Props) {
  const [repo, setRepo] = useState(false);
  const [rename, setRename] = useState("");
  const [plan, setPlan] = useState<TeamImportPlan | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const prefix = rename.trim() || null;

  useEffect(() => {
    // An answer for an earlier choice, arriving after a later one, is
    // dropped: the sheet shows the plan for what is chosen now.
    let live = true;
    const t = setTimeout(() => {
      agentEditorPlanTeamImport(paneId, bundle, repo, prefix)
        .then((p) => {
          if (!live) return;
          setPlan(p);
          setError(null);
        })
        .catch((e: unknown) => {
          if (!live) return;
          setPlan(null);
          setError(String(e));
        });
    }, 250);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [paneId, bundle, repo, prefix]);

  const conflict = !!plan?.files.some((f) => f.state === "conflict");
  const install = () => {
    setBusy(true);
    agentEditorImportTeam(paneId, bundle, repo, prefix)
      .then(({ plan, problem }) => onInstalled(plan, problem))
      .catch((e: unknown) => setError(String(e)))
      .finally(() => setBusy(false));
  };

  return (
    <div className="import-sheet">
      <div className="editor-head">
        <div className="editor-head-text">
          <span className="editor-title">
            Import {plan?.team ?? "team"}
            <span className="editor-kind">team</span>
          </span>
          <span className="editor-path">What it installs, and what its roles may use</span>
        </div>
        <button onClick={onCancel}>Cancel</button>
        <button
          className="primary"
          disabled={!plan || !!error || conflict || busy}
          title={error ?? (conflict ? "A file is already there with another text: give a prefix" : undefined)}
          onClick={install}
        >
          Install
        </button>
      </div>
      <div className="import-body">
        <label className="import-row">
          <span>Into</span>
          <select value={repo ? "repo" : "global"} onChange={(e) => setRepo(e.target.value === "repo")}>
            <option value="global">yours (config directory)</option>
            {hasRepo && <option value="repo">this repository (shared through git)</option>}
          </select>
        </label>
        {(conflict || rename) && (
          <label className="import-row">
            <span>Prefix</span>
            <input
              autoFocus
              placeholder="acme"
              value={rename}
              onChange={(e) => setRename(e.target.value)}
            />
            <span className="import-note">Installs every file as prefix-name, beside the ones there</span>
          </label>
        )}
        {error && <div className="editor-bar error">{error}</div>}
        {plan && (
          <>
            <h4>Roles</h4>
            {plan.grants.length === 0 && <p className="import-note">None of its own: only built-ins.</p>}
            {plan.grants.map((g) => (
              <div key={g.role} className="import-grant">
                <span className="import-name">{g.role}</span>
                {grantParts(g).map((p) => (
                  <span key={p.text} className={p.risky ? "import-risk" : undefined}>
                    {p.text}
                  </span>
                ))}
              </div>
            ))}
            {plan.builtins.length > 0 && (
              <>
                <h4>Ships with Mirador</h4>
                <p className="import-note">{plan.builtins.map((b) => `${b.kind} ${b.name}`).join(", ")}</p>
              </>
            )}
            <h4>Files</h4>
            {plan.files.map((f) => (
              <div key={f.path} className="import-file">
                <span className={`import-state ${f.state}`}>{f.state}</span>
                <span>{f.kind}</span>
                <span className="import-name">{f.name}</span>
                <span className="import-path" title={f.path}>
                  {f.path}
                </span>
              </div>
            ))}
            {plan.warnings.map((w) => (
              <div key={w} className="editor-bar warn">
                {w}
              </div>
            ))}
          </>
        )}
      </div>
    </div>
  );
}
