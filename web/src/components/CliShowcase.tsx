import CopyButton from "./CopyButton";

const COMMANDS = [
  'mira run --wait npm test',
  'mira agent new --role reviewer',
  'mira agent wall --grid',
  'mira team start squad "add OAuth"',
  'mira team save squad',
  'mira team resume squad',
  'mira team clear',
  'mira team restart --resume',
  'mira team cost squad',
  'mira team export squad',
  'mira team import squad.mirador-team.json',
  'mira shop add https://git.example.com/acme/teams',
  'mira team browse',
  'mira team install mirador-teams/omakase-claude',
  'mira shop new acme-teams',
  'mira shop check --base origin/main',
  'mira team publish squad ../acme-teams',
  'mira usage',
  'mira gpu',
  'mira agent board',
  'mira recap',
  'mira next',
  'mira agent trail worker',
  'mira telegram connect worker',
  'mira diff main...HEAD',
  'mira md PLAN.md',
  'mira tree',
  'mira view board',
  'mira layout grid',
  'mira browser open localhost:3000',
  'mira browser text main',
  'mira browser console --errors',
  'mira browser network --failed',
  'mira ssh open prod-box',
  'mira ssh open prod --tab --dir /srv/app',
  'mira ssh open --on prod',
  'mira computer test prod',
  'mira team start squad --host prod --dir /srv/app',
  'mira team start squad --on prod --dir ~/api',
  'mira send-file shot.png',
  'mira notify "build green"',
  'mira hooks setup',
  'mira completions zsh',
  'mira quit --end-sessions',
].join("\n");

export default function CliShowcase() {
  return (
    <section id="cli" style={{ padding: "66px 48px", borderTop: "1px solid var(--surface)", background: "var(--bg-alt)" }}>
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1.2fr", gap: 44, alignItems: "center", maxWidth: 1100, margin: "0 auto" }} className="cli-grid">
        <div>
          <span className="mono" style={{ fontSize: 12, letterSpacing: ".14em", color: "var(--accent)" }}>THE CLI</span>
          <h2 style={{ fontSize: 34, fontWeight: 750, letterSpacing: "-.02em", marginTop: 10, lineHeight: 1.1 }}>
            Everything is<br />drivable from <span className="mono" style={{ color: "var(--accent)" }}>mira</span>
          </h2>
          <p style={{ color: "var(--subtext)", fontSize: 15, lineHeight: 1.65, marginTop: 16 }}>
            Named for <em>mira</em> — Spanish for "look!". A single command and Unix socket expose every
            action, so your agents can open panes, run commands, drive a browser, and ping you when they're stuck.
          </p>
          <CopyButton
            text={COMMANDS}
            style={{
              marginTop: 22,
              display: "inline-flex",
              alignItems: "center",
              gap: 8,
              background: "var(--surface)",
              color: "var(--text)",
              border: "1px solid var(--overlay)",
              fontSize: 13,
              fontWeight: 600,
              padding: "9px 15px",
              borderRadius: 8,
            }}
          />
        </div>
        <div className="mono" style={{ background: "var(--crust)", border: "1px solid var(--surface)", borderRadius: 12, padding: "22px 24px", fontSize: 13, lineHeight: 2, boxShadow: "0 16px 40px rgba(0,0,0,.4)" }}>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira run --wait npm test<span style={{ color: "var(--muted)" }}>      # observable, exit code</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira agent new --role <span style={{ color: "var(--mauve)" }}>reviewer</span><span style={{ color: "var(--muted)" }}> # .mirador/roles/reviewer.md</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira agent wall --grid<span style={{ color: "var(--muted)" }}>      # its agents, in pages</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team start <span style={{ color: "var(--mauve)" }}>squad</span> <span style={{ color: "var(--green)" }}>"add OAuth"</span><span style={{ color: "var(--muted)" }}> # a tab of agents</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team save <span style={{ color: "var(--mauve)" }}>squad</span><span style={{ color: "var(--muted)" }}>       # before you shut down</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team resume <span style={{ color: "var(--mauve)" }}>squad</span><span style={{ color: "var(--muted)" }}>     # each back where it was</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team clear<span style={{ color: "var(--muted)" }}>            # a fresh start, lead last</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team restart --resume<span style={{ color: "var(--muted)" }}> # onto an updated Claude Code</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team cost <span style={{ color: "var(--mauve)" }}>squad</span><span style={{ color: "var(--muted)" }}>       # what it costs to start, and a turn</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team export <span style={{ color: "var(--mauve)" }}>squad</span><span style={{ color: "var(--muted)" }}>     # the team as one file, to share</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team import <span style={{ color: "var(--green)" }}>squad.mirador-team.json</span><span style={{ color: "var(--muted)" }}> # what it installs; --yes does</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira shop add <span style={{ color: "var(--green)" }}>https://git.example.com/acme/teams</span><span style={{ color: "var(--muted)" }}> # a team shop: any git repo</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team browse<span style={{ color: "var(--muted)" }}>           # the teams your shops offer</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team install <span style={{ color: "var(--mauve)" }}>mirador-teams/omakase-claude</span><span style={{ color: "var(--muted)" }}> # its plan, at the shop's commit</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira shop new <span style={{ color: "var(--mauve)" }}>acme-teams</span><span style={{ color: "var(--muted)" }}>     # a shop of your own, with its CI</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira shop check --base <span style={{ color: "var(--sapphire)" }}>origin/main</span><span style={{ color: "var(--muted)" }}> # each team by the format, versions raised</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team publish <span style={{ color: "var(--mauve)" }}>squad</span> <span style={{ color: "var(--green)" }}>../acme-teams</span><span style={{ color: "var(--muted)" }}> # your team, as a pull request to a shop</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira usage<span style={{ color: "var(--muted)" }}>                 # your plans, limits and tokens</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira gpu<span style={{ color: "var(--muted)" }}>                   # this computer's GPUs</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira agent board<span style={{ color: "var(--muted)" }}>           # who is doing what</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira recap<span style={{ color: "var(--muted)" }}>                 # what got done while you were away</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira next<span style={{ color: "var(--muted)" }}>                  # what to pick up next</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira agent trail <span style={{ color: "var(--mauve)" }}>worker</span><span style={{ color: "var(--muted)" }}>    # what it ran</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira telegram connect <span style={{ color: "var(--mauve)" }}>worker</span><span style={{ color: "var(--muted)" }}> # talk to it from your phone</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira diff <span style={{ color: "var(--sapphire)" }}>main...HEAD</span><span style={{ color: "var(--muted)" }}>        # review the branch</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira md <span style={{ color: "var(--green)" }}>PLAN.md</span><span style={{ color: "var(--muted)" }}>              # a plan, kept current</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira tree<span style={{ color: "var(--muted)" }}>                    # what changed, where</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira view <span style={{ color: "var(--sapphire)" }}>board</span><span style={{ color: "var(--muted)" }}>          # every pane at once</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira layout <span style={{ color: "var(--sapphire)" }}>grid</span><span style={{ color: "var(--muted)" }}>         # rearrange a tab's panes</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira browser open <span style={{ color: "var(--green)" }}>localhost:3000</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira browser text <span style={{ color: "var(--sapphire)" }}>main</span><span style={{ color: "var(--muted)" }}>      # what it says</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira browser console --errors<span style={{ color: "var(--muted)" }}> # what broke</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira ssh open <span style={{ color: "var(--mauve)" }}>prod-box</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira ssh open <span style={{ color: "var(--mauve)" }}>prod</span> --tab --dir <span style={{ color: "var(--sapphire)" }}>/srv/app</span><span style={{ color: "var(--muted)" }}> # its splits there too</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira ssh open --on <span style={{ color: "var(--mauve)" }}>prod</span><span style={{ color: "var(--muted)" }}>       # a saved computer's tab</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira computer test <span style={{ color: "var(--mauve)" }}>prod</span><span style={{ color: "var(--muted)" }}>    # can agents run there?</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team start <span style={{ color: "var(--mauve)" }}>squad</span> --host <span style={{ color: "var(--mauve)" }}>prod</span> --dir <span style={{ color: "var(--sapphire)" }}>/srv/app</span><span style={{ color: "var(--muted)" }}> # agents there</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira team start <span style={{ color: "var(--mauve)" }}>squad</span> --on <span style={{ color: "var(--mauve)" }}>prod</span> --dir <span style={{ color: "var(--sapphire)" }}>~/api</span><span style={{ color: "var(--muted)" }}> # a saved computer, there</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira send-file <span style={{ color: "var(--green)" }}>shot.png</span><span style={{ color: "var(--muted)" }}>    # its path, or an SSH pane's copy</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira notify <span style={{ color: "var(--green)" }}>"build green"</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira hooks setup<span style={{ color: "var(--muted)" }}>           # Claude Code, Codex, Pi, OpenCode, Antigravity</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira completions <span style={{ color: "var(--sapphire)" }}>zsh</span><span style={{ color: "var(--muted)" }}>       # Tab-complete mira</span></div>
          <div><span style={{ color: "var(--muted)" }}>$</span> mira quit --end-sessions<span style={{ color: "var(--muted)" }}>   # Cmd+Q keeps them</span></div>
        </div>
      </div>
    </section>
  );
}
