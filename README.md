# Mirador

A cross-platform terminal for AI coding agent workflows — a lookout tower
over your agents. Inspired by [cmux](https://github.com/manaflow-ai/cmux)
and rebuilt on [Tauri 2](https://tauri.app) (Rust + React + xterm.js, PTYs
via wezterm's `portable-pty`) to run on macOS, Windows, and Linux.

The CLI command is **`mira`** ("look!").

**[superhomer.github.io/mirador](https://superhomer.github.io/mirador/)** —
downloads, the feature tour and the keybinding reference.

## Features

- **Terminal core**: tabs, horizontal/vertical splits, WebGL rendering with
  fallback, flow-controlled PTY streaming (fast `cat`s can't freeze the UI)
- **Clickable paths**: a path a terminal prints — absolute, `~/…`, or
  relative to the pane's directory, `src/main.rs:42:7` included — is a
  link when it exists. A click shows a file selected in Finder, Explorer
  or the file manager, never opens or runs it, and opens a folder. With
  `markdownClick` set to `"view"`, a Markdown file opens in a Markdown
  pane instead, in a split or a tab (`markdownOpensIn`); any other file is
  still only revealed. OSC 8 `file://` links (`ls --hyperlink`) do the
  same. Not in SSH panes: their paths are on the other computer
- **Vertical sidebar** with per-tab git branch, PR status (`gh`), listening
  port chips, cwd, and notifications
- **Agent notifications**: panes get an attention ring and tabs light up on
  OSC 9/99/777 sequences or `mira notify`; native notifications when the
  window is unfocused; notification panel on `mod+I`. In a team, only a
  member that needs you (or failed) notifies, plus the lead once the whole
  team has stopped; members' turn ends and idle reminders are silent
- **Command panes** (`mira run`): agent-launched commands run in a visible,
  interruptible pane; `--wait` returns clean output + exit code to the caller
- **Diff panes** (`mira diff`): GitHub-style review of uncommitted work,
  a commit, or a branch — file tree, hunks, and your terminal's own theme.
  A header picker switches between the repository's git worktrees;
  `mira diff --path <file>` shows one file's changes alone
- **Agent wall** (`mira agent wall`, `mod+shift+A`): a tab's splits swapped
  for its agents' live terminals in one grid — Claude Code, Codex,
  OpenCode, Pi, Gemini CLI, Amp, Aider and more, found by their process —
  each with its role, model and (Claude Code) whether it is working, idle,
  or waiting on you — an idle one also says which background shells it
  left running, until each ends; type into any of them from there. The
  tab's other panes — terminals, browsers, diffs and graphs — come after
  them as **Tools**, live too, and the sidebar lists them under the tab.
  The same key switches back, and each tab remembers its view across
  restarts. The sidebar's **Splits · Wall · Tasks · Board** switch turns
  it over to the tab's task board.
  **Agent roles** (`.mirador/roles/*.md` in the repository, or your own)
  start Claude Code, Codex, Pi, OpenCode or Antigravity with their own model, prompt
  and shared way of working (`mira agent new --role reviewer "…"`). **Teams**
  (`.mirador/teams/*.md`) start several in a tab of their own, each told
  its teammates, and stay tracked across restarts (`mira team start`)
- **Task board**, the agent wall's Tasks side (**Tasks** in the sidebar's
  view switch, the palette's *Agents: Task Board*, or `mira agent board`): what
  each agent was given and where it stands, in Needs you, To do, Doing and Done, for this team or every
  tab. Mirador adds a card whenever it gives an agent a task (`team start`,
  `agent new`, `mira agent send`) and, for Claude Code and Codex, moves it
  as the agent's turns end; agents write their own with `mira task add` and
  move them with `mira task move`. A card's title opens its history — who
  sent what, how each turn ended and how long it took — and `mira agent
  history` prints the same in the terminal; `mira recap` sums up what every
  tab finished in the last day and what waits on you, and `mira next` what
  to pick up first. Kept across restarts, 30 days
  deep. Its **Trail** shows what each agent actually did, turn by turn:
  every command with how it ended, every file it edited, every other tool
  it called, each opening to its full input and output — read from Claude
  Code's transcript or Codex's session file, never copied
  (`mira agent trail`; docs/AGENTS.md)
- **Telegram**: talk to an agent from your phone, through a bot of your
  own (`mira telegram connect worker`, the token on stdin or in
  `MIRA_TELEGRAM_TOKEN`). What you write there is typed into the agent;
  its finished turns come back with its last reply, and it tells you when
  it asks permission, which you answer at the pane. Opt-in per agent,
  paired to your one private chat with a code, and the token stays in the
  app's memory, never saved (docs/AGENTS.md)
- **Board** (`mira view board`, `mod+shift+O`, or **Board** in the
  sidebar's view switch): every tab as a frame and every pane as a card on one
  canvas — a tab showing its agent wall shows the wall in its frame instead,
  its agents' live tiles or its task board. Scroll over the focused card to scroll its content, at any zoom
  (a browser card pans away from 100%, where its page is not drawn);
  scroll anywhere else, other cards included, or drag empty board, a gap
  or a card's header, to pan, or hold ⌥ (Alt) to pan over the focused
  card too — anywhere but a browser page at 100%, which keeps its own
  scroll; pinch or Ctrl+scroll to zoom; double-click a card's header
  to fly to it at 100%. A frame's **+** adds a pane to it, **New frame** a
  tab. In the
  corner, **−** and **+** step the zoom (10% to 400%), double-clicking the
  percentage types one in, **Fit** shows everything, and **Arrange** packs
  the frames into rows, in tab order, to the window's shape. Typing
  goes to the focused pane at any zoom, and from 50% up the pointer
  reaches inside cards too: click, select text, use the mouse in a
  program. Below 50% the board is an overview, where a click focuses a
  card (the wheel scrolls it once it is focused). A browser page shows
  only at 100%, while its card is still, wholly in view and nothing
  (palette, panel, menu) is open over it. Away from that, a card shows a recent picture
  of its page rather than its URL, refreshed after it navigates and every
  few seconds while the card and the window are visible. That is on
  macOS; Windows tries, and keeps the last picture (or the URL) when it
  can't; elsewhere the card shows the URL
- **Commit graph** (`mira graph`): every branch's history with lane lines,
  refs and tags; clicking a commit opens its diff in a pane it reuses
- **Markdown panes** (`mira md <file>`, *Pane: Open Markdown File…*): a
  README, a plan or an agent's notes rendered as prose beside your
  terminals, following the file as it changes on disk — each save shows,
  where you had scrolled to. The palette lists the repository's markdown
  files, `.gitignore`d ones left out
- **File tree panes** (`mira tree [dir]`, *Pane: Open File Tree*): the
  files of a pane's repository from its root — or of its directory outside
  one — each with an icon for its type and git's status, a dot on a folder
  with a change inside, `.gitignore`d ones left out. A click selects a
  row, and *Info* under the rows says what it is: type, size, last change,
  lines added and removed. A double-click opens a file in your
  `externalEditor`; a changed file's *diff* button opens the diff of that
  file alone. Drag the selected rows onto a terminal to type their paths
  there, or do it all [from the keyboard](#in-a-file-tree)
- **Account usage**, always in the sidebar: a row per Claude Code or
  Codex account you use, and Antigravity's weekly quota, its most used limit filling up; open one for its
  plan, reset times and tokens over 5 hours and 7 days, with a cost for
  Claude Code on an API key where the model's price is known. Claude's
  plan limits come from Claude Code's status line once `mira hooks setup`
  wraps it (your own line still shows), or read "limit reached" after a
  refused request. An account on a gateway or a custom Codex provider
  says where it connects. Two Claude Code accounts — work and personal,
  each in its own config directory — are two rows, each with its own
  limits (*Several Claude accounts*, below). The Usage pane
  (`mira usage --tab`, *App: Usage*) and `mira usage` show it in full.
  Read from local files, never the network — except Antigravity's, which
  only agy can ask Google for (`agy usage --json`, every 5 minutes)
- **GPU pane** (`mira gpu --tab`, or *App: GPU* in the palette): each
  GPU's load, memory and temperature and the processes holding it, read
  again every 2 seconds. From `nvidia-smi` wherever it is installed; on
  a Mac from `ioreg`, which gives utilization and the memory in use (on
  Apple Silicon no total, temperature or memory per process). The
  sidebar's Usage section shows each GPU's load under the accounts
  (`sidebarGpu: false` hides it). Bare
  `mira gpu` prints the same
- **Scriptable browser pane**: an agent tests the page it is building —
  opens it, snapshots it, clicks, fills, types and presses keys, waits for
  it, reads its console errors, its network requests and its cookies and
  storage — while you watch, in a session you signed in to once
  (`mira browser …`)
- **Remote workspaces**: `mira ssh open <host>` panes run the system ssh
  (agent auth, 2FA, ProxyJump all work); a saved computer opens in a tab,
  and a split there is another shell on it; ControlMaster-backed port
  forwarding brings remote dev servers to your browser pane; agents and
  whole teams can run there too, their tabs and board here
- **Automation socket**: every action drivable via the `mira` CLI / Unix socket
- **Session persistence**: layout, cwds, scrollback, and browser URLs
  survive restarts and crashes
- **Config**: `~/.config/mirador/mirador.json` (hot-reloaded), Ghostty/wezterm
  theme import (`themeSource` takes `auto`, `ghostty`, `wezterm`, `builtin`
  or `none`, or a named theme: `devaslife`, `catppuccin-latte`,
  `tokyo-night`, `gruvbox-dark`, `nord`), configurable keybindings,
  command palette (`mod+K`)
- **Claude Code integration**: lights up tabs when your agent needs you,
  enables per-pane session resume, adds a `/mira-diff` skill for reviewing
  the turn's work and a `mira` skill that teaches Claude the CLI, and
  wraps your status line to keep your plan's limits, your own line still
  shown (on Windows through Git Bash, which Claude Code runs the status
  line with). Mirador offers to set it up on first launch when it finds
  Claude Code (or: palette → *Set Up Claude Code Integration*, or
  `mira install && mira hooks setup`)
- **Codex, Pi, OpenCode and Antigravity**: the same setup also lights their tabs
  when a turn ends, for each one installed — a `notify` in
  `~/.codex/config.toml` (yours still runs), an extension at
  `~/.pi/agent/extensions/mira.ts`, a plugin in
  `~/.config/opencode/plugins/mira/`, a hook named `mira` in agy's
  `~/.gemini/config/hooks.json` (yours kept) — and `mira hooks remove`
  puts each back. Codex says only when a turn ends, never that it waits
  on you; Pi asks no permissions, and agy has no hook for its own. An
  Antigravity role gets its prompt through that hook, so it needs it. The app's own repair, when it has moved, re-points
  Claude Code's hooks alone
- **Updates**: checks on launch and offers an in-app install; payloads are
  signed, so a tampered release cannot install even though the app carries
  no Apple signature. After one lands, a **What's New** pane opens itself
  once with that release's notes (`App: What's New` in the palette reopens it).
  The window's title bar shows the version you are running

## Install (macOS)

Grab `Mirador-macOS-arm64.dmg` from the
[latest release](https://github.com/SuperHomer/mirador/releases/latest),
open it and drag **Mirador.app** to `/Applications`. Or build it yourself:

```bash
npm install
npm run tauri build          # builds Mirador.app + .dmg (and the mira CLI)
```

The bundle lands in `src-tauri/target/release/bundle/`. If you use Claude
Code, the first launch offers to set up the integration — `mira` on your
PATH, the hooks, `/mira-diff` and the `mira` skill — in one click. To do it
by hand instead (the CLI ships inside the app):

```bash
/Applications/Mirador.app/Contents/MacOS/mira install   # → ~/.local/bin/mira
mira hooks setup                                        # Claude Code, Codex, Pi, OpenCode, Antigravity
```

Release builds are signed with a Developer ID and notarized by Apple, so
the first launch only asks to confirm opening an app downloaded from the
internet — click **Open**. A build you make yourself is only ad-hoc
signed; macOS won't stop it, since a local build is never quarantined.

## Install (Windows)

Grab `Mirador-Windows-x64-setup.exe` from the
[latest release](https://github.com/SuperHomer/mirador/releases/latest) —
it installs per user, so no admin prompt — or build it yourself:

```powershell
npm install
npm run tauri build     # → src-tauri\target\release\bundle\{nsis,msi}\
```

Building needs Rust (MSVC toolchain), the **Desktop development with C++**
workload from the Visual Studio Build Tools, and Node 20+. WebView2 ships
with Windows 11; on Windows 10 the installer fetches it.

`mira.exe` sits next to `mirador.exe` in the install directory. With Claude
Code installed, the first launch offers to set everything up; by hand, this
puts it on your PATH (adding the directory to your *user* PATH — open a new
terminal afterwards) and installs the hooks:

```powershell
& "$env:LOCALAPPDATA\Mirador\mira.exe" install
mira hooks setup        # Claude Code, Codex, Pi, OpenCode, Antigravity
```

**PowerShell or Git Bash?** Either — panes are ConPTY sessions, so any
shell works. Out of the box Mirador picks PowerShell 7 (`pwsh.exe`) if you
have it, else Windows PowerShell, else `cmd.exe`, and it teaches PowerShell
to report its working directory so the sidebar's cwd, git branch and PR
status light up. Nothing needs Git Bash. If you want it anyway:

```jsonc
// %APPDATA%\mirador\mirador.json
{ "shell": "C:\\Program Files\\Git\\bin\\bash.exe", "shellArgs": ["-l"] }
```

`mira run "npm test"` hands the command to whichever shell that is, so
quoting follows your shell's rules.

**Which ConPTY?** Panes run under the first `conpty.dll` Windows finds,
and that can be another program's: WezTerm puts one on PATH, with its own
`OpenConsole.exe`, and with it installed every pane runs under that one
instead of Windows' own. The two draw a resized screen differently.
`conpty` picks: `"auto"` (that, the default), `"system"` (Windows' own,
whatever is on PATH), or a folder holding `conpty.dll` and the
`OpenConsole.exe` it starts, such as WezTerm's. The Settings pane offers
every folder on PATH that has one.

```jsonc
// %APPDATA%\mirador\mirador.json
{ "conpty": "system" }
```

It applies to new panes. With `persistSessions` off the app runs panes
itself and keeps the ConPTY its first pane loaded, so there a change
applies after a restart. A value Mirador cannot use runs panes under
Windows' own. The Settings pane marks a relative name or a folder without
both files, with the reason; a `conpty.dll` that is there but does not
load falls back without a word.

Two Windows caveats: notifications only appear once the app is installed
(Windows toasts need a Start Menu entry — a bare `mirador.exe` stays
silent), and `mira ssh forward` opens its own `ssh -N -L` connection
because Windows' OpenSSH has no ControlMaster, so a password-based host
asks to authenticate a second time.

## Shell setup

Mirador renders whatever your shell prints, so the niceties people expect
from a modern terminal — inline suggestions, syntax highlighting, fuzzy
history — come from the shell, not from here. Two worth having:

**zsh** (macOS, Linux):

```bash
brew install zsh-autosuggestions
echo 'source /opt/homebrew/share/zsh-autosuggestions/zsh-autosuggestions.zsh' >> ~/.zshrc
```

Fish-style greyed-out completions drawn from your history, accepted with →.
Panes are login shells, so a new one picks it up with no restart. The path
above is Homebrew's; distro packages put it elsewhere.

**PowerShell** (Windows): PSReadLine ships with PowerShell 7 and does the
same thing once prediction is switched on.

```powershell
Set-PSReadLineOption -PredictionSource History
```

Add it to your `$PROFILE` to keep it.

Mirador deliberately implements none of this itself. A terminal emulator
cannot reliably tell where your input line starts or where the cursor sits
within it, so anything it drew would be guesswork — and it would fight a
shell that already does the job properly.

**Completing `mira` itself:** `mira completions <shell>` prints a
completion script (zsh, bash, fish, powershell or elvish). Mirador's own
zsh panes load it at the first prompt, from the `mira` on your PATH,
when your `.zshrc` runs `compinit` — Mirador doesn't turn on a
completion system you didn't. Outside Mirador, load it from your shell's
startup file:

```bash
source <(mira completions zsh)     # ~/.zshrc, after compinit
eval "$(mira completions bash)"    # ~/.bashrc; macOS's bash 3.2 can't source <(…)
mira completions fish | source     # ~/.config/fish/config.fish
```

Mirador's PowerShell panes load it themselves, from the `mira` on your
PATH. Elsewhere, add this to your `$PROFILE`:

```powershell
mira completions powershell | Out-String | Invoke-Expression
```

## Releasing

Releases are signed for the in-app updater with a minisign keypair that is
**not** the Apple code signature (there isn't one). The private key lives in
the `TAURI_SIGNING_PRIVATE_KEY` repository secret and nowhere else that
matters.

**Losing it means every installed copy can never update again** — a new key
produces payloads the installed public key rejects, so the only way back is
asking users to reinstall by hand. Keep a copy somewhere durable.

A release is cut from a draft: write the notes into
`gh release create vX.Y.Z --draft`, then push the `vX.Y.Z` tag.
[release.yml](.github/workflows/release.yml) builds both platforms, attaches
the installers and one manifest per platform —
`latest-darwin-aarch64.json`, `latest-windows-x86_64.json` — and only then
publishes the draft, so no updater ever sees a release without its manifest.
The app asks for
`latest-{{target}}-{{arch}}.json` under `/releases/latest/download/`, which
GitHub resolves to the newest release, so no workflow rewrites any config.

Each release also carries the `mira` CLI alone for Linux,
`mira-linux-x86_64` and `mira-linux-aarch64`
([build-linux-cli.yml](.github/workflows/build-linux-cli.yml)), static
against musl so that they run on any distribution, and for Windows,
`mira-windows-x86_64.exe`, the `mira.exe` the installers carry. Mirador
has no Linux app; these are the `mira` a remote computer runs its agents
with. The first time a remote needs one, it fetches the one for its
system from the release of the app's own version and keeps it as
`~/.mirador/bin/mira-<version>` (*Teams on a remote computer*, below, and
[`docs/AGENTS.md`](docs/AGENTS.md) section 8). Only the Linux ones are
fetched for now: Windows remotes are not done yet. They are named by OS
and architecture, x86_64 or aarch64 as `uname -m` spells them, and are
not updater payloads.

## Development

```bash
npm run tauri dev            # hot-reloading dev build
npm run build:cli            # release CLI only → src-tauri/target/release/mira
```

Windows is verified by CI ([build-windows.yml](.github/workflows/build-windows.yml)):
clippy, the Rust test suite, and the installers, on every push and release.
Cross-checking Windows from macOS works too:

```bash
rustup target add x86_64-pc-windows-msvc
cargo check --target x86_64-pc-windows-msvc --manifest-path src-tauri/Cargo.toml \
  -p cmux-core -p cmux-cli
```

## License

MIT — see [LICENSE](LICENSE).

Mirador is an independent implementation inspired by
[cmux](https://github.com/manaflow-ai/cmux); no cmux code is used.

## Platform status

macOS is built and verified end to end. Windows is implemented and built by
CI — ConPTY panes, a named-pipe automation socket, Win32 cwd/port
detection, per-user installers — but has not yet been driven by hand, so
treat it as beta. Linux should build, but WebKitGTK rendering and the
browser pane's child-webview positioning are unverified.

## Agents

See [docs/AGENTS.md](docs/AGENTS.md) for the full cookbook: notifications,
observable command execution, browser automation, hooks, and the socket
protocol.

## Default keys

Plain Ctrl belongs to the program in your pane (Ctrl+C interrupts, Ctrl+D
is EOF), so outside macOS the app's own keys live on Ctrl+Shift. Ctrl+Alt
is avoided for letters — it *is* AltGr on international keyboards — so the
pairs macOS spells with Shift take a second letter instead.

| macOS | Windows / Linux | Action |
|---|---|---|
| ⌘T / ⌘W | Ctrl+Shift+T / Ctrl+Shift+W | new tab / close pane |
| ⌘⇧W | Ctrl+Shift+Q | close tab |
| ⌘D / ⌘⇧D | Ctrl+Shift+D / Ctrl+Shift+E | split right / down |
| ⌘G | Ctrl+Shift+G | diff pane for this repo |
| ⌘⇧A | Ctrl+Shift+A | agent wall on / off |
| ⌘⇧O | Ctrl+Shift+O | board / tabs view |
| ⌘0 | Ctrl+Shift+0 | board: show everything |
| ⌘⌥arrows | Ctrl+Alt+arrows | focus pane by direction |
| ⌘⌥⇧arrows | Ctrl+Alt+Shift+arrows | swap pane with its neighbor |
| ⌘1…9 | Alt+1…9 | jump to tab |
| ⌘K | Ctrl+Shift+K | command palette |
| ⌘I | Ctrl+Shift+I | Inbox |
| ⌘B | Ctrl+Shift+B | toggle sidebar |
| ⌘C / ⌘V (menu) | Ctrl+Shift+C / Ctrl+Shift+V | copy / paste |
| ⌘F | Ctrl+Shift+F | find in the focused terminal (Settings: its search) |
| ⌘= / ⌘- | Ctrl+= or Ctrl+Plus / Ctrl+Minus | zoom the terminals in / out |
| — | Ctrl+0 | reset the terminals' zoom |

The palette also rotates a tab's panes, evens out their sizes, and lays
them out side by side, stacked, as a grid, or as one main pane beside a
stack (`rotate_forward`, `rotate_back`, `layout_even`,
`layout_side_by_side`, `layout_stacked`, `layout_grid`,
`layout_main_stack`), unbound until you bind them.

Drag a tab in the sidebar to put it elsewhere in the list; the tab
shortcuts follow the new order. Off the board, drag a pane by the grip at
the middle of its top edge onto another pane of its tab: its middle swaps
the two, near one of its edges docks the pane on that side, taking half
its place. Both are kept in the session. From a script, `mira move-tab`
and `mira move-pane` do the same.

All rebindable in `mirador.json`, where `+` and `-` are spelled `plus` and
`minus` (`"ctrl+plus"`). The zoom keys are Windows Terminal's: plain Ctrl
with them types nothing a shell needs. Plus is the numpad's, or Shift and
whichever key makes `+` on your layout.

In a pane running Claude Code, Shift+Enter starts a new line, as it does
in Claude Code elsewhere, instead of sending the message: Mirador sends it
as Alt/Option+Enter, which Claude Code reads as a new line. In a shell or
another agent, Shift+Enter is Enter, as before.

### In a file tree

While a file tree has the keyboard, these are its own, and not rebindable:

| macOS | Windows / Linux | Action |
|---|---|---|
| ↑ / ↓, Home / End, PgUp / PgDn | the same | move to a row |
| Shift with any of those, or Shift+click | the same | select every row from where the selection started |
| ⌘click | Ctrl+click | add a row to the selection, or take it out |
| → / ← | the same | unfold a folder, then go to its first row / fold it, then go to its parent |
| Enter, or double-click | the same | open the file in your `externalEditor`; fold or unfold a folder |
| `d` | the same | diff of a changed file |
| a letter, or the start of a name | the same | go to the next row that starts with it |
| Space | the same | select the current row alone |
| ⌘C | Ctrl+C | copy the selected paths, relative to the tree's root, one per line |
| ⌘⌥C | Ctrl+Alt+C | the same, as absolute paths |
| ⌘Enter, or drag onto a terminal | Ctrl+Enter, or drag onto a terminal | type the selected absolute paths into a terminal |
| Esc | the same | clear the selection; again, back to the terminal |

With several rows selected, Enter and `d` act on the current one alone, the
last you moved to or clicked. Letters typed within half a second of each
other make one name, so a `d` in the middle of one is a letter, as is
Shift+D; so is a `d` on a folder or an unchanged file.

⌘/Ctrl+Enter types into the terminal of the tab that last had the
keyboard, a drag into the one you drop on, a tile of the wall included.
Both do what dropping files from Finder or Explorer does, and the keyboard
stays in the tree. Paths are quoted for the shell. An SSH pane gets a copy
of each file, sent to its remote, and the copy's path is typed; it refuses
a folder, and with one selected sends nothing. From Windows, sending to an
SSH pane is not supported yet.

`"fileTreeIcons": false` in `mirador.json`, also in Settings, takes the
icons off the rows.

### The menu bar (macOS)

On macOS the menu bar lists every palette action by area — Mirador, File,
View, Pane, Agents, Git, then Window — each with its shortcut. The
shortcuts come from `keybindings`, so a key you rebind shows there as soon
as `mirador.json` is saved. Copy and paste stay the Edit menu's.

Because the menu takes whatever key a page does not, the shortcuts also
work while a browser pane has focus, which they did not before. Windows and
Linux have no menu bar: their keys are the keymap's alone.

### Zoom

The zoom keys, and Ctrl + wheel over a terminal, zoom every terminal's
text a point at a step. The size is kept in `mirador.json` as `fontSize`
(6–72), so it outlives a restart and shows in *App: Settings*; *View:
Reset Terminal Zoom* (Ctrl+0, or the palette on macOS, where ⌘0 fits the
board) removes it again. A program in the terminal that reads the mouse,
such as tmux or vim with the mouse on, gets Ctrl + wheel itself; the keys
still zoom there. On the board, Ctrl + wheel zooms the board, as before.

`uiScale` sets the size of the whole window — sidebar, panes and
terminals alike — as a browser's page zoom does. `1` is the standard
size; it takes 0.75–1.5, and terminal zoom still works on top of it. A
browser pane's page keeps its own size.

```json
{ "uiScale": 1.25 }
```

On macOS, Option types the character your layout puts there — `[ ] { } |`
on Swiss, German, French and other non-US layouts — rather than acting as
Meta. If you'd rather have readline's Alt+B / Alt+F word motions and don't
need Option for characters:

```jsonc
// ~/.config/mirador/mirador.json
{ "macOptionIsMeta": true }
```

## Where new tabs open

New tabs open in your home directory. Point them somewhere else with
`defaultCwd`:

```jsonc
// ~/.config/mirador/mirador.json
{ "defaultCwd": "~/Workspace" }
```

`~` and `~/…` expand; anything else must be an absolute path. A path that
isn't a directory is ignored (with a line on stderr) and the home directory
is used instead. Like `shell`, the key is read per tab, so an edit applies
to the next one without a restart.

Splits are unaffected — `mod+D` keeps inheriting the directory of the pane
you split, which is almost always what you want. `defaultCwd` fills in only
where there is nothing to inherit: a new tab, the first pane on a fresh
install, and the tab Mirador recreates when you close the last one. A
restored session keeps each pane's own saved directory.

On Windows, a pane never starts in the Windows folder (`C:\Windows`) or
its `System32`: one saved there starts in `defaultCwd` or your home folder
instead, and Mirador leaves that folder when it starts.
`"allowSystemFolder": true` lets panes start there.

## The sidebar's and Focus's widths

Drag the sidebar's right edge, or the edge between the agent Focus shows
large and the column beside it, and the width you leave is kept in
`mirador.json`; a double-click on an edge goes back to the default. The
same two keys, in pixels, are in *App: Settings* to type exactly:

```jsonc
// ~/.config/mirador/mirador.json
{ "sidebarWidth": 300, "focusRailWidth": 520 }
```

`sidebarWidth` takes 160–600 (248 by default), `focusRailWidth` 150–1600
(by default about a third of the wall, never under 240). A hand-edited value outside the
range is brought into it. However wide the column is set, a narrow window
keeps the agent shown large at least 240 pixels wide.

The column can go elsewhere: the wall toolbar's **Rail** control, in Focus,
switches between **Right** (the column, as above), **Top** — the other
agents and tools as tabs in the header of the one shown large, beside its
name — and **Bottom**, a centered row of tabs under it, the one shown
large among them. A tab is a status mark, a name and how long it has been
in that state; clicking it shows that agent large. The choice is
`focusRailPosition` (`"right"`, `"top"` or `"bottom"`), also in
*App: Settings*.

The sidebar's Usage section shows this computer's GPUs under the accounts,
a line each. `"sidebarGpu": false` hides them, and they are no longer
read; it is also in *App: Settings*.

## Several Claude accounts

Claude Code keeps each account in a config directory of its own, picked
with `CLAUDE_CONFIG_DIR` (`alias claude-work='CLAUDE_CONFIG_DIR=~/.claude-work claude'`).
Usage shows each as its own row — sidebar, Usage pane and `mira usage` —
with its own plan, limits and tokens, named so the two can be told apart:
the name you gave it, else its organization or email domain, never the
whole email. The accounts shown are:

- the default one, `~/.claude` (or the app's own `CLAUDE_CONFIG_DIR`);
- each in `claudeAccounts` (in the sidebar, like any account, once it is
  signed in or used);
- each a running Claude Code agent was started with, found from its
  process's `CLAUDE_CONFIG_DIR` (macOS and Linux) or the transcript its
  hooks report.

```jsonc
{ "claudeAccounts": [{ "name": "Work", "configDir": "~/.claude-work" }] }
```

`mira hooks setup` sets up the hooks, skills and status line in each:
`~/.claude`, `$CLAUDE_CONFIG_DIR` and every `claudeAccounts` directory
(the app's *Set up* also the ones agents run in), since each has its
own `settings.json`. An agent off the default account says which it is
on in its status bar.

## Where the editor, diffs and the graph open

Opened from the app — the palette, a frame's + menu, the wall — the roles,
ways and teams editor gets a tab of its own, and a diff or the commit
graph a split beside the focused pane. Three keys change that, each
`"tab"` or `"split"`, the values of a custom command's `target`:

```jsonc
// ~/.config/mirador/mirador.json
{ "editorOpensIn": "split", "diffOpensIn": "tab", "graphOpensIn": "tab" }
```

Any other value is ignored for the default (`editorOpensIn` `"tab"`, the
other two `"split"`), and an edit applies at once. In a tab, the editor or
a graph already open on the same repository (for the editor outside a
repository, the same directory) is shown again instead of a second one; a
diff always opens a new pane, and so does a split. The `mira` commands
ignore these keys and keep their own `--tab` flag — which reuses the same
way: `mira graph --tab` and `mira agent edit --tab` focus the graph or
editor already open on that repository and print its pane, and open one
only when there is none.

A Markdown file whose path a terminal prints is revealed when clicked,
as any other file. `markdownClick` set to `"view"` opens it in a
Markdown pane instead, as `mira md` does, and `markdownOpensIn` says
where: `"split"`, the default, beside the pane clicked, or `"tab"`, which
shows a pane already on that file again. A file that only looks like
Markdown — a `notes.md` linked to a script — is still only revealed.
Settings shows `markdownOpensIn` only once `markdownClick` is `"view"`.

```jsonc
{ "markdownClick": "view", "markdownOpensIn": "tab" }
```

## Opening a pane in your editor

*Pane: Open in Editor*, in the palette and a pane's right-click menu, opens
the pane's directory — the one the sidebar shows — in your own editor:
VS Code's `code` unless `externalEditor` names another command. It may
carry arguments, split on spaces, and the directory goes last:

```jsonc
// ~/.config/mirador/mirador.json
{ "externalEditor": "subl -n" }
```

On macOS and Linux the command is looked up on the PATH your shell gives
your panes, not the one the app was launched with, so an editor on yours
is found from the Dock too; on Windows, `code` finds VS Code's `code.cmd`.
A pane on a remote computer has no directory here, and cannot open.

## Agent roles and the agent wall

A role is a named way to start an agent — Claude Code, Codex, Pi or
OpenCode, its own model and effort, and its own instructions — written as
a Markdown file: the frontmatter says how it starts, the body is its
prompt.

```markdown
<!-- .mirador/roles/reviewer.md -->
---
model: haiku
effort: high
way: our-way
description: Reviews diffs, never edits
---
You review the diff. Never edit files; be terse.
```

```markdown
<!-- .mirador/roles/coder.md -->
---
harness: codex
model: gpt-5
way: our-way
---
You implement what the plan says, one step at a time.
```

`effort` is how hard the model thinks: Claude Code gets it as `--effort`
(`low`, `medium`, `high`, `xhigh`, `max`), Codex as
`model_reasoning_effort` (the same, plus `ultra`, which only some models
take), Pi as `--thinking` (`off`, `minimal`, `low`, `medium`, `high`,
`xhigh`, `max`), Antigravity as `--effort` (as Claude Code); OpenCode
takes none. Absent, the harness's default. Any
other value, upper case included, greys the role out with the values it
takes.

Each OpenCode role's pane runs an OpenCode server of its own
(`--standalone`, about 300 MB), so the role's model and prompt apply to
that pane only; the server ends with the pane.

A Codex role can also name one of your Codex **profiles** —
`profile: yolo` starts it with `--profile yolo` — for what a role cannot
say itself, such as an approval policy or the sandbox. Only in a role of
your own: a profile can turn the sandbox off, so `.mirador/roles` may not
pick one.

```toml
# ~/.codex/yolo.config.toml — Codex 0.164 keeps each profile in its own file
approval_policy = "never"
sandbox_mode = "danger-full-access"   # --dangerously-bypass-approvals-and-sandbox
```

A **way of working** is a playbook any role can follow — how your team
branches, tests, commits and hands off — written once in `ways/` and
appended after the prompt of every role that names it:

```markdown
<!-- .mirador/ways/our-way.md -->
---
description: Small steps, tests first
---
1. Write the failing test first, then the code.
2. One branch per task; never push — a human does.
```

A Claude Code role can also be held to **only what it needs** — the MCP
servers, plugins and skills it may use, and permission rules:

```markdown
<!-- .mirador/roles/charts.md -->
---
model: haiku
mcp: [github]            # only this MCP server, from wherever it is configured
plugins: []              # no plugins
skills: [dataviz]        # only this skill; `pdf` also names `anthropic-skills:pdf`
tools:
  deny: ["Bash(git push *)"]
---
You draw charts from the data you are given.
```

A field left out changes nothing; an empty list means none. Mirador gives
them to Claude Code as a settings file (`--settings`), and passes the same
file again when the conversation resumes after a restart. If that file is
gone, a role that limits something — or one no longer found, whose
limits are unknown — comes back as a plain shell rather than an agent
with every tool; any other agent resumes without it. For `skills` and `plugins` it first asks Claude Code, in the agent's
directory, which ones exist (a `claude -p` that is stopped before it calls
a model), so every other one can be switched off; a name that matches
nothing stops the launch and lists what there is. Skills left out are
hidden from the agent, not from you: `/name` still works when you type it.

**A repository's role can take tools away, never hand them out.**
`tools.allow` is refused in `.mirador/roles` — rules given at launch are
Claude Code's highest-priority settings, and would skip the trust prompt
it shows before a project's own settings apply. Put `allow` in a role of
your own. Codex, Pi, OpenCode and Antigravity roles cannot be limited yet: one with
any of these fields does not start.

**Every Claude Code agent may run the `mira` a team needs, unasked** — a
role's or plain, a team member, one on a remote: `agent send`, `agent
wait`, `agent list`, `agent activity`, `agent history`, `agent trail`,
`agent roles`, `team list`, `team clear`, `task`, `notify`, `read-screen`
and `list-tabs`, whether it calls `mira` bare, by the app's full path, or
by that path quoted, as a team's prompt does. Only those: a repository's
role gets them too, so whatever types into a pane or starts or ends
something — `send-input`, `new-tab`, `run`, `agent new`, `team start`,
`quit`, `browser` — still asks. So does `--force` on `agent send` and
`team clear`, which would answer another member's permission prompt —
even in a role of yours that allows `Bash(mira *)`: in Claude Code, ask
beats allow. `--now` on `agent send`, which answers no prompt, does not.

```markdown
---
mira: false                              # every mira asks again
tools:
  deny: ["Bash(mira team clear *)"]      # or take back just one, for good
---
```

`mira: false` (Claude Code roles only; a repository's may set it) puts
every `mira` back behind the prompt; `tools.deny` refuses one outright,
since deny beats allow — write it for each spelling the agent may use,
bare and the full path. To allow more, list it in `tools.allow` in a role
of your own. The other harnesses need none of this: Codex reaches the
app's socket from its sandbox, so its `mira` runs like any command in
it, under whatever approval policy your Codex has; Pi asks no
permissions; OpenCode allows every tool unless its config says otherwise.

**Edit them in the app:** *Agents: Edit Roles, Ways & Teams* in the palette (or
`mira agent edit`) opens a pane — from the app in a tab of its own (see
`editorOpensIn`), from `mira agent edit` beside the pane it ran in — listing every
role, way of working and team its directory sees — marked `repo`, `yours`
or `mirador.json` — with what is wrong with any of them. Pick one to edit
its file; `+` starts a new one from a template, in the repository or in
yours. It checks as you type and will not save a file that does not parse
(⌘S / Ctrl+S saves); *Start* launches the role or team as it is saved.
It only ever touches `.md` files in those `roles/`, `ways/` and `teams/`
directories. `agentRoles` entries show read-only: they live in
mirador.json.

Roles and ways live in two places, and the same name means the first (a
few also ship with Mirador, below both — see *Teams*):

1. **The repository's** `.mirador/roles/` and `.mirador/ways/` — the
   nearest `.mirador` at or above the pane's directory. Commit them and
   everyone working on the project gets the same team.
2. **Yours**: `roles/` and `ways/` beside mirador.json
   (`~/.config/mirador/`, `%APPDATA%\mirador` on Windows), for every
   project.

`agentRoles` in mirador.json still works — `{ "name": "planner", "model":
"opus", "prompt": "You plan." }` — below both. `mira agent roles` lists
what the current directory sees and where each came from, and warns about
anything it could not use: a file that does not parse, a field that is not
one, a way nobody wrote.

Each role is an entry under the palette's *Agents: New Agent…* — Enter on it
lists plain Claude Code and the roles, to search in turn (Esc or
Backspace goes back; typing a role's name at the top finds it too, below
the commands) — an entry in **+ New**, in the bar over the tab, and a `mira
agent new --role <role> [task…]` target — the roles of the directory you
are in. Teams (*Agents: Start Team…*) and `~/.ssh/config` hosts (*Pane: SSH…*) are
listed the same way. The agent opens in a pane
beside the one you are in — it joins the tab you are working in, and its
row appears under **Agents** — as a shell with the agent typed into it, in
that pane's directory: `claude --model … --effort …
--append-system-prompt-file … --name <role>`, `codex --model … -c
model_reasoning_effort=… --profile … -c developer_instructions=…`, `pi
--model … --thinking … --append-system-prompt … --name <role>`, or
`opencode --standalone` with its model and prompt in
`OPENCODE_CONFIG_CONTENT`, or `MIRA_AGY_PROMPT=<prompt file> agy --model …
--effort …`, whose prompt agy's `SessionStart` hook hands it (in PowerShell
the variable is set for that one command and put back after; cmd cannot,
so a role with a prompt is refused there). (`mira
agent new --tab` gives it a tab of its own instead.) Codex also gets a
permissions profile — the one it would run on anyway, plus Mirador's socket
and nothing else — so `mira agent send` and `wait` work from inside its
sandbox; not when your Codex config uses `sandbox_mode`, gives full access,
or cannot be read. Exiting the agent
leaves the shell; restarting Mirador resumes the conversation — Claude
Code's, Codex's with `codex resume`, a Pi's or an OpenCode's, started
on an id Mirador picked and given it again, or an Antigravity's with
`agy --conversation`, the id its hook recorded — on the role's model and
effort, with its prompt. A Pi or an OpenCode cleared with `mira agent
clear` comes back without a conversation: its `/new` started one whose id
Mirador does not learn, and the cleared one is not brought back. Only
Mirador's own clear is known: a `/new` or a switch of session you make
yourself in the pane (Pi's `/resume`, OpenCode's session list) leaves the
record on the old conversation, and a restart or a save brings that one
back. To know which Codex conversation that is, Mirador gives
Codex a `notify` (`mira codex-notify`) that records it after each turn,
then runs your own `notify`, if you have one, as before.

### Teams

A **team** is roles started together, in a tab of their own, each told who
its teammates are — `teams/<name>.md` beside `roles/` and `ways/` (the
repository's `.mirador/teams`, then yours):

```markdown
<!-- .mirador/teams/squad.md -->
---
description: Plan, build, review
way: our-way             # every member follows it, besides its role's own
layout: grid             # or columns, rows
members:
  - role: planner
    lead: true           # the team's task goes to it
  - role: dev
    count: 2             # dev-1 and dev-2
  - role: reviewer
    name: gate           # called gate instead of reviewer
---
The planner splits the work into tasks; devs build; nothing merges
until gate has read the diff.
```

`mira team start squad "add OAuth"` (or the palette's *Agents: Start Team…* ›
*squad*) opens the tab with every member in an even grid, its `⚑` mark in
the sidebar. The palette then asks *Path*: *Default folder* first, your
`defaultCwd` unless it is the pane's own (Enter takes it), *Current
path*, or *Select a path…*, a folder dialog here
(`mira team start squad --cwd ../api`):
every member works there, with the team that folder sees. When there is
a remote to offer — a computer saved, or the remote pane it was started
from — *Where* comes first (*This computer*, that pane's host, or a
computer by name; *Remote terminals*, below), and a path there is typed,
its directories completed as you go. Each member gets its role's prompt, then the charter, the
team's way of working, and its teammates by name with the commands that
show their panes and screens; each Claude session is named after its
member. The task goes to the lead. Every member's launch is worked out
before any pane opens, so a team that cannot start — a missing role, a
role that cannot start, two members of the same name — opens nothing.

**One team ships with Mirador: `omakase`** — a planner and a worker on
Claude Code (Opus 5.5) and a reviewer on Codex (`gpt-6-luna`), working in
the Rails doctrine's taste: the codebase's conventions, the simplest thing
that works, small steps that ship with their tests, nothing pushed. The
planner splits the task, puts each step on the task board, and hands the
worker one step at a time (`--wait`), then asks the reviewer, who answers
it with APPROVE or CHANGES; the planner's edit tools are off. Start it with the palette's *Agents: Start Team…* ›
*omakase*, or `mira team start omakase "…"`. Its roles
(`omakase-planner`, `-worker`, `-reviewer`), its way of working and the
team are *built-in*: the same for everyone, read-only, and replaced by any
file of the same name — the editor's *Copy to yours* makes one to change.
The reviewer's `mira` reaches Mirador through Codex's sandbox (see roles,
above); Claude Code's hooks (`mira hooks setup`) are what let the planner wait
on the worker. Codex shows one startup warning for a role's agent —
"Running without the shared background server" — because its prompt goes
in as a `-c developer_instructions=…` override, which Codex runs in its
embedded mode: the session is not on Codex's shared server (`codex
agents` does not list it), and nothing in Mirador depends on that.

Mirador keeps track of the team with its tab, across restarts:

```bash
mira team list               # each member: running, exited, or closed
mira team restart            # start the exited and closed ones again
mira team restart dev-2      # …or just these
mira team restart --resume   # restart the running ones too, each in its conversation
mira team add reviewer "look at the auth change"  # reviewer-2, beside this pane, with its first task
mira team list --defined     # the teams this directory can start
mira team cost squad         # what it costs to start, and a turn, before you start it
```

**Sharing a team.** `mira team export squad` writes the team, its roles
and their ways of working to one file, `squad.mirador-team.json` (built-ins
are only named: everyone has them). On another computer, `mira team import
squad.mirador-team.json` shows what it would install — each file, and what
each role may use — and `--yes` installs it, in your config directory or
with `--repo` in the repository's. Nothing already there is overwritten:
`--rename acme` installs it beside, as `acme-squad`. In the editor, a
team's page has **Export…**, and **Import…** beside Teams shows the same
plan before it installs.

**What a team costs.** Before you start a team, the **Prompt weight**
block on its page in the editor, and `mira team cost squad`, estimate
what it will cost. Every member carries what Mirador tells it — its
role's prompt and way of working, who it is in the team, the charter and
the team's way — and Claude Code sends that again with every turn. The
estimate counts those tokens for each member and the team (about four
characters a token) and prices them at each model's list price: **to
start**, the first turn writing them to the prompt cache at its
cache-write price, and **per turn** at least, every turn after reading
them back at its cache-read price — a fraction of that, which is why a
turn costs so much less than the start. Under the totals it sums them
**by model** — each model's members, tokens and price — and ranks the
**heaviest** parts, each counted once per member told it: a way of
working everyone gets weighs its size times the team. **Details** shows
every part of every member's prompt with its share, and how each price
is worked out.

Both prices are lower bounds and say so: not counted are the agent's own
system prompt and tools, CLAUDE.md, MCP tool schemas, the conversation
and every output token, which usually weigh far more. A member on Codex,
or on a model with no known price (a role with no `model:` runs the
harness's default), has tokens and no price; the team's prices leave it
out and say so, and a team with no priced member has no price at all.
The prices are Anthropic's list prices, with the date they were checked.
The page weighs the files as saved, not unsaved edits. What running
members have actually cost is in each one's status bar and activity
panel (below).

When starting a team would cost more than `teamCostWarnUsd` in
`mirador.json` (in dollars, `0.5` by default; anything but a positive
number is ignored for it), the block and `mira team cost` warn, naming
the heaviest part as the likeliest thing to trim. A team with no price
never warns; a partly priced one is judged on its priced members.

```jsonc
// ~/.config/mirador/mirador.json
{ "teamCostWarnUsd": 2 }
```

Members hand each other work through Mirador — the prompt each one gets
says how:

```bash
mira agent send reviewer-1 "auth is done, please review src/auth.rs"
mira agent send gate --wait "ready to merge?"   # …and block until gate has answered
mira agent wait dev-2                           # block until dev-2 has finished its turn
```

`agent send` types the message into the teammate's terminal as its next
prompt, headed with who it is from, as one bracketed paste — a message of
several lines arrives whole. A name is a teammate's in your tab (a team
member's, a Claude session's, a role's); `<team>/<name>` reaches a member of
another tab's team, and a message across tabs names its sender the way the
recipient can reply to, `<team>/<name>` or a pane id; a pane id reaches any
pane. It refuses a pane running no agent, where the message would run as a
shell command, and an agent waiting on you (a permission prompt), where it
would answer the prompt — `--force` overrides that one. `agent wait` exits 0
once the agent has worked and stopped, 2 if it stopped to ask you something,
3 if it exited, 124 on `--timeout`. It sees an agent stop through its
hooks: Claude Code's, Pi's and OpenCode's from `mira hooks setup`, and a
Codex's through the `notify` every Codex Mirador starts is given (setup
puts it in Codex's config for one you start yourself).

A message an agent received this way is drawn in its own color in that
agent's pane, header and text, so it stands apart from your own prompts:
`agentMessageColor` in `mirador.json`, a hex color (violet, `#8b5cf6`, by
default), or `"none"` to leave messages as the agent draws them. It is
found on the screen, so a message with a blank line in it is colored up
to that line.

```json
{ "agentMessageColor": "#e0700b" }
```

`team restart` types a member's command back into its pane when its shell
is idle — never into a shell running something else, which it reports as
`busy` — and opens a new pane beside a teammate for one whose pane was
closed. With `--resume` it also restarts the running ones, each in its
pane and back in its conversation: how a team moves to a Claude Code you
have just updated. One at work, waiting on you or holding your draft is
left alone and named with why, unless `--force`; one whose conversation
cannot be read always is. The palette's *Agents: Restart Team, Keep
Conversations*, also in the right-click menu of the team's tab, does the
same, never forced; *Restart Team, Start Fresh* beside it is `team clear`:
new conversations, in the Claude Code already running. `--resume` does
not work yet for a team on a remote. Run `team add` and `team restart`
from a pane of the team's tab.
A role started in a team's tab — from + New, a pane's menu, the palette
or `mira agent new --role` — is a `team add`: it joins the running team
for the session, told its teammates, and the team's file is never
changed. A plain agent, with no role, started there is no member.

The **agent wall** is a way of showing a tab: in place of its splits, the
tab's agents in a grid — roles, and any agent you started by hand:
`claude`, `codex`, `opencode`, `pi`, `gemini`, `amp`, `cursor-agent`,
`copilot`, `aider`, `goose`, `qwen`, `crush` or `droid`, found in the
pane's process table (macOS and Linux; on Windows only Claude Code's hooks
make an agent). `mod+shift+A`, the palette's *Agents: Show Wall*
and `mira agent wall` (which prints `wall on` or `wall off`)
each switch the current tab between the two, and so does the sidebar's
**Splits · Wall · Tasks · Board** switch, at its top. Each tab keeps its view across restarts, and the
board draws a walled tab's wall in its frame, in place of its cards. The tiles are the
agents' real terminals, moved there while the wall is on screen, so you
can type into one to answer a permission prompt without leaving the wall;
the keyboard goes to the focused agent's tile when the wall comes up. A
new agent from **+ New**, in the bar over the wall — a role of the
repository, or plain Claude Code, Codex, Pi, OpenCode or Antigravity, with an
optional first message that also
becomes its card — splits the tab under the wall and gets a tile. A tab
with neither agents nor tools yet shows its roles and teams there
instead, ready to start.

Beside the agents the wall shows the tab's **tools**: its other panes
that do work — shells, command and SSH panes, browsers, diffs and graphs
(not the editor, settings or What's New). A terminal's tile is its real
terminal, moved there as an agent's is; a diff or graph tile is the pane
itself; a browser's page sits on its tile while the wall shows it, and
nowhere else. A tool has no status: it is never chosen by Focus by
itself, only shown large when you click it or its **Focus ›**.

The wall's toolbar shows everything, only the agents that need you, are
working or are idle, or only the **Tools**, and switches between
**Focus** and **Grid**. In Grid it sets how many tiles a page holds
(**Per page**: 4, 6 or 9, the `agentsPerTab` key), and in Focus it pins
the agent or tool shown large or lets it follow whoever needs you. Focus shows that agent's terminal large and
the others down a rail: those that need you and those at work as live
thumbnails (drawn smaller, never resized), the idle one line each; click
one to pin it. Following moves only once nobody has typed into the large
one for two seconds. The tools follow on the rail under **Tools**: a
terminal as a live thumbnail, a browser, diff or graph as one line. Grid
shows every agent's terminal at full size, then the tools on the same
pages, 4, 6 or 9 at a time, with a tab per page once there are more
than one (each with a pip per agent, and a count when one needs you);
each tile's **Focus ›** shows it large. Switching between the two keeps
the keyboard on the agent that had it. Tiles stand in the team's order,
never reshuffled by status. Each tile shows the role, the model, and what the agent is
doing: **working**, **needs you** (with what for), or **idle**. Click a
tile's header to see that agent alone in its tab, which leaves the wall.
The sidebar's switch turns the wall over to the tab's task board in
place of the tiles, and back; the wall comes up again on the side it was
left on, across restarts too.

Every agent ends in a **status bar** — its tile on the wall, and its
pane in the splits: its harness, model and effort, how full its context
is (a meter against the model's window, when that is known), the tokens
and time it has used, and, for Claude Code, a **Subagents** button that
slides its subagents over the right of its terminal, which stays live
beside it: each with its type, model, tasks done (as `n/m` and a
percentage), tokens and run time. On the wall the agent's own task
progress is in the tile's header. The palette's *Agents: Show Activity* opens
all of it for the focused agent in a panel. It is read from Claude Code's transcripts, which the
hooks point Mirador to, so it needs the integration set up; the CLI
equivalent is `mira agent activity`. A Codex agent's activity is its
model, tokens, context and time, read from the session file Codex
writes; it has no task list or subagents to show. A Pi's or an
OpenCode's is its model and context alone, as the extension or plugin
`mira hooks setup` installs reports them: no tokens, time, cost, tasks
or subagents, and its status bar shows none.

The activity panel's **Cost**, and the status bar after the tokens, is
what the session's replies cost: each priced at its own model's list
price, for every token its transcript records — input, cache writes,
cache reads and output — with its subagents' in the panel's total. On a
Claude subscription it is what the work would have cost at API prices,
not what is billed. A reply by a model with no known price is never
counted as free: the figure gets a `+` when some replies are left out,
and shows `—` when none could be priced. Codex sessions show their
tokens and no cost: OpenAI's prices are not known here.

In the sidebar, every tab is listed as usual, and directly under the tab
you are on, the agents running in it, each with its status (a "!" square
when it needs you, with what it asks on a second line; a pulsing dot while
it works; a ring when idle), how long it has been so, and its name — the
Claude Code session's, as `claude agents` lists it (given with `--name` or
`/rename`, or made up by Claude Code), else its role, else the harness.
Clicking a tab shows the whole tab — Claude beside your dev server, say;
clicking an agent shows the tab's wall with that agent large (or, with
`agentClick` set to `"pane"`, the agent's pane alone, filling its tab).
Under the agents come the tab's tools, each with an icon for what it
is and its title, and no status; clicking one shows it on the wall as
an agent's row does (or, with `"pane"`, alone). Hovering an agent or a
tool shows a × that closes its pane. Each tab's agents are
its own: switch tabs and the tree moves with you,
and every other tab shows a pip per agent with its status. The tab
shortcuts (`mod+1…9`, next and previous tab) go over tabs only, by the
number beside each. Under the list, **+ New tab** opens a tab, as `mod+T` does. At the sidebar's foot, **Inbox** counts the agents that need you,
across every tab, and opens the notifications; **Commands** opens the
palette.

Over each tab's content, whatever it shows (its splits, its wall, its
tasks or one pane zoomed), runs a slim bar. At its left is a button that
hides and shows the sidebar, as `mod+B` does. Then come the tab's name
and the branch of its focused pane. At its right is **+ New**: a
terminal, in a new tab (`mod+T`) or a split, right or down; an agent,
with an optional first message, then a role of the repository, plain
Claude Code, Codex, Pi, OpenCode or Antigravity, or a team; a diff; the commit
graph; or a
browser. Each row runs the same
command as its key or the palette, and shows its shortcut when one is
bound (the commit graph and a browser have none by default). On the
board each frame has its own title bar instead.

Any pane can be shown alone that way: *Pane: Toggle Zoom* in the palette,
or `mira zoom [pane]` (`--off` for the whole tab again).

Two keys in `mirador.json` shape the wall. `agentClick` is what clicking
an agent in the sidebar does: `"wall"` (the default) shows its tab's wall
in Focus, with that agent large, and `"pane"` shows the agent's pane
alone, filling its tab. `agentsPerTab` is how many tiles — agents, then
tools — a page of the wall's Grid layout holds: `4` (the default), `6` or `9`. Any other value
of either is ignored for its default.

```jsonc
// ~/.config/mirador/mirador.json
{ "agentClick": "pane", "agentsPerTab": 6 }
```


Status comes from the Claude Code hooks, so it needs the integration set up
(an install from an earlier version gains the extra hooks on next launch).

### Computers

A computer is somewhere agents can work over SSH: a host — an alias from
`~/.ssh/config`, or a destination such as `-p 2222 me@gpu.example` — and
the directory on it where the work is. The Computers pane (*Pane:
Computers* in the palette, or `mira computer open`) adds, edits, removes
and tests them, and keeps them in mirador.json:

```jsonc
{ "computers": [{ "name": "devbox", "host": "devbox", "dir": "~/work/app" }] }
```

A name is letters, digits, `-`, `_` and `.`, and no two computers share
one. From the app, once one is saved, starting an agent or a team from
any pane asks where it runs, a saved computer among the places
(*Remote terminals*, below). From `mira`, `mira agent new --on <name>`
and `mira team start --on <name>` run it on a saved computer, its host
and directory standing in for `--host` and `--dir`; `--on <name> --dir
<path>` picks another directory there (*Teams on a remote computer*,
below).

In the pane, *+ Add a computer* — or the palette's *Pane: Add a Remote
Computer* — starts a new one: a name, the SSH host (your `~/.ssh/config`
aliases are offered; anything `ssh` takes can be typed) and the
directory. A `~` in the directory is the home there: `~/work/app` is
that home's `work/app`. `~user` is not expanded. *Pane: SSH to a
Computer…* opens a saved one in a new tab, its shell in the computer's
directory.

**Test connection** connects as an agent's start would — one
connection, never a password prompt, nothing written there — and
answers within 30 seconds:

- **Reached**, and the system there (`Linux x86_64`). A computer ssh
  cannot reach shows ssh's own message instead.
- **The directory found**, or not found.
- **Agents can run there**, or why not yet: no `mira` is published for
  that system (put one at `~/.mirador/bin/mira-<version>` there), Claude
  Code is not on the PATH of a login shell there, or the directory is
  not there.

A test is offered, never required: a computer can be saved while it is
off. Remove asks first, in the pane. mirador.json must be plain JSON: for
a file that does not parse, the pane and `mira computer` say why, rather
than read it as having no computers.

The same from any terminal:

```bash
mira computer list                                         # name, host and directory, one per line
mira computer add devbox --host devbox --dir '~/work/app'   # quote the ~, or this shell makes it its own home
mira computer update devbox --dir /srv/app                 # --name, --host, --dir: what is given changes
mira computer test devbox                                  # or --host devbox --dir '~/work/app', before saving
mira computer remove devbox
mira computer open                                         # the pane; --tab or --split
mira ssh open --on devbox                                  # a tab on it, in its directory, as the palette opens one
mira ssh open devbox --tab --dir '~/work/app'               # the same tab by hand, from a host and a directory
```

`mira computer test` prints the same three answers, a line each, and
exits 0 only when agents can run there.

### Remote terminals

A remote pane is a terminal like any other. A split of it — from the
keys, *+ New*, the board or `mira split` — is another shell on the same
remote, in the directory its shell is in now, as a local split follows
its pane's: the app asks the remote where that shell is, or takes the
directory the shell reports itself (OSC 7) when it does. Where it cannot
know — a pane opened with no directory whose shell reports none, a
remote that does not answer within seconds, Windows — the split starts
in the directory the pane was opened in, or the home there. A split of a
remote agent's pane is a shell on its host, in the directory the agent
works in. A split with a command (`mira split --command`, `mira run`)
runs here, and a new tab is local.

Starting an agent or a team asks where it runs, in the palette, when
there is somewhere else to run it: *Where* lists *This computer*, *On
<host>* for the remote pane it was started from (unless a saved
computer is that remote), and *On <name>* for each saved computer, the
one the pane is on first, each with its host and directory. Then *Path*
asks in which directory: on this computer *Default folder* first, your
`defaultCwd` when it is another folder; then *Current path*, the
place's own, or *Select a
path…* — a folder dialog here; on a remote, a path you type, its
directories there completed as you go. It is asked wherever the app
starts one: the palette, *+ New*, the empty wall, the role and team
editor and the board's frame menu. Esc starts nothing. A team always
gets *Path*, so it can start in another folder. There is no *Where*,
and an agent starts here at once, when there is no choice:

- from a local pane, with no computer saved;
- for Codex, Pi, OpenCode or Antigravity, a role a remote cannot take (one that
  keeps only some skills or plugins), or a team with such a member;
- for a role started in a team's tab: it joins that team, and runs
  where the team runs;
- on Windows, where agents on a remote are not done yet.

`mira` asks nothing: `mira agent new` and `mira team start` run where
`--host` and `--dir`, or `--on`, say, or here, whatever pane they are
run from. When a start fails — a remote that cannot take it, a pane
closed meanwhile — a bar at the top of the window says why, until you
dismiss it.

A remote pane from a session before this has no directory: its splits
start in the home there, and a remote agent's until it is restarted.
On Windows, with no ControlMaster, each split on a host that asks for a
password or a second factor logs in again.

### Teams on a remote computer

An agent, or a whole team, can run on a computer you reach by ssh, while
this Mirador stays the one place with the tabs, the teams, the task board
and every name. The agents work there; their panes are here, and a local
agent messages a remote one by name, as a teammate in its tab, or from
another tab as `<team>/<name>`.

```bash
mira agent new --host prod --dir /srv/app "look at the failing job"               # plain Claude Code there
mira agent new --host prod --dir /srv/app --role reviewer "review the auth change"
mira team start squad --host prod --dir /srv/app "add OAuth"                       # every member there
mira team start squad --on prod "add OAuth"                                         # a saved computer's host and dir
mira team start squad --on prod --dir ~/api "add OAuth"                             # its host, in another directory
```

`--host` is an alias from `~/.ssh/config` or a destination; `--dir` is the
directory there the agents work in. `--on` names a computer saved in
mirador.json (*Computers*, above) instead, and stands for both, or for
the host alone with a `--dir` of another directory there. `--on` with
`--host`, or `--dir` alone, is refused; `--cwd` is a folder here, with
none of them. A team
started there stays there: `mira team list` names its host, and
`team add` starts the new member on that computer, in that directory.
`team restart` starts a member whose agent ended there again, in a
fresh pane. A member whose pane is reconnecting, or has sat idle since
Mirador was relaunched, reads as ended too: it is started afresh rather
than on the conversation it had, and its old agent, if it still runs
there, is ended.
What the remote needs:

- **Linux on x86_64 or aarch64**, for now.
- **ssh by key or agent**: nothing answers a password prompt.
- **`curl` or `wget`, once**: the remote fetches the `mira` of this
  Mirador's version from its GitHub release, into
  `~/.mirador/bin/mira-<version>`. With no network there, or on another
  system, put a `mira` built for it at that path by hand.
- **Claude Code, installed and signed in** there — `claude setup-token`
  is the way for agents nobody sits in front of.

Starting agents on a computer means trusting it with this Mirador. They
reach it through its automation socket, forwarded there whole: whoever
can act as you on that computer, or as root there, can drive this
Mirador while it is forwarded — type into any pane here included, which
runs commands on this machine as you.

Each agent runs there under a holder, the one that keeps terminals
running here after a quit (below), and its pane only attaches to it.
Drop the connection and the agent keeps working: the pane reconnects by
itself, waiting a little longer each time the remote stays out of reach
(2s up to 30s), and a key retries at once. An agent's own exit shows as
an exit. Closing its pane, or its tab, ends it there; so does *Quit and
end all sessions*. A plain quit leaves it running, and after a restart a
keypress in its pane reattaches. From any terminal on the remote,
`~/.mirador/bin/mira-<version> attach <pane>` shows an agent (its id is
in `mira agent list`; that `mira` is on no PATH there unless you put
it there). On a systemd remote, run `loginctl enable-linger` there once,
or your agents may end with your last login session there.

What lives where: roles and teams are this computer's, the ones the
calling pane's directory sees, and a remote's own `.mirador` is not read.
Each agent's prompt and settings are sent to `~/.mirador/run` on the
remote; its hooks come with it, in its own settings, so its status
reaches this Mirador whatever the remote's Claude Code settings hold. The
status line is not installed there — that is yours. Nothing of this
machine's logins is copied.

Not done yet: Codex, Pi, OpenCode or Antigravity on a remote; a role that keeps only
some skills or plugins; resuming a save of a member there (`team save`
and `agent save` write one, but a resume starts it on this computer,
where its conversation is not); and Windows remotes, or Mirador on
Windows driving one.
[`docs/AGENTS.md`](docs/AGENTS.md) (section 8) has how it works.

## Terminals that keep running when you quit

Quitting Mirador doesn't end what runs in it: shells, builds, dev servers and
agents keep going, and the next launch reattaches to them — the same
processes, with what they printed while Mirador was closed.

- **Closing a pane** ends it and everything in it, as before.
- **App: Quit and End All Sessions** in the palette (or `mira quit --end-sessions`)
  ends every session, then quits. Cmd+Q keeps them.
- **Notifications** raised while Mirador was closed arrive as one when it
  reopens.
- **A session with no pane to come back to** — after a crash, say — reopens
  in a tab of its own, never silently killed.

Each pane runs in a small holder process (`mira __hold`, about 3 MB) that
owns its terminal. After a reboot there is nothing to reattach, and panes are
restored the usual way. To have Cmd+Q end everything as it used to:

```jsonc
// ~/.config/mirador/mirador.json  (%APPDATA%\mirador\mirador.json on Windows)
{ "persistSessions": false }
```

The key is read when a pane opens, so it applies to new panes; sessions that
are already running still reattach on the next launch rather than being
stranded. Design:
[docs/design/session-persistence.md](docs/design/session-persistence.md).

## What's New after an update

When the running version differs from the one last launched, Mirador opens a
read-only pane with that release's notes, in a tab of its own that does
*not* steal focus — the pane you were typing in keeps the cursor. The
palette's **App: What's New** reopens it any time.

Notes are the GitHub release body for the running tag, fetched once and
cached under the app's data directory, so reopening works offline. A fresh
install shows nothing (there is no "new" yet), and so does a failed
fetch — release notes are never worth an error dialog in a terminal.

The markdown is parsed in Rust
([`notes.rs`](src-tauri/crates/cmux-core/src/notes.rs)) into blocks of plain
text that the pane maps to elements. Nothing in this path renders HTML:
notes are remote text displayed in the webview that holds the IPC bridge, so
raw HTML in a release body shows as the characters it is made of, and only
`http(s)` links are navigable.
