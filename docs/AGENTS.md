# Agent cookbook

How AI coding agents (Claude Code, Codex, OpenCode, Gemini CLI, …) plug
into Mirador. Everything below works over the `mira` CLI, which talks to
the running app through a local socket — a Unix socket on macOS/Linux, a
named pipe on Windows. The discovery file points at it:
`~/.config/mirador/socket.json` (`%APPDATA%\mirador\socket.json`).
`mira --json …` gives machine-readable output everywhere.

## 1. Light up the tab when you need the human

Any of these fires a notification: the pane gets an attention ring, the
tab lights up with an unread badge, and a native OS notification appears
if the window is unfocused.

```bash
mira notify "tests are green"                 # OSC escape — works over SSH too
mira notify --title "Claude" "need approval"
printf '\033]777;notify;Title;Body\033\\'      # raw OSC 777
printf '\033]9;Body\033\\'                     # iTerm2-style OSC 9
```

`mira notify` prints an escape sequence, so it reaches Mirador through any
nesting (tmux, ssh). Use `--socket` to target the app directly instead.

## 2. Claude Code hooks (recommended)

```bash
mira hooks setup      # idempotent; edits ~/.claude/settings.json, and
                      # Codex's, Pi's and OpenCode's config when installed
mira hooks remove     # uninstall, each put back
```

Mirador offers this on first launch when it finds `~/.claude` (once — "Not
now" is remembered; the palette's *App: Set Up Claude Code Integration* runs it
later). The hooks call `mira` by its absolute path, so they work whether or
not `mira` is on PATH; if the app moves, the next launch points them at the
new location.

This installs two skills in `~/.claude/skills/` — `/mira-diff` for you and
`mira` for the model — and wires these hooks, all calling `mira claude-hook`:

- **Notification** → the pane running that Claude session lights up with
  Claude's message (needs-permission, idle, …)
- **Stop** → "finished responding" notification when a turn completes;
  **StopFailure** → "stopped on an error" when an API error ends it
- **SessionStart** → records the Claude session id on the pane;
  **SessionEnd** → Claude exited, so a restart does not bring that session
  back (not on `/clear` or `/resume`, where it goes on in another, nor
  for an end Claude reports as `other`, such as its console window
  being closed)
- **UserPromptSubmit**, **PostToolUse**, **PostToolUseFailure** → the
  agent wall's status: working, or back to work after a permission prompt.
  The tool hooks fire on every tool call; the app answers them without a
  lookup unless some agent is waiting on you.

In a team's tab, members hand work to each other all day, so only two
things notify: a member that needs you (a permission prompt, a question)
or whose turn failed, and the lead's turn end once no other member is
working — the team has stopped. Members' turn ends, their OSC 9s and
everyone's idle reminders are silent.

A launch that finds hooks from an earlier version, which installed fewer
events, adds the missing ones — calling the same `mira` the hooks already
call.

It also puts `mira claude-statusline` in front of your
`statusLine`, because the status line is the only place Claude Code tells
your plan's limits (`rate_limits`): the wrapper keeps the latest in
`claude-limits.json` in Mirador's data directory, then runs your own
status line command with the same input, so what you see is unchanged. Your
command becomes `"<mira>" claude-statusline --run '<your command>'`, kept
whole in one quoted argument, its other keys (`padding`, …) untouched;
`mira hooks remove` puts it back exactly. With no status line of your own,
setup adds the bare wrapper, which prints nothing; remove takes it out. A
status line that is not a `command` is left as it is. The wrapper runs
your command with `sh -c` on every platform: on Windows, Claude Code runs
the status line through Git Bash, whose `sh` the wrapper finds on the
PATH it inherits.

`/mira-diff` is the human's side of `mira diff`: typing it in a Claude Code
pane opens the same review surface, with the same arguments. It sets
`disable-model-invocation`, because an agent that wants a diff pane should
run `mira diff` rather than reach for a slash command.

`mira` is the model's. Without it a plain Claude Code session in a Mirador
pane never learns the CLI exists: the hooks only report to Mirador, and
only a team's members are told about `mira`, in their prompt. Claude loads
it when you name Mirador, `mira` or a pane, or ask it to start, message or
wait for another agent or a team, or for a card on the task board. Its body
is a one-screen map of the main commands that points at
`mira <command> --help` for the rest. Its description is the only cost in
every session; the body loads only when the skill is used. It pre-approves
no command, so each `mira` call goes through your own permission rules.

Both skills carry the same marker, and both actions only touch a file
carrying it, so a `/mira-diff` or `mira` skill you wrote yourself is left
alone by `setup` and by `remove`. Delete the marker line from an installed
one and Mirador stops managing it.

A skill rather than a `commands/mira-diff.md`: Claude Code merged custom
commands into skills and both spellings still produce `/mira-diff`, but
skills are where new work goes. Its one shell line needs Claude Code
2.1.228 or newer to run.

The hook resolves *which pane* its Claude session runs in from its
terminal: on unix, the pane whose tty it runs on, so five parallel agents
notify five different tabs correctly. A session hosted by Claude Code's
background daemon (`claude --bg`) runs on the daemon's terminal instead, and
belongs to the pane running `claude attach <job>` for it. The inherited
`MIRA_PANE` is used only where there are no ttys (Windows) — the daemon
passes on the `MIRA_PANE` of whichever pane started it to every session it
hosts, so trusting it put every tab's session on the same pane.

**Session resume**: because session ids are recorded per pane, restarting
Mirador brings each agent pane back as the shell it was, with `claude
--resume <id>` (or `claude attach <job>`) typed in for you — no keypress,
and `/exit` leaves you at a prompt, on every platform. A session you exited
before quitting is forgotten, so it does not come back: its `SessionEnd`
hook says so. A Claude Code started with `CLAUDE_CONFIG_DIR` resumes with
it set again, for that command only. On Windows, which cannot see a Codex,
Pi or OpenCode exit, their panes wait for a keypress instead — and so does
a Claude Code session that started before Mirador heard its `SessionEnd`
(saved by an older version), which may have ended unseen; once resumed,
it starts under the hook and comes back by itself after that.

**Codex, Pi, OpenCode and Antigravity.** Setup also wires each of these that is
installed — its directory exists; none is created — so a turn's end
lights its tab and its session is recorded, all through `mira agent-hook`
(nothing outside a Mirador pane). `mira hooks remove` takes each out.
The app's first-launch offer (and its palette entry) does all of them
too; its repair, when the app has moved, re-points Claude Code's alone.

- **Codex**: a top-level `notify` in `$CODEX_HOME/config.toml`
  (`~/.codex`), `mira codex-notify`, which still runs yours; remove
  puts yours back. The file is edited in place, comments and order kept,
  and one that does not parse is left alone. Codex's notify fires only
  when a turn ends, so a Codex is never working or needs-you, only idle.
  Every Codex Mirador starts gets the same notify on its command line.
- **Pi**: an extension, `extensions/mira.ts` in `$PI_CODING_AGENT_DIR`
  (`~/.pi/agent`): session start, work, and the turn's end
  (`agent_settled`), each with Pi's model and context, and a model
  change (`model_select`), which says only those. Pi asks no
  permissions, so it never needs you.
- **OpenCode**: a plugin, `plugins/mira/` in `$XDG_CONFIG_HOME/opencode`
  (`~/.config/opencode`): work, the turn's end, a permission asked, and
  at each step's end and on a model change, OpenCode's model and context
  (the step's tokens, the window from the model's limit). Every
  OpenCode on a server hears every session, so each reports only the one
  its screen shows (and, once it reported work for one, that one's end).
- **Antigravity** (`agy`): a hook named `mira` in agy's global
  `~/.gemini/config/hooks.json`, beside your own named hooks, which are
  kept; a file that does not parse is left alone. Its handlers run
  `mira agy-hook` on `SessionStart` (the conversation is recorded),
  `PreInvocation` (working) and `Stop` (idle, or a failed turn when agy
  stopped on an error). agy has no hook for a permission prompt, so it
  never shows as needing you, and none reports its context. The same
  `SessionStart` hook gives an Antigravity role its prompt (section 6).

A Pi's or an OpenCode's model and context are what its status bar and
`agent activity` show (an Antigravity agent has neither to show); neither reports its tokens, tool calls, cost,
tasks, subagents or plan limits.

Like the skills, these files carry a marker, and a file of your own is
left alone.

## 3. Run commands the human can watch (and interrupt)

```bash
PANE=$(mira run "npm run dev")          # visible command pane, 🤖 chip
mira run --wait "npm test"              # blocks; prints clean output;
echo $?                                  # exits with the command's code
mira run --wait --quiet "npm test"      # human-watching variant
mira runs                                # history: status, duration, command
mira read-screen --pane "$PANE"         # what's on that pane's screen
mira send-input --pane "$PANE" $'\003'  # Ctrl-C it
```

`run --wait` makes Mirador a drop-in observable executor: same output, same
exit code as running it yourself — but the human sees every line live and
can Ctrl-C in the pane (you'll observe the interrupted exit). Completion
fires a notification automatically.

## 4. Test the page you are building, in the browser pane

The browser pane is a real browser the human watches while you drive it.
Use it to check a web change the way a person would: load the page, use
it, wait for it, read its errors.

```bash
mira run "npm run dev"                 # the dev server, in a pane the human sees
mira browser open localhost:5173       # returns once its page has loaded
mira browser snapshot                  # what is on the page, with ids to act on:
# Sign in — http://localhost:5173/
# [1] <h1> "Sign in"
# [2] <input> "email" type=email value=""
# [3] <input> "password" type=password value=""
# [4] <button> "Sign in" type=submit
mira browser fill 2 "ada@example.com"  # sets a value at once
mira browser type 3 "hunter2"          # key by key, for pages that listen to keys
mira browser press Enter               # submits the form, as a browser does
mira browser wait --url /dashboard     # instead of sleeping
mira browser wait --gone .spinner
mira browser text main                 # what the page says (a snapshot lists
                                       # only what you can act on)
mira browser console --errors          # what went wrong on this page
mira browser network --failed         # which of its requests failed
mira browser network 3                 # one of them in full: headers, bodies
mira browser storage                   # its cookies, localStorage, sessionStorage
mira browser eval "document.title"     # anything else, as JSON
mira browser screenshot                # a PNG of what the pane shows; prints its path
```

The commands. All but `open` take `--pane <id>`; without it they go to
the active tab's browser pane, else the one used last:

- `open <url> [--tab]`, `navigate <url>`, `back`, `forward`, `reload`.
  `open` waits for the pane to be drawn (up to 5 s; it fails if it never
  is) and then for its page to load (up to 10 s more; past that it
  returns the pane anyway). `navigate` and the others return at once.
  `localhost:5173`, `127.0.0.1:8000` and other loopback hosts open over
  http; any other host without a scheme gets https; `/path`, `?query` and
  `#hash` are taken against the current page.
- `snapshot`: title, URL and up to 400 elements, each with an id that
  stays the same on that page. A select lists its options.
- `click <target>`, `fill <target> <value>`, `type <target> <text>`: a
  target is a snapshot id or a CSS selector. `fill` sets a value at once
  (a select takes an option's value or text). `type` sends keydown,
  keypress, input and keyup per character, typing at the cursor and
  replacing a selection as a person would; a field or editable element
  (`contenteditable`) it has to focus gets the cursor at the end of its
  text, so there it appends. `change` comes
  only when the field loses focus.
- `press <key> [--target <t>]` (a field or editable element it focuses
  gets the cursor at the end): Enter, Tab, Escape, Backspace, Delete,
  Space, the arrows, Home, End, PageUp, PageDown, a letter or digit, with
  `Shift+`, `Control+`, `Alt+`, `Meta+`. Enter in a form's field submits it
  by the browser's rule (through its default button, if it has one); Tab
  moves focus.
- `text [selector]`: the visible text of an element, or of the page, as
  laid out; long text stops at 100,000 characters, saying how many more.
- `wait <selector>`, `wait --text <text>`, `wait --url <part>`,
  `wait --gone <selector>`, each with `--timeout <secs>` (default 10). Met,
  it says so in a line ("#result is shown"); on a timeout it says what it
  waited for and what the page showed instead.
- `console [--errors] [--clear]`: console output, uncaught errors,
  unhandled rejections and failed loads, oldest first, or "(no errors)" /
  "(no console output)". Exits 0 whatever it shows.
- `network [--failed] [--url <part>] [--clear]`: the page's fetch and
  XHR requests, oldest first, a line each: id, method, status (or why it
  failed: `network error`, `aborted`, `timed out`), time taken and URL.
  `--failed` keeps those with no response or a status of 400 and up,
  `--url` those whose URL contains the part. "(no requests)" /
  "(no failed requests)" when there are none. Exits 0 whatever it shows.
- `network <id>`: one request from that list in full, as a browser's
  developer tools show it: status, type, time taken, then the request's
  and the response's headers and bodies, as sent and received. A body
  past 20,000 characters is cut there, saying how many bytes were left
  out. An id not on the page is an error: the list starts again on
  each page load.
- `storage`: what the page keeps, in three sections: the cookies the
  browser sends to it — HttpOnly ones too, read from the browser rather
  than `document.cookie` — each with its domain, path, expiry (or
  `session`) and flags; then its origin's localStorage and
  sessionStorage, sorted by key, up to 100 entries each. A cookie's value
  past 2,000 characters is cut, a stored one's past 1,000. An area the
  page may not use (an opaque origin, `about:blank`) says why, and the
  others still show.
- `eval <js>`: the result as JSON; a Promise is awaited.
- `screenshot [--out <path>]`: a PNG of the part of the page the pane
  shows, at screen resolution, written to `--out` or else to a new file
  in the temp directory; prints the path. A pane that is hidden — on the
  board, in another tab, the window minimised — is captured as its page
  is now. macOS and Windows only.

What to know:

- The key and mouse events are synthetic (`isTrusted` is false). A few
  pages ignore them.
- The console log belongs to the page: a navigation or a reload starts it
  empty, so read it before moving on. It keeps the last 500 entries.
- `network` sees what the page's own scripts ask for — `fetch` and
  `XMLHttpRequest` — and nothing else: not the document itself, its
  images, scripts or stylesheets, whose failures show in `console`
  ("Failed to load <img> …"). Its log is the page's too: a navigation
  starts an empty one. It keeps the 200 most recent requests, and each
  body up to 20,000 characters.
- An answer is at most 1 MB, and a command waits up to 10 s for it
  (`wait`: its `--timeout`).
- The URL a pane reports is the last page that finished loading: a
  single-page app's `pushState` routes do not change it. `eval
  location.href` does see them.
- A pane opens web pages only: http, https and `about:blank`, never
  Mirador's own (`tauri://`, its dev server). The page gets **no** access
  to Mirador's commands, so a malicious page cannot drive your terminal.

### Signed-in pages: log in, then hand over

A page behind a sign-in needs the human once. Ask them to sign in in the
browser pane — never type their credentials yourself — and then drive it:

```bash
mira browser open localhost:5173/login   # then ask the human to sign in there
mira browser storage                     # is the session cookie there?
mira browser network --failed            # a 401 says it is not, or has expired
```

Browser panes share one browser store. Cookies hold across navigations,
in every browser pane, the ones opened later too, and across a quit and
relaunch: a cookie with an expiry lasts until it expires, and a session
cookie (one with none) ends with the app. localStorage lives in the same
store, so it should hold the same way, though no test pins it.
sessionStorage belongs to one pane and ends with it: a page that keeps
its token there needs the sign-in done in the pane you will drive. So
one sign-in kept in a cookie serves every pane until it expires or the
page signs out.

## 5. Show the human what you changed

```bash
mira diff                      # uncommitted changes, in a reviewable pane
mira diff --staged             # the index against HEAD
mira diff 0e47a2c              # one commit
mira diff main...HEAD          # everything on this branch
mira diff --tab                # new tab instead of a split
mira diff --list-worktrees     # this repository's checkouts
mira diff --worktree feature/x # review another checkout than this pane's
mira diff --path src/main.rs   # only this file's changes
```

A diff pane is the review surface for a turn's work: file tree on the
left, hunks on the right, and the repository taken from the pane you ran
it in — so no path argument for the repository. Untracked files are included in the
uncommitted view, because a file git has never seen is still work you
just did. Working-tree diffs re-run whenever the pane regains focus, so
the view never lies about the current state.

When a repository has several worktrees, `--list-worktrees` names them and
marks the one the calling pane sits in; `--worktree` takes either a branch
name or a path and reviews that checkout instead. The diff pane also has a
picker in its header, so a human can move between checkouts without
reopening anything. A bare or stale (prunable) worktree is refused, since
neither has files to diff.

`--path` limits the pane to one file, with any spec: a path relative to
where `mira` ran, or absolute, and inside the repository — the app refuses
anything else. The file need not exist, since a deleted file has a diff
too. Its name is taken literally, never as a pattern. A file tree pane's
*diff* button on a changed row opens the same thing. A file renamed in
the change shows as added: the path names the new file only, so git has
no old one to pair it with.

Because the repository comes from the calling pane, `mira diff` refuses to
run outside one: from another terminal it has no way to tell which repo you
mean, and guessing would show the human someone else's work. Inside the app,
the command palette's "Git: New Diff Pane" is the same action.

Opening one when you finish a turn beats asking the human to scroll your
transcript.

```bash
mira graph                     # the commit graph, in a reviewable pane
mira graph --tab               # in a tab: this repository's graph, if one is open, else a new tab
```

The graph pane draws every ref's history with branch lines, and clicking a
commit opens its diff — it keeps one diff pane and retargets it, so walking
history does not bury the graph under a pane per commit. Like `mira diff`,
it takes the repository from the pane it ran in and refuses outside one.
With `--tab`, a graph of the same repository already open in some tab is
focused and its pane id printed, rather than a second one opened; without
it, a graph always opens as a split beside your pane.

```bash
mira md PLAN.md                # a markdown file, rendered, beside your pane
mira md docs/notes.md --tab    # in a tab: the file's pane, if one is open, else a new tab
```

A markdown pane shows a file as prose — a plan you keep, notes for the
human, a README — and follows it: each save reads it again, where the
reader had scrolled to. A relative path is taken from the directory `mira`
runs in. Headings, lists, quotes, fenced code and `http(s)` links render;
raw HTML shows as the text it is, and an image shows as its alt text.
With `--tab`, a pane already on that file is focused and its pane id
printed; without it, a new split always opens. It works from any
terminal, and outside a pane it splits the focused one.
`mira read-screen --pane <id>` on a markdown pane prints the text it
shows, all of it (`--lines` does not apply), so you can check what the
human sees.

```bash
mira tree                      # this pane's repository's files, with git's status, beside your pane
mira tree ../other --tab       # another directory's, in a tab: its tree's pane, if one is open
```

A file tree pane lists a repository's files — what git tracks or would,
never what `.gitignore` leaves out — each marked with git's status: M
modified, A added, D deleted, R renamed, U untracked, and a dot on a
directory with a change under it. Outside a repository it lists the
directory, hidden entries left out. Without a directory it takes the
calling pane's; a directory inside a repository shows the whole
repository, from its root. A relative path is taken from the directory
`mira` runs in. It lists again whenever the pane regains focus. A click
selects a row, and the info panel under the rows says what it is; a
double-click opens a file in the human's editor (`externalEditor`), and a
changed file's *diff* opens the diff of that file alone, as `mira diff
--path` does. The human can also drop the selected rows onto your pane,
which types their absolute paths into it, as `mira send-file` does.
With `--tab`, a pane already on that root is focused and its pane id
printed; without it, a new split always opens. A remote pane's directory
is not on this computer, so a tree from one needs a directory.
`mira read-screen --pane <id>` on a file tree pane prints the rows it
shows, a line each: `> ` before a selected one, which tells you what the
human is pointing at, then `▸` or `▾` for a folded or unfolded directory,
the name, and the status letter. A folded directory's files are left out,
as on screen. While the info panel is open, a blank line and what it says
follow, a line for each fact — or `3 selected`, with several rows:

```
> ▸ sub
    .gitignore
    clean.txt
    edited.txt M
    new.txt U

sub
Folder
1 file
```

```bash
mira settings                  # mirador.json's settings, where editorOpensIn says
mira settings --tab            # in a tab of its own
mira settings --split          # as a split of this pane
```

The settings pane lists every key of `mirador.json` by group, with what
the file sets it to, the default otherwise, and a mark on a value the key
does not take. There is only one such pane: when one is open, in any tab,
it is focused and its pane id printed, whatever the flags say. It works
from any terminal, and outside a pane it splits the focused one.

## 6. Agents with roles, and the wall

```bash
mira agent roles                              # the roles and ways this directory sees
mira agent edit [--tab]                       # a pane to edit them, and teams; --tab shows the one open on this repository (outside one, this directory)
mira agent new --role reviewer "review the auth change"   # a pane beside this one
mira agent new --tab "fix the flaky test"     # plain claude, in a tab of its own
mira agent new --harness codex "fix the flaky test"   # plain codex, beside this one
mira agent new --harness pi "fix the flaky test"      # plain pi; or --harness opencode, agy
mira agent list                               # pane, status, harness, name, model
mira agent wall                               # this tab as its agents' wall, or its splits again
mira agent wall --focus | --grid              # the wall, in that layout (never turns it off)
mira agent activity [--pane <id>]             # its tasks and subagents
mira agent trail [NAME | --pane <id>]         # what it did, turn by turn
```

`agent wall` switches the tab it runs in between its splits and the wall,
its agents' terminals, and prints the new state, `wall on` or `wall off`
(`agent_wall` answers `{"wall": true, "wallMode": "focus"}`). With `--focus`
or `--grid` it shows the wall's agents in that layout instead of
switching, turning the wall on if it is off, and prints `wall on: focus` or
`wall on: grid` (`agent_wall` with `"mode"`). Focus fits one agent's
terminal to the large tile and draws the others as thumbnails that are
never resized; Grid fits every terminal on the page shown. The same tab, not a
tab of its own: its panes keep running under the wall, `read-screen` and
`send-input` reach them as before, and the tab remembers the wall, and
which side of it (agents or tasks, `wallView` in `list-tabs --json`), across
restarts: turned on again, the wall is on the side it was left on.
Zooming one agent (`zoom_pane`) leaves the wall. The wall also shows the
tab's tools — its other terminals, browsers, diffs and graphs — after the
agents: `wallTools` in `list-tabs --json` lists them (`paneId`, `kind`:
`terminal`, `browser`, `diff` or `graph`, and `title`), and `wallPages`,
the Grid's pages, holds the agents in team order and then those tools.
`wallUrgency`, who Focus shows when none is pinned, holds agents only.

A role is a Markdown file — its frontmatter says how it starts, its body is
its prompt — and may follow a *way of working*, a playbook in `ways/` that
any role can share:

```markdown
<!-- .mirador/roles/reviewer.md -->
---
harness: claude        # or codex, pi, opencode, antigravity; Claude Code when absent
model: haiku
effort: high           # how hard the model thinks; its default when absent
way: our-way           # .mirador/ways/our-way.md, appended after this prompt
description: Reviews diffs, never edits
---
You review. Never edit files.
```

Roles come from the nearest `.mirador/roles/` at or above the pane's
directory (the repository's, committed and shared), then the config
directory's `roles/` (yours, everywhere), then `agentRoles` in mirador.json;
the same name means the first of those. Ways of working resolve the same
way. `agent roles` prints what the current directory sees, with each
role's source, and warns about anything it could not use — a file that
does not parse, an unknown field, a way nobody wrote; `--json` gives the
whole catalog, including `problem` on a role that cannot start.

`effort` goes to Claude Code as `--effort` (`low`, `medium`, `high`,
`xhigh`, `max`) and to Codex as `-c model_reasoning_effort="…"` (`low`,
`medium`, `high`, `xhigh`, `max`, `ultra` — Codex itself refuses one the
model does not support, and only some models take `ultra`); to Pi as
`--thinking` (`off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`);
to Antigravity as `--effort` (`low`, `medium`, `high`, `xhigh`, `max`);
OpenCode takes none. Lower case
only: any other value is the role's `problem`, which names the accepted
ones, and the role is listed greyed out until it is fixed.

`profile` (Codex only) goes to Codex as `--profile`: your own
`<name>.config.toml` beside Codex's `config.toml` (Codex 0.164 refuses the
older `[profiles.<name>]` table), for what a role cannot say itself — an
approval policy, a sandbox, a provider. A Claude Code role with one, and
a repository's role with one (a profile can turn the sandbox off, so it is
yours to pick), report it as their `problem`.

A Claude Code role may also list what it is allowed: `mcp: [names]`,
`plugins: [names]`, `skills: [names]` (only those; `[]` is none; absent is
everything) and `tools: { allow: [...], deny: [...] }` in Claude Code's
permission syntax. They become one settings file passed with `--settings`
(`allowedMcpServers`, `enabledPlugins`, `skillOverrides`, `permissions`),
kept with the pane so a resume passes it again. `skills` and `plugins`
first ask `claude` itself what exists, in the agent's directory; an
unknown name stops the launch with the list. A repository's role may not
`allow` tools, and a Codex, Pi, OpenCode or Antigravity role may not use any of these
yet — both are reported as the role's `problem`.

Every Claude Code agent Mirador starts — a role's or plain, a team
member, one on a remote — gets a settings file, and in it `mira` rules
after the role's own `allow`: `Bash(<mira> <sub> *)` for `agent send`,
`agent wait`, `agent list`, `agent activity`, `agent history`, `agent
trail`, `agent roles`, `team list`, `team clear`, `task`, `notify`,
`read-screen` and `list-tabs`, where `<mira>` is `mira`, the app's
`mira` by its full path, and that path quoted (the team section names it
quoted; on a remote, the remote's own `mira` too). Nothing that types
into a pane or starts or ends something is among them, `team restart`
included, since a repository's role gets them as well.
`permissions.ask` holds
`Bash(<mira> agent send *--force*)` and `Bash(<mira> team clear
*--force*)`, which would answer another pane's permission prompt; ask
beats allow, so they ask even under a role's `Bash(mira *)` — and so does
a message that merely contains `--force`. `mira: false` (Claude Code
roles only, a repository's included) leaves both lists out; a
`tools.deny` rule takes back one subcommand. When the settings file is
gone on a restore, only a role that limits something (`mcp`, `plugins`,
`skills` or `tools`) loses its resume; any other agent resumes without
the file.

`agent new` splits the pane it runs in (the focused pane, from outside
Mirador), opens a shell there and types the agent into it, with the task as
the first message — so `/exit` leaves a prompt. Claude Code gets the role's
`--model`, `--effort`, `--name`, and its prompt (the role's, then its
way's) through `--append-system-prompt-file`; the session resumes like any
other, on the role's model and effort, and keeps that prompt. Codex gets
`--model`, `model_reasoning_effort`, `--profile` and the prompt as
`-c developer_instructions="…"`; it has no session Mirador can resume.
Pi gets `--model`, its effort as `--thinking` (off, minimal, low, medium,
high, xhigh, max), `--name`, and the prompt through
`--append-system-prompt`, given the file's path, whose contents it reads.
OpenCode's TUI has no flag for a model or a prompt: an OpenCode role runs
`opencode --standalone`, on a server of its own, with
`OPENCODE_CONFIG_CONTENT` holding its model (`provider/model`) and an agent
named after it, the default, whose prompt is `{file:<the prompt file>}`.
It takes no effort, and is not done on Windows yet.
Antigravity (`agy`) gets `--model` (a name `agy models` lists) and
`--effort`. It has no flag for a prompt: an Antigravity role starts with
`MIRA_AGY_PROMPT` naming the prompt file, set for that one command in the
pane's shell's own form (`MIRA_AGY_PROMPT=<file> agy` in a POSIX shell;
in PowerShell a `$env:` set and put back after, in a `try`/`finally`),
and the `SessionStart` hook `mira hooks setup` puts in agy (section 2)
gives agy that file as a system message, which it keeps in the
conversation — after a `/clear` too, the process keeping the variable. So
an Antigravity role is refused until that hook is set up; and one with a
prompt is refused in cmd, which has no way to set a variable for one
command and put its own back (a resume from a save, which drops the
variable, still goes ahead there).
Without a role, `--harness codex`, `pi`, `opencode` or `agy` starts that agent
plain instead of plain Claude Code (no other harness can be started that
way, and `--harness` with `--role` is refused: a role names its own).
Pi gets the task as an argument after `--`, OpenCode as `--prompt`, agy as
`-i` (it runs it and stays interactive). None
of the four runs on a remote yet: there, only Claude Code starts.
In a team's tab, `agent new --role` (without `--tab`) is `team add`: the
agent joins the running team as a member, told its teammates (see
*Teams*). A plain agent there, with no role, is no member.
Any Codex, a role's or plain, also gets `-c` overrides for a permissions profile, `mirador`, that
extends the one Codex would run on — your `default_permissions`, else
`:workspace` in a trusted project and `:read-only` elsewhere — with
Mirador's socket and nothing else (network only through Codex's proxy),
so its `mira` reaches the app. They are left out when your Codex config
uses `sandbox_mode` (Codex then ignores profiles), gives full access, or
cannot be read or parsed — the role's profile file first, then
`config.toml`, as Codex reads them.
A `-c` override makes Codex run in its embedded mode rather than on its
shared background server, which it says once at startup ("Running without
the shared background server"); the agent works the same, but `codex
agents` does not list it. A team member goes by its member name in `agent
list` and the app (`member`), a Codex one included. The
arguments are quoted for the pane's shell and put on one line: they are
typed, so a newline would submit half a command.

`agent list` and the wall cover every agent, not only Claude Code: on macOS
and Linux a pane whose terminal runs `codex`, `opencode`, `pi`, `agy`, `gemini`,
`amp`, `cursor-agent`, `copilot`, `aider`, `goose`, `qwen`, `crush` or
`droid` (directly, or under `node`/`bun`/`python`) is an agent for as long
as that process runs, with the `--model`/`-m` it was started with. Their
subcommands that serve rather than converse (`codex mcp-server`, `opencode
serve`, …) are not, nor `agy`'s that manage it (`agy usage`, `agy models`,
`agy mcp`, …). Only the harnesses `mira hooks setup` wires (section 2)
have a status and resume after a restart: Gemini CLI and the rest are
listed, never followed.

A Claude Code agent goes by its session's name, as `claude agents` lists
it: read from Claude Code's own session file (`~/.claude/sessions/<pid>.json`,
matched by the process on the pane's terminal, the hooks' session, or the
job a `claude attach` names), whether given with `--name` or `/rename` or
made up by Claude Code. Without one it goes by its role. The same file's
busy/idle is the status of an agent whose hooks have not reported one.

`agent activity` (or the palette's *Agents: Show Activity* in the app) reads a Claude
Code agent's transcripts: the session's tokens, context and task list
(`TaskCreate`/`TaskUpdate`, or `TodoWrite`), then each subagent under
`<session>/subagents/` with its state (`running`, `done`, or `stopped`
when the Claude Code hosting it is gone), tasks done/total, tokens,
context and run time. The hooks tell Mirador where the transcript is
(`transcript_path`), and only a `<session_id>.jsonl` path is accepted.
For a Codex agent it reads the rollout its process holds open, the one
`agent trail` reads: the model, tokens (input not from the cache, plus
output), the last call's context, and the context window Codex itself
reports. There are no tasks or subagents for Codex.
For a Pi or an OpenCode agent it gives what the agent itself last
reported, through the extension or plugin `mira hooks setup` installs:
its model, its context and the model's context window — a Pi's with
each turn, an OpenCode's at the end of each step, both on a model
change — kept until the next report that has them. Nothing else is
read for them: no tokens processed, tool calls, cost, run time, tasks,
subagents or plan limits. Those come as 0 and null with `contextOnly:
true`, which says to leave them out rather than show them as 0, and the
text output prints only the model and the context. Until one has
reported its context it has no activity. An Antigravity agent never
has any: its hooks report no context.

Each summary in it — the session and every subagent — carries `costUsd`
and `unpriced`. `costUsd` is what its replies cost at API list prices
(`pricing.rs`, with the date they were checked), each reply at its own
model's rates for every token the transcript records: input, cache
writes, cache reads and output. On a Claude subscription it is what the
work would have cost, not what is billed. It is `null` when no reply
could be priced — always for Codex, whose prices are not known — and
`unpriced` is true when some replies had no known price and are not in
it. The plain output adds a cost column, with a `+` for a figure that
leaves replies out, and a closing line with the session and its
subagents together.

For Claude Code, `agent list` reads what the hooks reported: `working`, `needs-you` (with the
message, e.g. the tool awaiting permission), `idle`, `background` (its
turn ended with shells it started in the background still running, named
after it), or `-` before the first hook. `--json` lists those shells in `background` while the agent
works as well as once its turn ends, where the table names them only for a `background` agent;
Monitors are not counted. `--json` also adds the cwd, branch and when the status last changed,
and for a Claude Code agent here the account it runs on: `account`, its
usage row's label, and `claudeConfigDir`, null on the default account.

### Teams

```bash
mira team list --defined                 # teams this directory can start
mira team start squad "add OAuth"        # a tab of its own; the task goes to the lead
mira team start squad --host prod --dir /srv/app "add OAuth"   # every member on prod (see section 8)
mira team start squad --on prod --dir ~/api "add OAuth"   # a saved computer, in another directory there
mira team start squad --cwd ../api "add OAuth"   # in another folder here, with the team it sees
mira team start squad --skills add|skip "add OAuth"   # set up the skills it brings in the project, or start without
mira team list                           # running teams: each member's state and pane
mira team add reviewer [--name gate] [task…]  # another member, beside this pane; the task is its first message
mira team restart [member…]              # bring back exited or closed members
mira team restart --resume [--force] [member…]  # and restart running ones, each in its conversation
mira team clear [--force]                # every running member on a new conversation, the lead last
mira team save [name]                    # this team's conversations, as name (the team's by default)
mira team resume <name>                  # a tab of its own, each member back in its conversation
mira team saves                          # every save, team's and agent's, newest first
mira team cost <name> [--json]           # what it costs to start, and a turn: per member, by model, heaviest parts
mira team export <name> [-o <file>]      # the team, its roles and ways, as one file to hand to someone
mira team import <file> [--repo] [--rename <prefix>] [--yes]   # what it would install; with --yes, installs it
mira agent save [name | --pane <id>] [--as <save>]  # one agent's (this pane's by default)
mira agent resume <save> [--tab]         # beside this pane, or in a new tab
```

`team start` starts the team the calling pane's directory sees, and
every member works there. `--cwd <folder>` starts it in that folder
instead: the team is looked up in the catalog that folder sees (its
`.mirador/teams/` counts), and every member's pane works in it. A
relative folder is from where `mira` runs, as for any path you type; a
folder that is not there is refused and opens nothing. It is a folder on
this computer, so it goes with none of `--host`, `--dir` or `--on`; a
directory on a saved computer is `--on <name> --dir <path>`.

A team installed from a shop can bring skills (`skills/<skill>/` beside
its team file). A start on this computer sets up the ones a member's
role names in the project's `.claude/skills/`, where Claude Code finds
them: the project is the start's repository root, else its folder. A
skill there is open to every Claude Code session in the project, so the
start asks first. Without `--skills`, it is refused before any pane
opens, with each skill and what the project has of it: new, differs
(each file, with a diff of a text one, from the project's to the
team's), or refused (a link on the way, never written through). Then
`--skills add` writes the team's files, replacing those that differ and
deleting nothing, and `--skills skip` starts without them. An answer is
remembered for the project and the team, and holds while the team's
skills stay the same. An add always is. A skip is only when the members'
Claude Code already sees every skill the project lacks, asked as their
launch asks it: a member whose role names a skill it cannot see does not
start, and the question says so. A remembered skip is asked again once
a skill they cannot see goes missing, and a remembered add while a skill
differs, which may be your own edits, or is refused. An add is refused when a skill is
refused or the team's own copy of its skills cannot be read; a skip
still starts. A skill the team carries and no role names is never set
up, and neither is a plugin's. Nothing is set up in your own skills:
when the project is the home folder or a Claude Code account's folder,
an add is refused and says to start the team in a project. A start on a
remote sets up none. In the app, the palette asks the same after Path:
Add the skills, Start without them, or Cancel. Over the socket,
`"skills": "add"` or `"skip"` on `team_start`.

`team cost` estimates, before a team starts, what its prompts cost — the
team the calling pane's directory sees, refused as `team start` would
refuse it. Each member's layers, exactly as it starts with them, are
counted in tokens (about four characters a token) and priced at its
model's list price: what the first turn costs to write them to the prompt
cache (cache-write price), and the least each turn costs to read them
back (cache-read price). Both are lower bounds: the agent's own system
prompt and tools, CLAUDE.md, MCP tool schemas, the conversation and all
output are not counted. The plain output gives each member and the
team; a warning line when the team's start is over `teamCostWarnUsd`
(the exit code stays 0); the team by model; and its five heaviest parts.
`--json` prints the answer as the socket gives it, the weight under
`weight` (`team_cost` from the app gives the weight itself); here for
omakase, its members, models and parts trimmed to the first:

```json
{
  "weight": {
    "team": "omakase",
    "seats": [
      {
        "name": "planner",
        "role": "omakase-planner",
        "harness": "claude",
        "model": "claude-opus-5-5",
        "effort": null,
        "layers": [
          {
            "kind": "role",
            "source": "builtin:roles/omakase-planner.md",
            "tokens": 460
          },
          {
            "kind": "team",
            "source": "written by Mirador",
            "tokens": 204
          },
          {
            "kind": "charter",
            "source": "builtin:teams/omakase.md",
            "tokens": 97
          },
          {
            "kind": "teamWay",
            "source": "builtin:ways/omakase.md",
            "tokens": 343
          }
        ],
        "tokens": 1104,
        "cacheReadPerMillion": 0.2,
        "perTurnFloorUsd": 0.0002208,
        "startUsd": 0.00552
      }
    ],
    "tokens": 2829,
    "perTurnFloorUsd": 0.0003858,
    "startUsd": 0.009645,
    "warnUsd": 0.5,
    "overBudget": false,
    "unpriced": 1,
    "byModel": [
      {
        "harness": "claude",
        "model": "claude-opus-5-5",
        "seats": ["planner", "worker"],
        "tokens": 1929,
        "startUsd": 0.009645,
        "perTurnFloorUsd": 0.0003858
      }
    ],
    "heaviest": [
      {
        "kind": "teamWay",
        "source": "builtin:ways/omakase.md",
        "role": null,
        "tokensPerCopy": 343,
        "copies": 3,
        "tokens": 1029,
        "share": 0.3637327677624602
      }
    ],
    "pricesChecked": "2026-10-06"
  }
}
```

A layer's `kind` is `role`, `roleWay`, `team`, `charter` or `teamWay`. A
seat's `model` is as its role says it, `null` for the harness's default;
its `cacheReadPerMillion` is the model's cache-read price in dollars per
million tokens, which `perTurnFloorUsd` is worked out at, and `startUsd`
is the first turn's cache write; all three are `null` when the model has
no known price.

The team's `perTurnFloorUsd` and `startUsd` sum its priced seats, and
`unpriced` counts the seats they leave out; both are `null` when no seat
has a price (in v0.1.41 `perTurnFloorUsd` was always a number, `0`
then). `warnUsd` is the limit `startUsd` was held to, the
`teamCostWarnUsd` setting (0.5 by default), and `overBudget` whether it
is over it: never for a team with no price, and for one partly priced,
judged on its priced seats.

`byModel` groups the seats by harness and model (`model` `null` for the
harness's default), heaviest first: their names, tokens, and start and
floor summed, `null` for a model with no known price. `heaviest` gives
each part once, with every seat told it — a way all five members get
counts five times — heaviest first: its `kind` and `source`, `role` for a
role's prompt (roles in `mirador.json` share one source), `tokensPerCopy`
(`null` when the copies differ, as Mirador's own part does), `copies`,
their `tokens` together, and `share`, of the team's tokens from 0 to 1.

A team is `teams/<name>.md` (the repository's `.mirador/teams`, then the
config directory's): frontmatter `members` — each a `role`, with an
optional `name`, `count` (named `<name>-1`, `-2`, …) and `lead` — plus
`way`, `layout` (`grid`, `columns`, `rows`) and `description`; the body is
its charter. Each member's prompt is its role's, then a section naming the
team, its teammates and the `mira` commands to find them (by absolute
path: the agent's shell may not have `mira` on its PATH), the charter, and
the team's way of working unless the role already follows it. A Claude
member's session is named after the member.

The running team is kept with its tab (`team` on a tab of the workspace
snapshot, persisted in the session). A member is `running` while its pane
runs an agent, `exited` when the pane is back to a shell, `closed` when
the pane is gone. `team restart` types an exited member's command into its
pane only if the shell is idle (on macOS and Linux it checks the
terminal's processes; anything else on it is `busy`), and gives a closed
member a new pane beside a teammate.

`team restart --resume` restarts running members too: it ends each one's
process and starts it again in the same pane, back in its conversation,
on the Claude Code (or other harness) installed now — how a team moves to
an update. How each starts again is worked out before any is ended, and
one that cannot is left running. Each member is reported with an outcome,
and under one not restarted, why (`why` with `--json`):

- `resumed`: back in its conversation. `restarted`: started fresh, as an
  exited member is, or a running one never spoken to, which has no
  conversation yet. `reopened`: a closed member, in its new pane.
- `needs you`: waiting on a person, a menu or no input box on its screen,
  or a draft or keys typed lately in its pane (keys in the caller's own
  do not count). `working`: its turn, or shells it left in the
  background, would end with it. `--force` restarts both all the same,
  and what they were doing is lost. An agent that runs this is itself at
  work, so its own pane is `working`.
- `no conversation`: its conversation cannot be read, for the reasons
  `team save` refuses a member (below), and would be lost. `cannot
  start`: its role is gone or does not start. `not running`: its terminal
  has not started since Mirador was relaunched; show its tab once.
  `--force` passes none of these.
- `did not end`: it had not gone 10 seconds after being told to, so it
  was not started again beside itself.

A role edited since is taken as it is now: its model and limits at once;
its prompt, for Claude Code and Codex, once the conversation is compacted.
A team on a remote is refused with `--resume`, nothing touched.

`team clear` does `agent clear` for each member, teammates first and the
lead last, and reports each as
`cleared`, `not running`, `needs you` or `no harness`; `needs you` also
covers, unless `--force`, a member whose screen shows a numbered menu, or
no input box after the wait `send` makes. Under a member it did not
clear it prints why, in `agent clear`'s words (`why` with `--json`).
Keys typed lately in the caller's own pane do not stop it being cleared
(they are the person typing the command, `! mira team clear`); a draft
in its box still does, as do keys in a teammate's pane.
`team add`, `team
restart` and `team clear` act on the team of the calling pane's tab.
From a pane there that is no member's, `team restart` looks the roles up
in the team's directory, not that pane's.
`team add` gives the new member its task as its first message, as `team
start` gives the lead its, and files the task's card for it. In a team's
tab, `agent new --role` is `team add`, and so is a role opened from the
app there (+ New, a pane's menu, the palette). A member added either way
belongs to the running team, kept with its tab, never to the team's
file: the next `team start` does not have it.
On a team running on a remote, `team add` and `team restart` start the
member there, and a restart reopens it in a fresh pane rather than typing
into its old one (section 8). `agent new --role --host` in a team's tab
is refused, for now, whatever the host, the team's own included: `team
add` there is the way to add a member where the team runs.

A save is what to make before turning the computer off: running agents
survive quitting Mirador, not a restart. It is `saves/<name>.json` in the
data directory (beside `session.json`): the team, its layout and cwd, and
each member's role, harness, cwd and conversation — Claude Code's session
id, the thread id of the rollout a Codex holds open, the id Mirador
started a Pi or an OpenCode on (`--session-id`, `--session ses_…`), the
conversation an Antigravity's hook last recorded. Saving
again under a name replaces it. Nothing is saved unless every member can
be: not one exited or closed, run by Claude Code's background daemon
(`claude --bg`, whose jobs do not outlive a restart), Codex on Windows,
which cannot see a process's open files, or a Pi or an OpenCode cleared
since it started: `/new` moves it to a conversation of its own making,
whose id Mirador does not learn. Only Mirador's own clear is known: a
`/new` or a switch of session typed in the pane itself (Pi's `/resume`,
OpenCode's session list) leaves the record on the old conversation, and
the save keeps that one. `team resume` opens a team's save as `team
start` lays a team out, a team like any other from then on; each member
runs `claude --resume <id>`, `codex resume <id>` or `agy --conversation
<id>` with its role's flags,
or its Pi's or OpenCode's launch line with the saved id, its prompt
passed again, since a conversation keeps its own only until it
is compacted. A resume is refused while any pane runs one of the saved
conversations, naming it — two processes on one conversation write over
each other — and `team resume` refuses an agent's save, `agent resume` a
team's. `agent save` names a save after what the agent goes by.

Built in: Mirador ships the `omakase` team, its roles `omakase-planner`,
`omakase-worker` (Claude Code, `claude-opus-5-6`) and `omakase-reviewer`
(Codex, `gpt-6-luna`), and the `omakase` way of working
(`src-tauri/crates/cmux-core/builtin/`). They are listed with source
`builtin`, below `agentRoles` and every file: a file or entry of the same
name replaces one. The reviewer reports back with `mira agent send planner`
— nobody can `wait` on a Codex agent — and Codex's default sandbox asks
before letting it reach Mirador's socket.

A team is shared as one file. `team export <name>` writes the team the
calling pane's directory sees to `./<name>.mirador-team.json`, refused if
that file exists; `-o <file>` writes where it says, over a file already
there. A file, not stdout, because PowerShell's `>` writes UTF-16. It
holds the team's file, every role its members are and every way of
working the team or those roles follow, each as the exact text of its
file and where it came from (`repo` or `global`). What ships with Mirador
is only named: every Mirador has it, and a copy would replace the
built-in for good. A built-in team is not exported, nor a team that
cannot start, nor one with a role from `agentRoles` — move it to a
`roles/` file first.

`team import <file>` checks the whole bundle first — every name, every
file parses, every role and way it names is in it or built in — and then
shows the plan: each file, `new`, `same` (already there with the same
text) or `conflict` (there with another), and its path; the built-ins it
relies on; for each role it brings, its harness and only what it sets of
model, effort, profile, tools allowed and denied, MCP servers, plugins and
skills; and warnings, such as a file the repository has too, which it
uses instead of yours. Nothing is installed without `--yes`: the plan
ends with a line saying so and the exit code is 1. A conflict is never
overwritten; `--rename <prefix>` installs every file as `<prefix>-<name>`
and follows its references (members' roles, the team's and roles' ways;
a built-in keeps its name), and members keep the names the charter calls
them by. It goes into the config directory, or with `--repo` into the
repository's `.mirador`, where a role that allows tools or picks a Codex
profile is refused, as a repository's role always is. With `--yes` the
files are written, then the team is checked as `team start` would check
it: if it cannot start, why is printed and the exit code is 1. `--json`
prints the answer as the socket gives it, `{"plan": …, "problem": …}`,
whatever `--yes` says. Over the socket:
`{"cmd":"team_export","team":"squad"}` answers `{"bundle": "<text>"}`, and
`{"cmd":"team_import","bundle":"<text>","repo":false,"rename":null,"yes":false}`
the plan and the problem; the app reads no file it is pointed at, so a
bundle goes as its text. The agent editor does the same with Export… on a
team's page and Import… beside Teams, through the system's file dialogs.

### Team shops

```bash
mira shop list                                   # name and URL, the official one marked; --json for the data
mira shop add git@git.example.com:platform/teams.git
mira shop remove platform-teams
mira team browse                                 # every shop's teams; or one: mira team browse mirador-teams
mira team show mirador-teams/omakase-claude      # what it may do, its members, cost, flow, README and plan
mira shop open [--tab | --split]                 # the shop pane: every shop's teams, one read in full, installed
mira team install mirador-teams/omakase-claude   # the plan; --yes installs it
mira team install https://git.example.com/me/teams squad   # from a shop not added
mira shop new acme-teams                         # a new shop, with its CI; --name --description --license --maintainer
mira shop check                                  # this folder's shop by the format; --write writes index.json
mira shop check --base origin/main               # and every team changed since main raised its version
mira team publish squad ../acme-teams            # into your clone of a shop; --bump --description --no-push
```

A shop is a git repository of teams, on any host, laid out as the
official shop's README says:
[SuperHomer/mirador-teams](https://github.com/SuperHomer/mirador-teams),
listed first and always. `shop add` takes an `https://`, `ssh://` or
`user@host:path` remote, refuses any other form, fetches it, and saves it
in mirador.json's `shops` under the name its `shop.json` gives, printing
that name, its description, maintainer, license, how many teams its index
lists, and the URL. A shop whose `shop.json` or `index.json` does not
parse is refused, and so is a name or URL already listed. To change a
shop's URL, remove it and add it again.

`team browse` fetches each shop again and prints, under its name, URL
and commit, each team's name, version, license and description, and its
members with their role, harness and model, the lead marked. A member on
a role that ships with Mirador shows this Mirador's harness and model
for it: the shop's index leaves them out. A shop that cannot be fetched
or read shows its error and the others still print; the exit code is
then 1. Over the socket: `{"cmd":"team_browse","shop":null}` answers
`browsed`, an entry per shop with `name`, `url`, `commit` and `teams`,
or `error`.

`team show` (`<shop>/<team>`, or a URL and a team, as for `team
install`) fetches the shop and prints, from the team's own folder at
that commit, what you would want to read before installing it. First,
per member, what its role allows: each command it may run without
asking, a push or a merge first (a `git` or `gh` rule a wildcard ends,
as `Bash(git *)`, may push and merge); a Codex profile, which can turn
Codex's sandbox and approvals off; and the MCP servers, plugins and
skills it keeps, with each shipped skill's files, or "all of yours"
where the role lists none. Then the members with their harness and
model, and everything they are told: each role's file once, the
charter, and each way of working with who is told it. Then each skill
the team ships, its `SKILL.md` in full (instructions Claude Code
follows) and its other files by name, what the team's prompts cost (as
`team cost` estimates it, from the team's own roles and the built-ins,
nothing of yours), the flow a phase at a time, the README as plain text
(an image shows only as its alt text), and the plan `team install`
would show. Every line is printed without control characters (a tab
aside), bidi controls or zero-width characters, which would let a
shop's text draw over, reorder or hide what it says; so are
`team browse`'s, `team install`'s, `shop add`'s and the skills
question a refused `team start` prints.
`--json` prints `detail`, as `{"cmd":"shop_team","from":"mirador-teams","team":"omakase-claude"}`
answers it, each role's full file in its member's `prompt`, and
`charter`, `ways` and `shippedSkills`, every text file of a skill with
its text, one that is not text by its size alone.

`shop open` shows the shop pane, or opens one where `editorOpensIn` says
(or as `--tab` or `--split` say): one pane, as the shops are one list.
It lists every shop's teams, each fetched as it opens, a shop that
cannot be read showing why, and adds a shop by its URL as `shop add`
does. A team picked shows what `team show` prints, laid out: where it
comes from, what each member may do (and, where a role keeps no list of
MCP servers, plugins or skills, that it has all of yours), its members
with each role's file a click away, the charter, the ways of working and
every text file of each skill it ships a click away too, the cost, the flow drawn as a
sequence diagram (a lifeline per actor and member, an arrow per edge,
a band per phase with its loop), the README and the plan. Install asks
once more, then installs as `team install --yes` does, of the commit
read: a shop that moved on since is refused, to be read again. A
conflict refuses it, as there, and says to use `--rename`. A shop pane
restored at launch fetches its shops as a new one does. git's and
ssh's own prompts are off, so a shop that needs a password says it
could not be read instead of asking, though a credential helper or an
ssh agent that asks per use (a sign-in window, a Touch ID key) can
still show its own dialog for a private shop. Over
the socket: `{"cmd":"shop_open","target":"tab"}` answers its `paneId`.
In the palette: *Agents: Shop — Browse Shared Teams…*, and the last entry of
*Start Team*.

`team install` fetches the shop, reads the team's own folder and checks
that the index says what it does (the folder's files are what is
installed, never the index's description of them), then goes on as
`team import` does, with its `--repo`, `--rename`, `--yes` and `--json`.
Above the plan it says where the team comes from and what trusting it
means:

```
omakase-claude 1.0.0 from mirador-teams at 02e6eae, MIT
A team is prompts and permissions: "in the official shop" means reviewed, not safe. Read the roles before --yes.
```

A team's skills, its `skills/<skill>/` folders, install with it in
`<teams dir>/<team>/skills/<skill>/`, beside the team file (the
installed name, after `--rename`), where nothing that reads `teams/`
looks; deleting the team in the agent editor deletes that folder too.
The plan lists every file of them, scripts included, as new, the
same or a conflict, and a conflict refuses the install as any other
file's does; the files' executable bits are not carried. A plugin's
skill is only required, as `plugin:skill` in `requiredSkills`: the user
must have that plugin, and Mirador never copies or sets one up. A
start sets the installed skills up in the project, asking first (see
`team start`). With `--yes`, once installed, a pin is written beside
the team file,
`<teams dir>/<team>.shop.json` (the installed name, after `--rename`):
`{"url", "commit", "path", "version"}`, what a later update compares
with. Over the socket:
`{"cmd":"team_install","from":"mirador-teams","team":"omakase-claude","repo":false,"rename":null,"yes":false}`
answers the import's `plan` and `problem`, and `team`, `shop` (null for
a URL), `url`, `commit`, `version` and `license`.

The fetch is plain `git`, so a private shop works through your own git
credentials: a credential helper for HTTPS, ssh keys or an agent for SSH.
Mirador stores no token. It fetches where nobody would see a password
prompt, so a host that asks for one is refused, with git's error and a
hint saying which to set up. Over the socket: `{"cmd":"shop_list"}`,
`{"cmd":"shop_add","url":"…"}` (answers `shop`, `url` and `teams`) and
`{"cmd":"shop_remove","name":"…"}`.

Keeping a shop takes two commands, which run in the CLI alone, with no
Mirador and no socket, so a shop's CI can run them on Linux.

`shop check [<dir>]` (`.` by default) reads a shop's working copy by the
format and prints every problem it finds, each on its own line, then
exits 1; or one line, ``ok: shop `acme-teams`, 2 teams``. It checks that
`shop.json` parses; that everything under `teams/` but a dot-entry is a
team folder with its `README.md`, bundle, `team.json` and `flow.json`;
that the bundle is the folder's team and passes what `team import`
checks, without writing anything; that `team.json` parses and
`flow.json` holds together against the team's members, and its
`requiredSkills` names skills or a plugin's `plugin:skill`; that each
skill a role names is in `skills/<skill>/SKILL.md` or the team's
`requiredSkills`, and each skill shipped is named, has a plain name (a
plugin's skill is never shipped), and holds only files and folders with
plain names, no link and no file over 1 MB, and 5 MB in all; that the
shop's files are 20 MB in all at most, since a fetch refuses a larger
shop; and that no file of the team, its skills' included, carries a
path of one computer (`/Users/…`, `/home/…`, `C:\Users\…`, inside an
`.app`). And that `index.json` is what the team folders give, to the
byte: `--write` writes it when it is the only problem, and leaves it as
it is when anything else is wrong.

With `--base <ref>`, a team folder that differs from the ref, a file not
yet added counted, must have raised its `version` from what it was
there, compared as numbers (`1.0.10` is above `1.0.9`). A team not at
the ref is new and passes. The ref must name a commit, in a git work
tree. It is compared at its tip, not where the branch left it: on a
branch behind main, a team that main has raised since can read as
lowered here. Merging main clears it, and the workflow below never
sees it, since a pull request's checkout is its merge with the base.

`shop new <dir>` writes a new shop that passes `shop check` as written,
into a folder that does not exist or is empty: `shop.json` (the name is
the folder's unless `--name`, the license MIT unless `--license`, and
`--description` and `--maintainer`), an `index.json` with no teams,
`teams/` with a `.gitkeep`, a `.gitignore`, a README on installing from
the shop and adding a team, and `.github/workflows/check.yml`. Then it
prints what is left: `git init`, a LICENSE file for the license it
names, a push, `mira shop add`.

That workflow runs `mira shop check` on each push to main and each pull
request, with `--base origin/<base>` on a pull request. actions/checkout
fetches the pull request's commit alone, so there is no `origin/<base>`
until it is fetched, which the workflow does first. It downloads the
latest release's `mira` for Linux, unpinned: the job holds a read-only
token and no secret, so a bad binary could change only the check's
verdict. That is the trust you give Mirador when you install it.

`team publish <team> <shop-dir> [--bump major|minor|patch]
[--description <d>] [--no-push]` puts a team this directory sees into a
shop, as a pull request. You fork the shop and clone your fork yourself;
`<shop-dir>` is that clone. The team is exported as `team export`
exports it and written into `teams/<team>/`. A team new to the shop
needs `--description`, and gets version 1.0.0, a `flow.json` from you to
its lead and from the lead to each other member, and a README from its
members, both for you to write on. A team already there gets its bundle
and its version raised (`--bump`, patch by default) and keeps its
README and flow; `--description` replaces its description. The skills
its roles name go with it. A plugin's (`plugin:skill`) and Mirador's own
(`mira`, `mira-diff`) are added to team.json's `requiredSkills`, never
shipped. Each other one is copied into `teams/<team>/skills/<skill>/`
from the first place that has it: the installed team's own copy
(`<teams dir>/<team>/skills/`, where a shop's install put it), this
project's `.claude/skills/` (the repository root of the folder you run
publish in, else that folder), then each Claude Code account's
`skills/`. Publish says where each came from. A skill folder may be a
link; inside it, files must be plain files with plain names, hidden ones
and `__pycache__` and `node_modules` folders are left out, the size
caps `shop check` names apply to the shop as it would be after, and no
file may hold a path of one computer. A skill found nowhere is refused, with the places looked. `teams/<team>/skills/`
then holds exactly the skills shipped: one no role names any more is
removed (it stays in git's history). `requiredSkills` only grows: a
plugin's skill no role names any more stays in team.json until you take
it out by hand. When any skill came from somewhere other than the
installed team's own copy (this project's or an account's), publish
stops after the commit, as `--no-push` does, and says to read
`teams/<team>/skills/` in the clone before you push it: those are your
own files, never read for a shop before. The team is checked as `shop
check` checks it before anything is written, and the index is written
after.

The clone must be a git work tree with nothing uncommitted. Publish
commits the team and the index on a new branch,
`publish/<team>-<version>`, with your own git identity; then it pushes
the branch to `origin` and opens the pull request: with `gh` when
origin is on github.com and `gh` is installed, with `glab` when its host
is a GitLab one, otherwise it prints the branch to open one from.
`--no-push` stops after the commit and prints the push. The push and
the pull request run in your terminal, and may ask for your
credentials. It branches from wherever the clone is, and after a
publish the clone is left on the publish branch. So before the next
one, switch back to the default branch and bring it up to date from
the shop itself, not from `origin`: origin is your fork, and a merged
pull request lands in the shop, so a pull from origin leaves the team
out and the next publish takes it for new. With the shop as a remote
named `upstream`, `git pull upstream <branch>`; on GitHub, `gh repo
sync` updates the fork, then `git pull`. The command prints this.

### Handoffs

```bash
mira agent send <name|pane> <message…> [--force] [--now] [--title <t>] [--wait [--timeout N]]
mira agent send-queued <name|pane>            # type its queued messages now
mira agent wait <name|pane> [--timeout N]     # 0 idle, 2 needs you, 3 exited, 4 waiting on background shells, 124 timeout
mira agent clear [name | --pane <id>] [--force]  # a new conversation; this pane's agent by default
```

`send` resolves a name among the agents of the calling pane's tab — a
team member's name first, then a Claude session's, then a role's; the
first kind that matches must match exactly one pane — or takes any pane id.
`<team>/<name>` looks the name up the same way in the tab running team
`<team>` (`mira team list` names them).

**A Codex with a thread is not typed into.** A message for a running
Codex whose thread Mirador has recorded (from its first turn on) is
handed to it with `codex queue --thread <id> --message <text>`, the
sender's header included: it runs at once when Codex is idle, and as a
turn of its own after the one at work, never as a steer; a draft in its
input box is left alone. So no screen is read, and neither the person's
draft nor Codex's turn holds the message back. `codex queue` runs with
the Codex process's own `CODEX_HOME` and PATH, and is killed after 5 s.
A Codex in a pane on a remote is handed its messages the same way, over
ssh, under the login shell's PATH and `CODEX_HOME` there (a wrong
`CODEX_HOME` finds no thread and says so, and the message is typed). The
first Codex with `codex queue` is 0.149.0.

The message is **typed** instead, as below, for every other harness, and
for a Codex before its first turn (no thread yet), one older than
0.149.0, one whose `codex queue` fails or does not answer in time, and
with `--now`, which asks for a steer. On Windows the app sees no
processes, so it never knows a Codex is running there: every message to a
Codex there is typed.

It writes the message as a bracketed paste (`ESC[200~ … ESC[201~`), every
control character but newline and tab removed so nothing in it can end
the paste, then Enter as a separate write. When the caller is an agent the
message opens with `[message from <name>, via mira agent send]`, where
`<name>` is what the recipient replies to: from another tab it is
`<team>/<name>` when the sender's tab runs a team, else the sender's pane
id. An agent
started but not yet running (just launched, resumed or restored, its
command still to reach its shell) is waited for, up to the 20 s the app
gives any agent to show up. Refused: a pane that runs no agent, the
caller's own pane, a pane whose terminal has not started, an agent that
has not started within that time, and an agent whose status is `needsYou`
unless `--force`. Unless `--force`, `send` also reads the agent's screen,
since a dialog reports no status (Codex's update prompt, an approval,
Claude Code's own questions). It refuses a numbered menu (`❯ 1. Yes`),
naming the selected row, and Pi's and OpenCode's menus by how each draws
them: Pi's project-trust question and pickers (`→ Trust`, `/resume`'s
`› dev`), OpenCode's permission prompt (`Allow once   Always allow
Reject`) and its dialogs (the command palette, `/models`, `/sessions`,
whose title row ends in `esc`), and agy's (a `↑/↓ Navigate` line, its
selected row marked `> `); Pi asks no approval for its tools. For Claude Code, Codex, Pi, OpenCode and Antigravity, it waits up to 10 s for
the input box — `❯ `, `› `, Pi's box between its last two rules over its
footer, OpenCode's ending in its `╹▀` edge, agy's `> ` between two rules
with nothing under them but its footer (its permission prompt, never seen
by Mirador yet, would come below; so does anything else, and then there
is no input box) — then refuses: without one,
the message could dismiss a welcome screen and its Enter pick from the
menu that follows.

A message is never typed into the person's draft. Unless `--force`, a
message for a Claude Code or Codex agent whose input box holds something
typed and not sent — seen by where the terminal's cursor is, after the
glyph or past it, and by whether what follows it is drawn dim, since an
empty box shows a dim placeholder — or whose pane
the person typed into in the last 2 s, is **queued** instead, and so is
any message for a pane that already has some queued, to keep their order.
A message typed to a **Codex agent at work on a turn** — its screen showing
`• Working (… esc to interrupt)` over its input box — is queued too, to go
in once the turn ends: Codex takes a message entered mid-turn as a steer,
and may drop what it was doing. Any other agent at work takes a message at
once, as before: Claude Code holds a message entered mid-turn in its
input box until its current step ends, agy queues it for after the turn.
Every message but Codex's is typed, agy's too: its programmatic inputs (`agy -p`,
`agy acp`) run an agent of their own, headless, that cannot reach the one
in the pane.
`send` answers at once: `queued for lead: the person has a draft in its
pane; it goes in once that is sent or cleared` (with `--json`, a `queued`
object: its `id`, how many are `ahead`, and `why`). The app then looks
about every half second and types the oldest once the agent is neither
working nor waiting on a person, its input box is up and empty, and the
person has not typed there for 2 s — one message a look, so each is a
prompt of its own. A queued message waits until it goes in or its pane is
closed or stops running an agent; it is held in memory, not across a
quit; while any wait, the agent's bar (and its card on the board) shows
`2 messages waiting`, and `agent list` gives the count as `queued`. While a message is being typed, keys the person presses in that
pane are held and typed after its Enter. `--force` types at once, into a
draft or a Codex agent's running turn too.

A typed message is checked after its Enter: within 2 s it has to leave
the input box (the box's first line no longer the one it was typed on;
for Pi, OpenCode and agy, which draw no glyph, the screen no longer as
it was), or a turn has to start (Codex's status line, or a hook status
the agent did not have). If not, Enter is pressed once more and it is
checked again. A message still in the box then fails the send, `typed
but not submitted: the message is still in its input box`, exit 1, and
the pane gets the attention ring, as a failed turn does. One the queue
typed is taken off the queue and not typed again, and `send --wait` on it
exits 1 saying so. Until a look shows the box without it, it counts as
the person's draft: the next messages wait behind it rather than being
pasted in with it. A screen that cannot be read proves nothing, and the
message counts as sent.

`--now` sends a message into the turn at work rather than after it, to
pause or redirect an agent. For Claude Code it presses send-now after the
Enter, when the agent is working: the key bound to `chat:sendNow` in the
`Chat` context of the `keybindings.json` of the account the agent runs
on (its `CLAUDE_CONFIG_DIR`, else `~/.claude`), the first a terminal can
type, else Claude Code's default `ctrl+x ctrl+s`; an agent on a remote
gets the default, since its file is on that machine. With that default
unbound and no other key, it is refused, saying what to bind. For Codex,
`--now` types it into the running turn as a steer rather than queue it.
Any other harness refuses `--now`, before anything is typed. Unlike
`--force` it never answers a permission prompt, and behind the person's
draft, their typing or messages already queued it is still queued — and
goes in once the agent is idle, with no key to press.

`send-queued` is the person's `--now` for what is already queued: it
types every message queued for the agent (found as `send` finds it) now,
oldest first, past the person's draft or typing — the first goes into
the draft, as `--force` would — and past the agent's work: into a Codex
agent's running turn, and for a working Claude Code followed by its
send-now, as `--now` resolves it (without one it can press, it goes in
without). It still never answers a question: an agent whose status is
`needsYou`, or whose screen shows a menu or no input box, holds them
until it shows its input box again. Only the messages queued when it is
run are pushed; one sent after waits its turn. It is refused when none
are queued. In the app, clicking an agent's `2 messages waiting` label —
in its bar or its card's header — or the palette's *Agents: Send Queued
Messages Now* on the focused agent does the same. A count made only of
messages handed to Codex cannot be pushed: Codex already holds them.

`--wait` on a queued message first waits for it to go in, then for the
turn it starts; if the timeout runs out first it says the message is
still queued (exit 124). A message handed to Codex counts as waiting
(`queued` in `agent list`, the bar's `messages waiting`) until the turn
carrying it starts, and `--wait` on it ends when that turn ends: matched
by Codex's turn id and the message's exact text (as Codex's rollout and
its notify tell them), not by which turn ends first. It exits 0 then; 2
if the agent asks a person something after the send; 3 if its Codex
stopped first; 124 at the timeout.

**After an Esc.** When the person interrupts Codex with Esc, the messages
handed to it stay with Codex, unrun, until the person's next prompt has
run; then each runs after it as a turn of its own. Waiting, or handing it
another message, releases none, and Codex's screen shows nothing pending.
The count goes on showing them, and `send --wait` waits that long, or
until its timeout.

`wait` polls `agent list` once a second and ends on a status that changed
after it started, or after it saw the agent working — so a wait begun
right after a `send` does not end on the idle from before the message. It
reads status from the hooks `mira hooks setup` wires (Claude Code's,
Codex's notify, Pi's extension, OpenCode's plugin, agy's hooks); an agent
without them only ends a wait by exiting. An agent whose turn ended with
shells still running in the background ends it with exit 4, naming them
(`dev is waiting on 1 background shell: Run the tests`), rather than
waiting for them: a shell whose end is never written would hold the wait
until its timeout. Another `wait` waits for its next change.

`clear` finds the agent as `send` does and types its harness's
new-conversation command as plain keystrokes — `/clear` for Claude Code,
`/new` for Codex, Pi and OpenCode, `/clear` for Antigravity — then Enter as a separate write; any
other harness is refused. The process keeps running, so the role's prompt (a launch flag)
holds. Refused as `send` is, except that it may name the caller's own
pane, and, unless `--force`, while the person has a draft in its input box
or typed there in the last 2 s: it is not queued. A working agent is not refused: the line queues behind its turn.

### Tasks, the board and history

```bash
mira task add <title…> [--to <name>] [--description <text>]   # a card in To do, on this tab's board or --to's agent's; prints its id
mira task move <id> <todo|doing|needs-you|done>
mira task done <id>                            # same as move <id> done
mira task list [--all]                         # this tab's cards by column; every tab's
mira recap [--hours N]                         # what every tab finished lately, and what needs you
mira next [--hours N]                          # what to pick up next, most pressing first
mira agent send <name> --card <id> <message…>  # the message is that card's
mira agent history [NAME | --pane <id> | --card <id> | --all]
mira agent board                               # this tab's wall, on its Tasks side
```

Mirador keeps a log of tasks: one line per event, kept across restarts.
It logs a task given once the start or the send has worked — `team start`
(the task, to the lead), `team add` and `agent new` with a task, `agent
send` — each with who sent it (the calling agent's name — from another
tab `<team>/<name>` or its pane id — or `you`), the agent it went to (its
team member name, else its session's, else its role's, else its
harness's: `claude`, `codex`), and
its tab and team. It logs a Claude Code agent's turn ending when its
status changes: working or needs-you to idle (or to background, its
shells still running) is done, anything to
needs-you is needs-you, needs-you back to working is a resume — that
status from its hooks or else its session file. A Codex agent has no
status, but writes each turn's end to its rollout (see *The trail*
below): on macOS and Linux Mirador follows a running Codex's rollout and
logs a turn done for each `task_complete` in it, and for each
`turn_aborted` (an interrupted turn, waiting for its next prompt). It
starts at the rollout's end when it first sees it, so a session's
history is never logged again, and reads a newer one after it (`/new`)
from its start. Codex (0.163) writes no approval request to its rollout,
so a Codex waiting on a person is never needs-you. Its status, idle once
a turn ends, comes from its notify (section 2). Pi, OpenCode and
Antigravity, once `mira hooks setup` installs their extension, plugin and
hooks, report as Claude Code does and their turns are logged the same way
— Antigravity's never needs-you, which no hook of agy's says. **Every other harness
has neither, so its turns are not logged.** An agent's exit is logged when its pane or
tab is closed, and on macOS and Linux when its process is gone from the
pane.

The log folds into cards, in four columns — To do, Doing, Needs you,
Done:

- A task Mirador gives is a card in Doing that follows its agent: Needs
  you when it asks a person, Doing again when it resumes, Done when its
  turn ends or it exits. A newer task to the same agent puts the older
  card in Done — which is how the card of an agent whose turns are not
  logged closes.
- A card written with `task add` starts in To do and moves only with
  `task move` / `task done`. A card Mirador made is not moved by hand
  (refused: its agent moves it).
- `agent send --card <id>` logs the message on that written card, in its
  history, and makes no card of its own; the card stays in its column (a
  card written for no one becomes the agent's it was sent to). An
  unknown id, an ambiguous prefix or a card Mirador made refuses the send
  before anything is typed.
- A card's title is the first line of its task, cut at a word to 80
  characters (with `…`), and its description the whole task when that
  says more. `--title <t>` on `agent new`, `agent send` and `team start`
  gives the card that title instead, the task becoming its description;
  `task add --description <text>` gives a written card one. The log keeps
  the whole task either way, and `agent history` shows its first line.

Options go before or after a title or a message, in `task add` as in
`agent send`; words after `--` are text, so a message or title with a
word that starts with `-` goes there: `mira agent send worker -- "- fix A"`.

A card's id is 8 hex characters; `move`, `done`, `--card` and
`history --card` take any prefix that names one card only. `--to` and
`agent history NAME` find the agent as `agent send` does. `task list` and
the board belong to the calling pane's tab (its team's, in a team's tab),
`--all` to every tab, and show of the Done cards only the 20 most recently
moved. `agent history` prints one line per event, oldest first: how long
ago, who to whom, how it was given and the text's first line, or how a
turn ended and how long it took (since the task, or since it resumed).
Without a name it is this tab's; with one, the tasks given to that agent
or sent by it, the moves of its cards, and its turns.

The task board is the agent wall's other side: **Tasks** in the
sidebar's view switch shows the tab's task board in place of its agents' tiles.
`agent board` turns the tab it runs in to its wall on the Tasks side and
prints `wall on: tasks` (`agent_board` answers `{"wall": true,
"wallView": "tasks"}`) — also the palette's *Agents: Task Board*. Its
old `--tab`, from when the board was a pane of its own, is still taken
and does nothing. The board's one row switches between Cards, History (newest first) and
Trail (below), its scope between this team and all agents, and its
**+ Card** writes a card (a title, a description, and an agent it is for
or no one; for an idle agent, *Add and send* sends it at once). Its
columns read Needs you, To do, Doing, Done (today's, or all of them),
and **Columns | Swimlanes** (kept per tab) turns them into a row per
agent, in the wall's order of urgency, then one for cards given to no
one; an idle agent's empty To do offers the tab's unassigned cards to
send it, and with all agents the rows group under their tabs.
A card's title opens its history, its description opens in full, its
agent's name goes to its pane. A card waiting on a person says what its
agent asks and **Open** shows the agent large on the wall; one written
for no one has **Assign ▾**, which sends it to an agent of the tab; one
in Doing has **History** and **Trail** (Trail on its agent at the turn
the card started — the first to begin since it was given), and the
failed steps of that turn. Going to an agent of this tab turns the wall
back to its tiles. It reads the log again whenever
something is appended.

`mira recap` is for coming back to agents left working: of every tab,
the cards done in the last `--hours` (24 by default; `0` is refused),
and every card in Needs you, however long it has waited, since that is
what is left for you to pick up. It groups them under their team's
name, else their tab's own title while the tab is open, else `tab
<id>` (its first 8 characters); in each group Needs you comes first,
then Done, newest first, each card with its id, agent, how long ago and
title. Nothing to show prints `(nothing finished in the last 24h, and
nothing waits on you)`. `recap` answers `{"recap": [{"tab", "team",
"title", "done", "waiting"}]}`, the two lists of cards as `task_list`
gives them. It reads the same log, so it knows only the turns the log
knows: those of the harnesses above whose turns are logged.

`mira next` says what to pick up, across every tab, most pressing first:
`answer`, each card in Needs you, the longest waiting first; `fix`, an
agent's latest card, in Doing or done within the last `--hours` (24 by
default; `0` is refused), when that agent's latest turn had failed
actions, as its trail counts them, the most recent first; `follow-up`, the To do cards an agent
wrote with `task add`, oldest first, each saying who wrote it; and
`send`, the rest of To do, oldest first. Each line has the card's kind,
id, agent (`team/name` when it is a team's), how long ago and title — a
fix also how many actions failed — and under it the command that acts on
it: `mira focus <pane>` to answer, `mira agent trail <pane>` to see what
failed, `mira agent send <pane> --card <id> "<message>"` to send a card
that has an agent (the message is logged on that card, which stays in To
do until it is moved), else `mira task list --all`. The hints name panes
by id, which works from any tab, where a name works only in its own.
Nothing to show prints `(nothing to do next: nothing waits on you,
failed, or is in To do)`. `next` answers `{"next": [{"kind", "card",
"failing"}]}`: `kind` is `answer`, `fix`, `followUp` or `send`, `card`
as `task_list` gives it, `failing` the failed actions for a fix and 0
otherwise.

The log is `tasks.jsonl` in the data directory (on macOS
`~/Library/Application Support/Mirador/`, on Linux `$XDG_DATA_HOME/mirador`
or `~/.local/share/mirador`, on Windows `%APPDATA%\mirador`). The app is
its only writer; at each start it keeps the last 30 days and at most the
newest 10,000 events, and a line a crash left half-written is skipped.
The built-in `omakase` planner puts each step up as a card for the worker
and hands it over with `--card`.

### The trail

```bash
mira agent trail [NAME | --pane <id>] [--turns N]   # its last N turns (3)
mira agent trail [NAME | --pane <id>] --detail <action-id>
```

The task log says what an agent was given and how its turns ended; the
trail says what it did. Each turn is its prompt's first line and how long
ago it began, then one line per tool call, in order: how long ago, how
long it took, `✓` done, `✗` failed, `…` still running or `-` left without
a result (interrupted), the tool, what it was about, the exit code when
it is not 0, and the call's id. What it was about: a command, the file
an edit, write or read touched, a search's pattern, a fetch's URL, a
subagent's description, and for any other tool its name and first string
input. A failed command's exit code is the one its result reports.
`--detail` prints one call in full — its input (as JSON, or the text a
tool took as its input) and its output, marked when it is an error. NAME
is found as `agent send` finds it; with neither, this pane's agent (the
focused pane's, outside one).

Nothing is copied: the trail is read from the agent's own file each time,
and holds only the summaries (the first five lines of a result); the
detail is read when asked for. So it lasts as long as that file does.

- **Claude Code**: the session's transcript, which its hooks name
  (`transcript_path`), as for `agent activity`. A subagent's own work is
  in its own transcript and not in the trail: its `Agent` call is one
  line of it.
- **Codex**: its rollout, `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-….jsonl`
  (`~/.codex` by default). Which one is not guessed from a directory and a
  start time: it is the one the Codex process, or one beneath it, holds
  open, found with `lsof` — two Codex agents started together in one
  worktree never share it — and only when exactly one is open. It is
  looked for again when the process changes or a newer rollout appears
  (`/new` starts one in the same process). Codex 0.163 runs its tools
  from a script; what the trail shows are the commands, file changes,
  searches and image views that script did, each once it has finished —
  a command still running is not written yet. **Windows has no Codex
  trail**: there is no cheap way to list another process's open files.

Once an agent exits, its pane keeps the last file it was read from, so
its trail stays readable until another agent starts in that pane or the
pane is closed. A pane with no trail answers with why, not an error:
`not an agent pane`, `no transcript found`, `no Codex session found`,
`more than one Codex session in this pane`, `Codex on Windows has no
trail yet`, or `only Claude Code and Codex agents have a trail`. An
action id the file does not hold is an error.

On the board, Trail lists the scope's agents with their harness and
status, and shows the picked one's turns newest first — its latest 20,
with *Show older turns* for 20 more, and the whole prompt on opening a
turn — each action opening to its input and output. It reads the trail
again two seconds after each read while it is shown and the window is
visible.

### Account usage

```bash
mira usage            # each harness's account, its limits, what it used
mira usage --json     # the same as data
mira usage --tab      # the usage pane, in a tab of its own
mira usage --split    # ...or as a split of this pane
```

One block per harness: how it is signed in (a subscription and its plan,
an API key, `plan or API key` when that cannot be told, or `not signed
in`) and the account's email where the
harness keeps one; then each limit window the plan reports, with how
much is used and when it resets; then the tokens used in the last 5
hours and the last 7 days, the plans' own windows, with their cost at
list prices when the login is an API key. On a plan the cost is left
out: the list price is not what a plan pays.

```
Claude Code — subscription (claude_max) · you@example.com
  weekly 64% used, resets in 2d 3h
  5h 23% used, resets in 1h 40m
  as of 14:52
  last 5h: 7.4M tokens
  last 7d: 1.0B tokens
Codex — subscription (plus)
  weekly 71% used, resets in 3d 4h
  last 5h: 260.8K tokens
  last 7d: 82.6M tokens
```

Everything but Antigravity's is read from the harnesses' own files, with
no network, and never a credential — only the shape of the login.

- **Claude Code**: the sign-in in `.claude.json` (in `$CLAUDE_CONFIG_DIR`,
  else the home directory). An `apiKeyHelper` in `settings.json` makes
  it an API key. `ANTHROPIC_API_KEY` in the app's environment does only
  if you said yes to it: Claude Code asks once and keeps the answer in
  `.claude.json` (`customApiKeyResponses`), of which only how many keys
  were approved and rejected is read. Approved: an API key. Declined: the
  plan, with `API key in env, declined`. Both, for different keys: `plan
  or API key`. Never asked: an API key, as Claude Code will offer it.
  Whether the key is set is asked of the panes' login shell (the one
  `-ilc env` run that finds their PATH, done in the background) as well
  as the app's own environment, so a Dock launch sees a key `.zshrc`
  exports; on Windows, the app's environment only. A plan's limits are
  the 5-hour and weekly windows Claude Code last gave its status line,
  which the wrapper `mira hooks setup` installs keeps (see section 2),
  "as of" when it did; a window whose reset has passed since reads 0%.
  A request the plan refused, logged in a transcript, shows its window
  as `limit reached` until it resets, unless the status line spoke
  later. With no limits yet, the account says how to get them: run
  `mira hooks setup`, or wait for Claude Code's next reply once the
  wrapper is in. An API key has no plan limits. The tokens are added up
  from the transcripts under `projects/`, subagents' included.
- **Codex**: the login in `$CODEX_HOME/auth.json` (`~/.codex`); a key
  in `OPENAI_API_KEY` counts only when that file holds no login, as
  Codex prefers its stored one. A `model_provider` in `config.toml`
  that names one of its `model_providers` (a gateway, Azure) wins over
  both, since Codex sends there instead: the login is an API key when
  the variable its `env_key` names is set (only whether, never its
  value), else not signed in, with `<VAR> not set`. The limits and the
  plan are the ones the newest rollout on that provider last recorded,
  so they are as of Codex's last turn there; a rollout from before a
  switch of provider counts its tokens but not its limits. It has no
  cost: Mirador knows no OpenAI prices.
- **Antigravity**: agy keeps its quota on Google's servers, so Mirador
  runs `agy usage --json` — a network call, agy's own — at most every 5
  minutes, in the background, and only where agy is installed (on the
  login shell's PATH or in `~/.local/bin`) and `~/.gemini/antigravity-cli`
  exists. Nothing on its stdin, killed after 5 s: an agy not signed in
  waits for a code. Its updater is off for that run
  (`AGY_CLI_DISABLE_AUTO_UPDATE=true`): on Windows it opens a console
  window. Until it has answered, or when it fails, there is no
  Antigravity row. Each bucket is a window (`weekly`), used by the share
  not left, "as of" when agy answered. agy counts no tokens Mirador can
  read, so its last 5 hours and 7 days show 0.

An account that does not talk to its maker's own API says where it does,
as `via <name> · <host>`: Codex's custom provider, or the host of
`OPENAI_BASE_URL` or, for Claude Code, `ANTHROPIC_BASE_URL`.

Codex's limits are "as of" the rollout line that carried them.

Each Claude Code config directory is an account of its own, with its
own `.claude.json`, `settings.json` and transcripts: the default
(`~/.claude`, or the app's `$CLAUDE_CONFIG_DIR`), then each in
`claudeAccounts` in mirador.json (`[{ "name": "Work", "configDir":
"~/.claude-work" }]`), then each a running Claude Code agent was started
with (its process's `CLAUDE_CONFIG_DIR`, else the directory its
transcript is under), each once. Every account carries `configDir` and
a `label` — its configured `name`, else its organization (not a personal
plan's `<email>'s Organization`), else its email's domain, else the
directory's name — and with two Claude accounts the plain output names
each: `Claude Code (Work) — subscription (claude_team)`. The status
line's snapshot is kept per account, by the `CLAUDE_CONFIG_DIR` the
status line runs under (`claude-limits.json` for the default account,
`claude-limits-<hash>.json` for another), so one account's limits never
show on another's. `mira hooks setup` wraps the status line in each:
`~/.claude`, `$CLAUDE_CONFIG_DIR` and every `claudeAccounts` directory.

The usage pane (also *App: Usage* in the palette) shows the same, a card
per account with a bar per limit window. It reads the files when it
opens and on its Refresh button, never on a timer. As with the settings
pane there is only one: when one is open, in any tab, it is focused and
its pane id printed, whatever the flags say. It comes back after a
relaunch and reads the files again.

### GPUs

```bash
mira gpu              # each GPU: how busy, its memory, who holds it
mira gpu --json       # the same as data
mira gpu --tab        # the GPU pane, in a tab of its own
mira gpu --split      # ...or as a split of this pane
```

A line per GPU with what its tool reports — how busy it is, its memory
in use out of its total, its temperature — then a line per process
holding it, by pid and name, with the memory it holds where that is
known. A reading the tool does not give is left out, never shown as 0.

```
GPU 0 NVIDIA GeForce RTX 4090 — 87% busy · 20.0 / 24.0 GiB · 71°C
  4242 python3 · 0.5 GiB
```

and on an M1 Mac:

```
GPU 0 Apple M1 — 9% busy · 0.4 GiB in use
  650 WindowServer
```

`nvidia-smi` is asked first, on any OS: NVIDIA's driver puts it on PATH
on Linux and Windows. On a Mac without it, `ioreg` gives each GPU's
utilization and the memory it has in use. Apple silicon's memory is the
system's, so there is no total, nor a temperature, and the processes are
the ones with a connection to the GPU — their names cut at 16
characters, and no memory each. With neither tool, it says no
`nvidia-smi` was found. A tool that does not answer within 5 seconds (a
wedged driver) is killed and the reason printed instead. `--json` gives
`{source, gpus, error}`, `source` being `nvidia-smi`, `apple` or `none`.

The GPU pane (also *App: GPU* in the palette) shows the same, a card per
GPU with a bar for how busy it is and its processes, the most memory
first. Unlike the usage pane it reads again on its own, two seconds after
each reading answers, for as long as it is open, its tab on screen or
not. There is only one: when one is open, in any tab, it is focused and
its pane id printed, whatever the flags say. It comes back after a
relaunch and starts reading again.

### Telegram

Talk to an agent from your phone, through a bot of your own:

```bash
mira telegram connect worker     # bridge your bot to the agent `worker`
mira telegram status             # every bridge: agent, pane, paired or waiting for /start
mira telegram disconnect worker  # end it
```

Make a bot with [@BotFather](https://t.me/BotFather) and keep its token.
`connect` reads it from `MIRA_TELEGRAM_TOKEN`, else from stdin: one
line, typed without echo in a terminal on macOS and Linux; on Windows
the variable or a pipe (`… | mira telegram connect worker`), as a
terminal there is refused. Never as an argument, where it would show in
`ps` and stay in the shell's history; one given there is refused. The
app checks it with Telegram and prints a code:

```
Send /start 3f9c0a1b2d4e to your bot from Telegram, in a private chat.
Or open https://t.me/my_bot?start=3f9c0a1b2d4e
```

The first private chat that sends it pairs with the bridge and is told
`Connected to worker`. From then on what it writes is typed into the
agent as `mira agent send` would (queued behind a draft, with
`(queued: …)` sent back; refused, with why). Back to the chat come:

- **a turn's end**, with the agent's last reply (a Claude Code's from its
  transcript, a Codex's from its `notify`), or `<agent> finished its
  turn.`;
- **a permission prompt**, with its tool and what it is about.

Long replies are split into Telegram's 4096-character messages.
Answering a permission prompt from Telegram is not in this version: go
to the pane.

What keeps it yours:

- **Only the paired chat reaches the agent.** Anyone can find a bot by
  name; before pairing, nothing but `/start <code>` with the right code
  is heeded, and only from a private chat — a group would let every
  member type into the agent. After it, every other chat is ignored.
- **The token lives in the app's memory only**: never in the session,
  `mirador.json` or a log (an error that would name it shows `<token>`),
  and gone at quit. A relaunch starts with no bridges; connect again for
  a new code. A bridge also ends with its pane, with `disconnect`, with a
  new `connect` for the same agent, and when Telegram refuses the token
  (revoked in @BotFather).
- **One bot, one agent.** A second agent's `connect` with a token another
  pane bridges is refused: two bridges would steal each other's
  messages.

Over the socket: `{"cmd":"telegram_connect","to":"worker","token":"…"}`
answers `{paneId, code, bot}`; `telegram_disconnect` takes `to`;
`telegram_status` answers `{bridges: [{paneId, agent, paired}]}`, never
a token.

## 7. Workspace control

```bash
mira list-tabs                 # tabs + panes, focus markers (--json for data)
mira new-tab --command "htop"
mira split --dir column --command "npm run dev"
mira focus <pane>
mira zoom <pane>               # that pane alone, filling its tab
mira zoom <pane> --off         # the whole tab again
mira swap <pane> --dir left    # trade places with its neighbor there (left|right|up|down)
mira move-pane <pane> --onto <target> --side left  # dock it beside target (left|right|up|down)
mira move-pane <pane> --onto <target>              # ...or, without --side, trade places with it
mira rotate [--back]           # every pane of the tab one place along
mira move-tab --to 1           # the tab to the first place in the tab bar
mira equalize                  # every split of the tab in equal shares
mira layout grid               # side-by-side | stacked | grid | main-stack
mira send-file shot.png        # type its path in, as a drop does; in an SSH pane, sent there first
mira close-pane <pane>
mira close-tab <tab>           # the tab and every pane in it
mira view                      # which view is shown: tabs or board
mira view board                # every tab on one board
mira view tabs                 # back to tabs
mira quit                      # with persistSessions, terminals keep running
mira quit --end-sessions       # ...or end every one of them first
mira completions zsh           # a completion script: zsh, bash, fish, powershell, elvish
```

`rotate`, `equalize`, `layout` and `move-tab` act on `--tab <tab>`, else
the tab they run in, else the active one; `swap` and `move-pane` without
a pane move the focused one. `move-pane` moves a pane anywhere in its own
tab and gives it the focus: docked on one side of the target it takes half
the target's place, and the split it left closes up behind it. `move-tab
--to N` counts places from 1, as the tab shortcuts do (`to` from 0 on the
socket); past the last it goes last. A swapped, rotated or moved pane
takes the focus along if it had it, and every pane keeps running as it
moves. Each refuses a change that changes nothing —
no neighbor on that side, a tab of one pane, sizes already even, a target
in another tab, a tab already in that place — with an error, so a script
can tell.

The board shows every tab as a frame and every pane as a card — but a
tab showing its agent wall shows the wall in its frame, its agents or its
task board, with its cards kept under it; `wall` in `list-tabs --json`
says which tabs those are. Where a
card sits on the board and how its tab is split are separate layouts, and
neither changes the other. A pane created with `mira` lands in a free spot
of its tab's frame, and a new tab's frame lands at the centre of the view
if that is free, else in the free place beside a frame nearest to it,
else right of every frame. A person can repack every frame into rows,
in tab order, with Arrange, so a frame's place on the board is not
something to rely on.

## 8. Remote workspaces (SSH)

```bash
mira ssh hosts                     # aliases from ~/.ssh/config
mira ssh open prod                 # remote pane running `ssh -tt prod`
mira ssh open "-p 2222 user@box"   # or a full destination with options
mira ssh open prod --tab
mira ssh open prod --tab --dir '~/work/app'   # its shell starts there; quote the ~
mira ssh open --on devbox          # a saved computer: a tab on its host, in its directory
mira ssh forward 3000              # remote localhost:3000 -> your localhost:3000
mira ssh unforward 3000
```

The pane runs the *system* ssh, so agent auth, 2FA prompts, and ProxyJump
behave exactly as in any terminal. On macOS/Linux a shared ControlMaster
connection backs the forwards, so they need no second login; Windows'
OpenSSH has no ControlMaster, so each forward is its own `ssh -N -L`
process and authenticates again.

Forwarding is what makes a remote dev server reviewable: `mira ssh forward
3000` then `mira browser open http://localhost:3000` and the browser pane
renders the remote app.

Disconnects leave a plain SSH pane idle with `[press any key to
reconnect]`; restarting Mirador restores remote panes idle too — it never
re-opens an SSH session behind your back. (An agent's pane on a remote
reconnects by itself: below.)

**`mira split` of a remote pane is remote.** Splitting is a property of
the pane split: as a split of a local pane opens in its directory, a
split of an SSH pane is another shell on the same host, in the directory
its shell is in now: the one the shell reports itself (OSC 7), else the
remote's answer when asked where the pane's shell is (from `/proc`, or
`lsof`), within a few seconds. Failing both — a pane opened with no
directory, whose shell has no pid the app was told, a remote that does
not answer, Windows — it is the directory the pane was opened in
(`--dir`, or a saved computer's), or with none the home there. A split of a remote agent's pane is a shell on its host, in the
agent's directory. An agent driving `mira` should expect this: `mira
split --pane <ssh pane>` is not a local shell. `split --command` and
`run` still run here, whatever pane they come from, and `new-tab` is
local. A remote pane from an older session has no directory, so its
splits start in the home (an agent's, until restarted). On Windows, with
no ControlMaster, each split logs in again.

### Saved computers

```bash
mira computer list                                          # name, host, dir; --json for the data
mira computer add devbox --host devbox --dir '~/work/app'
mira computer update devbox --host "-p 2222 me@devbox"      # --name, --host, --dir: at least one
mira computer remove devbox
mira computer test devbox                                   # a saved one, or --host H --dir D before saving
mira computer open                                          # the Computers pane; --tab or --split
```

A computer is an entry of `computers` in mirador.json: a name, an ssh
host and the directory there. A `~` in the directory is the remote's
home; quote it, or the shell you type in expands it to its own. `~user`
is not expanded. The app reads the file at each request, and a file that
does not parse is the answer, not an empty list.

`computer test` connects as an agent's start would (BatchMode, over the
shared ControlMaster), changes nothing there, and gives up after 30
seconds. It prints three lines:

```
reached: Linux x86_64
directory: found
agents: can run there
```

or `directory: not found`, and `agents: cannot run there: <why>`. It
exits 0 when agents can run there and 1 when they cannot. A computer
not reached is ssh's error on stderr, exit 1. With `--json`, a computer
that was reached exits 0 whatever the answer, which is in `check`
(`check.agents` null when agents can run), as `run --wait --json` leaves
the exit code in its answer; one not reached still exits 1.

### Agents and teams on a remote computer

An agent, or a whole team, can run on a computer you reach by ssh. The
agents, their files and their `mira` are there; their panes, tabs,
board and every name stay here, in the one Mirador, which they reach
through a forwarded socket. A local agent messages a remote one by name,
as a teammate in its tab, or from another tab as `<team>/<name>`; from
anywhere, by pane id.

```bash
mira agent new --host prod --dir /srv/app "look at the failing job"               # plain Claude Code there
mira agent new --host prod --dir /srv/app --role reviewer "review the auth change"
mira team start squad --host prod --dir /srv/app "add OAuth"                       # every member there
mira agent new --on prod "look at the failing job"                                  # a saved computer's host and dir
mira agent new --on prod --dir ~/api "look at the failing job"                      # its host, in another directory
```

`--host` is an alias from `~/.ssh/config` or a destination, and `--dir`
the directory there the agents work in; the two go together. `--on
<name>` stands for the host and, unless `--dir` gives another, the
directory: a computer saved in mirador.json's `computers` (*Saved
computers*, above; `{ "name": "prod", "host": "prod", "dir":
"/srv/app" }`), looked up by the app in its own config, since a `mira`
on a remote has none. `--dir` with it is a directory there, read as the
saved one is (a leading `~` is the home there). `--on` is refused with
`--host`, `--dir` alone is refused, and an unknown name is refused with
the names there are; none opens a pane. `agent new` and `team start` ask
nothing and follow no pane: without `--host` or `--on` they run here,
even when run from a remote pane. (In the app, a start asks *Where* —
*This computer*, the pane's remote, or a saved computer by name — and
then *Path*; that is the person's question, not the socket's. The
socket's `start_places` request — `paneId`, and `role`, `harness` or
`team` — gives what *Where* lists: `computers` and `paneRemote`, and
when no remote can run the start, why in `unavailable`; when mirador.json
does not parse, why in `configProblem`.) The remote
needs Linux on x86_64 or aarch64 (other systems: see its `mira`, below),
ssh by key or agent (nothing answers a password prompt), and Claude
Code, installed and signed in (`claude setup-token` for agents nobody
sits in front of). Nothing of this machine's logins is copied there.

Roles and teams are this computer's: the ones the calling pane's
directory sees, as for agents here; the remote's own `.mirador` is not
read. A role's prompt and settings are worked out here and sent there,
as `~/.mirador/run/<pane>.prompt.md` and `<pane>.settings.json`. Every
agent there, role or plain, gets Mirador's hooks in its own
`--settings`, calling the remote's `mira`, so its status comes back
here whatever the remote's Claude Code settings hold (where `mira hooks
setup` was also run there, both fire). The status line is not given:
that is the person's own.

An agent's pane opens only once the remote has its `mira`, this app's
socket and the agent's files. The agent then runs there under a
*holder*: the same `mira __hold` that keeps terminals running here when
Mirador quits, started by the remote's `mira`. The holder runs
`sh ~/.mirador/run/<pane>.sh`, a script written there first: nothing is
typed into the pane, and nothing is quoted for the remote's login
shell. The script starts the person's login shell as an interactive
login shell, for the PATH their own terminal there would have (where
nvm or `npm -g` put `claude`), and that shell runs the script again with
`sh`, which goes to the directory (or says loudly there is none) and
starts `claude` with `MIRA_PANE` and `MIRA_SOCKET` set. An rc file that
execs tmux or fish takes the agent's terminal over before the agent
starts: the pane shows tmux or a fish prompt, and no agent.

The pane only looks at the agent: it runs `ssh -tt <host> '<mira>'
attach '<pane>'`. So the agent outlives the connection. When the
connection drops (wifi gone, the laptop asleep), the agent keeps
working, and the pane says `[disconnected] — reconnecting in 2s` and
reattaches by itself. It waits 2s, then 4, 8 and so on up to 30s
between tries while the host stays out of reach (ssh gives up on each
after 15s), back to 2s once a connection has held a minute. A key
retries at once. Reattached, the pane shows what the agent printed
meanwhile. A send that meets the pane between tries is refused: `<name>
on <host> is not attached right now: send again once its pane is back`.
A pane opened moments ago (by `agent new`, `team add` or a restart) has
its agent started before it attaches; a send or clear then waits for the
attach, as long as it would wait for an agent to start, rather than being
refused.
The agent's own exit shows as a command's does, `[done ✓]` or
`[exit N]`, and is not retried.

Closing the pane or its tab ends the agent there, holder and all; so
does *Quit and end all sessions*. A remote that cannot be reached then
keeps it running, and the app's log says so.
A plain quit leaves the agent running: after a restart its pane comes
back idle like any SSH pane, and a keypress reattaches to the same
agent, if it still runs. Before each attach the socket's forward is
checked, and made again if the connection it rode on is gone, so the
agent reaches this app again; if that forward fails, the pane says so.

Mirador sees no process on the remote, so a send does not wait for the
agent to be seen running, as on Windows; its status comes from its
hooks.

On the remote, `~/.mirador/bin/mira-<version> attach <pane>` (the id
from `mira agent list`; that `mira` is on no PATH there unless you put it
there) shows an agent in any terminal there and takes its keys, as its
pane does here; closing that terminal leaves the agent running. A
holder has one viewer at a time, the newest: the pane here then says
`taken by another attach` and waits for a key. With no session for
that pane there it says `mira: no session <pane> on <host>: it has
ended, or never started here`, and exits 1.

The holder's socket is in the runtime directory there:
`$XDG_RUNTIME_DIR/mirador/holders`, or `~/.mirador/holders` without one.
Two things follow:
- On a systemd remote, `/run/user/<uid>` goes when your last session
  there ends, and with `KillUserProcesses=yes` your processes go too,
  the agent's included, unless lingering is on for you:
  `loginctl enable-linger`.
- A shell startup file that sets `XDG_RUNTIME_DIR` itself sends `mira
  attach` to a different directory than the holder's, and it finds no
  session.

`team start --host` starts every member as `agent new --host` starts
one, in one tab here. Each member is told its teammates as usual, with
`mira` named by its path on the remote. A team with a member a remote
cannot run is refused, naming that member, before anything opens or
reaches the remote. Every member's files are sent before the tab opens,
and each member starts once it has, so its first status finds its pane.
A team that cannot start opens nothing here, and ends there any member
it had started.

The team keeps its host and directory with its tab, and `team list`
names the host. `team add` starts the new member there, in that
directory, as `team start` started the others, and refuses a role the
remote cannot run before anything opens. `team restart` counts a member
there as running while its pane is attached, since its agent is never
seen from here. It reopens one that exited or was closed: a fresh pane
in the old one's place (else beside a teammate), started there again,
with the old pane closed. Every member's files are sent before any pane
opens, and the members start once all their panes are in the tab. One
that cannot start is named; its seat stays on its closed pane, so the
next restart tries it again, and the others run on. It is not rerun in
its old pane: a remote pane runs again only on a keypress. So a member
whose pane is between reconnects, or idle since a relaunch, has no
terminal here and reads as exited too, although its agent may still run
there. A restart then starts it afresh, not on the conversation it had,
and ends the old agent there with its old pane.

Not done yet: Codex, Pi, OpenCode or Antigravity there; a role that keeps only some
skills or plugins (listing them runs Claude Code here, which says nothing
of the remote's); resuming a save of a member there (`team save` and `agent
save` write one, but `team resume` and `agent resume` start it on this
computer, where its conversation is not); and a Windows remote, or
Mirador on Windows driving one.

### How a remote reaches this app

```bash
mira ssh forward --app [--pane <id>]   # this app's socket, on the remote; prints its path there
```

The `mira` a remote runs is its own, never copied from this machine
(whose `mira` is built for macOS): `~/.mirador/bin/mira-<version>` on
the remote, of this app's version exactly. The first time it is needed,
the remote fetches it with `curl` (or `wget`) from that version's
release on GitHub, `mira-linux-x86_64` or `mira-linux-aarch64`, and
keeps it. Only Linux on those two is published; on any other system,
or with no network there, put a `mira` built for it at that path by
hand, and it is used as it is (`mira --version` says which version a
`mira` is).

`mira ssh forward --app`, macOS and Linux only for now, forwards this
app's socket to the pane's host over the same ControlMaster, and prints
the socket's path there: `$XDG_RUNTIME_DIR/mira-<hash>.sock` on the
remote (`/tmp` without one, or when that path would be too long for a
socket), named for this app's own socket, so it is the same path after
the app restarts. sshd makes it owner-only. A `mira` on the remote
reaches this app with `MIRA_SOCKET` set to that path. `MIRA_SOCKET`,
wherever it is set, names the socket outright, before any discovery
file; a remote has none, so without it `mira` there says Mirador is not
running. Agents started there are given it; this command is for
anything else run there by hand.

Starting agents on a computer means trusting it with this Mirador: the
forwarded socket is the whole automation socket. Whoever can act as
that user on the remote, or as root there, can drive this Mirador while
it is forwarded, `send-input` into any local pane included, which runs
commands on this machine as you. The socket's owner-only mode keeps
other users there out, not those.

## 9. Raw socket protocol

Newline-delimited JSON on the socket named in the discovery file:

```
{"id":1,"cmd":"run","command":"npm test","wait":true}
{"id":1,"ok":true,"data":{"paneId":"…","exitCode":0,"output":"…"}}
```

Verbs: `list_tabs new_tab split_pane close_pane focus_pane send_input
read_screen send_file notify run list_runs agent_session codex_thread agent_new
agent_list agent_wall zoom_pane swap_pane move_pane move_tab rotate_panes equalize_panes
apply_layout browser_open browser_navigate browser_snapshot browser_click
browser_fill browser_type browser_press browser_text browser_eval
browser_history browser_wait browser_console browser_network browser_storage
browser_screenshot ssh_open ssh_hosts
ssh_forward diff_open task_list task_add task_move recap next agent_history agent_board
agent_trail agent_trail_detail usage usage_open gpu gpu_open computer_list computer_add
computer_update computer_remove computer_test computer_open start_places
telegram_connect telegram_disconnect telegram_status`. Requests are
snake_case-tagged (`"cmd"`); responses are `{id, ok, data|error}`.

## Other agents (Codex, OpenCode, Antigravity, Gemini CLI…)

They count as agents with no setup — see section 6. For notifications,
anything that can run a shell command integrates: call `mira notify` from
the agent's finished/attention hooks, and prefer `mira run` for commands
worth watching. Wire their equivalents of Stop/Notification hooks to
`mira notify --title "<agent>" "<message>"`.

A Codex that Mirador starts (a role's, `agent new --harness codex`, a
team member, a restored pane) is given a `notify` of its own, `-c
notify=["<mira>","codex-notify","--",…]`: after each turn Codex runs it
with a JSON payload, and `mira codex-notify` records the payload's
`thread-id` on the pane (`codex_thread`), so a restart can type `codex
resume <id>` with the role's flags when the Codex is gone by then. It is
how Windows learns the thread at all; on macOS and Linux the rollout the
Codex holds open says it too. Your own `notify` from Codex's
`config.toml` (or the role's profile) runs after it, given the same
JSON, after the `--`; it never makes Codex fail, app running or not.

An Antigravity agent's conversation is the one its `SessionStart` hook
last recorded on the pane (`antigravity:<id>`): agy cannot be started on
an id of Mirador's. A restart types `agy --conversation <id>` with the
role's model and effort, but not its prompt's variable: the conversation
keeps the system message it was given at its start, and giving it again
would add it again. When agy no longer has the conversation — its
`~/.gemini/antigravity-cli/conversations` holds no `<id>.db` — the pane
starts a new agy on the same flags and says so; with no such directory it
resumes as usual. `agent clear` (`/clear`) drops the record until the new
conversation's hook records that one.
