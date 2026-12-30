import { useCallback, useEffect, useRef, useState } from "react";
import {
  BrowsedShop,
  HARNESS_LABEL,
  ShopMemberDetail,
  ShopShippedSkill,
  ShopTeam,
  ShopTeamDetail,
  TeamImportPlan,
  closePane,
  focusPane,
  shopAdd,
  shopBrowse,
  shopTeamDetail,
  shopTeamInstall,
} from "../bindings";
import { BlockView } from "../notes/NoteBlocks";
import { TeamWeightBlock } from "../agents/TeamPage";
import { FlowDiagram } from "./FlowDiagram";

type Props = {
  paneId: string;
  focused: boolean;
};

/** The team picked in the grid: its shop's name and its own. */
type Picked = { shop: string; team: string };

/** What a shop's README image stands as: Rust already turned each into
 *  its alt text, so none reaches here. */
const NoImage = ({ alt }: { alt: string; url: string }) => <span>{alt}</span>;

/**
 * Every shop's teams as one grid of cards, each shop fetched when the pane
 * opens; in its place, for the team picked, what Rust says of it
 * (`shop_team_detail`): where it comes from, what each member may do,
 * who they are, its cost, its flow as text, its README, and the install's
 * plan with an Install that asks once more. Everything decided is
 * decided in Rust; this lays it out.
 */
export function ShopPane({ paneId, focused }: Props) {
  const [shops, setShops] = useState<BrowsedShop[] | null>(null);
  const [listError, setListError] = useState<string | null>(null);
  const [picked, setPicked] = useState<Picked | null>(null);
  const [detail, setDetail] = useState<ShopTeamDetail | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [url, setUrl] = useState("");
  const [addError, setAddError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [query, setQuery] = useState("");

  // Only the latest read is shown: two in a row can come back in either order.
  const latest = useRef(0);
  const read = useCallback(async () => {
    const n = ++latest.current;
    setShops(null);
    try {
      const list = await shopBrowse();
      if (n === latest.current) {
        setShops(list);
        setListError(null);
      }
    } catch (e) {
      if (n === latest.current) setListError(String(e));
    }
  }, []);
  useEffect(() => {
    void read();
  }, [read]);

  const asked = useRef(0);
  const pick = (p: Picked) => {
    setPicked(p);
    setDetail(null);
    setDetailError(null);
    const n = ++asked.current;
    shopTeamDetail(p.shop, p.team, paneId).then(
      (d) => n === asked.current && setDetail(d),
      (e) => n === asked.current && setDetailError(String(e)),
    );
  };

  const add = () => {
    const typed = url.trim();
    if (!typed) return;
    setBusy(true);
    setAddError(null);
    shopAdd(typed)
      .then(() => {
        setUrl("");
        setAdding(false);
        return read();
      })
      .catch((e) => setAddError(String(e)))
      .finally(() => setBusy(false));
  };

  return (
    <div className={`pane agent-editor${focused ? " focused" : ""}`} onMouseDown={() => void focusPane(paneId)}>
      <div className="graph-chrome">
        <span className="graph-badge">Shop</span>
        <span className="graph-repo">shared teams</span>
        <button
          className="graph-refresh"
          title="Fetch every shop again"
          onClick={() => void read()}
        >
          ⟳
        </button>
        <button className="graph-close" title="Close" onClick={() => void closePane(paneId)}>
          ✕
        </button>
      </div>
      {listError && <div className="editor-bar error">{listError}</div>}
      <div className="editor-body">
        <div className="editor-main shop-main">
          {picked ? (
            <>
              <div className="shop-back">
                <button onClick={() => setPicked(null)}>← All teams</button>
              </div>
              {detailError ? (
                <div className="editor-bar error">{detailError}</div>
              ) : !detail ? (
                <p className="editor-empty">Fetching {picked.team}…</p>
              ) : (
                <TeamDetail detail={detail} paneId={paneId} from={picked.shop} />
              )}
            </>
          ) : (
            <div className="shop-browse">
              <input
                className="shop-search"
                value={query}
                // Only the focused pane takes the keyboard: a restored one
                // beside the terminal must not pull it away at launch.
                autoFocus={focused}
                spellCheck={false}
                placeholder="Search teams"
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape" && query) {
                    e.stopPropagation();
                    setQuery("");
                  }
                }}
              />
              <div className="shop-top">
                {adding ? (
                  <div className="shop-add">
                    <input
                      value={url}
                      autoFocus
                      spellCheck={false}
                      placeholder="https://, ssh:// or user@host:path"
                      disabled={busy}
                      onChange={(e) => setUrl(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") add();
                        if (e.key === "Escape") setAdding(false);
                      }}
                    />
                    <div className="shop-add-buttons">
                      <button className="primary" disabled={busy || !url.trim()} onClick={add}>
                        {busy ? "Fetching…" : "Add"}
                      </button>
                      <button disabled={busy} onClick={() => setAdding(false)}>
                        Cancel
                      </button>
                    </div>
                    {addError && <p className="shop-error">{addError}</p>}
                  </div>
                ) : (
                  <button onClick={() => setAdding(true)}>+ Add a shop…</button>
                )}
              </div>
              {(shops ?? []).map((shop) =>
                shop.error ? (
                  <p key={shop.name} className="shop-error" title={shop.url}>
                    <strong>{shop.name}</strong> {shop.error}
                  </p>
                ) : (
                  shop.teams.length === 0 && (
                    <p key={shop.name} className="shop-note" title={shop.url}>
                      {shop.name}: no teams yet
                    </p>
                  )
                ),
              )}
              {shops === null ? (
                !listError && <p className="editor-empty">Fetching the shops…</p>
              ) : (
                <ShopCards shops={shops} query={query} onPick={pick} />
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

/** A harness as people call it; one this Mirador does not know, as written. */
const harnessLabel = (h: string) => (HARNESS_LABEL as Record<string, string>)[h] ?? h;

/** Every word of `query` is somewhere in what the card says of `team`,
 *  case aside: its name, description, members, roles, harnesses and
 *  models, and its shop's name, or "official" for the official shop. An
 *  empty query matches every team. */
function teamMatches(query: string, shop: BrowsedShop, team: ShopTeam): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  // One field a line, so no word is found across two of them.
  const said = [
    team.name,
    team.description,
    shop.name,
    shop.official ? "official" : "",
    ...team.members.flatMap((m) => [m.name, m.role]),
    ...team.harnesses.map(harnessLabel),
    ...team.models,
  ]
    .join("\n")
    .toLowerCase();
  return words.every((w) => said.includes(w));
}

/** The grid: every shop's teams that match `query`, in shop order. */
function ShopCards({ shops, query, onPick }: { shops: BrowsedShop[]; query: string; onPick: (p: Picked) => void }) {
  const cards = shops.flatMap((shop) =>
    shop.teams
      .filter((t) => teamMatches(query, shop, t))
      .map((t) => (
        <TeamCard
          key={`${shop.name} ${t.name}`}
          shop={shop}
          team={t}
          onPick={() => onPick({ shop: shop.name, team: t.name })}
        />
      )),
  );
  if (cards.length === 0 && query.trim()) {
    return <p className="shop-note">No team matches “{query.trim()}”</p>;
  }
  return <div className="shop-cards">{cards}</div>;
}

/** One team in the grid: what it is, whose it is, who is in it and on
 *  what. */
function TeamCard({ shop, team, onPick }: { shop: BrowsedShop; team: ShopTeam; onPick: () => void }) {
  const members = team.members.map((m) => (m.lead ? `${m.name} (lead)` : m.name)).join(", ");
  const runs = [team.harnesses.map(harnessLabel).join(", "), team.models.join(", ")].filter(Boolean).join(" · ");
  return (
    <button className="shop-card" title={team.description} onClick={onPick}>
      <span className="shop-card-head">
        <span className="shop-card-name">{team.name}</span>
        {shop.official ? (
          <span className="shop-card-badge official">Official</span>
        ) : (
          <span className="shop-card-badge" title={shop.url}>
            {shop.name}
          </span>
        )}
      </span>
      <span className="shop-card-description">{team.description}</span>
      <span className="shop-card-line">
        {team.members.length} {team.members.length === 1 ? "member" : "members"}: {members}
      </span>
      {runs && <span className="shop-card-line">{runs}</span>}
      <span className="shop-card-version">{team.version}</span>
    </button>
  );
}

function TeamDetail({ detail: d, paneId, from }: { detail: ShopTeamDetail; paneId: string; from: string }) {
  const lead = (name: string) => d.team.members.some((m) => m.name === name && m.lead);
  return (
    <div className="shop-detail">
      <div className="editor-head">
        <div className="editor-head-text">
          <span className="editor-title">
            {d.team.name} <span className="editor-kind">{d.team.version}</span>
          </span>
          <span className="editor-path">
            {d.shop ?? d.url} at {d.commit.slice(0, 7)} · {d.team.license}
          </span>
        </div>
      </div>
      <p className="shop-description">{d.team.description}</p>
      <p className="shop-trust">
        {d.official
          ? "In the official shop: reviewed, not safe. A team runs with your permissions."
          : `From ${d.shop ? `a shop you added, ${d.shop}` : d.url}. A team runs with your permissions.`}
      </p>

      <h3>What it may do</h3>
      <p className="shop-note">
        The most far-reaching first, as a hint: every rule each role allows or denies is listed below it.
      </p>
      {d.members.map((m) => (
        <MemberRisks key={m.name} member={m} />
      ))}
      {d.requiredSkills.length > 0 && (
        <p className="shop-note">Skills you must have already: {d.requiredSkills.join(", ")}</p>
      )}

      <h3>Members</h3>
      {d.members.map((m) => (
        <MemberRow key={m.name} member={m} lead={lead(m.name)} />
      ))}
      {d.charter !== null && (
        <details className="shop-member">
          <summary>
            <span className="shop-member-name">The charter</span>
            <span className="shop-member-runs">told to every member</span>
          </summary>
          <pre className="shop-prompt">{d.charter}</pre>
        </details>
      )}
      {d.ways.map((w) => (
        <details key={w.name} className="shop-member">
          <summary>
            <span className="shop-member-name">{w.name}</span>
            <span className="shop-member-role">way of working{w.builtin ? " (built in)" : ""}</span>
            <span className="shop-member-runs">told to {w.members.join(", ")}</span>
          </summary>
          <pre className="shop-prompt">{w.prompt}</pre>
        </details>
      ))}
      {d.shippedSkills.map((skill) => (
        <ShippedSkill key={skill.name} skill={skill} />
      ))}

      <h3>Cost</h3>
      {d.cost || d.costProblem ? (
        <TeamWeightBlock weight={{ weight: d.cost, error: d.costProblem }} dirty={false} />
      ) : null}

      <h3>How it works</h3>
      <FlowDiagram layout={d.flowLayout} />

      <h3>README</h3>
      <article className="shop-readme whatsnew-notes">
        {d.readme.map((block, i) => (
          <BlockView key={i} block={block} depth={2} Image={NoImage} />
        ))}
      </article>

      <h3>Install</h3>
      <Install detail={d} paneId={paneId} from={from} />
    </div>
  );
}

/** A member's risks, what it keeps of MCP servers, plugins and skills
 *  among them, then every rule as written. */
function MemberRisks({ member: m }: { member: ShopMemberDetail }) {
  return (
    <div className="shop-risks">
      <div className="shop-risks-member">{m.name}</div>
      <ul>
        {m.risks.map((r) => (
          <li key={r}>{r}</li>
        ))}
        {m.allow.length === 0 && <li className="shop-quiet">allows nothing without asking beyond your own settings</li>}
      </ul>
      {(m.allow.length > 0 || m.deny.length > 0) && (
        <div className="shop-rules">
          {m.allow.map((r) => (
            <code key={`a ${r}`} className="shop-rule allow">
              allow {r}
            </code>
          ))}
          {m.deny.map((r) => (
            <code key={`d ${r}`} className="shop-rule deny">
              deny {r}
            </code>
          ))}
        </div>
      )}
    </div>
  );
}

/** A skill the team ships, each of its files one click away as plain
 *  text; a file that is not text by its size alone. */
function ShippedSkill({ skill }: { skill: ShopShippedSkill }) {
  const used = skill.members.length > 0 ? `used by ${skill.members.join(", ")}` : "used by no member";
  return (
    <div className="shop-risks">
      <div className="shop-risks-member">
        Skill {skill.name} <span className="shop-quiet">ships with the team, {used}</span>
      </div>
      {skill.files.map((f) =>
        f.text === null ? (
          <div key={f.name} className="shop-quiet">
            {f.name} (not text, {f.bytes} bytes)
          </div>
        ) : (
          <details key={f.name} className="shop-member">
            <summary>
              <span className="shop-member-name">{f.name}</span>
              {f.name === "SKILL.md" && <span className="shop-member-runs">instructions Claude Code follows</span>}
            </summary>
            <pre className="shop-prompt">{f.text}</pre>
          </details>
        ),
      )}
    </div>
  );
}

/** A member's line, and its role's file one click away, as plain text. */
function MemberRow({ member: m, lead }: { member: ShopMemberDetail; lead: boolean }) {
  const runs = [HARNESS_LABEL[m.harness], m.model, m.effort].filter(Boolean).join(" · ");
  return (
    <details className="shop-member">
      <summary>
        <span className="shop-member-name">{m.name}</span>
        <span className="shop-member-role">
          {m.role}
          {m.builtin ? " (built in)" : ""}
        </span>
        <span className="shop-member-runs">{runs}</span>
        {lead && <span className="editor-source">lead</span>}
      </summary>
      <pre className="shop-prompt">{m.prompt}</pre>
    </details>
  );
}

const STATE = { new: "new", same: "same", conflict: "conflict" } as const;

/** The plan, then Install, which asks once more; a conflict refuses it,
 *  as `team install` would. */
function Install({ detail: d, paneId, from }: { detail: ShopTeamDetail; paneId: string; from: string }) {
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<{ plan: TeamImportPlan; problem: string | null } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const conflict =
    d.plan.files.some((f) => f.state === "conflict") || d.plan.skills.some((f) => f.state === "conflict");
  const install = () => {
    setBusy(true);
    setError(null);
    shopTeamInstall(from, d.team.name, d.commit, paneId)
      .then(setDone, (e) => setError(String(e)))
      .finally(() => {
        setBusy(false);
        setAsking(false);
      });
  };
  return (
    <div className="shop-install">
      <ul className="shop-plan">
        {d.plan.files.map((f) => (
          <li key={f.path} className={`shop-plan-${f.state}`}>
            <span className="shop-plan-state">{STATE[f.state]}</span> {f.kind} {f.name}{" "}
            <span className="shop-quiet">{f.path}</span>
          </li>
        ))}
        {d.plan.skills.map((f) => (
          <li key={f.path} className={`shop-plan-${f.state}`}>
            <span className="shop-plan-state">{STATE[f.state]}</span> skill {f.skill}/{f.file}{" "}
            <span className="shop-quiet">{f.path}</span>
          </li>
        ))}
      </ul>
      {d.plan.builtins.length > 0 && (
        <p className="shop-note">Ships with Mirador: {d.plan.builtins.map((b) => `${b.kind} ${b.name}`).join(", ")}</p>
      )}
      {d.plan.warnings.map((w) => (
        <p key={w} className="shop-note">
          Warning: {w}
        </p>
      ))}
      {done ? (
        <p className={done.problem ? "shop-error" : "shop-note"}>
          Installed team {done.plan.team}: {done.plan.files.filter((f) => f.state === "new").length} file(s)
          written.{done.problem ? ` It cannot start: ${done.problem}` : ""}
        </p>
      ) : conflict ? (
        <p className="shop-error">
          A file above is already there with another text. Install it beside them with mira team install --rename
          &lt;prefix&gt;.
        </p>
      ) : asking ? (
        <div className="shop-confirm">
          <span>
            Install {d.team.name} {d.team.version} from {d.shop ?? d.url} at {d.commit.slice(0, 7)}?
          </span>
          <button className="primary" disabled={busy} onClick={install}>
            {busy ? "Installing…" : "Yes"}
          </button>
          <button disabled={busy} onClick={() => setAsking(false)}>
            Cancel
          </button>
        </div>
      ) : (
        <button className="primary" onClick={() => setAsking(true)}>
          Install…
        </button>
      )}
      {error && <p className="shop-error">{error}</p>}
    </div>
  );
}
