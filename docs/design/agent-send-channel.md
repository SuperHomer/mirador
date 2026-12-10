# Agent send: a channel instead of the keyboard

Status: **investigation complete** (#303), 2026-12-01. Measured on
macOS, against the local model (Qwen 3.5 0.8B under `llama-server`, no
real model): Codex 0.166.0 and Claude Code 2.1.333, each running
interactively in a PTY, with sandboxed homes. Pi 1.7.0, OpenCode 2.0.31
and A2A were read from their docs only. Windows and ssh remotes were not
tried. No product code changed for this issue, so there is no interim
fix and no `tests/live.rs` case.

**Codex follow-up: built in #356** (2026-12-08). A running Codex with a
thread gets messages through `codex queue`, local or remote; see
*Follow-up issue* below for what was built and where it differs.

## The problem

`mira agent send` hands a message to an agent by typing it into the
agent's TUI: a bracketed paste, then Enter (`src-tauri/src/handoff.rs`:
`send`, `type_message`). Whether that is safe is guessed from the screen
— is the input box empty, is the agent at work, is a dialog up
(`screen_refusal`, `person_in`, `deliver`) — and every guess rests on how
one version of a TUI draws itself. Each fix so far has been one more
heuristic over the screen:

- #244: a send merged into the person's half-typed prompt and submitted
  it (fixed by #245, the draft check).
- #246: a send to a working Codex was taken as a steer of the running
  turn, not as a prompt of its own (fixed by holding it while Codex's
  screen shows it at work).
- #303: it is still unreliable. The ask is to stop typing, and hand the
  message over through a channel the harness itself provides.

This document compares the channels, harness by harness. Codex first,
since it is where the failures show.

## Summary

Each row is in the section of its harness below, with what was observed
and what was only read.

| Option | Reliability | Person sees it in the pane | Windows | Effort |
|---|---|---|---|---|
| **Codex: `codex queue`** | No screen read. Idle: runs at once. Mid-turn: its own turn after, never a steer. A draft is untouched. Fails loudly with no thread yet (before the first turn). Experimental methods underneath. | Yes, as an ordinary user message | Not tested | Small to moderate |
| Codex: typing (today) | Screen heuristics: #244 and #246 were fixed one at a time, and #303 is still open. No turn-start signal, so "at work" is read from the screen. | Yes | Works (typing) | None, already there |
| **Claude Code: inbox socket** | No screen read. Idle: its own turn. A draft is untouched. Mid-turn: **steers**, so it must wait for the hooks' `Stop`. A bypass-permissions session holds it for approval (read). | Yes, framed as another session's message | Read: named pipe, token required; not tested | Moderate |
| Claude Code: typing (today) | Screen heuristics for the draft and the input box. Hooks bracket turns, but there is no `Stop` after Esc. | Yes | Works (typing) | None, already there |
| OpenCode: `POST …/prompt`, `delivery: "queue"` | Read only: queued until the agent finishes, idempotent by `id` | Not tested | Not tested | Unknown: the `--standalone` server's address |
| Pi | No channel into a TUI: RPC mode is headless | n/a | n/a | n/a |
| A2A | Not spoken natively by any of them. The adapters run agents headless. | No | n/a | Large, and solves nothing alone |

## Codex

**The answer: yes.** `codex queue` puts a message on a thread that a
Mirador-run Codex TUI has open, with no typing, no daemon, and no
change to how Mirador starts Codex. The TUI picks it up within about a
second and shows it as an ordinary user message. When idle it runs it at
once. Mid-turn it runs it as **its own turn after the current one**,
never as a steer. A draft in the input box is left alone. The other
channels (a second app-server, `exec resume`) are refused while the TUI
holds the thread.

### How it was measured

Everything under **Observed** was run on 2026-12-01 with **codex-cli
0.166.0** (macOS 26, arm64). Codex ran on the **local model**, Qwen 3.5
0.8B under `llama-server` with thinking off, the template fix from
`tests/local_model.rs`, and that file's `set_up_codex` config. No real
model was used and no tokens were spent. The sandbox:

- `HOME=/tmp/cxq/home`, `CODEX_HOME=/tmp/cxq/home/.codex`, a trusted
  project `/tmp/cxq/proj`, environment built with `env -i`.
- The TUI was started as Mirador starts one: `codex -c "notify=[…]"`. It
  has a `-c`, so no daemon starts, and the config has
  `features.daemon_auto_start = false`. Mirador's permission-profile
  `-c`s were left out. They concern the sandbox's socket access, not
  input.
- The TUI ran under a PTY (a Python driver with `pyte` keeping a
  120×40 screen). The notify program logged every
  `agent-turn-complete`, so each turn's id and input can be checked, not
  just the screen.
- The thread id came from that notify (`thread-id`), as
  `mira codex-notify` records it.

Anything not observed is marked **Read** (from `--help` or the
generated schema) or **Not tested**.

### Option 1: `codex queue --thread <id> --message <text>`

**Read.** `codex queue` is described as "Queue a message for an existing
session". It takes `--resume` ("After queueing, try to resume the thread
on the local daemon or selected --remote server"), `--remote`, and `-c`.
`codex --help` does not mark `queue` experimental, while it does mark
`app-server` and `remote-control`. In the app-server schema, the methods
`thread/queue/{add,list,update,delete,reorder,start}` appear only with
`generate-json-schema --experimental`. The `thread/queue/changed`
notification is in the schema without it.

**Inferred**, not read anywhere: `codex queue` goes through
`thread/queue/add`. Its error text names that method (`thread/queue/add
failed: …`), and calling `thread/queue/add` from a separate app-server
behaved the same (last row of the table below).

**Observed.** The message is written to `$CODEX_HOME/queue_1.sqlite`
(table `queued_items`, payload
`{"UserInput":{"content":[{"type":"text","text":…}]}}`). A revision
trigger bumps `queued_thread_revisions`. The TUI owning the thread takes
the item off the queue and runs it:

| Case | What happened |
|---|---|
| TUI idle | `codex queue` exits 0 in ~0.7 s ("Queued message … for thread …"). Within ~1 s the TUI shows `› Reply with the word QUEUED-ONE.` as a user message and answers it. The notify logs it as its own turn. |
| TUI mid-turn (a `sleep 25` tool call running, the screen at `Working (11s …)`) | Nothing is shown while the turn runs: no pending indicator. When the turn ends, the queued message runs as a **separate turn**, with its own `turn-id`. The running turn's answer was unaffected. **Not a steer.** |
| Two queued mid-turn (`ALPHA`, then `BETA`) | After the running turn, each ran as its own turn, in order, both visible in the pane. |
| Draft `half typed draft` in the input box, idle | The queued message ran as its own turn. The draft was still in the box afterwards, untouched. |
| A modal over the TUI (the F2 warnings overlay) | Still delivered and run behind the overlay. |
| `--resume` with no daemon | Message queued, plus `Warning: … could not resume thread …: start a local daemon or specify a server with --remote`. Exit 0. The open TUI ran it anyway. With a TUI open, `--resume` is not needed, and without a daemon it does nothing. |
| TUI closed | Queued and kept in the sqlite store. A later `codex resume <id>` (what Mirador types to restore a pane) **runs the pending message as soon as it starts**, without a keypress. |
| Unknown thread id | `Error: … no rollout found for thread id …`, exit 1. |
| Fresh TUI before its first message | It already holds a thread id (`thread-writer-locks/<id>.lock`, open in the process) but has no rollout yet, so `codex queue` to it fails the same way ("no rollout found"), exit 1. |
| `thread/queue/add` from a separate `codex app-server` (stdio, `experimentalApi: true`) | Same as `codex queue`: the TUI ran it. |

**Reliability.** No screen is read, so no TUI redraw can break it. Every
case Codex handled itself and #246 cannot happen: a queued message never
joins the running turn. What it does not cover:

- **No thread before the first turn.** A Codex started with no task has
  no rollout until someone sends it a first message. Mirador's roles
  normally start with a task, so their thread exists from the first
  turn. A send before that has to fall back (type as today, or wait for
  the thread).
- **Experimental API.** The `thread/queue/*` methods are experimental and
  may change. The `queue` subcommand is not marked so, but sits on them. If
  Mirador detects a failure (a non-zero exit, a missing subcommand on an
  older Codex), it can fall back to typing. The first version with it
  is **0.149.0** (#356): openai/codex#39092 ("Add a command to queue
  messages for existing sessions", merged 2026-08-17) is in rust-v0.149.0
  and not in rust-v0.148.0, and installed from npm, 0.149.0 answers `codex
  queue --help` while 0.148.0 refuses `--thread` (`unexpected argument`,
  exit 2), which Mirador reads as "no queue" and types.
- **The right `CODEX_HOME`.** The queue lives in `$CODEX_HOME`, so `codex
  queue` has to run with the pane's `CODEX_HOME`. That is not
  necessarily the app's, since a `.zshrc` can set it. A wrong one fails
  loudly ("no rollout found"), so it never delivers silently to the wrong
  place.
- **Restored pane.** A message queued while the pane's Codex is not
  running runs the moment `codex resume` starts it. The resume itself
  only happens on a keypress or by `agents::restore_pane`'s rule. But
  the restored agent then acts on its own, which today's in-memory
  queue never does (it dies with the app). Mirador should only queue to
  a running Codex.
- **Interrupt.** Probed in #356 (codex 0.173.0, the local model): Esc
  ends the turn (`turn_aborted`, "interrupted"), and a message queued
  during it stays in `queue_1.sqlite`, unrun. Waiting (60 s, and 300 s)
  releases nothing, nor does queueing a second one (both wait, in
  order). The person's next prompt runs first, as a turn of its own, and
  the queued message runs right after it as another, once. The TUI shows
  nothing pending meanwhile. Codex 0.165.0's notes say why: "Prevented
  queued agent messages from restarting work after an interrupt"
  (openai/codex#56330).
- **An approval prompt mid-turn.** **Not tested** directly. Going by the
  mid-turn case, the message should wait for the turn to end.
- **Notify order.** Turns ending within the same second can have their
  notify processes finish out of order: `BETA` was logged before
  `ALPHA`, although the screen shows ALPHA ran first. Each notify
  carries its own `turn-id` and `input-messages`, so matching a sent
  message to its turn (for `send --wait`) should go by content, not by
  arrival order.

**Does the person still see it?** Yes, as a normal user message in the
pane (`› …`), answered in place, like any prompt they typed. The Mirador
sender prefix (`[message from …]`) can be put in the text as today. The
one difference: nothing shows a message waiting during a turn. Mirador's
own pane counter (`AgentInfo::queued`) could keep showing it until the
turn that carries it starts.

**Windows.** **Not tested.** The CLI is the same on Windows. The
mechanism seen here uses an in-process app-server, a sqlite file, and the
TUI watching it, with no Unix socket and no daemon, so nothing in it is
obviously unix-only. A Windows run is needed before relying on it.

**Remote (ssh) agents.** The queue is the remote's `$CODEX_HOME`, so the
command has to run on the remote host: `ssh <host> codex queue …`, with
the pane's environment there. Mirador already runs one-shot ssh commands
for remote panes (`cmux-core/src/ssh.rs`: `start_held`, `put_file`). It
needs the remote Codex's thread id, which Mirador already records for
remote panes through the session hook (#301/#304). **Not tested** on a
real remote.

**Effort.** Small to moderate, all in `handoff.rs` and `cmux-core`:
for a Codex pane with a recorded thread, run `codex queue --thread <id>
--message <text>` (locally or over ssh) with the pane's environment,
instead of the screen checks and `type_message`. Keep typing as the
fallback for no thread yet, a failed queue, or another harness. A
`src-tauri/crates/cmux-e2e` case needs a fake `codex queue` or the local model:
`fake-agent` would have to implement the queue, so `local_model.rs`
with the real Codex is the honest test.

### Option 2: a second `codex app-server` attaching to the TUI's thread

**Read.** The app-server speaks JSON-RPC (`initialize`, `thread/resume`,
`turn/start`, `turn/steer`, `turn/interrupt`, …, with notifications such
as `turn/started`, `turn/completed` and `item/agentMessage/delta`).
`codex app-server --listen unix://|ws://` serves it. The TUI also
accepts `--remote <addr>`, which runs it against such a server rather
than its own in-process one.

**Observed.** From a separate `codex app-server` (stdio), on the TUI's
thread:

- `thread/loaded/list` → `[]`. The TUI's thread is not loaded in the
  other server.
- `thread/resume {threadId}` → `-32600 thread … already has an active
  writer`.
- `turn/start` → `thread not found`.

The TUI also listens on a localhost TCP port (`127.0.0.1:53482` in this
run), which answers HTTP `401 Unauthorized`. Its purpose and token are
undocumented. It is internal and not a channel to build on.

So no second client can start a turn on a thread an embedded-server TUI
owns. The only cross-process path is the queue (Option 1).

**Not tested:** running the TUI against a shared server (`codex
--remote unix://…` on a `codex app-server --listen unix://` that Mirador
starts) and sending `turn/start` from Mirador to the same server. That
would give events and turn boundaries from the harness. But it changes
how every Codex is started, and the daemon is what CLAUDE.md warns
copies 400 MB into the home and talks to chatgpt.com. `turn/start` on a
busy thread also needs checking: it may steer as #246 did. Not worth it
while the queue does the job.

### Option 3: `codex exec resume <thread> <prompt>`

**Observed.** With the TUI open on the thread:

```
ERROR codex_core::session: Failed to create session: thread-store conflict:
  thread 01a231eb-… already has an active writer
Error: thread/resume: thread/resume failed: thread … already has an active writer (code -32600)
```

It refuses, so it cannot fork or corrupt the TUI's conversation. Nothing
reaches the pane. **Not tested** with the TUI closed. There it would
continue the thread headless, and the pane would only see the result
after a `codex resume`. That is not what `agent send` wants.

### Option 4: `codex remote-control`

**Read only.** It manages "the app-server daemon with remote control
enabled" (`start`, `stop`, `pair`). It is for pairing a remote client
(the desktop/cloud app) with the daemon. Like Option 2 it needs the
daemon. **Not tested.**

### Codex: recommendation

Use **`codex queue`** for a Codex pane whose thread Mirador has recorded,
and keep typing only as the fallback (no thread yet, the queue fails, an
older Codex). It removes the screen reading for the case that keeps
breaking. The person sees the message in the pane as today, and Codex
decides the turn boundary, so a message can no longer steer a turn or
merge into a draft. Still to verify before relying on it: Windows, a
real remote, Esc mid-turn, and the first Codex version that has it.

## Claude Code

**The answer: yes, with a catch.** Claude Code 2.1.333 has a
cross-session inbox: a Unix socket each interactive session listens on,
`/tmp/cc-socks/<pid>.sock` here. A line written to it reaches the live
session the person is watching, with no typing. When the session is
idle, the line starts a turn of its own. A draft in the input box is
left alone. The catch is that **mid-turn the message joins the running
turn**, as Codex's typed steer did in #246. It is also shown and framed
as a message from **another Claude session**, not from the person. Every
other channel either does not reach an interactive session, or writes
behind its back.

### How it was measured

**Observed** on 2026-12-01 with **Claude Code 2.1.333**, on the same
local model as Codex (Qwen 3.5 0.8B, `llama-server`, the template fix).
It used `set_up_claude` from `tests/local_model.rs`: `ANTHROPIC_BASE_URL`
and `ANTHROPIC_AUTH_TOKEN`, every model variable set to `qwen`, and a
`.claude.json` with onboarding done and the project trusted. The sandbox
had `HOME=/tmp/ccq/home` and `env -i`. Nothing of the person's
`~/.claude` was used, and no real model was called.

The session was interactive under the same PTY driver:
`claude --settings <hooks> --session-id <uuid>`, in the default
permission mode, which this version starts in auto mode. A hook script on
`SessionStart`, `UserPromptSubmit`, `Stop` and `Notification` logged each
event's input, so each turn's `prompt_id` can be checked.

### Option 1: the cross-session inbox socket

**Read** (code.claude.com/docs/en/cross-session-messaging): "Other
sessions on the machine deliver messages" to a session's inbox socket, a
named pipe on Windows. "When the receiving session is idle, Claude Code
starts a new turn with the message." During a turn, "the receiving
Claude reads the message between tool calls". The socket's path and a
token are given to the session's hooks and Bash commands as
`CLAUDE_CODE_MESSAGING_SOCKET` and `CLAUDE_CODE_MESSAGING_TOKEN`. A script
sends `{"type":"auth","token":…}` as its first line. The token is
optional on macOS/Linux and required on Windows. The setting
`crossSessionInbound` takes `accept`, `hold` or `refuse`. When it is
unset, a session that bypasses permissions holds peer messages for
approval. Requires v2.1.224 (macOS/Linux) and v2.1.234 (Windows). The
wire format of a message is not documented. The Claude Code binary's own
help text gives it: `{"type":"user","message":{"role":"user","content":"…"}}`
after the auth line.

**Observed.** The session's process listened on
`/tmp/cc-socks/<pid>.sock`, and its hooks had both variables in their
environment. A Python client wrote the auth line and one `user` line, then
closed. The socket sends nothing back.

| Case | What happened |
|---|---|
| Idle | A turn started within about a second. `UserPromptSubmit` and `Stop` fired as for a typed prompt. The pane showed `❯ Another Claude session sent a message: Reply with the word INBOX-IDLE.`, followed by Claude Code's notice that this came from another session and is no consent of the user's. Then the answer. In the transcript: a `user` entry, `isMeta: true`, `origin: {kind: "peer", from: "unknown", verifiedPeerPid: <the client's pid>}`. |
| Mid-turn (a `sleep 20` Bash call running) | **Joined the running turn.** `UserPromptSubmit` fired again with the **same `prompt_id`**, and only one `Stop` came at the end. The pane showed the Bash call (`1 failed`), then the message as `❯ Reply with the word INBOX-BUSY.`. The model answered the message and never came back to the running prompt. Transcript: `queue-operation` entries, then the message as an attachment. **This is a steer.** |
| Draft `half typed draft` in the box, idle | Ran as its own turn. The draft stayed in the box. |
| No auth line (macOS) | Accepted the same way, `verifiedPeerPid` set. |

**Reliability.** No screen is read. For an idle session it does what
`agent send` wants, and #244 cannot happen. Mid-turn it steers. So
Mirador would still have to hold the message until the turn ends, which
it already knows from the hooks (`Stop` after `UserPromptSubmit`; see
*Turn boundaries* below). That leaves a race with a prompt the person
submits at the same moment. Also:

- **Framing.** The model is told the message is a peer's, "not typed by
  your user", and cannot count as consent. The docs add that commands in
  it (`/compact`) do not run. For a teammate's message that is arguably
  right. It is a change from today, where a typed message is the user's
  own.
- **Bypass sessions hold it.** **Read**, from the docs and the strings
  in the binary: a sender that asserts no permission mode is held for
  approval ("no-mode-asserted") when the session bypasses permissions,
  as some roles may. Then nothing runs until the person approves it.
  **Not tested.**
- **Not acknowledged.** The socket answers nothing. Delivery shows only
  through the hooks (`UserPromptSubmit` with the text as `prompt`).
- **Not documented** beyond the auth line. The format came from the
  binary, so it could change without notice.

**Does the person see it?** Yes, in the pane, as a message from another
session (dim header, the text, Ctrl+O for all of it). Not as `❯` text
they typed.

**Windows.** **Read:** a named pipe, token required, v2.1.234+. **Not
tested.**

**Remote.** The socket is on the remote host. Delivering there means
running a sender on the remote, such as the `mira` Mirador already puts
there (`ssh::ensure_mira`), with the socket and token the session's
`SessionStart` hook reported. **Not tested.**

**Effort.** Moderate: `mira claude-hook session-start` records the
pane's `CLAUDE_CODE_MESSAGING_SOCKET` and `…_TOKEN`. The two variables
reach hooks, as observed. `send` then writes to the socket when the hooks
say the turn is over, instead of typing. It keeps typing as the fallback
for a Claude Code too old to have the inbox. A `local_model.rs` case can
pin it, since the real Claude Code on the local model shows it all.

### Option 2: a `Stop` hook that returns `decision: "block"`

**Observed.** The test hook printed
`{"decision":"block","reason":"<the queued message>"}` when a message
was waiting in a file. At the end of the next turn Claude Code went on
working. The pane showed `Ran 1 stop hook ⎿ Stop hook reported a
problem` with the message under it, and then the answer, inside the
**same turn** (`stop_hook_active: true` on the second `Stop`, same
`prompt_id`). The transcript records it as `isMeta` user text `Stop hook
feedback: …` and a `hook_blocking_error` attachment.

So it only delivers at the end of a turn, never to an idle session. It
is framed as an error. And it extends a turn rather than starting one, so
`send --wait` could not tell the message's turn from the one before.
Not a channel.

### Option 3: `claude -p --resume <id>` on the session a TUI has open

**Observed.** `claude -p --resume <uuid> "Reply with the word
PRINT-RESUME."` was neither refused nor forked. It appended its turn to
the **same transcript file** (47 → 58 lines, same session id,
`entrypoint: sdk-cli`). The TUI showed nothing. The TUI's next prompt was
written as a child of the same parent entry, so the file now has two
branches. The TUI's conversation never contains the `-p` turn. **Read**
(docs/sessions): "both write to one transcript … messages from one of
them can be missing". `--fork-session` avoids that by not being the same
conversation, so it is no use here either. Not a channel, and a risk to
the transcript.

### Option 4: the rest, read only

- `--input-format stream-json` works in print mode only (`claude
  --help`), on a process the caller starts. It cannot join a TUI. The
  Agent SDK resumes a session into a process of its own and does not
  attach to a live one (docs/agent-sdk/sessions).
- **Channels** (`--channels`, research preview) push events into a live
  session through an MCP server that the session itself starts with that
  flag. They need claude.ai or Console authentication (docs/channels),
  so not the local model, and a server of Mirador's in every session.
  Mid-turn, events are delivered together on the next turn. **Not
  tested.**
- **Remote Control** routes messages from claude.ai or the app into the
  session through Anthropic, and needs a claude.ai login (docs/
  remote-control). No local client.
- `claude --resume <id> "prompt"` sends a prompt as the next turn of a
  **background** (`--bg`) session (docs/sessions, since 2.1.285).
  Mirador's panes are foreground sessions.
- Hooks: `UserPromptSubmit` can add context but "can't replace the
  prompt". `Notification` has no decision control. `asyncRewake` wakes
  Claude with a system reminder, not a prompt (docs/hooks).

### Claude Code: recommendation

The inbox socket is the channel, used only between turns: record the
socket at `SessionStart`, and post when the hooks say the session is idle.
That removes typing, and with it the draft merge and the screen reads
for "is the input box empty". It does not remove the wait for the turn
to end, and it changes the framing to a peer's message. Before relying
on it: a bypass-permissions role, Windows, a remote.

## Pi and OpenCode (read only)

Nothing here was run. Pi 1.7.0 and OpenCode 2.0.31 are installed;
everything else is from their docs, checked 2026-12-01.

**Pi.** `pi --mode rpc` is a headless process driven by JSONL on
stdin/stdout, with `prompt`, `steer`, `follow_up`, `abort`. A `prompt`
sent while the agent works must say `streamingBehavior: "steer" |
"followUp"`, or it is an error. `follow_up` waits until the agent is
done (docs.pi.dev/latest/rpc, /rpc-commands). RPC mode **is** the
process: there is no TUI in it, and nothing documents a TUI and an RPC
client sharing one live session. **No channel into a TUI the person
watches** was found. Using RPC would mean Mirador drawing Pi's
conversation itself, in place of Pi's TUI.

**OpenCode.** The TUI is a client of a server that owns the sessions:
one shared server per user by default, a private one with
`--standalone`, as Mirador starts a role (opencode.ai/docs/cli).
`POST /api/session/{id}/prompt` takes `text` and `delivery: "steer" |
"queue"`. `queue` "waits until the agent finishes its current work,
then delivers one queued item at a time". The default is `steer`. The
call returns once the message is queued. An `id` makes retries
idempotent. Pending items can be listed and cancelled
(`/api/session/{id}/inbox`), and events (`session.inbox.enqueued`,
`…delivered`) are broadcast (opencode.ai/docs/server, openapi.json).
The TUI has the same split: Enter steers, Ctrl+X Enter queues
(opencode.ai/docs/tui). This is the shape `agent send` wants. **Not
tested:** whether the TUI shows a message another client posts, and how
Mirador finds a `--standalone` server's address.

## A2A

**Read only** (checked 2026-12-01). A2A is at spec 1.0
(a2a-protocol.org/latest/specification). An agent publishes an agent
card. Clients `SendMessage` and get back a message or a task, with states
`working`, `input-required` and `completed`, streaming, and push
webhooks. It runs over JSON-RPC, gRPC or HTTP+JSON.

**No harness Mirador runs speaks it natively.** There are open requests
for Codex (github.com/openai/codex/issues/58146), Claude Code
(github.com/anthropics/claude-code/issues/104852) and OpenCode
(github.com/anomalyco/opencode/issues/62903). Nothing was found for Pi.
The adapters all run the agent **headless**, through ACP or its SDK,
never into a TUI a person is watching:

- hybroai/a2a-adapter (Claude Code, Codex, Pi)
- a2aproject/a2a-serve (ACP agents, in Docker)
- kanywst/a2acode (any ACP agent)

So A2A does not solve #303. Underneath, Mirador would still need each
harness's own channel, as above.

**Fit.**

- **Inside a team** (`agent send` / `wait`): `mira` and the socket
  already do what A2A's message and task do. A2A would add a protocol
  without removing a single screen read.
- **As the outward face of a team**, for agents outside Mirador: an
  agent card per team, with `SendMessage` mapped to `agent send` to the
  lead and the task state to the lead's turns. That is plausible later,
  as a layer over whatever channel each harness gets. It is not a
  reason to choose one now.

## Turn boundaries from the harness

The issue's third point: keep typing, but wait on the harness's own
"turn ended" signal instead of the screen.

**What Mirador has today** (read in the code):

- **Claude Code:** `mira claude-hook` on `UserPromptSubmit` (working),
  `Stop` and `StopFailure` (idle), `Notification` (waiting on the
  person), `PostToolUse` (back at work), `SessionStart`
  (`claude_integration.rs`, `HOOK_EVENTS`). `deliver` already holds a
  queued message while the status is `Working` or `NeedsYou`.
- **Codex:** only `notify`, which runs at the **end** of a turn (`mira
  codex-notify` reports a `stop`). Nothing says a turn started, so "at
  work" for Codex comes from its screen (`at_work_on_screen`, #246).
  Codex's own `hooks.json` is not used: it needs a trust hash, or Codex
  asks at every start (`codex_integration.rs`).

**What waiting only on those signals would remove, and what not:**

| Failure | Removed by hook signals alone? |
|---|---|
| Steer of a running turn (#246) | Claude Code: mostly, since `UserPromptSubmit` → `Stop` brackets every turn. Not the race with a prompt the person submits as Mirador types, and not after Esc, which fires no `Stop` (already noted in `deliver`). Codex: **no**, because notify gives no turn start. A prompt the person just submitted is invisible to it. |
| Draft merge (#244) | **No.** A draft is not a turn: the person can have one in the box at any point, idle included, and no hook reports it. Typing into that box merges whatever the timing. Only the screen (today's `has_draft`) or a channel that does not type sees it. Observed: `codex queue` and the Claude Code inbox both left a draft untouched. |
| A dialog or menu over the box | Partly. Claude Code's `Notification` covers permission prompts. Codex reports none. A slash-command menu or a picker reports nothing in either. |
| Agent not yet showing its input box (starting up) | No. There is no hook for "ready for input" before the first turn. `SessionStart` fires earlier than the box. |
| Typed but not submitted / lost Enter | No. It is a property of typing, not of timing. |

So hook signals tighten *when* to type, but the failure that keeps
coming back is *typing into a box the person also uses*, and only a
channel that does not type removes it. Codex has one that is also
turn-safe (`codex queue`). Claude Code has one that is safe between turns
(the inbox), where hook signals are exactly what decides "between
turns". OpenCode documents one (`delivery: "queue"`). Pi has none for a
TUI.

## Recommendation

1. **Codex first: `codex queue`.** For a Codex pane whose thread
   Mirador has recorded, and whose Codex is running, `mira agent send`
   queues the message on the thread instead of typing it. Typing stays
   as the fallback: no thread yet (before the first turn), a queue that
   fails (an older Codex without `queue`, a wrong `CODEX_HOME`). Never
   queue to a Codex that is not running: a resume would run the message
   at start, on its own.
2. **Claude Code next, separately: the inbox socket, between turns.**
   Record the socket and token at `SessionStart`, and post when the
   hooks say the turn has ended. Its own issue, since the framing
   changes (a peer's message) and bypass-permissions roles need a
   decision.
3. **OpenCode later.** Try its queue API against a TUI first. It is
   the right shape on paper.
4. **A2A not now.** Revisit as the outward face of a team once each
   harness has a channel.

Order of work: the Codex issue below, then the Claude Code inbox, then
an OpenCode experiment. Pi stays on typing.

## Follow-up issue

> **mira agent send to Codex: queue on the thread instead of typing (#303)**
>
> `mira agent send` types into a Codex TUI and guesses from the screen
> whether that is safe (#244, #246, #303). Codex 0.166 has `codex queue
> --thread <id> --message <text>`, which hands a message to the thread a
> running TUI has open. Measured in `docs/design/agent-send-channel.md`:
> it runs at once when idle, runs as its own turn after a running one
> (never a steer), and leaves a draft in the input box alone.
>
> **Change**
>
> - `src-tauri/src/handoff.rs` `send` and `deliver`: for a Codex pane
>   with a recorded `codex:<thread>` and a running Codex, run `codex
>   queue --thread <thread> --message <text>` (with the sender prefix as
>   today). Skip `screen_refusal`, the draft check and the at-work hold
>   for it.
> - Run it with the pane's environment, its `CODEX_HOME` above all (the
>   queue is `$CODEX_HOME/queue_1.sqlite`). A `.zshrc` can set it, so
>   take it from the pane's process, not the app's.
> - A remote pane: run it on the remote over ssh (as `cmux-core/src/ssh.rs`
>   already runs one-shot commands), with the remote's environment.
> - Keep the pane's counter (`AgentInfo::queued`) on the message until
>   the turn that carries it starts. Codex shows nothing while it waits.
> - `send --wait`: match the message to its turn by the notify's
>   `input-messages` content, not by arrival order. Two turns ending in
>   the same second had their notifies arrive out of order.
>
> **Fallbacks:** type as today when the pane has no thread yet (before
> its first turn `codex queue` fails, "no rollout found"), when `codex
> queue` exits non-zero or does not exist (an older Codex), and for
> every other harness. Never queue to a Codex that is not running.
>
> **Verify before relying on it:** Windows, a real ssh remote, Esc
> mid-turn with messages queued, and the first Codex version that has
> `codex queue`. (A bypass-permissions hold is a Claude Code concern and
> does not apply to Codex.)
>
> **Test:** a `src-tauri/crates/cmux-e2e/tests/local_model.rs` case with
> the real Codex on the local model: a send to an idle Codex runs; a
> send during a running turn (a `sleep` tool call) runs as its own turn
> after it, not inside it; a draft in the box is still there afterwards.
> Where possible, show it failing against today's typing path first (the
> draft and mid-turn cases).

**Built in #356**, as planned except where noted:

- `send` and the queue's deliverer hand a message to a running Codex with
  a recorded thread through `codex queue`, with the Codex process's
  `CODEX_HOME` and PATH, killed after 5 s; a remote pane's over ssh,
  under the login shell's environment there (its Codex's process is not
  seen from here). Every fallback above types as before, and so does
  `--now`, which asks for a steer.
- The count is kept until the turn carrying the message starts, read
  from the rollout. **Differs:** the rollout's turn start is not seen for
  a remote Codex, so the notify's `input-messages` at the turn's end is
  a second report of it, which also catches a start missed here.
- `send --wait` waits for the end of the turn carrying the message.
  **Differs:** matched by Codex's turn id once its start is seen, else by
  the exact text, one message an input, with ended turns remembered so a
  start read late or an end told twice takes nothing, not by the
  notify's content alone. A `mira` older than the notify's inputs (on a
  remote kept across an app update) gets the oldest handed message.
- **Added:** a typed message, Codex's fallbacks included, is checked
  after its Enter and fails the send ("typed but not submitted") when it
  is still in the box, with the pane's attention ring; the next messages
  wait behind it.
- Tests: the `handoff_` cases of `local_model.rs` on the real Codex
  0.173.0 and Claude Code 2.1.339, which CI runs (`local-model.yml`) on
  pull requests and daily against their latest releases. The typing path
  fails the draft case (the message waits behind the draft for good); the
  mid-turn case passes there too, by its screen-read hold.
- Esc: as under *Interrupt* above. Left as it is: nothing is lost or run
  twice, and the count and `--wait` say the message is still waiting.
- **Still unverified:** Windows (where Mirador sees no process, so it
  never hands over and always types), and a real ssh remote: the remote
  script is tested under a local `sh`, not over ssh against a remote
  Codex.

The Claude Code inbox (record the socket at `SessionStart`, post between
turns) gets an issue of its own.
